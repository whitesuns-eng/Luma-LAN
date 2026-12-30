//! The rendezvous endpoints carry membership only. All data links are peer to peer.
use super::*;

include!("registry.rs");
fn apply(r:&Router,s:&Snapshot,token:[u8;32])->Res<()>{
    if !s.denied.is_empty(){
        let mut b=r.board.lock().unwrap();
        b.directory.clear();b.lanes.clear();b.selected.clear();b.pending.clear();
        let mut v=r.view.lock().unwrap();v.recovering.clear();v.peers.clear();v.roster.clear();v.devices.clear();
        v.blocked=s.denied.clone();v.command=None;v.note=s.denied.clone();
        return Ok(())
    }
    let id=s.members.iter().find(|(_,e)|e.token==token).map(|(&id,_)|id).ok_or("Missing member")?;
    let mut b=r.board.lock().unwrap();
    if id==0 || id==255 || (b.member!=0 && id!=b.member) {
        if (1..=254).contains(&id){r.view.lock().unwrap().reassign=Some(id);}
        return Err("Address conflict".into());
    }
    b.member=id;
    b.known=Some(Instant::now());
    let own=s.policy.manager(&hex(&token));
    b.directory=s.members.iter().filter(|(who,e)|**who==id || !s.policy.isolated || own || s.policy.manager(&hex(&e.token))).map(|(&id,e)|(id,(e.name.clone(),e.keys.clone(),0))).collect();
    let mut v=r.view.lock().unwrap();
    v.blocked.clear();
    let mut devices:BTreeMap<u8,String>=s.members.iter().map(|(&id,e)|(id,hex(&e.token))).collect();
    if r.servers.directory.is_none() {
        for (&slot,e) in &s.members {
            if slot!=id && b.directory.contains_key(&slot) && s.policy.leases.get(&hex(&e.token))==Some(&slot){
                v.cache.insert(slot,(hex(&e.token),e.name.clone(),e.keys.clone()));
            }
        }
        v.cache.retain(|slot,(key,_,_)|*slot!=id && s.policy.leases.get(key)==Some(slot) && s.policy.permits(key)
            && (!s.policy.isolated || own || s.policy.manager(key)));
        for (&slot,(key,name,keys)) in &v.cache{
            if !s.members.contains_key(&slot){
                b.directory.insert(slot,(name.clone(),keys.clone(),0));
                devices.insert(slot,key.clone());
            }
        }
    }
    if v.devices!=devices || v.policy.rev!=s.policy.rev{r.replies.lock().unwrap().clear();}
    v.devices=devices;
    v.policy=s.policy.clone();
    v.pending=s.pending.clone();
    if v.command.as_ref().is_some_and(|c|c.rev!=s.policy.rev){v.command=None;}
    v.roster=s.members.iter().map(|(&id,e)|(id,e.name.clone())).collect();
    v.coordinator=s.leader;
    v.directory_down=false;
    Ok(())
}
fn elected(b:&Board)->bool{
    b.member>0 && !b.selected.keys().any(|&id|id<b.member&&!b.silent(id))
}
async fn answer(c:Connection,r:Router,db:Arc<Mutex<Registry>>,k:[u8;32])->Res<()>{
    if !db.lock().unwrap().admit(c.remote_id()){return Err("Rate limited".into())}
    let Envelope{hello:h,command,..}=verified(&read(&c,&r).await?)?;
    if !h.entry.keys.values().any(|&x|x==c.remote_id()){return Err("Endpoint mismatch".into())}
    let bytes={
        let mut d=db.lock().unwrap();
        serde_json::to_vec(&d.process(h,&k,command.as_ref())?)?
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
    let token=crate::policy::public(&r.seed);
    snapshot.policy=r.view.lock().unwrap().policy.clone();
    let mut leader:Option<Arc<Mutex<Registry>>>=None;
    let mut listeners=tokio::task::JoinSet::new();
    loop {
        let routes=r.local.lock().unwrap().clone();
        if routes.len()<2 {sleep(Duration::from_millis(250)).await;continue}
        let (my,eligible)={let b=r.board.lock().unwrap();(b.member,elected(&b))};
        let hello=Hello{proof:proof(&k),preferred:if my!=0{my}else if creator{1}else{j.preferred},
            entry:Entry{token,name:j.nick.clone(),keys:routes.iter().map(|(&i,(ep,_))|(i,ep.id())).collect()}};
        if my==0 && r.servers.directory.is_none() && !snapshot.policy.owner.is_empty() && r.view.lock().unwrap().blocked.is_empty(){
            let me=hex(&token);
            if let Some(&slot)=snapshot.policy.leases.get(&me).filter(|&&slot|(1..=254).contains(&slot)&&snapshot.policy.permits(&me)){
                let mut local=snapshot.clone();
                local.members.insert(slot,hello.entry.clone());
                let _=apply(&r,&local,token);
            }
        }
        let command=r.view.lock().unwrap().command.clone();
        let step_down={let mut s=r.view.lock().unwrap();std::mem::take(&mut s.yield_to_peer)};
        if leader.is_some() && step_down {
            listeners.abort_all();leader=None;misses=0;

            sleep(Duration::from_secs(2)).await;continue
        }
        if let Some(db)=&leader {
            let state={let mut d=db.lock().unwrap();let mut reply=d.process(hello,&k,command.as_ref()).ok();if let Some(s)=&mut reply {if let Some((&id,_))=s.members.iter().find(|(_,e)|e.token==token){d.snapshot.leader=id;s.leader=id;}}reply};
            if let Some(state)=state {snapshot=state.clone();let _=apply(&r,&state,token);
                if !state.denied.is_empty(){listeners.abort_all();leader=None;}
            }
            sleep(Duration::from_secs(1)).await;
            continue
        }
        let mut attempts=tokio::task::JoinSet::new();
        for (&i,(ep,addr)) in &routes {
            if i>=2 {continue}
            let (ep,addr,rc,data)=(ep.clone(),addr.clone(),r.clone(),signed_bytes(hello.clone(),command.clone(),&r.seed));
            attempts.spawn(async move{
                if i==1 {sleep(Duration::from_millis(700)).await;}
                timeout(Duration::from_secs(5),fetch(ep,addr,rc,data)).await.ok()?.ok()
            });
        }
        let mut found=false;
        while let Some(result)=attempts.join_next().await {
            if let Ok(Some(state))=result{
                if apply(&r,&state,token).is_ok(){
                    snapshot=state;misses=0;found=true;break
                }
                r.view.lock().unwrap().note="Конфликт IP · меняем адрес…".into();
                found=true;break
            }
        }
        attempts.abort_all();
        if found {
            let eco=r.opts.lock().unwrap().eco;
            let quiet=r.board.lock().unwrap().activity.values().all(|t|t.elapsed().as_secs()>5);
            sleep(Duration::from_secs(if eco{12}else if quiet{9}else{5})).await;continue
        }
        if r.servers.directory.is_some(){
            let mut s=r.view.lock().unwrap();
            s.note="Координатор VPS недоступен · повтор подключения".into();
            s.directory_down=true;
        }
        if r.servers.directory.is_some(){sleep(Duration::from_secs(3)).await;continue}
        if !r.view.lock().unwrap().blocked.is_empty(){sleep(Duration::from_secs(3)).await;continue}
        misses+=1;
        if misses==1 || misses%10==0 {
            let enabled=r.opts.lock().unwrap().record;
            r.board.lock().unwrap().guard.anomaly(0,format!("directory_retry attempts={misses}"),enabled);
        }
        let promote=if my==0 {creator || (j.preferred>0 && misses>=3)} else {eligible && misses>=2 && elected(&r.board.lock().unwrap())};
        if promote {
            if snapshot.policy.owner.is_empty(){
                if !creator {sleep(Duration::from_secs(3)).await;continue}
                snapshot.policy.owner=hex(&token);
            }
            if !snapshot.policy.permits(&hex(&token)){sleep(Duration::from_secs(3)).await;continue}
            let db=Arc::new(Mutex::new(Registry::inherit(snapshot.clone())));
            let online=Arc::new(AtomicU8::new(0));
            for i in 0..2 {
                if let Ok(p)=make_route(k,true,online.clone(),View::default(),i,&r.servers).await {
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
    #[test]
    fn known_devices_survive_split_but_not_revocation(){
        let r=node(1).0;
        let mut state=Snapshot::default();
        for i in [1u8,2]{
            let e=Entry{token:[i;32],name:format!("p{i}"),keys:BTreeMap::from([(0,SecretKey::from_bytes(&[i;32]).public())])};
            state.policy.leases.insert(hex(&e.token),i);
            state.members.insert(i,e);
        }
        apply(&r,&state,[1;32]).unwrap();
        state.members.remove(&2);apply(&r,&state,[1;32]).unwrap();
        assert!(r.board.lock().unwrap().directory.contains_key(&2));
        state.policy.banned.insert(hex(&[2;32]),"blocked".into());
        apply(&r,&state,[1;32]).unwrap();
        assert!(!r.board.lock().unwrap().directory.contains_key(&2));
    }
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
    async fn file_and_trusted_hop(){
        timeout(Duration::from_secs(22),async{
            let(mut a,_ar)=node(1);let (b,_br)=node(2);let (c,mut cr)=node(3);
            a.seed=[8;32];
            let public=crate::policy::public(&a.seed);
            let (ea,eb,ec)=(local().await,local().await,local().await);
            let mut first=Registry::default();
            first.snapshot.policy.owner=hex(&[2;32]);
            first.snapshot.policy.rights.insert(hex(&public),1);
            for (id,e) in [(1,&ea),(2,&eb),(3,&ec)]{
                let mut h=hello(id,e);if id==1{h.entry.token=public;}
                first.join(h,&[9;32]).unwrap();
            }
            first.snapshot.leader=2;
            for (key,r) in [(public,&a),([2;32],&b),([3;32],&c)]{
                apply(r,&first.snapshot,key).unwrap();r.opts.lock().unwrap().relay=true;
            }
            let mut jobs=tokio::task::JoinSet::new();
            link_pair(&ea,&eb,a.clone(),b.clone(),&mut jobs).await;
            link_pair(&eb,&ec,b.clone(),c.clone(),&mut jobs).await;
            for r in [a.clone(),b.clone(),c.clone()] {
                jobs.spawn(async move{loop{r.maintenance();sleep(Duration::from_millis(10)).await;}});
            }
            while b.board.lock().unwrap().selected.len()!=2||a.board.lock().unwrap().selected.is_empty(){sleep(Duration::from_millis(25)).await;}
            let conn=a.files.lock().unwrap().links[&(2,0)].clone();
            let src=std::env::temp_dir().join(crate::device::code());
            fs::write(&src,vec![77u8;65536]).unwrap();
            let job=tokio::spawn(transfer::send_file(conn,src.clone(),a.view.clone()));
            loop{
                let offer=b.files.lock().unwrap().inbox.take();
                if let Some((_,tx))=offer{assert!(!job.is_finished());tx.send(true).unwrap();break}
                sleep(Duration::from_millis(15)).await;
            }
            job.await.unwrap().unwrap();
            let note=b.files.lock().unwrap().note.clone();
            let dest=PathBuf::from(note.strip_prefix("Сохранено: ").unwrap());
            assert!(dest.starts_with(std::env::temp_dir().join("LumaTestReceived")));
            assert_eq!(fs::read(&dest).unwrap(),fs::read(&src).unwrap());
            fs::remove_file(dest).unwrap();fs::remove_file(src).unwrap();
            loop{
                a.route(udp(1,3),0);
                if let Ok(Some(packet))=timeout(Duration::from_millis(150),cr.recv()).await{
                    assert_eq!(packet,udp(1,3));break
                }
            }
            assert!(b.view.lock().unwrap().relayed>0);
        }).await.unwrap()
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
            let next=fetch(fourth.clone(),addr(&entry),node(4).0,signed_bytes(hello(4,&fourth),None,&[4;32])).await.unwrap();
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
            let data=signed_bytes(hello(2,&b),None,&[2;32]);
            let state=fetch(ep.clone(),addr.clone(),b.clone(),data).await.unwrap();
            apply(&a,&state,[1;32]).unwrap();apply(&b,&state,crate::policy::public(&[2;32])).unwrap();
            sleep(Duration::from_secs(5)).await;
        }
    }))
}
