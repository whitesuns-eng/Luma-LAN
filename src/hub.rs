//! The rendezvous endpoints carry membership only. All data links are peer to peer.
use super::*;

type Keys=BTreeMap<usize,EndpointId>;
#[derive(Clone,Serialize,Deserialize)]
struct Entry { token:[u8;32], name:String, keys:Keys }
#[derive(Serialize,Deserialize)]
struct Hello { proof:[u8;32], preferred:u8, entry:Entry }
#[derive(Clone,Default,Serialize,Deserialize)]
struct Snapshot { leader:u8, members:BTreeMap<u8,Entry> }
#[derive(Default)]
struct Registry {
    snapshot:Snapshot,
    seen:BTreeMap<u8,Instant>,
    reserved:BTreeMap<u8,([u8;32],Instant)>,
}
impl Registry {
    fn join(&mut self,h:Hello,k:&[u8;32])->Res<u8>{
        let e=h.entry;
        if h.proof!=proof(k) || !(3..=24).contains(&e.name.trim().chars().count())
            || e.name.chars().any(char::is_control) || e.keys.is_empty() || e.keys.keys().any(|&i|i>=4) {
            return Err("Invalid hub membership".into());
        }
        let now=Instant::now();
        self.seen.retain(|_,t|t.elapsed()<Duration::from_secs(40));
        self.snapshot.members.retain(|id,_|self.seen.contains_key(id));
        self.reserved.retain(|_,(_,t)|t.elapsed()<Duration::from_secs(180));
        let id=self.reserved.iter().find(|(_,v)|v.0==e.token).map(|(&id,_)|id)
            .or_else(||std::iter::once(h.preferred).chain(1..=254).find(|i|(1..=254).contains(i)&&!self.reserved.contains_key(i)))
            .ok_or("Hub full")?;
        self.seen.insert(id,now);
        self.reserved.insert(id,(e.token,now));
        self.snapshot.members.insert(id,e);
        Ok(id)
    }
    fn refresh(&mut self,hello:Hello,k:&[u8;32])->Res<Snapshot>{
        let id=self.join(hello,k)?;
        self.snapshot.leader=id;
        Ok(self.snapshot.clone())
    }
    fn inherit(snapshot:Snapshot)->Self{
        let now=Instant::now();
        Self{seen:snapshot.members.keys().map(|&id|(id,now)).collect(),
            reserved:snapshot.members.iter().map(|(&id,e)|(id,(e.token,now))).collect(),snapshot}
    }
}
fn apply(r:&Router,s:&Snapshot,token:[u8;32])->Res<()>{
    let id=s.members.iter().find(|(_,e)|e.token==token).map(|(&id,_)|id).ok_or("Missing member")?;
    let mut b=r.board.lock().unwrap();
    if id==0 || id==255 || (b.member!=0 && id!=b.member) {
        return Err("Address conflict".into());
    }
    b.member=id;
    b.known=Some(Instant::now());
    b.directory=s.members.iter().map(|(&id,e)|(id,(e.name.clone(),e.keys.clone(),0))).collect();
    let mut v=r.view.lock().unwrap();
    v.roster=s.members.iter().map(|(&id,e)|(id,e.name.clone())).collect();
    v.coordinator=s.leader;
    Ok(())
}
fn elected(b:&Board)->bool{
    b.member>0 && !b.selected.keys().any(|&id|id<b.member&&!b.silent(id))
}
async fn answer(c:Connection,r:Router,db:Arc<Mutex<Registry>>,k:[u8;32])->Res<()>{
    let h:Hello=serde_json::from_slice(&read(&c,&r).await?)?;
    if !h.entry.keys.values().any(|&x|x==c.remote_id()){return Err("Endpoint mismatch".into())}
    let bytes={
        let mut d=db.lock().unwrap();
        d.join(h,&k)?;
        serde_json::to_vec(&d.snapshot)?
    };
    send(&c,&bytes,&r).await?;
    let _=timeout(Duration::from_secs(3),c.closed()).await;
    Ok(())
}
async fn listener(ep:Endpoint,r:Router,db:Arc<Mutex<Registry>>,k:[u8;32]){
    let mut tasks=tokio::task::JoinSet::new();
    while let Some(req)=ep.accept().await {
        while tasks.try_join_next().is_some(){}
        if tasks.len()>=64 {continue}
        let (rc,db)=(r.clone(),db.clone());
        tasks.spawn(async move{
            let _=timeout(Duration::from_secs(8),async move{
                if let Ok(c)=req.await {let _=answer(c,rc,db,k).await;}
            }).await;
        });
    }
}
async fn fetch(ep:Endpoint,addr:EndpointAddr,r:Router,payload:Vec<u8>)->Res<Snapshot>{
    let c=ep.connect(addr,ALPN).await?;
    send(&c,&payload,&r).await?;
    let s=serde_json::from_slice(&read(&c,&r).await?)?;
    c.close(0u32.into(),b"synced");
    Ok(s)
}
async fn directory(r:Router,k:[u8;32],j:Arc<Join>,creator:bool){
    let mut snapshot=Snapshot::default();
    let mut misses=0u32;
    let token=*blake3::hash(&j.session).as_bytes();
    let mut leader:Option<Arc<Mutex<Registry>>>=None;
    let mut listeners=tokio::task::JoinSet::new();
    loop {
        let routes=r.local.lock().unwrap().clone();
        if routes.len()<2 {sleep(Duration::from_millis(250)).await;continue}
        let (my,eligible)={let b=r.board.lock().unwrap();(b.member,elected(&b))};
        let hello=Hello{proof:proof(&k),preferred:if my!=0{my}else if creator{1}else{j.preferred},
            entry:Entry{token,name:j.nick.clone(),keys:routes.iter().map(|(&i,(ep,_))|(i,ep.id())).collect()}};
        if let Some(db)=&leader {
            let state=db.lock().unwrap().refresh(hello,&k);
            if let Ok(state)=state {let _=apply(&r,&state,token);}
            sleep(Duration::from_secs(1)).await;
            continue
        }
        let mut attempts=tokio::task::JoinSet::new();
        for (&i,(ep,addr)) in &routes {
            if i>=2 {continue}
            let (ep,addr,rc,data)=(ep.clone(),addr.clone(),r.clone(),serde_json::to_vec(&hello).unwrap());
            attempts.spawn(async move{
                if i==1 {sleep(Duration::from_millis(700)).await;}
                timeout(Duration::from_secs(5),fetch(ep,addr,rc,data)).await.ok()?.ok()
            });
        }
        let mut found=false;
        while let Some(result)=attempts.join_next().await {
            if let Ok(Some(state))=result{
                if apply(&r,&state,token).is_ok(){snapshot=state;misses=0;found=true;break}
                r.view.lock().unwrap().note="Конфликт IP. Переподключись к сети.".into();
                found=true;break
            }
        }
        attempts.abort_all();
        if found {sleep(Duration::from_secs(5)).await;continue}
        misses+=1;
        let promote=if my==0 {creator || (j.preferred>0 && misses>=3)} else {eligible && misses>=2 && elected(&r.board.lock().unwrap())};
        if promote {
            let db=Arc::new(Mutex::new(Registry::inherit(snapshot.clone())));
            let online=Arc::new(AtomicU8::new(0));
            for i in 0..2 {
                if let Ok(p)=make_route(k,true,online.clone(),View::default(),i).await {
                    let (rc,store)=(r.clone(),db.clone());
                    listeners.spawn(async move{listener(p.ep.clone(),rc,store,k).await;drop(p);});
                }
            }
            if !listeners.is_empty(){leader=Some(db);continue}
        }
        sleep(Duration::from_millis(600+30*my as u64)).await;
    }
}
pub(super) fn spawn(r:Router,k:[u8;32],join:Arc<Join>,creator:bool)->Monitor{
    Monitor(tokio::spawn(directory(r,k,join,creator)))
}

