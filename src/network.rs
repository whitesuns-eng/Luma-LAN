#[path = "resilience.rs"]
mod resilience;
#[path="peer_relay.rs"] mod peer_relay;
#[path="transfer.rs"] mod transfer;
#[path="lab.rs"] mod lab;
pub(crate) use lab::Lab;
#[path="hub.rs"] mod hub;
#[path="link.rs"] mod link;
#[path="guard.rs"] mod guard;
use super::*;
use iroh::{
    Endpoint, EndpointAddr, RelayMap, RelayMode, RelayUrl, SecretKey, endpoint::Connection,
};
use packets::Inbox;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU8, Ordering},
};
use std::time::Instant;
use tokio::{
    sync::mpsc,
    time::{sleep, timeout},
};
type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
const ALPN: &[u8] = b"luma/2.1";
#[derive(Default, Clone)]
pub struct Peer {
    pub name: String,
    pub ms: u64,
    pub loss: Option<f32>,
    pub gap: u64,
    pub ready: bool,
}
#[derive(Default, Clone)]
pub struct Status {
    pub fps:Option<u32>,
    pub history:crate::pulse::History,
    pub memory:BTreeMap<String,[u16;4]>,
    pub regions:Option<[usize;4]>,
    pub session:u64,
    pub recovering:BTreeMap<u8,Instant>,
    pub incident:String,
    pub relayed:u64,pub last_relay:u8,
    pub cache:PeerCache,
    pub notify:bool,
    pub alerts:BTreeMap<u8,(u64,u32)>,
    pub reassign:Option<u8>,pub yield_to_peer:bool,
    pub policy:crate::policy::Policy,
    pub pending:BTreeMap<String,String>,
    pub devices:BTreeMap<u8,String>,
    pub command:Option<crate::policy::Request>,
    pub blocked:String,
    pub filtered:u64,

    pub coordinator:u8,
    pub directory_down:bool,
    pub discovery:BTreeMap<(u8,u16),Instant>,
    pub mtu:usize,
    pub roams:u64,
    pub traffic:Traffic,
    pub diag: BTreeMap<u8, Report>,
    pub log: VecDeque<String>,
    pub switches: u64,
    pub restored: u64,
    pub congested: u64,
    pub injection_drops: u64,
    pub nat: [String; 4],
    pub routes: Vec<String>,

    pub note: String,
    pub my: u8,
    pub subnet: u8,
    pub peers: BTreeMap<u8, Peer>,
    pub drops: u32,
    pub error: bool,
    pub roster: Vec<(u8, String)>,
}
type View = Arc<Mutex<Status>>;
fn flow(d:&[u8])->Option<(u8,u16,u16)>{
    if d.len()<20 || !matches!(d[9],6|17) || d[6]&0x3f!=0 || d[7]!=0{return None}
    let h=(d[0] as usize & 15)*4;
    if h<20||d.len()<h+(if d[9]==6{20}else{8}){return None}
    Some((d[9],u16::from_be_bytes([d[h],d[h+1]]),u16::from_be_bytes([d[h+2],d[h+3]])))
}
fn protected_service(d:&[u8])->bool{
    if !matches!(d.get(9),Some(6|17)){return false}
    flow(d).is_none_or(|(_,_,port)|matches!(port,135..=139|445|3389|5355|5985|5986))
}
fn port_allowed(d:&[u8],ports:&std::collections::BTreeSet<u16>)->bool{
    ports.is_empty() || flow(d).is_some_and(|(_,_,port)|ports.contains(&port))
}
fn destination(d: &[u8], net: u8, source: u8) -> Option<u8> {
    if d.len() < 20
        || d[0] >> 4 != 4
        || d[0] & 15 < 5
        || d.len() != u16::from_be_bytes([d[2], d[3]]) as usize
        || d[12..15] != [10, 186, net]
        || d[15] < 1
        || d[15] > 254
        || source != 0 && d[15] != source
    {
        return None;
    }
    if d[16..20] == [255; 4] || (224..=239).contains(&d[16]) {
        return Some(255);
    }
    if d[16..19] != [10, 186, net] || d[19] == 0 {
        return None;
    }
    Some(d[19])
}
struct Device(Arc<wintun::Session>);
impl Drop for Device {
    fn drop(&mut self) {
        let _ = self.0.shutdown();
    }
}
async fn attach(router: Router, mut input: mpsc::Receiver<Vec<u8>>, id: u8) -> Res<Device> {
    let ip = {
        let mut s = router.view.lock().unwrap();
        s.note = "Создаём адаптер…".into();
        format!("10.186.{}.{id}", s.subnet)
    };
    let a = tokio::task::spawn_blocking(move || device::adapter(&ip)).await??;
    let tun = Device(a.clone());
    let b = a.clone();
    let r = router.clone();
    let (queue,rx)=mpsc::channel(512);
    tokio::spawn(link::schedule(r,rx));
    let drops=router.view.clone();
    std::thread::spawn(move || {
        while let Ok(p) = b.receive_blocking() {
            if queue.try_send(p.bytes().to_vec()).is_err(){drops.lock().unwrap().congested+=1;}
        }
    });
    let stats=router.view.clone();
    tokio::spawn(async move {
        let mut batch=Vec::with_capacity(32);
        while input.recv_many(&mut batch,32).await>0 {
          for d in batch.drain(..){
            if let Ok(mut p) = a.allocate_send_packet(d.len() as u16) {
                p.bytes_mut().copy_from_slice(&d);
                a.send_packet(p);
            } else { stats.lock().unwrap().injection_drops += 1; }
          }
        }
    });
    let mut s = router.view.lock().unwrap();
    s.my = id;
    s.note = "Адаптер готов".into();
    Ok(tun)
}
fn derive(name: &str, pass: &str) -> [u8; 32] {
    let mut k = [0; 32];
    let salt = blake3::hash(name.trim().to_lowercase().as_bytes());
    argon2::Argon2::default()
        .hash_password_into(pass.as_bytes(), salt.as_bytes(), &mut k)
        .unwrap();
    k
}
pub fn subnet(room: &Room) -> u8 {
    derive(&room.name, &room.password)[0] % 250 + 1
}
struct Monitor(tokio::task::JoinHandle<()>);
impl Drop for Monitor {
    fn drop(&mut self) {
        self.0.abort();
    }
}
const REGIONS:[&str;4]=["euc1","use1","usw1","aps1"];
fn region_url(i:usize)->String{
    format!("https://{}-1.relay.n0.iroh-canary.iroh.link./",REGIONS[i])
}
fn rank_relays(samples:[[Option<u64>;3];4])->[usize;4]{
    let mut order=[3,0,1,2];
    order.sort_by_key(|&i|{
        let mut v=samples[i].map(|x|x.unwrap_or(u64::MAX));
        v.sort_unstable();
        v[1]
    });
    order
}
async fn relay_order()->[usize;4]{
    let Ok(client)=reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(850)).build() else{return [3,0,1,2]};
    let mut tasks=tokio::task::JoinSet::new();
    for i in 0..4{
        let c=client.clone();
        tasks.spawn(async move{
            let mut times=[None;3];
            for t in &mut times {
                let start=Instant::now();
                if let Ok(resp)=c.get(format!("{}/ping",region_url(i).trim_end_matches("./"))).send().await {
                    if resp.status().is_success() {
                        *t=Some(start.elapsed().as_millis() as u64);
                        let _=resp.bytes().await;
                    }
                }
            }
            (i,times)
        });
    }
    let mut samples=[[None;3];4];
    let _=timeout(Duration::from_millis(1150),async{
        while let Some(out)=tasks.join_next().await{if let Ok((i,t))=out{samples[i]=t;}}
    }).await;
    #[cfg(test)] println!("RELAY https_ms={samples:?}");
    rank_relays(samples)
}
#[test]
fn relay_selection_handles_failures(){
    let mut v=[[Some(48),Some(46),Some(500)],[Some(92);3],[Some(155);3],[Some(209);3]];
    assert_eq!(rank_relays(v)[0],0);
    v[0]=[Some(1),None,None];assert_eq!(rank_relays(v)[0],1);
    assert_eq!(rank_relays([[None;3];4])[0],3);
}
#[derive(Default,Clone)]
struct Servers {
    ranked:Option<[usize;4]>,
    urls:Vec<RelayUrl>,
    directory:Option<EndpointId>,
    device:Option<[u8;32]>,
}
impl Servers {
    fn parse(urls:&str,directory:&str)->Result<Self,String>{
        let mut cfg=Self::default();
        for item in urls.split_whitespace(){
            if cfg.urls.len()>=4 {return Err("До четырёх адресов VPS через пробел.".into())}
            let url=reqwest::Url::parse(item).map_err(|_|"Нужен адрес https://relay.example.org")?;
            if !item.starts_with("https://") || url.scheme()!="https" || url.host_str().is_none()
                || !url.username().is_empty() || url.password().is_some() || url.query().is_some()
                || url.fragment().is_some() || url.path()!="/" || item.contains('@') || item.contains('\\'){
                return Err("Нужен HTTPS-адрес без логина, пути и параметров.".into())
            }
            let relay:RelayUrl=url.as_str().parse().map_err(|_|"Некорректный адрес Iroh Relay")?;
            if !cfg.urls.contains(&relay){cfg.urls.push(relay);}
        }
        let id=directory.trim();
        if !id.is_empty(){
            if cfg.urls.is_empty(){return Err("Сначала укажи адрес VPS.".into())}
            cfg.directory=Some(id.parse().map_err(|_|"Проверь публичный ID координатора.")?);
        }
        Ok(cfg)
    }
    fn device_key(&self,i:usize)->Option<SecretKey>{
        self.device.map(|key|SecretKey::from_bytes(blake3::keyed_hash(&key,format!("luma14/client/{i}").as_bytes()).as_bytes()))
    }
}
pub(super) fn check_servers(urls:&str,dir:&str)->Result<(),String>{Servers::parse(urls,dir).map(|_|())}
fn directory_key(k:&[u8;32],i:usize)->SecretKey{
    SecretKey::from_bytes(blake3::keyed_hash(k,format!("luma21/host/{i}").as_bytes()).as_bytes())
}
pub(super) fn public_ids(room:&Room)->String {
    let k=*blake3::keyed_hash(&derive(&room.name,&room.password),b"luma-hub-v2").as_bytes();
    let cfg=Servers{device:Some(identity(room,&k).session),..Default::default()};
    let mut ids:Vec<_>=(0..4).map(|i|cfg.device_key(i).unwrap().public().to_string()).collect();
    if room.directory_id.trim().is_empty(){
        ids.extend((0..2).map(|i|directory_key(&k,i).public().to_string()));
    }
    ids.join("\n")
}
#[cfg(test)]
mod private_tests{
    use super::*;
    #[test]
    fn private_config_and_ids(){
        for value in ["http://example.org","https://guest@example.org","https://example.org/a","https://x/?y"]{
            assert!(check_servers(value,"").is_err());
        }
        let mut room=Room{identity:"device1".into(),name:"game".into(),password:"test".into(),..Default::default()};
        let a=public_ids(&room);assert_eq!(a.lines().count(),6);
        room.identity="device2".into();let b=public_ids(&room);
        assert_ne!(a.lines().next(),b.lines().next());assert_eq!(a.lines().last(),b.lines().last());
        room.directory_id=a.lines().last().unwrap().into();
        assert_eq!(public_ids(&room).lines().count(),4);
        assert!(check_servers("https://example.org:8443",&room.directory_id).is_ok());
        assert!(check_servers("",&room.directory_id).is_err());
    }
}
struct Route {
    online: Arc<AtomicU8>,
    _monitor: Monitor,
    ep: Endpoint,
    addr: EndpointAddr,
}
async fn paths(key: [u8; 32], host: bool, online: Arc<AtomicU8>, view: View,servers:&Servers) -> Res<Vec<Route>> {
    let mut routes = vec![];
    for i in 0..4 {
        routes.push(make_route(key, host, online.clone(), view.clone(), i,servers).await?);
    }
    Ok(routes)
}
async fn make_route(
    key: [u8; 32],
    host: bool,
    online: Arc<AtomicU8>,
    view: View,
    i: usize,
    servers:&Servers,
) -> Res<Route> {
    let region=if !host && i==3 {servers.ranked.map_or(i,|v|v[0])}else{i};
    let id = directory_key(&key,i);
    let relay:RelayUrl=if servers.urls.is_empty(){
        region_url(region).parse()?
    }else{servers.urls[i%servers.urls.len()].clone()};
    let mut builder = Endpoint::builder()
        .clear_discovery()
        .alpns(vec![ALPN.to_vec()])
        .relay_mode(RelayMode::Custom(RelayMap::from_iter([relay.clone()])));
    if host {
        builder = builder.secret_key(id.clone());
    }else if let Some(device)=servers.device_key(i){
        builder=builder.secret_key(device);
    }
    // Keep a wildcard lane for roaming. Alternate lanes follow the OS preferred source.
    if !host && i==3 { builder=builder.path_selection(iroh::endpoint::PathSelection::RelayOnly); }
    if !host && i==1 {
        if let Some(std::net::IpAddr::V4(ip))=link::source_ip(){
            if !ip.is_loopback() && !ip.is_unspecified() && ip.octets()[..2]!=[10,186]{
                builder=builder.bind_addr_v4(std::net::SocketAddrV4::new(ip,0));
            }
        }
    }
    let ep = builder.bind().await?;
    let e = ep.clone();
    let view2 = view.clone();
    let o = online.clone();
    let monitor = tokio::spawn(async move {
        loop {
            use iroh::Watcher;
            if let Some(rep) = e.net_report().get() {
                let txt = format!(
                    "UDP4 {}  UDP6 {}  NAT {}",
                    if rep.udp_v4 { "+" } else { "?" },
                    if rep.udp_v6 { "+" } else { "?" },
                    match rep.mapping_varies_by_dest_ipv4 {
                        Some(true) => "зависит от адреса",
                        Some(false) => "стабильный",
                        None => "н/д",
                    }
                );
                view2.lock().unwrap().nat[i] = txt;
            }
            if e.addr().relay_urls().next().is_some() {
                if o.fetch_or(1 << i, Ordering::Relaxed) & (1 << i) == 0 && cfg!(test) {
                    println!("online {host} {i}");
                }
            } else {
                o.fetch_and(!(1 << i), Ordering::Relaxed);
            }
            sleep(Duration::from_secs(2)).await;
        }
    });
    Ok(Route {
        online,
        _monitor: Monitor(monitor),
        ep,
        addr: EndpointAddr::new(servers.directory.unwrap_or_else(||id.public())).with_relay_url(relay),
    })
}
#[derive(Default,Clone)]
pub struct Traffic {
    pub up:u64, pub down:u64, pub control_up:u64, pub control_down:u64,
    pub datagrams:u64,
}
impl Traffic {
    fn record(&mut self,out:bool,len:usize,control:usize) {
        if out {self.up+=len as u64;self.control_up+=control as u64;}
        else {self.down+=len as u64;self.control_down+=control as u64;}
    }
    fn packet(&mut self,out:bool,d:&[u8]){
        self.datagrams+=1;
        let control=match d.first(){Some(6)=>0,Some(15)=>4.min(d.len()),_=>d.len()};
        self.record(out,d.len(),control);
    }
}
fn emit(c:&Connection,r:&Router,d:Vec<u8>)->Res<()>{
    let len=d.len();
    let code=d.first().copied();
    c.send_datagram(d.into())?;
    let mut s=r.view.lock().unwrap();
    s.traffic.datagrams+=1;
    s.traffic.record(true,len,match code{Some(6)=>0,Some(15)=>4,_=>len});
    Ok(())
}
async fn send(c: &Connection, d: &[u8],r:&Router) -> Res<()> {
    let mut s = c.open_uni().await?;
    s.write_all(d).await?;
    s.finish()?;
    r.view.lock().unwrap().traffic.record(true,d.len(),d.len());
    Ok(())
}
async fn read(c: &Connection,r:&Router) -> Res<Vec<u8>> {
    let bytes=c.accept_uni().await?.read_to_end(if r.hub{262144}else{65536}).await?;
    r.view.lock().unwrap().traffic.record(false,bytes.len(),bytes.len());
    Ok(bytes)
}
fn proof(k: &[u8; 32]) -> [u8; 32] {
    *blake3::keyed_hash(k, b"guest access").as_bytes()
}

