use iroh::{Endpoint,EndpointAddr,EndpointId,SecretKey,RelayUrl,RelayMap,RelayMode,endpoint::Connection};
use iroh_relay::server::{Server,ServerConfig,RelayConfig,AccessConfig,Access};
use serde::{Deserialize,Serialize};
use std::{time::Instant,sync::{Arc,Mutex},collections::{BTreeMap,BTreeSet},fs,io::Read,env};
use tokio::time::{timeout,Duration};
type Res<T>=Result<T,Box<dyn std::error::Error+Send+Sync>>;
const ALPN:&[u8]=b"luma/2.1";
fn proof(k:&[u8;32])->[u8;32]{*blake3::keyed_hash(k,b"guest access").as_bytes()}
#[path="../../src/policy.rs"] mod policy;
include!("../../src/registry.rs");
fn key(room:&str,password:&str)->[u8;32]{
    let mut k=[0;32];
    let salt=blake3::hash(room.trim().to_lowercase().as_bytes());
    argon2::Argon2::default().hash_password_into(password.as_bytes(),salt.as_bytes(),&mut k).unwrap();
    *blake3::keyed_hash(&k,b"luma-hub-v2").as_bytes()
}
fn identity()->Res<SecretKey>{
    use std::os::unix::fs::OpenOptionsExt;
    use std::io::Write;
    let path="directory.key";
    if !std::path::Path::new(path).exists(){
        let mut bytes=[0;32];fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(path)?.write_all(&bytes)?;
    }
    let bytes:[u8;32]=fs::read(path)?.try_into().map_err(|_|"Invalid directory.key")?;
    Ok(SecretKey::from_bytes(&bytes))
}
fn allowed(path:&str)->Res<BTreeSet<EndpointId>>{
    let mut ids=BTreeSet::new();
    for line in fs::read_to_string(path)?.lines(){
        let value=line.split('#').next().unwrap().trim();
        if !value.is_empty(){ids.insert(value.parse()?);}
    }
    Ok(ids)
}
type Ids=Arc<BTreeSet<EndpointId>>;
async fn start_relay(port:u16,ids:Ids)->Res<Server>{
    let access=AccessConfig::Restricted(Box::new(move |id|{
        let ok=ids.contains(&id);
        Box::pin(async move{if ok{Access::Allow}else{Access::Deny}})
    }));
    Ok(Server::spawn(ServerConfig::<(),()>{
        relay:Some(RelayConfig{http_bind_addr:([127,0,0,1],port).into(),tls:None,
            limits:Default::default(),key_cache_capacity:Some(1024),access}),
        quic:None,metrics_addr:None,
    }).await?)
}
async fn endpoint(secret:SecretKey,relay:RelayUrl)->Res<Endpoint>{
    Ok(Endpoint::builder().secret_key(secret).clear_discovery().alpns(vec![ALPN.to_vec()])
        .relay_mode(RelayMode::Custom(RelayMap::from_iter([relay]))).bind().await?)
}
async fn respond(c:Connection,db:Arc<Mutex<Registry>>,k:[u8;32],ids:Ids)->Res<()>{
    if !ids.contains(&c.remote_id()){return Err("Unknown endpoint".into())}
    if !db.lock().unwrap().admit(c.remote_id()){return Err("Rate limited".into())}
    let bytes=c.accept_uni().await?.read_to_end(4096).await?;
    let Envelope{hello:request,command,..}=verified(&bytes)?;
    if !request.entry.keys.values().any(|id|*id==c.remote_id()) ||
        !request.entry.keys.values().all(|id|ids.contains(id)){return Err("Endpoint mismatch".into())}
    let bytes={
        let mut registry=db.lock().unwrap();
        let rev=registry.snapshot.policy.clone();
        registry.snapshot.leader=255;
        let state=registry.process(request,&k,command.as_ref())?;
        if rev!=registry.snapshot.policy && !cfg!(test){
            fs::write("policy.tmp",serde_json::to_vec(&registry.snapshot.policy)?)?;
            fs::rename("policy.tmp","policy.json")?;
        }
        serde_json::to_vec(&state)?
    };
    let mut stream=c.open_uni().await?;
    stream.write_all(&bytes).await?;stream.finish()?;
    let _=timeout(Duration::from_secs(3),c.closed()).await;
    Ok(())
}
async fn serve(ep:Endpoint,k:[u8;32],ids:Ids,policy:Policy){
    let mut reg=Registry::default();reg.snapshot.policy=policy;
    let db=Arc::new(Mutex::new(reg));
    let mut jobs=tokio::task::JoinSet::new();
    while let Some(incoming)=ep.accept().await{
        while jobs.try_join_next().is_some(){}
        if jobs.len()>=64 {continue}
        let (db,ids)=(db.clone(),ids.clone());
        jobs.spawn(async move{let _=timeout(Duration::from_secs(10),async move{
            if let Ok(c)=incoming.await {let _=respond(c,db,k,ids).await;}
        }).await;});
    }
}
#[tokio::main]
async fn main()->Res<()>{
    let id=identity()?;
    println!("Directory ID {}",id.public());
    if env::args().nth(1).as_deref()==Some("--print-id"){return Ok(())}
    let mut users=allowed("members.txt")?;
    let directory=match (env::var("PEPSA_ROOM").or_else(|_|env::var("LUMA_ROOM")),env::var("PEPSA_PASSWORD").or_else(|_|env::var("LUMA_PASSWORD"))){
        (Ok(name),Ok(pass)) if name.trim().chars().count()>=3 && !pass.is_empty()=>Some(key(&name,&pass)),
        (Err(_),Err(_))=>None,
        _=>return Err("Set both PEPSA_ROOM and PEPSA_PASSWORD or neither".into())
    };
    if directory.is_some(){users.insert(id.public());}
    let ids=Arc::new(users);
    let mut server=start_relay(3340,ids.clone()).await?;
    if let Some(k)=directory{
        let rules:Policy=if std::path::Path::new("policy.json").exists(){serde_json::from_slice(&fs::read("policy.json")?)?}else{
            let owner=env::var("PEPSA_OWNER").or_else(|_|env::var("LUMA_OWNER"))?.to_lowercase();if owner.len()!=64||!owner.bytes().all(|b|b.is_ascii_hexdigit()){return Err("Expected device fingerprint".into())}
            Policy{owner,..Default::default()}
        };
        let ep=endpoint(id,"http://127.0.0.1:3340".parse()?).await?;
        tokio::select!{
            _=serve(ep,k,ids,rules)=>return Err("Directory stopped".into()),
            _=server.task_handle()=>return Err("Relay stopped".into()),
            _=tokio::signal::ctrl_c()=>{}
        }
    }else{
        tokio::select!{_=server.task_handle()=>return Err("Relay stopped".into()),_=tokio::signal::ctrl_c()=>{}}
    }
    server.shutdown().await?;
    Ok(())
}
#[cfg(test)]
mod tests{
    use super::*;
    #[tokio::test]
    async fn private_relay_and_directory(){
        let owner=SecretKey::from_bytes(&[10;32]);let guest=SecretKey::from_bytes(&[11;32]);
        let ids=Arc::new(BTreeSet::from([owner.public(),guest.public()]));
        let server=start_relay(0,ids.clone()).await.unwrap();
        let relay:RelayUrl=format!("http://{}/",server.http_addr().unwrap()).parse().unwrap();
        let dir=endpoint(owner,relay.clone()).await.unwrap();
        let client=endpoint(guest,relay.clone()).await.unwrap();
        let k=key("Room","testing");
        timeout(Duration::from_secs(20),async{
            dir.online().await;client.online().await;
            let addr=EndpointAddr::new(dir.id()).with_relay_url(relay.clone());
            tokio::spawn(serve(dir,k,ids,Policy::default()));
            for _ in 0..2 {
                let c=client.connect(addr.clone(),ALPN).await.unwrap();
                let h=Hello{proof:proof(&k),preferred:4,entry:Entry{token:[1;32],name:"guest".into(),keys:BTreeMap::from([(0,client.id())])}};
                let mut stream=c.open_uni().await.unwrap();
                stream.write_all(&signed_bytes(h,None,&[7;32])).await.unwrap();stream.finish().unwrap();
                let s:Snapshot=serde_json::from_slice(&c.accept_uni().await.unwrap().read_to_end(4096).await.unwrap()).unwrap();
                assert_eq!(s.leader,255);assert_eq!(s.members[&4].keys[&0],client.id());
                c.close(0u32.into(),b"done");
            }
        }).await.unwrap();
        client.close().await;
        server.shutdown().await.unwrap();
    }
}
