#[cfg(test)]
mod wire_bench {
    use super::*;
    async fn local()->Endpoint{
        Endpoint::builder().clear_discovery().relay_mode(RelayMode::Disabled)
            .bind_addr_v4("127.0.0.1:0".parse().unwrap()).alpns(vec![ALPN.to_vec()]).bind().await.unwrap()
    }
    fn node(id:u8)->(Router,mpsc::Receiver<Vec<u8>>){
        let (tx,rx)=mpsc::channel(2048);
        let s=Status{my:id,subnet:9,..Default::default()};
        (Router::new(id==1,format!("peer{id}"),Arc::new(Mutex::new(s)),tx,Default::default()),rx)
    }
    fn stats(r:&Router)->Traffic{r.view.lock().unwrap().traffic.clone()}
    #[tokio::test(flavor="multi_thread",worker_threads=4)]
    async fn traffic_loopback(){
        let (mut a,mut a_rx)=node(1);let (mut b,mut b_rx)=node(2);
        a.hub=true;a.host=false;b.hub=true;
        a.board.lock().unwrap().lease([2;32],2);
        b.board.lock().unwrap().member=2;
        let mut jobs=tokio::task::JoinSet::new();
        for i in 0..4 {
            let ea=local().await;let eb=local().await;
            let ip=ea.bound_sockets().into_iter().find(|x|x.is_ipv4()).unwrap();
            let addr=EndpointAddr::from_parts(ea.id(),[iroh::TransportAddr::Ip(ip)]);
            let (ca,cb)=timeout(Duration::from_secs(8),async{
                tokio::join!(async{ea.accept().await.unwrap().await.unwrap()},async{eb.connect(addr,ALPN).await.unwrap()})
            }).await.unwrap();
            a.local.lock().unwrap().insert(i,(ea.clone(),eb.addr()));
            b.local.lock().unwrap().insert(i,(eb.clone(),ea.addr()));
            a.board.lock().unwrap().directory.entry(2).or_default().1.insert(i,eb.id());
            b.board.lock().unwrap().directory.entry(1).or_default().1.insert(i,ea.id());
            let (aa,bb)=(a.clone(),b.clone());
            jobs.spawn(async move{channel(ea,ca,aa,2,i,"peer2".into()).await.unwrap();});
            jobs.spawn(async move{channel(eb,cb,bb,1,i,"peer1".into()).await.unwrap();});
        }
        let sync=hub::bench_sync(a.clone(),b.clone());
        for r in [a.clone(),b.clone()] {jobs.spawn(async move{
            loop{r.maintenance();r.drain_buffers();sleep(Duration::from_millis(10)).await;}
        });}
        sleep(Duration::from_secs(5)).await;
        for r in [&a,&b] {assert_eq!(r.board.lock().unwrap().lanes.len(),4);}
        let start=Instant::now();
        for active in [false,true] {
            let before=stats(&a);
            let at=Instant::now();
            let mut sent=0u64;let mut delays=Vec::new();
            let mut tick=tokio::time::interval(Duration::from_millis(20));
            let done=sleep(Duration::from_secs(20));tokio::pin!(done);
            loop {
                tokio::select!{
                    biased;
                    _=&mut done=>break,
                    Some(d)=a_rx.recv()=>delays.push(start.elapsed().as_micros() as u64-u64::from_be_bytes(d[248..256].try_into().unwrap())),
                    Some(d)=b_rx.recv()=>delays.push(start.elapsed().as_micros() as u64-u64::from_be_bytes(d[248..256].try_into().unwrap())),
                    _=tick.tick(),if active=>{
                        for (r,src,dst) in [(&a,1u8,2u8),(&b,2,1)]{
                            let mut d=vec![0u8;256];d[0]=0x45;d[2]=1;d[9]=17;
                            d[12..20].copy_from_slice(&[10,186,9,src,10,186,9,dst]);
                            d[24..26].copy_from_slice(&236u16.to_be_bytes());
                            d[248..].copy_from_slice(&(start.elapsed().as_micros() as u64).to_be_bytes());
                            r.route(d,0);sent+=1;
                        }
                    }
                }
            }
            let after=stats(&a);
            if active {
                let drain=sleep(Duration::from_millis(400));tokio::pin!(drain);
                while delays.len()<sent as usize{
                    let d=tokio::select!{_=&mut drain=>break,Some(d)=a_rx.recv()=>d,Some(d)=b_rx.recv()=>d};
                    delays.push(start.elapsed().as_micros() as u64-u64::from_be_bytes(d[248..256].try_into().unwrap()));
                }
            }
            delays.sort_unstable();
            let us=|pct:usize|delays.get(delays.len()*pct/100).copied().unwrap_or_default();
            println!("TRAFFIC {} active={active} ms={} up={} down={} control={} datagrams={} sent={sent} got={} p50us={} p95us={}",env!("CARGO_PKG_VERSION"),at.elapsed().as_millis(),after.up-before.up,after.down-before.down,after.control_up+after.control_down-before.control_up-before.control_down,after.datagrams-before.datagrams,delays.len(),us(50),us(95));
            assert_eq!(jobs.len(),10);assert!(!sync.0.is_finished());assert_eq!(a.view.lock().unwrap().coordinator,1);assert_eq!(b.view.lock().unwrap().coordinator,1);
            assert_eq!(a.board.lock().unwrap().lanes.len(),4);
            assert!(after.control_up>before.control_up && after.control_down>before.control_down);
            if active {assert!(delays.len()>1800);}
        }
    }
}