#[cfg(test)]
mod tests{
    use super::*;
    async fn local()->Endpoint{
        Endpoint::builder().clear_discovery().relay_mode(RelayMode::Disabled)
            .bind_addr_v4("127.0.0.1:0".parse().unwrap()).alpns(vec![ALPN.to_vec()]).bind().await.unwrap()
    }
    fn addr(e:&Endpoint)->EndpointAddr{
        EndpointAddr::from_parts(e.id(),[iroh::TransportAddr::Ip(e.bound_sockets().into_iter().find(|x|x.is_ipv4()).unwrap())])
    }
    fn node(id:u8)->(Router,mpsc::Receiver<Vec<u8>>){
        let (tx,rx)=mpsc::channel(128);
        let mut r=Router::new(false,format!("peer{id}"),Arc::new(Mutex::new(Status{my:id,subnet:9,..Default::default()})),tx,Default::default());
        r.hub=true;
        (r,rx)
    }
    fn hello(id:u8,e:&Endpoint)->Hello{
        Hello{proof:proof(&[9;32]),preferred:id,entry:Entry{token:[id;32],name:format!("peer{id}"),keys:BTreeMap::from([(0,e.id())])}}
    }
    async fn link_pair(x:&Endpoint,y:&Endpoint,a:Router,b:Router,jobs:&mut tokio::task::JoinSet<()>){
        let (cx,cy)=tokio::join!(x.connect(addr(y),ALPN),async{y.accept().await.unwrap().await.unwrap()});
        let (x,y)=(x.clone(),y.clone());
        jobs.spawn(async move{mesh_accept(y,cy,b,0).await.unwrap();});
        let cx=cx.unwrap();assert_eq!(read(&cx,&a).await.unwrap(),b"mesh");
        let (id,nick)={let b=a.board.lock().unwrap();let (&id,m)=b.directory.iter().find(|(_,m)|m.1[&0]==cx.remote_id()).unwrap();(id,m.0.clone())};
        jobs.spawn(async move{let _=channel(x,cx,a,id,0,nick).await;});
    }
    fn udp(from:u8,to:u8)->Vec<u8>{
        let mut p=vec![0;64];p[0]=0x45;p[3]=64;p[9]=17;
        p[12..20].copy_from_slice(&[10,186,9,from,10,186,9,to]);p[22..24].copy_from_slice(&27015u16.to_be_bytes());p[25]=44;p
    }
    #[tokio::test(flavor="multi_thread",worker_threads=3)]
    async fn hub_creator_exit(){
        timeout(Duration::from_secs(30),async{
            let (a,_ar)=node(1);let (b,mut br)=node(2);let (c,mut cr)=node(3);
            let (ea,eb,ec)=(local().await,local().await,local().await);
            let mut first=Registry::default();
            for (id,e) in [(1,&ea),(2,&eb),(3,&ec)]{assert_eq!(first.join(hello(id,e),&[9;32]).unwrap(),id);}
            first.snapshot.leader=1;
            for (id,r) in [(1,&a),(2,&b),(3,&c)]{apply(r,&first.snapshot,[id;32]).unwrap();}
            let mut jobs=tokio::task::JoinSet::new();
            link_pair(&ea,&eb,a.clone(),b.clone(),&mut jobs).await;
            link_pair(&ea,&ec,a.clone(),c.clone(),&mut jobs).await;
            link_pair(&eb,&ec,b.clone(),c.clone(),&mut jobs).await;
            for r in [a.clone(),b.clone(),c.clone()] {
                jobs.spawn(async move{loop{r.maintenance();r.drain_buffers();sleep(Duration::from_millis(10)).await;}});
            }
            while [&a,&b,&c].iter().any(|r|r.board.lock().unwrap().selected.len()!=2){sleep(Duration::from_millis(25)).await;}
            assert!(!elected(&b.board.lock().unwrap()));
            a.route(udp(1,255),0);
            assert_eq!(br.recv().await.unwrap(),udp(1,255));assert_eq!(cr.recv().await.unwrap(),udp(1,255));
            ea.close().await;
            while b.board.lock().unwrap().selected.contains_key(&1)||c.board.lock().unwrap().selected.contains_key(&1){sleep(Duration::from_millis(20)).await;}
            assert!(elected(&b.board.lock().unwrap()));assert!(!elected(&c.board.lock().unwrap()));
            eb.network_change().await;
            b.route(udp(2,3),0);assert_eq!(cr.recv().await.unwrap(),udp(2,3));
            let mut mdns=udp(2,255);mdns[16..20].copy_from_slice(&[224,0,0,251]);
            b.route(mdns.clone(),0);assert_eq!(cr.recv().await.unwrap(),mdns);
            c.route(udp(3,255),0);assert_eq!(br.recv().await.unwrap(),udp(3,255));
            assert!(b.view.lock().unwrap().discovery.contains_key(&(3,27015)));
            let mut db=Registry::inherit(first.snapshot);
            db.snapshot.leader=db.join(hello(2,&eb),&[9;32]).unwrap();
            let entry=local().await;let fourth=local().await;
            jobs.spawn(listener(entry.clone(),b.clone(),Arc::new(Mutex::new(db)),[9;32]));
            let next=fetch(fourth.clone(),addr(&entry),node(4).0,serde_json::to_vec(&hello(4,&fourth)).unwrap()).await.unwrap();
            assert_eq!(next.leader,2);assert_eq!(next.members[&4].keys[&0],fourth.id());
            apply(&b,&next,[2;32]).unwrap();apply(&c,&next,[3;32]).unwrap();
            assert_eq!(c.board.lock().unwrap().member,3);
        }).await.unwrap()
    }
}
#[cfg(test)]
#[allow(dead_code)]
pub(super) fn bench_sync(a:Router,b:Router)->Monitor{
    Monitor(tokio::spawn(async move{
        let dir=Endpoint::builder().clear_discovery().relay_mode(RelayMode::Disabled)
            .bind_addr_v4("127.0.0.1:0".parse().unwrap()).alpns(vec![ALPN.to_vec()]).bind().await.unwrap();
        let addr=EndpointAddr::from_parts(dir.id(),[iroh::TransportAddr::Ip(dir.bound_sockets().into_iter().find(|x|x.is_ipv4()).unwrap())]);
        let db=Arc::new(Mutex::new(Registry::default()));
        let hello=|id:u8,r:&Router|Hello{proof:proof(&[9;32]),preferred:id,entry:Entry{token:[id;32],name:format!("peer{id}"),keys:r.local.lock().unwrap().iter().map(|(&i,(e,_))|(i,e.id())).collect()}};
        db.lock().unwrap().refresh(hello(1,&a),&[9;32]).unwrap();
        let _server=Monitor(tokio::spawn(listener(dir,a.clone(),db.clone(),[9;32])));
        let ep=b.local.lock().unwrap()[&0].0.clone();
        loop{
            db.lock().unwrap().refresh(hello(1,&a),&[9;32]).unwrap();
            let data=serde_json::to_vec(&hello(2,&b)).unwrap();
            let state=fetch(ep.clone(),addr.clone(),b.clone(),data).await.unwrap();
            apply(&a,&state,[1;32]).unwrap();apply(&b,&state,[2;32]).unwrap();
            sleep(Duration::from_secs(5)).await;
        }
    }))
}