use crate::advanced::Options;
use crate::fec;
use iroh::{EndpointId, Watcher, endpoint::ConnectionType};
const REG: [&str; 4] = ["A", "B", "C", "D"];
type Port = mpsc::Sender<Vec<u8>>;
type Lane = (u8, usize);
pub(super) type PeerCache=BTreeMap<u8,(String,String,BTreeMap<usize,EndpointId>)>;
type Directory = BTreeMap<u8, (String, BTreeMap<usize, EndpointId>, u32)>;
#[derive(Default, Clone)]
pub struct Report {
    pub path: String,
    pub pin:Option<usize>,pub backup:String,pub burst:bool,pub copies:u64,
    pub jitter: f32,
    pub tx: u64,
    pub rx: u64,
    pub saved: u64,
    pub overhead: u64,
    pub block: u8,
    pub samples: Arc<VecDeque<(u64, f32, f32)>>,
    pub fault:String,
    pub speed: (u64, u64),
    speed_base: (u64, u64),
    pub measured: Option<f64>,
}
#[derive(Default, Clone)]
struct Health {
    recovered_window:bool,
    progress:Option<(u32,Instant)>,
    inbound:Option<Instant>,
    echo:Option<(Instant,u32)>,
    fragment:usize,
    idle:bool,
    rtt: u64,
    loss: f32,
    jitter: f32,
    kind: &'static str,
    ready: bool,
    block: u8,
}
impl Health {
    fn routing_loss(&self)->f32{if self.recovered_window{self.loss.min(1.)}else{self.loss}}
    fn score(&self, gap: u64) -> u32 {
        (self.rtt as f32
            + self.jitter * 2.4 + (self.jitter-12.).max(0.) * 1.6
            + self.routing_loss() * 10.
            + (if self.kind == "P2P" { 0. } else { 12. })) as u32
            + gap.min(5) as u32 * 220
    }
}
struct Path {
    tx: Port,
    remote: EndpointId,
    connection: usize,
    ack: Instant,
    h: Health,
    name: String,
}
#[derive(Default)]
struct Board {
    activity:BTreeMap<u8,Instant>,
    guard: guard::Guard,
    origin: u32,
    numbers: BTreeMap<u8, u64>,
    buffers: BTreeMap<u8, (u32, resilience::Buffer)>,
    protect: BTreeMap<u8, Option<Instant>>,
    changed: BTreeMap<u8, Instant>,
    leases: BTreeMap<u8, ([u8; 32], Instant)>,
    lanes: BTreeMap<Lane, Path>,
    selected: BTreeMap<u8, usize>,
    directory: Directory,
    pending: BTreeMap<u8, VecDeque<(Instant, Vec<u8>)>>,
    down: BTreeMap<u8, Instant>,
    nick: String,
    member: u8,
    stamp: u64,
    epoch: u64,
    known: Option<Instant>,
    since: Option<Instant>,
    probe: Option<(u8, Instant)>,
    test_token: Option<(u8, u32)>,
}
impl Board {
    fn lease(&mut self, token: [u8; 32], preferred: u8) -> Option<u8> {
        self.leases.retain(|i, (_, t)| {
            t.elapsed().as_secs() < 180 || self.lanes.keys().any(|k| k.0 == *i)
        });
        let existing = self
            .leases
            .iter()
            .find(|(_, v)| v.0 == token)
            .map(|(i, _)| *i);
        let id = existing.or_else(|| {
            std::iter::once(preferred)
                .chain(2..=254)
                .find(|n| (2..=254).contains(n) && !self.leases.contains_key(n))
        })?;
        self.leases.insert(id, (token, Instant::now()));
        Some(id)
    }
    fn pick(&self, id: u8, smart: bool) -> Option<usize> {
        let choices = self.lanes.iter().filter(|((n, _), v)| {
            *n == id && !v.tx.is_closed() && v.h.ready && v.ack.elapsed() < Duration::from_secs(6)
        });
        let (best, p) = choices.min_by_key(|(k, p)| {
            (
                Self::stale(p),
                if smart {
                    self.cost(**k,p).saturating_add(if k.1==3||p.h.kind=="RELAY"{40}else{0})
                } else {
                    k.1 as u32
                },
            )
        })?;
        if let Some(&old) = self.selected.get(&id) {
            if let Some(o) = self.lanes.get(&(id, old)) {
                let locked = self
                    .changed
                    .get(&id)
                    .is_some_and(|t| t.elapsed().as_millis() < 8000 && !(old==3 && best.1!=3));
                if o.h.ready && !o.tx.is_closed()
                    && o.ack.elapsed().as_secs() < 6
                    && (Self::stale(p)
                        || (locked && !Self::stale(o))
                        || (!Self::stale(o)
                            && (!smart
                                || locked
                                || o.h.score(0) <= p.h.score(0).saturating_add(if old==3 {20}else{68}))))
                {
                    return Some(old);
                }
            }
        }
        Some(best.1)
    }
    fn directory(&self) -> Directory {
        let mut d = Directory::new();
        for (&(id, i), p) in &self.lanes {
            let v = d.entry(id).or_insert((p.name.clone(), BTreeMap::new(), 0));
            v.1.insert(i, p.remote);
            if self.selected.get(&id) == Some(&i) {
                v.2 = p.h.score(p.ack.elapsed().as_secs()) / 10 * 10;
            }
        }
        d
    }
}
fn event(s: &mut Status, text: String) {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        % 86400;
    if s.log.len() == 30 {
        s.log.pop_front();
    }
    s.log.push_back(format!(
        "{:02}:{:02}:{:02}  {}",
        t / 3600,
        t / 60 % 60,
        t % 60,
        text
    ));
}
#[derive(Clone)]
struct Router {
    relay:Arc<Mutex<peer_relay::RelayState>>,
    files:Arc<Mutex<transfer::Files>>,
    replies:Arc<Mutex<BTreeMap<(u8,u8,u16,u16),Instant>>>,
    seed:[u8;32],
    servers:Servers,
    hub:bool,
    hints:Arc<Mutex<BTreeMap<u8,(usize,Instant)>>>,
    local:Arc<Mutex<BTreeMap<usize,(Endpoint,EndpointAddr)>>>,
    host: bool,
    view: View,
    board: Arc<Mutex<Board>>,
    inject: Port,
    opts: Arc<Mutex<Options>>,
}
impl Router {
    fn new(host: bool, nick: String, v: View, inject: Port, opts: Arc<Mutex<Options>>) -> Self {
        Self {
            host,files:Default::default(),relay:Default::default(),
            replies:Default::default(),seed:[0;32],servers:Servers::default(),hub:false,hints:Default::default(),local:Default::default(),
            view: v,
            board: Arc::new(Mutex::new(Board {
                nick,
                member: if host { 1 } else { 0 },
                epoch: rand_epoch(),
                origin: rand_epoch() as u32,
                ..Default::default()
            })),
            inject,
            opts,
        }
    }
    fn route(&self, d: Vec<u8>, via: u8) {
        let (net, my) = {
            let s = self.view.lock().unwrap();
            (s.subnet, s.my)
        };
        if my == 0 {
            return;
        }
        let source = if via == 0 {
            my
        } else if !self.hub && !self.host && via == 1 {
            0
        } else {
            via
        };
        let Some(dst) = destination(&d, net, source) else {
            return;
        };
        if self.hub && via==0 && dst!=255 {
            if let Some((proto,source,service))=flow(&d){
                let track={let s=self.view.lock().unwrap();
                    !s.policy.ports_for(s.devices.get(&dst)).is_empty() &&
                    (s.policy.ports_for(s.devices.get(&my)).is_empty()||s.policy.ports_for(s.devices.get(&my)).contains(&service))};
                if track{
                    let mut flows=self.replies.lock().unwrap();
                    if flows.len()>=2048 {flows.retain(|_,t|t.elapsed().as_secs()<120);}
                    if flows.len()<2048{flows.insert((dst,proto,service,source),Instant::now());}
                }
            }
        }
        if self.hub && via!=0 {
            let mut s=self.view.lock().unwrap();
            let reply=||dst==my && flow(&d).is_some_and(|(proto,remote,local)|{
                let h=(d[0] as usize&15)*4;
                (s.policy.ports_for(s.devices.get(&my)).is_empty()||s.policy.ports_for(s.devices.get(&my)).contains(&remote)) && (proto!=6||d[h+13]&16!=0) &&
                    self.replies.lock().unwrap().get(&(via,proto,remote,local)).is_some_and(|t|t.elapsed().as_secs()<120)
            });
            let reject=(self.opts.lock().unwrap().shield && protected_service(&d)) || !s.blocked.is_empty() || (!s.devices.is_empty() && !s.devices.contains_key(&via)) ||
                (s.policy.isolated && !s.devices.get(&via).is_some_and(|id|s.policy.manager(id))
                    && !s.devices.get(&my).is_some_and(|id|s.policy.manager(id))) ||
                (!port_allowed(&d,s.policy.ports_for(s.devices.get(&via)))&&!reply());
            if reject {s.filtered+=1;let now=crate::policy::now();let a=s.alerts.entry(via).or_default();if now.saturating_sub(a.0)>=60{*a=(now,0);}a.1=a.1.saturating_add(1);return;}
        }
        if dst==255 && via!=0 {
            if let Some(port)=link::discovery(&d) {
                let mut s=self.view.lock().unwrap();
                s.discovery.retain(|_,t|t.elapsed()<Duration::from_secs(30));
                if s.discovery.len()<128 {s.discovery.insert((via,port),Instant::now());}
            }
        }
        if via != 0 && (dst == my || dst == 255) && d[15] != my {
            if !self.host || dst==my {
                if self.inject.try_send(d).is_err(){self.view.lock().unwrap().injection_drops+=1;}
                return
            }
            if self.inject.try_send(d.clone()).is_err() { self.view.lock().unwrap().injection_drops += 1; }
        }
        if (!self.host && via != 0) || dst == my {
            return;
        }
        let mut b = self.board.lock().unwrap();
        let duplicate = self.opts.lock().unwrap().duplicate;
        let targets = if (self.hub || self.host) && dst == 255 {
            b.selected
                .keys()
                .copied()
                .filter(|id| *id != via)
                .collect::<Vec<_>>()
        } else if !self.hub && !self.host && (dst == 255 || !b.selected.contains_key(&dst)) {
            vec![1]
        } else {
            vec![dst]
        };
        let mut frame=Some(d);
        let count=targets.len();
        for (index,target) in targets.into_iter().enumerate() {
            let d=if index+1==count{frame.take().unwrap()}else{frame.as_ref().unwrap().clone()};
            if self.hub && via==0 && dst!=255 && b.backups(target,usize::MAX)[0].is_none() && self.via_peer(&b,target,&d){continue}
            if b.selected.contains_key(&target) && !b.silent(target) {
                b.resume_recent(target,duplicate);
                if !b.forward(target, d, duplicate) {
                    self.view.lock().unwrap().congested += 1;
                }
            } else if (self.hub && b.directory.contains_key(&target)) || target == 1 || b.leases.contains_key(&target) {
                b.hold_recent(target,&d);
            }
        }
    }
    fn maintenance(&self) {
        let opts = self.opts.lock().unwrap().clone();
        let mut b = self.board.lock().unwrap();
        let mut s = self.view.lock().unwrap();
        if !self.hub && !self.host && b.known.is_some_and(|t| t.elapsed().as_secs() > 180) {
            b.directory.clear();
            s.roster.clear();
        }
        let ids = b
            .lanes
            .keys()
            .map(|k| k.0)
            .chain(b.selected.keys().copied()).chain(s.recovering.keys().copied())
            .collect::<std::collections::BTreeSet<_>>();
        let sample = b
            .since
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
        if sample {
            s.notify=opts.notify;
            b.since = Some(Instant::now());
            s.routes.clear();
        }
        for id in ids {
            if opts.record {if let Some(m)=s.devices.get(&id).and_then(|k|s.memory.get(k)){b.guard.memory.insert(id,*m);}else{b.guard.memory.remove(&id);}}
            b.watch(id,&opts,sample,&mut s);
            if !b.silent(id) {s.recovering.remove(&id);}
            else if s.peers.contains_key(&id) {
                if s.recovering.entry(id).or_insert_with(Instant::now).elapsed().as_secs()>=8 {
                    s.peers.remove(&id);
                    s.recovering.remove(&id);
                }
            }
            let mut new = b.guarded(id, opts.smart);
            if self.hub && opts.smart && !b.selected.contains_key(&id) && !b.down.contains_key(&id) {
                if new.is_some() {
                    let elapsed=b.guard.startup.entry(id).or_insert_with(Instant::now).elapsed();
                    let ready=b.lanes.iter().filter(|((who,_),p)|*who==id&&p.h.ready&&!Board::stale(p)&&p.h.rtt>0).count();
                    if elapsed<Duration::from_millis(if ready>=2{180}else{650}){continue}
                    let Some(i)=new else{continue};
                    let rtt=b.lanes[&(id,i)].h.rtt;
                    b.guard.anomaly(id,format!("initial_choice lane={i} rtt_ms={rtt}"),opts.record);
                    b.guard.startup.remove(&id);
                }else{b.guard.startup.remove(&id);}
            }
            let old = b.selected.get(&id).copied();
            if !self.hub && !self.host && id != 1 {
                if !opts.mesh {
                    new = None;
                }
                if let (Some(i), Some(host), Some(v)) = (
                    new,
                    b.selected.get(&1).and_then(|i| b.lanes.get(&(1, *i))),
                    b.directory.get(&id),
                ) {
                    if Board::stale(&b.lanes[&(id,i)]) && !Board::stale(host){new=None;}
                    else if opts.smart && !b.guard.pins.contains_key(&id)
                        && v.2 > 0
                        && b.lanes[&(id, i)].h.score(0)
                            > host
                                .h
                                .score(host.ack.elapsed().as_secs())
                                .saturating_add(v.2)
                                .saturating_add(if old.is_some() { 20 } else { 5 })
                    {
                        new = None;
                    }
                }
            }
            if new!=old{
                b.guard.anomaly(id,format!("route {} -> {}",guard::label(old),guard::label(new)),opts.record);
                if old.is_some() && opts.burst {b.guard.burst(id);}
            }
            match new {
                Some(i) => {
                    if old != new {
                        b.selected.insert(id, i);
                        b.changed.insert(id, Instant::now());
                        if old.is_some() {
                            b.protect.insert(id, Some(Instant::now()));
                        }
                        if old.is_some() {
                            s.switches += 1;
                            event(&mut s, format!(".{id} → {}", REG[i]));
                        } else if let Some(t) = b.down.remove(&id) {
                            b.guard.anomaly(id,format!("reconnect after_ms={}",t.elapsed().as_millis()),opts.record);
                            s.restored += 1;
                            event(
                                &mut s,
                                format!(".{id} снова в сети за {:.1} с", t.elapsed().as_secs_f32()),
                            );
                        } else {
                            event(&mut s, format!(".{id} подключён"));
                        }
                    }
                    if b.pending.contains_key(&id) && !b.silent(id) {b.resume_recent(id,opts.duplicate);}
                    if new!=old {b.watch(id,&opts,false,&mut s);}
                    let p = &b.lanes[&(id, i)];
                    let h = &p.h;
                    s.peers.insert(
                        id,
                        Peer {
                            name: p.name.clone(),
                            ms: h.rtt,
                            loss: Some(h.loss),
                            gap: p.ack.elapsed().as_secs(),
                            ready: true,
                        },
                    );
                    let r = s.diag.entry(id).or_default();
                    r.fault=if b.guard.incidents.get(&id).is_some_and(|x|x.1){"Нет ответа ни по одному маршруту"}
                        else if b.guard.incidents.contains_key(&id){"Сбой отдельного маршрута · проверь резерв"}
                        else if h.loss>=2. || h.jitter>=12. {"Нестабильная доставка до участника"}
                        else if h.kind=="RELAY"{"Прямой UDP не установлен · проверь NAT с обеих сторон"}
                        else{"Маршрут отвечает"}.into();
                    r.path = format!("{} · {}", h.kind, REG[i]);
                    r.pin=b.guard.pins.get(&id).copied();
                    r.backup=(0..4).filter(|&j|b.warming(id,j)).map(|j|REG[j]).collect::<Vec<_>>().join(" + ");
                    if r.backup.is_empty(){r.backup="—".into();}
                    r.burst=b.guard.active(id);r.copies=b.guard.copies.get(&id).copied().unwrap_or_default();
                    r.block = h.block;
                    r.jitter = h.jitter;
                    if sample {
                        let samples=Arc::make_mut(&mut r.samples);
                        if samples.len()>=1800{samples.pop_front();}
                        samples.push_back((h.rtt, h.loss, h.jitter));
                        r.speed = (r.tx - r.speed_base.0, r.rx - r.speed_base.1);
                        r.speed_base = (r.tx, r.rx);
                    }
                }
                None => {
                    if old.is_some() {
                        b.selected.remove(&id);
                        if !s.recovering.contains_key(&id){s.peers.remove(&id);}
                        let fallback = !self.hub && !self.host && id != 1 && b.selected.contains_key(&1);
                        if fallback {
                            s.switches += 1;
                            event(&mut s, format!(".{id} через хоста"));
                        } else {
                            b.guard.anomaly(id,"disconnect".into(),opts.record);
                            b.down.insert(id, Instant::now());
                            s.drops += 1;
                            event(&mut s, format!(".{id} нет ответа"));
                        }
                    }
                }
            }
        }
        if sample {
            let stamp=Instant::now();
            let traffic=(s.traffic.up,s.traffic.down);
            let mut rows=BTreeMap::new();
            for (&(id,i),p) in &b.lanes {
                if i>=4 || !p.h.ready{continue}
                let row=rows.entry(id).or_insert_with(||crate::pulse::Sample::new(stamp,traffic));
                row.lanes[i]=crate::pulse::Lane{
                    ms:p.h.rtt.min(65535) as u16,
                    echo:p.h.echo.filter(|(t,_)|t.elapsed().as_secs()<2).map(|(_,x)|x as u16),
                    jitter:p.h.jitter as u16, loss:p.h.loss, live:!Board::stale(p)&&!p.tx.is_closed(),
                    relay:i==3||p.h.kind=="RELAY",mtu:p.h.fragment as u16
                };
                if b.selected.get(&id)==Some(&i){row.active=Some(i);}
            }
            for (&id,_) in &s.recovering{rows.entry(id).or_insert_with(||crate::pulse::Sample::new(stamp,traffic));}
            for (id,mut row) in rows{
                let key=s.devices.get(&id).cloned().unwrap_or_default();
                if let Some(d)=s.diag.get(&id){row.copies=d.copies;row.saved=d.saved;}
                if opts.record{row.fps=s.fps;}
                row.local=s.congested+s.injection_drops;
                if !key.is_empty() && (s.memory.contains_key(&key)||s.memory.len()<254) {
                    let memo=s.memory.entry(key.clone()).or_default();
                    for (i,p) in row.lanes.iter().enumerate(){
                        if p.live && p.ms>0 {
                            let score=(p.ms as u32+2*p.jitter as u32+(p.loss*10.) as u32).min(2000);
                            memo[i]=if memo[i]==0{score as u16}else{((memo[i] as u32*15+score+8)/16) as u16};
                        }
                    }
                    b.guard.memory.insert(id,*memo);
                }
                s.history.push(id,&key,row);
            }
            for (&(id, i), p) in &b.lanes {
                s.routes.push(format!(
                    "{} .{}  {}  {}  {} мс  {:.1}%",
                    if b.selected.get(&id) == Some(&i) {
                        "*"
                    } else {
                        " "
                    },
                    id,
                    REG[i],
                    p.h.kind,
                    p.h.rtt,
                    p.h.loss
                ));
            }
        }
        s.discovery.retain(|_,t|t.elapsed()<Duration::from_secs(30));
        if self.hub && !s.blocked.is_empty(){s.note=s.blocked.clone();}else if self.hub && s.my!=0 {s.note=if s.directory_down {"VPS недоступен · повтор подключения"}else if s.coordinator==255 {"Хаб · координатор VPS"}else if s.coordinator==s.my {"Хаб · координатор"} else {"Хаб · прямые соединения"}.into();} else if !self.host && s.my != 0 {
            s.note = if b.selected.contains_key(&1) {
                "Адаптер готов".into()
            } else {
                "Восстановление связи с хостом…".into()
            };
        }
    }
}
fn rand_epoch() -> u64 {
    u64::from_str_radix(&device::code()[..16], 16).unwrap()
}
#[derive(Serialize, Deserialize)]
struct Join {
    key: [u8; 32],
    session: [u8; 32],
    preferred: u8,
    nick: String,
}
#[derive(Serialize, Deserialize)]
struct Welcome {
    slot: u8,
    nick: String,
    epoch: u64,
}
#[derive(Serialize, Deserialize)]
struct Roster {
    epoch: u64,
    serial: u64,
    peers: Directory,
}
fn kind(ep: &Endpoint, c: &Connection) -> &'static str {
    match ep.conn_type(c.remote_id()).map(|mut w| w.get()) {
        Some(ConnectionType::Direct(_)) => "P2P",
        Some(ConnectionType::Mixed(..)) => "MIX",
        Some(ConnectionType::Relay(_)) => "RELAY",
        _ => "…",
    }
}

async fn roster_task(c: Connection, r: Router) -> Res<()> {
    loop {
        let mut stream = c.accept_uni().await?;
        let Ok(Ok(bytes)) = timeout(Duration::from_secs(3), stream.read_to_end(65536)).await else { continue };
        r.view.lock().unwrap().traffic.record(false,bytes.len(),bytes.len());
        let msg: Roster = serde_json::from_slice(&bytes)?;
        let mut b = r.board.lock().unwrap();
        if b.epoch != msg.epoch || b.stamp >= msg.serial {
            continue;
        }
        b.stamp = msg.serial;
        b.known = Some(Instant::now());
        let mut s = r.view.lock().unwrap();
        s.roster = msg.peers.iter().map(|(id, v)| (*id, v.0.clone())).collect();
        b.directory = msg.peers;
    }
}
async fn channel(
    ep: Endpoint,
    c: Connection,
    r: Router,
    id: u8,
    i: usize,
    name: String,
) -> Res<()> {
    let tag = c.stable_id();
    let (tx, rx) = mpsc::channel(256);
    {
        let mut b = r.board.lock().unwrap();
        b.lanes.insert(
            (id, i),
            Path {
                remote: c.remote_id(),
                name,
                tx,
                connection: tag,
                ack: Instant::now(),
                h: Health::default(),
            },
        );
    }
    let _roster = if !r.hub && !r.host && id == 1 {
        let c = c.clone();
        let r = r.clone();
        Some(Monitor(tokio::spawn(async move {
            let _ = roster_task(c, r).await;
        })))
    } else {
        None
    };
    // Supervise independently so a stuck pump can be interrupted without restarting other peers.
    let supervisor = {
        let rc=r.clone();
        let conn=c.clone();
        let endpoint=ep.clone();
        Monitor(tokio::spawn(async move {
            loop {
                sleep(Duration::from_millis(200)).await;
                let mut b=rc.board.lock().unwrap();
                if b.lanes.get(&(id,i)).is_none_or(|p|p.connection!=tag){break}
                let age=b.lanes[&(id,i)].ack.elapsed();
                if age>=Duration::from_millis(950) && b.guard.refresh.get(&id).is_none_or(|t|t.elapsed().as_secs()>=4) {
                    b.guard.refresh.insert(id,Instant::now());
                    let e=endpoint.clone();
                    tokio::spawn(async move{e.network_change().await;});
                }
                if b.restart_due(id,i,tag) && b.guard.restart.get(&id).is_none_or(|t|t.elapsed().as_millis()>850) {
                    if let Some(j)=b.backups(id,i)[0] {
                        if b.selected.get(&id)==Some(&i) {
                            b.selected.insert(id,j);
                            b.guard.note(id,format!("handoff {i} -> {j}"));
                        }
                    } else if age.as_secs()<12 && (i==3 || b.selected.get(&id)==Some(&i)) {continue}
                    b.guard.restart.insert(id,Instant::now());
                    b.guard.note(id,format!("watchdog reconnect {}",REG[i]));
                    conn.close(0u32.into(),b"probe timeout");
                    break
                }
            }
        }))
    };
    if r.hub {
        r.files.lock().unwrap().links.insert((id,i),c.clone());
        tokio::spawn(transfer::receive_loop(c.clone(),r.clone(),id,i));
    }
    let result = pump(&ep, &c, &r, id, i, tag, rx).await;
    drop(supervisor);
    {
        let mut b = r.board.lock().unwrap();
        if b.lanes.get(&(id, i)).is_some_and(|p| p.connection == tag) {
            b.lanes.remove(&(id, i));
            r.files.lock().unwrap().links.remove(&(id,i));
            b.guard.healthy.remove(&(id,i));b.guard.warm.remove(&(id,i));
            let record=r.opts.lock().unwrap().record;
            let remaining=b.lanes.keys().filter(|k|k.0==id).count();
            b.guard.anomaly(id,format!("closed lane={i} remaining={remaining}"),record);
            if let Some(lease) = b.leases.get_mut(&id) {
                lease.1 = Instant::now();
            }
        }
    }
    c.close(0u32.into(), b"retry");
    result
}
fn quality_flags(ms:u64,base:f64,loss:f32,jitter:f32)->u8 {
    u8::from(ms>=180 || (base>0. && ms as f64>=base+30. && ms as f64>=base*1.5))
        | (u8::from(jitter>=15.)<<1) | (u8::from(loss>0.)<<2)
}
#[test]
fn detect_quality(){assert_eq!(quality_flags(30,25.,0.,1.),0);assert_eq!(quality_flags(80,25.,1.,18.),7);}
fn pulse_ms(h:&Health,age:u64,hot:bool)->u64 {
    if !hot {return 40}
    if age>=30 || h.jitter>=12. || h.loss>=2. {10} else {20}
}
async fn pump(
    ep: &Endpoint,
    c: &Connection,
    r: &Router,
    id: u8,
    i: usize,
    tag: usize,
    mut rx: mpsc::Receiver<Vec<u8>>,
) -> Res<()> {
    // Never block datagrams on a reliable control stream. Keep only the newest snapshot.
    let (roster_tx, mut updates) = tokio::sync::watch::channel(None::<Vec<u8>>);
    let _publisher = if r.host {
        let conn = c.clone();
        let router = r.clone();
        Some(Monitor(tokio::spawn(async move {
            while updates.changed().await.is_ok() {
                let snapshot = updates.borrow_and_update().clone();
                if let Some(bytes) = snapshot {
                    if !matches!(timeout(Duration::from_secs(3),send(&conn,&bytes,&router)).await, Ok(Ok(_))) {
                        router.board.lock().unwrap().guard.note(id,format!("roster_send_failed lane={i}"));
                    }
                }
            }
        })))
    } else { None };
    let mut flags=0u8;
    let mut advertised:Option<(usize,Instant)>=None;
    let mut baseline=0f64;
    let mut waking:Option<Instant>=None;
    let mut idle_before=false;
    let mut previous_beat=Instant::now();
    let mut fast = tokio::time::interval(Duration::from_millis(20));
    fast.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut warm=tokio::time::interval(Duration::from_secs(1));
    let mut compact=false;
    let started=Instant::now();
    let mut sent_at=started;
    let mut game_probe=false;
    let mut warm_round=0u32;
    warm.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut nonce = 0u32;
    let mut confirmed = 0u32;
    let mut beat = tokio::time::interval(Duration::from_millis(500));
    let mut flush = tokio::time::interval(Duration::from_millis(20));
    beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last = Instant::now();
    let mut ping = 0u32;
    let mut seq = 0u32;
    let mut probes: VecDeque<(u32, bool)> = VecDeque::new();
    let mut enc = fec::Encoder::default();
    let mut dec = fec::Decoder::default();
    let mut inbox = Inbox::default();
    let mut prev = Directory::new();
    let mut h = Health::default();
    let mut eco=false;
    let mut protection=0f32;
    let mut mtu=link::Mtu::default();
    let mut redundancy=link::Redundancy::default();
    let mut stamps=[None::<(u32,Instant)>;16];
    let mut remote_loss = 0f32;
    let (mut tx, mut received, mut overhead, mut recovered) = (0u64, 0u64, 0u64, 0u64);
    let mut incoming_test: Option<(u32, u32)> = None;
    let mut checking: Option<(u32, Instant)> = None;
    let mut test_tick = tokio::time::interval(Duration::from_millis(1));
    test_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
        _=warm.tick()=>{
            let standby={let b=r.board.lock().unwrap();b.warming(id,i)};
            if standby && !compact {let mut d=vec![0u8;1000];d[0]=9;d[1..5].copy_from_slice(&nonce.to_be_bytes());emit(c,r,d)?;}
        }
        _=fast.tick()=>{
        let (hot,idle)={
            let mut board=r.board.lock().unwrap();
            let uncertain=board.guard.incidents.contains_key(&id) || last.elapsed().as_millis()>700;
            let hot=uncertain||board.selected.get(&id)==Some(&i)||board.warming(id,i);
            let idle=!uncertain && board.activity.get(&id).unwrap_or(&started).elapsed()>=Duration::from_secs(3)
                && h.ready && h.loss<2. && h.jitter<12. && last.elapsed()<Duration::from_millis(740);
            if idle_before && !idle{waking=Some(Instant::now());}
            idle_before=idle;
            if waking.is_some_and(|t|last>=t||t.elapsed().as_millis()>=(h.rtt*2+100).clamp(200,650) as u128){waking=None;}
            if let Some(p)=board.lanes.get_mut(&(id,i)){if p.connection==tag {p.h.idle=idle||waking.is_some();}}
            (hot,idle)
        };
        h.idle=idle;
        let period=if eco&&!hot{80}else{pulse_ms(&h,last.elapsed().as_millis() as u64,hot)};
        let idle_ms=if h.kind=="RELAY"{300}else if eco{620}else{410};
        fast.reset_after(Duration::from_millis(if idle{idle_ms}else{period}));
        if idle && sent_at.elapsed()<Duration::from_millis(idle_ms-5){continue}
        if game_probe && sent_at.elapsed()<Duration::from_millis(period) {
            fast.reset_after(Duration::from_millis(period).saturating_sub(sent_at.elapsed()).max(Duration::from_millis(1)));
            continue
        }
        game_probe=false;sent_at=Instant::now();
        nonce=nonce.wrapping_add(1);let mut data=vec![7];data.extend(nonce.to_be_bytes());emit(c,r,data)?;} frame=rx.recv()=>{
        let Some(d)=frame else{break};seq=seq.wrapping_add(1);tx+=d.len()as u64;
        if h.idle{h.idle=false;fast.reset_immediately();}
        let size=mtu.size(link::part(c.max_datagram_size(),r.hub));
        for part in packets::sized_frames(&d,seq,size){
        let(data,extra)=enc.encode(&part,h.block);
        if compact && sent_at.elapsed()>=Duration::from_millis(15) && data.len()<=1100 {
            nonce=nonce.wrapping_add(1);
            let mut packet=vec![15];packet.extend(nonce.to_be_bytes());packet.extend(&data);
            emit(c,r,packet)?;game_probe=true;sent_at=Instant::now();
            fast.reset_after(Duration::from_millis(pulse_ms(&h,last.elapsed().as_millis() as u64,true)));
        } else {emit(c,r,[&[6u8][..],&data].concat())?;}
        if let Some(p)=extra{overhead+=p.len()as u64;emit(c,r,[&[6u8][..],&p].concat())?;}
        }
        }
        _=flush.tick()=>{for p in enc.flush_all(h.block!=0){overhead+=p.len()as u64;emit(c,r,[&[6u8][..],&p].concat())?;}}
        _=test_tick.tick(),if checking.is_some()=>{
        if let Some((token,start))=checking{
        let end=start.elapsed()>=Duration::from_secs(2);
        let mut b=vec![if end{4}else{3}];b.extend(token.to_be_bytes());
        if !end{b.resize(1000,0);}else{checking=None}
        emit(c,r,b)?;
        }
        }
        msg=c.read_datagram()=>{
        let data=msg?;

        r.view.lock().unwrap().traffic.packet(false,&data);
        if data.len()<5{continue}
        let num=u32::from_be_bytes(data[1..5].try_into()?);
        let now=Instant::now();
        h.inbound=Some(now);
        // Only advancing peer probes prove forward progress. A late echo
        // or a reordered packet can be in flight after an outage.
        if (data[0]==7&&data.len()==5||data[0]==15&&data.len()>5)
            && h.progress.is_none_or(|(n,_)|(num.wrapping_sub(n) as i32)>0){
            h.progress=Some((num,now));
        }
        if let Some(p)=r.board.lock().unwrap().lanes.get_mut(&(id,i)){
            if p.connection==tag{p.h.inbound=h.inbound;p.h.progress=h.progress;}
        }
        match data[0]{
        20 if r.servers.ranked.is_some() && data.len()==6 && data[1..5]==*b"LR56" && data[5]<4=>{
            r.hints.lock().unwrap().insert(id,(data[5] as usize,Instant::now()));
        }
        17..=19 if r.hub=>r.relay_in(id,&data),
        16 if data.len()==37 && r.hub && r.servers.directory.is_none()=>{
            let mut s=r.view.lock().unwrap();
            let same=data[5..]==s.policy.same_rules_tag();
            if s.my==s.coordinator && id<s.my && s.devices.contains_key(&id) && same && data[1..5]==*b"LL16"{
                s.yield_to_peer=true;
            }
        }
        11 if data.as_ref()==b"\x0bLL15"=>{emit(c,r,b"\x0cLL15".to_vec())?;}
        12 if data.as_ref()==b"\x0cLL15"=>{compact=true;}
        13 if matches!(data.len(),64|1000)=>{remote_loss=data[5] as f32;let mut reply=data[..6].to_vec();reply[0]=14;emit(c,r,reply)?;}
        9 if data.len()==1000=>{let mut b=data[..5].to_vec();b[0]=10;emit(c,r,b)?;} 10 if data.len()==5=>{if num<=nonce&&nonce-num<50{r.board.lock().unwrap().guard.warm.insert((id,i),Instant::now());}} 7 if data.len()==5=>{let mut b=data.to_vec();b[0]=8;emit(c,r,b)?;} 8 if data.len()==5&&num>confirmed&&num<=nonce=>{let missed=confirmed!=0&&num-confirmed>=3;
        confirmed=num;last=Instant::now();h.ready=true;let (burst,duplicate)={let o=r.opts.lock().unwrap();(o.burst,o.duplicate)};
        let mut b=r.board.lock().unwrap();
        if missed&&burst&&b.selected.get(&id)==Some(&i){b.guard.burst(id);}if let Some(p)=b.lanes.get_mut(&(id,i)){if p.connection==tag{
            p.ack=last;p.h.ready=true;
            if b.pending.contains_key(&id) && b.selected.contains_key(&id){b.resume_recent(id,duplicate);}
        }}}
        0 if data.len()==6=>{remote_loss=data[5]as f32;let mut b=data.to_vec();b[0]=1;emit(c,r,b)?;}
        1|14 if data.len()==6=>{if let Some((_,ok))=probes.iter_mut().find(|(j,_)|*j==num){
        if !*ok{*ok=true;last=Instant::now();h.ready=true;
            if let Some((seq,at))=stamps[num as usize%16]{
                if seq==num{h.echo=Some((last,at.elapsed().as_millis().min(65535) as u32));}
            }
            if data[0]==14 && ping.wrapping_sub(num)<4 {r.board.lock().unwrap().guard.warm.insert((id,i),last);}
        }}
        }
        3 if data.len()==1000=>{if incoming_test.is_none_or(|(t,_)|t!=num){incoming_test=Some((num,0));}if let Some((_,n))=&mut incoming_test{*n=n.saturating_add(1000);}}
        4 if data.len()==5=>{if let Some((token,n))=incoming_test.take(){if token==num{let mut b=vec![5];b.extend(token.to_be_bytes());b.extend(n.to_be_bytes());emit(c,r,b)?;}}}
        5 if data.len()==9=>{let mut b=r.board.lock().unwrap();if b.test_token==Some((id,num)){b.test_token=None;let n=u32::from_be_bytes(data[5..9].try_into()?);
        r.view.lock().unwrap().diag.entry(id).or_default().measured=Some(n as f64*8./2e6);}}
        6|15 if data.len()>5=>{
            let offset=if data[0]==15{let mut ack=data[..5].to_vec();ack[0]=8;emit(c,r,ack)?;5}else{1};
            for frame in dec.receive(&data[offset..]){if let Some(d)=inbox.push(&frame){
                r.board.lock().unwrap().activity.insert(id,Instant::now());
                received+=d.len()as u64;r.deliver(id,d);
            }}
        } _=>{}
        }
        }
        _=beat.tick()=>{
        if i!=3 && r.servers.ranked.is_some(){
            let home=r.local.lock().unwrap().get(&3).and_then(|(_,a)|{
                let u=a.relay_urls().next()?;
                (0..4).find(|&j|region_url(j).parse::<RelayUrl>().ok().as_ref()==Some(u))
            });
            if let Some(j)=home{
                if advertised.is_none_or(|(last,t)|last!=j||t.elapsed().as_secs()>=5){
                    let _=emit(c,r,vec![20,b'L',b'R',b'5',b'6',j as u8]);
                    advertised=Some((j,Instant::now()));
                }
            }
        }
        let elapsed=previous_beat.elapsed().as_millis();
        previous_beat=Instant::now();
        if elapsed>850 {
            let mut b=r.board.lock().unwrap();
            b.guard.anomaly(id,format!("beat_interval_ms={elapsed} lane={i}"),r.opts.lock().unwrap().record);
            b.guard.delayed=Some(Instant::now());
        }
        if last.elapsed().as_secs()>if h.ready{20+2*i as u64}else{40}{break}
        let opts=r.opts.lock().unwrap().clone();
        let n=probes.len().saturating_sub(2);
        let lost=probes.iter().take(n).filter(|(_,ok)|!*ok).count();
        h.loss=if n>=3{100.*lost as f32/n as f32}else{0.};
        let ms=c.rtt().as_millis()as u64;
        if ping>0{h.jitter=h.jitter*0.8+ms.abs_diff(h.rtt)as f32*0.2;}
        h.rtt=ms;h.kind=kind(ep,c);
        eco=opts.eco;
        h.recovered_window=n>=8 && probes.iter().take(n).rev().take(8).all(|(_,ok)|*ok);
        let short_loss=probes.iter().take(n).rev().take(6).filter(|(_,ok)|!*ok).count();
        let recent=if short_loss>=2{8.0}else if short_loss==1{3.0}else{0.0};
        protection=(protection*0.78).max(h.loss).max(remote_loss).max(recent);
        h.block=redundancy.width(opts.fec,eco,protection,short_loss as usize);
        h.fragment=mtu.size(link::part(c.max_datagram_size(),r.hub));
        let mut roster=None;
        {
        let mut b=r.board.lock().unwrap();
        if h.ready {
            let state=quality_flags(ms,baseline,h.loss,h.jitter);
            if state!=flags{
                b.guard.anomaly(id,format!("quality lane={i} ping_spike={} jitter_high={} probe_loss={} rtt_ms={ms} baseline_ms={baseline:.1} jitter_ms={:.1} probe_loss_pct={:.2}",state&1!=0,state&2!=0,state&4!=0,h.jitter,h.loss),opts.record);
                flags=state;
            }
            baseline=if baseline==0.{ms.max(1) as f64}else{baseline*0.94+ms as f64*0.06};
        }
        if opts.fec&&opts.burst&&b.guard.active(id){h.block=3;}
        if (r.hub||(!r.host&&id!=1))&&((!r.hub&&!opts.mesh)||b.directory.get(&id).and_then(|a|a.1.get(&i))!=Some(&c.remote_id())){break}
        let Some(p)=b.lanes.get_mut(&(id,i))else{break};
        if p.connection!=tag{break}
        if last>p.ack{p.ack=last;}p.h=h.clone();p.h.idle|=waking.is_some();
        if b.selected.get(&id)==Some(&i)&&b.probe.is_some_and(|(who,t)|who==id&&t.elapsed().as_secs()<5)&&checking.is_none(){
        b.probe=None;let token=rand_epoch()as u32;b.test_token=Some((id,token));test_tick.reset();checking=Some((token,Instant::now()));
        }
        if r.host&&ping%2==0{
        let list=b.directory();
        if prev!=list||ping%10==0{
        b.stamp+=1;prev=list.clone();
        roster=Some(Roster{epoch:b.epoch,serial:b.stamp,peers:list});
        }
        }
        }
        if let Some(list)=roster{roster_tx.send_replace(Some(serde_json::to_vec(&list)?));}
        {
        let mut s=r.view.lock().unwrap();s.mtu=h.fragment;let rep=s.diag.entry(id).or_default();
        rep.tx+=tx;rep.rx+=received;rep.overhead+=overhead;rep.saved+=dec.recovered-recovered;
        recovered=dec.recovered;tx=0;received=0;overhead=0;
        }
        ping=ping.wrapping_add(1);stamps[ping as usize%16]=Some((ping,Instant::now()));probes.push_back((ping,false));if probes.len()>62{probes.pop_front();}
        if ping%6==0 && r.hub{r.announce(c,id,i);}
        if ping%10==0 && r.hub && r.servers.directory.is_none(){
            let rev={let s=r.view.lock().unwrap();(s.my>0&&s.my==s.coordinator).then(||s.policy.same_rules_tag())};
            if let Some(rev)=rev{let mut msg=b"\x10LL16".to_vec();msg.extend(rev);emit(c,r,msg)?;}
        }
        if !compact && (ping<=3 || ping%60==0){emit(c,r,b"\x0bLL15".to_vec())?;}
        let combine=compact && ping%(if h.idle{4}else{2})==0 && r.board.lock().unwrap().warming(id,i);
        let mut b=vec![if combine{13}else{0}];b.extend(ping.to_be_bytes());b.push(h.loss.round()as u8);
        if combine {
            warm_round=warm_round.wrapping_add(1);
            let full=warm_round%(if eco{40}else if h.idle{24}else{15})==1 || h.loss>=1. || h.jitter>=12. || remote_loss>=1.;
            b.resize(if full{1000}else{64},0);
        }
        emit(c,r,b)?;
        }
        }
    }
    Ok(())
}
async fn accept_guest(ep: Endpoint, c: Connection, r: Router, i: usize, k: [u8; 32]) -> Res<()> {
    let j: Join = serde_json::from_slice(&timeout(Duration::from_secs(8), read(&c,&r)).await??)?;
    if j.key != proof(&k)
        || j.nick.trim().chars().count() < 3
        || j.nick.chars().count() > 24
        || j.nick.chars().any(char::is_control)
    {
        return Err("Проверка входа".into());
    }
    let reply = {
        let mut b = r.board.lock().unwrap();
        let slot = b.lease(j.session, j.preferred).ok_or("Нет адресов")?;
        Welcome {
            slot,
            nick: b.nick.clone(),
            epoch: b.epoch,
        }
    };
    send(&c, &serde_json::to_vec(&reply)?,&r).await?;
    channel(ep, c, r, reply.slot, i, j.nick).await
}
async fn guest_lane(ep: Endpoint, a: EndpointAddr, r: Router, i: usize, join: Arc<Join>) {
    loop {
        let _ = timeout(Duration::from_secs(4), ep.online()).await;
        if let Ok(Ok(c)) = timeout(Duration::from_secs(12), ep.connect(a.clone(), ALPN)).await {
            let mut request = serde_json::to_value(&*join).unwrap();
            let my = r.board.lock().unwrap().member;
            if my != 0 {
                request["preferred"] = my.into();
            }
            let hello = async {
                send(&c, &serde_json::to_vec(&request)?,&r).await?;
                Ok::<Welcome, Box<dyn std::error::Error + Send + Sync>>(serde_json::from_slice(
                    &read(&c,&r).await?,
                )?)
            };
            if let Ok(Ok(w)) = timeout(Duration::from_secs(8), hello).await {
                let accept = {
                    let mut b = r.board.lock().unwrap();
                    if w.slot < 2 || w.slot == 255 || (b.member != 0 && w.slot != b.member) {
                        false
                    } else {
                        if b.epoch != w.epoch {
                            b.epoch = w.epoch;
                            b.stamp = 0;
                            b.directory.clear();
                        }
                        b.member = w.slot;
                        true
                    }
                };
                if accept {
                    let _ = channel(ep.clone(), c, r.clone(), 1, i, w.nick).await;
                } else {
                    let mut s = r.view.lock().unwrap();
                    s.note = "Прежний IP занят. Переподключись к комнате.".into();
                    s.error = true;
                }
            }
        }
        sleep(Duration::from_millis(800 + 250 * i as u64)).await;
    }
}
async fn mesh_accept(ep: Endpoint, c: Connection, r: Router, i: usize) -> Res<()> {
    if !r.hub && !r.opts.lock().unwrap().mesh {
        return Ok(());
    }
    let (id, nick) = {
        let b = r.board.lock().unwrap();
        let (&id, m) = b
            .directory
            .iter()
            .find(|(id, m)| **id < b.member && m.1.get(&i) == Some(&c.remote_id()))
            .ok_or("Нет в списке")?;
        (id, m.0.clone())
    };
    send(&c, b"mesh",&r).await?;
    channel(ep, c, r, id, i, nick).await
}
async fn mesh_loop(index: usize, ep: Endpoint, base: EndpointAddr, r: Router) {
    let mut attempts=BTreeMap::<u8,usize>::new();
    let mut jobs: BTreeMap<Lane, tokio::task::JoinHandle<()>> = Default::default();
    loop {
        let missing={let b=r.board.lock().unwrap();b.directory.keys().any(|id|*id>b.member&&!b.lanes.contains_key(&(*id,index)))};
        sleep(Duration::from_millis(if missing{150}else{450})).await;
        jobs.retain(|_, h| !h.is_finished());
        if index==3{let b=r.board.lock().unwrap();attempts.retain(|id,_|!b.lanes.contains_key(&(*id,3)));}
        if !r.hub && !r.opts.lock().unwrap().mesh {
            continue;
        }
        let (my, dir) = {
            let b = r.board.lock().unwrap();
            (b.member, b.directory.clone())
        };
        if my == 0 || (!r.hub && my < 2) {
            continue;
        }
        for (&id, (name, lanes, _)) in dir.iter().filter(|(id, _)| **id > my) {
            for (&i, &remote) in lanes {
                if jobs.contains_key(&(id, i))
                    || !dir.get(&my).is_some_and(|v| v.1.contains_key(&i))
                {
                    continue;
                }
                if i != index {
                    continue;
                };
                let mut addr = base.clone();
                addr.id = remote;
                if let Some(order)=r.servers.ranked.filter(|_|i==3){
                    let hint=r.hints.lock().unwrap().get(&id).copied()
                        .filter(|(_,t)|t.elapsed().as_secs()<16).map(|v|v.0);
                    let attempt=attempts.entry(id).or_default();
                    let mut list=order;
                    if let Some(j)=hint{list.sort_by_key(|&k|k!=j);}
                    let target=if *attempt%2==0{list[0]}else{list[1+(*attempt/2)%3]};
                    *attempt=attempt.wrapping_add(1);
                    if let Ok(url)=region_url(target).parse::<RelayUrl>(){
                        addr=EndpointAddr::new(remote).with_relay_url(url);
                    }
                }
                let ep = ep.clone();
                let rc = r.clone();
                let n = name.clone();
                jobs.insert(
                    (id, i),
                    tokio::spawn(async move {
                        if let Ok(Ok(c)) =
                            timeout(Duration::from_secs(if i==3&&rc.servers.ranked.is_some(){4}else{9}), ep.connect(addr, ALPN)).await
                        {
                            if let Ok(Ok(greeting)) =
                                timeout(Duration::from_secs(4), read(&c,&rc)).await
                            {
                                if greeting == b"mesh" {
                                    let enabled=rc.opts.lock().unwrap().record;
                                    rc.board.lock().unwrap().guard.anomaly(id,format!("mesh_connected lane={i}"),enabled);
                                    let _ = channel(ep, c, rc.clone(), id, i, n).await;
                                    sleep(Duration::from_millis(250)).await;
                                    return;
                                }
                            }
                        }
                        let enabled=rc.opts.lock().unwrap().record;
                        rc.board.lock().unwrap().guard.anomaly(id,format!("mesh_retry lane={i}"),enabled);
                        sleep(Duration::from_millis(350+125*i as u64)).await;
                    }),
                );
            }
        }
    }
}
async fn serve(routes: Vec<Route>, r: Router, k: [u8; 32], join: Arc<Join>) {
    let mut tasks = tokio::task::JoinSet::new();
    for (i, mut p) in routes.into_iter().enumerate() {
        let r = r.clone();
        let join = join.clone();
        tasks.spawn(async move{
let online=p.online.clone();
let mut config=r.servers.clone();
let mut reselect=false;
let mut review=Instant::now();
let mut refresh=None::<tokio::task::JoinHandle<[usize;4]>>;
loop{
let mut children=tokio::task::JoinSet::new();
if !r.host{
if r.hub {r.local.lock().unwrap().insert(i,(p.ep.clone(),p.addr.clone()));}else{children.spawn(guest_lane(p.ep.clone(),p.addr.clone(),r.clone(),i,join.clone()));}
children.spawn(mesh_loop(i,p.ep.clone(),p.addr.clone(),r.clone()));
}
let mut healthy=Instant::now();
let mut local_ip=link::source_ip();
let mut tick=tokio::time::interval(Duration::from_secs(2));
loop{
tokio::select!{
_=tick.tick()=>{
if i==3 && config.ranked.is_some() {
    if review.elapsed().as_secs()>=900 && refresh.is_none(){review=Instant::now();refresh=Some(tokio::spawn(relay_order()));}
    if refresh.as_ref().is_some_and(|job|job.is_finished()){
        if let Ok(order)=refresh.take().unwrap().await {
            r.view.lock().unwrap().regions=Some(order);
            let live=r.board.lock().unwrap().lanes.iter().any(|((_,j),q)|*j==3&&q.h.ready&&!Board::stale(q));
            let changed=config.ranked.is_some_and(|prev|prev[0]!=order[0]);
            if changed&&!live {config.ranked=Some(order);reselect=true;break;}
        }
    }
}
let now_ip=link::source_ip();
if now_ip!=local_ip{
    local_ip=now_ip;
    let e=p.ep.clone();children.spawn(async move{e.network_change().await;});
    if i==0 {let mut s=r.view.lock().unwrap();s.roams+=1;event(&mut s,"Сеть изменилась · обновляю маршруты".into());}
    let mut b=r.board.lock().unwrap();
    b.guard.warm.clear();
    b.guard.healthy.clear();
    if i==1 && now_ip.is_some(){break;}
}
if p.ep.addr().relay_urls().next().is_some()||r.board.lock().unwrap().lanes.keys().any(|key|key.1==i){healthy=Instant::now();}
else if healthy.elapsed().as_secs()>=16+2*i as u64{break;}
}
req=p.ep.accept()=>{
let Some(req)=req else{break};
let ep=p.ep.clone();let rc=r.clone();
children.spawn(async move{
if let Ok(Ok(c))=timeout(Duration::from_secs(10),req).await{
if rc.host{let _=accept_guest(ep,c,rc,i,k).await;}else{let _=mesh_accept(ep,c,rc,i).await;}
}
});
}
_=children.join_next(),if !children.is_empty()=>{}
}
}
event(&mut r.view.lock().unwrap(),format!("{} · повтор подключения",REG[i]));
r.local.lock().unwrap().remove(&i);
children.shutdown().await;
p.ep.close().await;drop(p);
{let mut b=r.board.lock().unwrap();b.lanes.retain(|key,_|key.1!=i);}
online.fetch_and(!(1<<i),Ordering::Relaxed);
r.view.lock().unwrap().nat[i].clear();
loop{
if i==3 && !reselect {if let Some(order)=config.ranked.as_mut(){order.rotate_left(1);}}
reselect=false;
match make_route(k,r.host,online.clone(),r.view.clone(),i,&config).await{
Ok(new)=>{p=new;break;}
Err(_)=>sleep(Duration::from_secs(4)).await,
}
}
}
});
    }
    loop {
        r.maintenance();
        r.drain_buffers();
        sleep(Duration::from_millis(10)).await
    }
}
pub struct Network {
    files:Arc<Mutex<transfer::Files>>,
    pub view: View,
    pub online: Arc<AtomicU8>,
    opts: Arc<Mutex<Options>>,
    board: Arc<Mutex<Board>>,
    rt: Option<tokio::runtime::Runtime>,
}
impl Drop for Network {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background()
        }
    }
}
impl Network {
    pub fn options(&self, o: Options) {
        *self.opts.lock().unwrap() = o;
    }
    pub fn measure(&self, id: u8) {
        let mut b = self.board.lock().unwrap();
        b.probe = Some((id, Instant::now()));
        self.view
            .lock()
            .unwrap()
            .diag
            .entry(id)
            .or_default()
            .measured = None;
    }
    pub fn start(room: Room, options: Options) -> Result<Self, String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(std::thread::available_parallelism().map_or(2,|n|(n.get()/2).clamp(2,6)))
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let view = View::default();
        view.lock().unwrap().note = "Подготовка комнаты…".into();
        let online = Arc::new(AtomicU8::new(0));
        let opts = Arc::new(Mutex::new(options));
        let (inject, incoming) = mpsc::channel(512);
        let servers=Servers::parse(&room.relays,&room.directory_id)?;
        let mut r = Router::new(
            false,
            room.nick.clone(),
            view.clone(),
            inject,
            opts.clone(),
        );
        r.hub=true;
        r.seed=crate::policy::device_seed(&room.identity);
        view.lock().unwrap().policy=room.policy.clone();
        {let mut s=view.lock().unwrap();s.session=rand_epoch();s.memory=room.quality.clone();}
        if room.directory_id.is_empty(){view.lock().unwrap().cache=room.cache.clone();}
        if !room.ticket.is_empty(){view.lock().unwrap().command=Some(crate::policy::Request{rev:0,op:crate::policy::Op::Redeem(room.ticket.clone())});}
        r.servers=servers;
        let board = r.board.clone();let files=r.files.clone();
        let (s, o) = (view.clone(), online.clone());
        rt.spawn(async move {
            if let Err(e) = run(room, r, o, incoming).await {
                let mut v = s.lock().unwrap();
                v.error = true;
                v.note = e.to_string();
                v.my = 0;
            }
        });
        Ok(Self {
            rt: Some(rt),files,
            view,
            online,
            opts,
            board,
        })
    }
}
fn identity(room: &Room, k: &[u8; 32]) -> Join {
    Join {
        key: proof(k),
        session: *blake3::keyed_hash(k, room.identity.as_bytes()).as_bytes(),
        preferred: room.preferred,
        nick: room.nick.clone(),
    }
}
async fn run(
    room: Room,
    mut r: Router,
    online: Arc<AtomicU8>,
    incoming: mpsc::Receiver<Vec<u8>>,
) -> Res<()> {
    let logger=r.clone();let log=|msg:&str|{let enabled=logger.opts.lock().unwrap().record;logger.board.lock().unwrap().guard.anomaly(0,msg.into(),enabled);};
    log("startup_begin");
    let discovery=(r.hub&&r.servers.urls.is_empty()).then(||tokio::spawn(relay_order()));
    let k = derive(&room.name, &room.password);
    {
        let mut s = r.view.lock().unwrap();
        s.subnet = k[0] % 250 + 1;
        s.note = if r.hub {"Поиск участников хаба…"}else{"Поиск хоста… "}.into();
    }
    let k=if r.hub {*blake3::keyed_hash(&k,b"luma-hub-v2").as_bytes()}else{k};
    let join = Arc::new(identity(&room, &k));
    r.servers.device=Some(join.session);
    if let Some(mut pending)=discovery{
        let order=match timeout(Duration::from_millis(1250),&mut pending).await{
            Ok(Ok(order))=>order,_=>{pending.abort();[3,0,1,2]}
        };
        r.view.lock().unwrap().regions=Some(order);
        r.servers.ranked=Some(order);
        log(&format!("relay_preference region={}",REGIONS[order[0]]));
    }
    let routes = paths(k, r.host, online, r.view.clone(),&r.servers).await?;
    log("startup_endpoints_bound");
    let endpoints: Vec<_> = routes.iter().map(|p| p.ep.clone()).collect();
    let _directory=r.hub.then(||hub::spawn(r.clone(),k,join.clone(),room.host));
    let worker = Monitor(tokio::spawn(serve(routes, r.clone(), k, join)));
    let my = loop {
        let n = r.board.lock().unwrap().member;
        if n > 0 {
            break n;
        }
        sleep(Duration::from_millis(150)).await;
    };
    log("startup_address_assigned");
    let _device = match attach(r.clone(), incoming, my).await {
        Ok(d) => {log("startup_adapter_ready");d},
        Err(e) => {
            log("startup_adapter_failed");
            drop(worker);
            for ep in endpoints {
                ep.close().await;
            }
            return Err(e);
        }
    };
    let _worker = worker;
    std::future::pending::<()>().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leases() {
        let mut b = Board::default();
        assert_eq!(b.lease([1; 32], 2), Some(2));
        assert_eq!(b.lease([2; 32], 2), Some(3));
        assert_eq!(b.lease([1; 32], 4), Some(2));
    }
    #[test]
    fn routing() {
        let mut b = Board::default();
        let mut receivers=Vec::new();
        for (i, rtt) in [40, 35].into_iter().enumerate() {
            let (tx,rx)=mpsc::channel(256);receivers.push(rx);
            b.lanes.insert(
                (2, i),
                Path {
                    tx,
                    remote: SecretKey::from_bytes(&[8; 32]).public(),
                    name: String::new(),
                    connection: i,
                    ack: Instant::now(),
                    h: Health {
                        ready: true,
                        rtt,
                        ..Default::default()
                    },
                },
            );
        }
        b.selected.insert(2, 0);
        assert_eq!(b.pick(2, true), Some(0));
        b.lanes.get_mut(&(2, 0)).unwrap().h.loss = 8.;
        assert_eq!(b.pick(2, true), Some(1));
        assert_eq!(b.pick(2, false), Some(0));
        b.lanes.get_mut(&(2, 0)).unwrap().ack = Instant::now() - Duration::from_secs(4);
        assert_eq!(b.pick(2, false), Some(1));
        drop(receivers);assert_eq!(b.pick(2,true),None);
    }
    async fn wait(r: &Router, id: u8) {
        for _ in 0..220 {
            if r.board.lock().unwrap().selected.contains_key(&id) {
                return;
            }
            sleep(Duration::from_millis(200)).await;
        }
        let s = r.view.lock().unwrap();
        panic!("missing {id} {:?} {:?} {:?}", s.log, s.routes, s.roster);
    }
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn internet_three() {
        let k = *blake3::hash(crate::device::code().as_bytes()).as_bytes();
        let mut nodes = vec![];
        for id in 1..=3 {
            let (tx, rx) = mpsc::channel(128);
            let v = Arc::new(Mutex::new(Status {
                my: id,
                subnet: 9,
                ..Default::default()
            }));
            let r = Router::new(
                id == 1,
                format!("peer{id}"),
                v.clone(),
                tx,
                Arc::new(Mutex::new(Options::default())),
            );
            let routes = paths(k, id == 1, Arc::new(AtomicU8::new(0)), v,&Servers::default())
                .await
                .unwrap();
            let j = Join {
                key: proof(&k),
                session: [id; 32],
                preferred: id,
                nick: format!("peer{id}"),
            };
            tokio::spawn(serve(routes, r.clone(), k, Arc::new(j)));
            nodes.push((r, rx));
        }
        let a = nodes[1].0.clone();
        let b = nodes[2].0.clone();
        wait(&a, 1).await;
        wait(&b, 1).await;
        wait(&a, 3).await;
        wait(&b, 2).await;
        let mut d = vec![0; 1400];
        d[0] = 0x45;
        d[2..4].copy_from_slice(&1400u16.to_be_bytes());
        d[12..20].copy_from_slice(&[10, 186, 9, 2, 10, 186, 9, 3]);
        for mesh in [true, false, true] {
            a.opts.lock().unwrap().mesh = mesh;
            sleep(Duration::from_millis(800)).await;
            if mesh {
                wait(&a, 3).await;
            }
            assert_eq!(a.board.lock().unwrap().selected.contains_key(&3), mesh);
            a.route(d.clone(), 0);
            assert_eq!(
                timeout(Duration::from_secs(3), nodes[2].1.recv())
                    .await
                    .unwrap()
                    .unwrap(),
                d
            );
            println!("mesh {mesh} passed");
        }
        a.board.lock().unwrap().probe = Some((1, Instant::now()));
        sleep(Duration::from_secs(4)).await;
        assert!(a.view.lock().unwrap().diag[&1].measured.unwrap() > 0.);
        a.board.lock().unwrap().lanes.retain(|(n, _), _| *n != 1);
        a.maintenance();
        wait(&a, 1).await;
        assert_eq!(a.board.lock().unwrap().member, 2);
        assert!(a.view.lock().unwrap().restored > 0);
    }
}

#[cfg(test)]
#[test]
fn allowed_ports_and_fragment_filter(){
    let ports=crate::policy::parse_ports("6969,25565").unwrap();
    let mut d=vec![0u8;48];d[0]=0x45;d[9]=17;
    d[22..24].copy_from_slice(&25565u16.to_be_bytes());
    assert!(port_allowed(&d,&ports));d[9]=6;assert!(port_allowed(&d,&ports));
    d[6]=32;assert!(!port_allowed(&d,&ports));d[6]=0;
    d[22..24].copy_from_slice(&445u16.to_be_bytes());assert!(!port_allowed(&d,&ports));
}

#[test]
fn isolated_guests_and_udp_replies(){
    let (tx,mut rx)=mpsc::channel(10);
    let mut r=Router::new(false,"test".into(),Arc::new(Mutex::new(Status{my:2,subnet:9,..Default::default()})),tx,Default::default());
    r.hub=true;
    {
        let mut s=r.view.lock().unwrap();
        s.devices=BTreeMap::from([(1,"owner".into()),(2,"guest".into()),(3,"other".into())]);
        s.policy.owner="owner".into();s.policy.isolated=true;s.policy.ports.insert(25565);
    }
    let pkt=|from:u8,to:u8,sp:u16,dp:u16|{
        let mut d=vec![0u8;32];d[0]=0x45;d[3]=32;d[9]=17;
        d[12..20].copy_from_slice(&[10,186,9,from,10,186,9,to]);
        d[20..22].copy_from_slice(&sp.to_be_bytes());d[22..24].copy_from_slice(&dp.to_be_bytes());d
    };
    r.route(pkt(3,2,50000,25565),3);assert!(rx.try_recv().is_err());
    r.route(pkt(1,2,25565,50000),1);assert!(rx.try_recv().is_err());
    r.route(pkt(2,1,50000,25565),0);
    r.route(pkt(1,2,25565,50000),1);assert!(rx.try_recv().is_ok());
    r.route(pkt(1,2,25565,50001),1);assert!(rx.try_recv().is_err());
    r.view.lock().unwrap().policy.access.insert("owner".into(),[7777].into_iter().collect());
    r.route(pkt(1,2,50000,25565),1);assert!(rx.try_recv().is_err());
    r.route(pkt(1,2,50000,7777),1);assert!(rx.try_recv().is_ok());
}

#[test]
fn windows_services_blocked(){
    let mut d=[0u8;40]; d[0]=0x45;d[9]=6;
    for port in [135u16,139,445,3389,5986]{d[22..24].copy_from_slice(&port.to_be_bytes());assert!(protected_service(&d));}
    d[22..24].copy_from_slice(&25565u16.to_be_bytes());assert!(!protected_service(&d));
    d[6]=32;assert!(protected_service(&d));
}
