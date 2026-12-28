#[cfg(test)]
mod wire_bench {
    use super::*;
    static CLOCK:std::sync::OnceLock<Instant>=std::sync::OnceLock::new();
    static COUNT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
    pub(super) async fn drop_rx(i:usize)->bool{
        let Some(t)=CLOCK.get() else{return false};
        let sec=t.elapsed().as_secs();
        if (2390..2395).contains(&(sec%2400)){return true}
        let n=COUNT.fetch_add(1,Ordering::Relaxed);
        match sec%600 {
            5..=9=>i<3,
            14..=18=>i==3,
            23..=27=>i%2==0,
            28..=32=>i%2==1,
            35..=44=>{
                if n%23==0{sleep(Duration::from_millis(45+n%37)).await;}
                n%17==0
            }
            _=>false
        }
    }
    async fn relay(map:RelayMap)->Endpoint{
        let e=Endpoint::builder().clear_discovery().relay_mode(RelayMode::Custom(map))
            .path_selection(iroh::endpoint::PathSelection::RelayOnly)
            .insecure_skip_relay_cert_verify(true)
            .bind_addr_v4("127.0.0.1:0".parse().unwrap()).alpns(vec![ALPN.to_vec()]).bind().await.unwrap();
        timeout(Duration::from_secs(30),e.online()).await.unwrap();e
    }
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
        let (map,url,_server)=iroh::test_utils::run_relay_server().await.unwrap();
        assert!(url.to_string().starts_with("https://127.0.0.1:"));
        for i in 0..4 {
            let ea=if i==3{relay(map.clone()).await}else{local().await};
            let eb=if i==3{relay(map.clone()).await}else{local().await};
            let ip=ea.bound_sockets().into_iter().find(|x|x.is_ipv4()).unwrap();
            let addr=EndpointAddr::from_parts(ea.id(),[if i==3{iroh::TransportAddr::Relay(url.clone())}else{iroh::TransportAddr::Ip(ip)}]);
            a.local.lock().unwrap().insert(i,(ea.clone(),eb.addr()));
            b.local.lock().unwrap().insert(i,(eb.clone(),ea.addr()));
            a.board.lock().unwrap().directory.entry(2).or_default().1.insert(i,eb.id());
            b.board.lock().unwrap().directory.entry(1).or_default().1.insert(i,ea.id());
            let (aa,bb)=(a.clone(),b.clone());
            jobs.spawn(async move{loop{
                let pair=timeout(Duration::from_secs(10),async{
                    tokio::join!(async{ea.accept().await.unwrap().await},eb.connect(addr.clone(),ALPN))
                }).await;
                if let Ok((Ok(ca),Ok(cb)))=pair{
                    let _=tokio::join!(channel(ea.clone(),ca,aa.clone(),2,i,"peer2".into()),channel(eb.clone(),cb,bb.clone(),1,i,"peer1".into()));
                }
                sleep(Duration::from_millis(300)).await;
            }});
        }
        let sync=hub::bench_sync(a.clone(),b.clone());
        for r in [a.clone(),b.clone()] {jobs.spawn(async move{
            loop{r.maintenance();r.drain_buffers();sleep(Duration::from_millis(10)).await;}
        });}
        sleep(Duration::from_secs(5)).await;
        for r in [&a,&b] {assert_eq!(r.board.lock().unwrap().lanes.len(),4);}
        let secs=std::env::var("SOAK_SECS").unwrap().parse::<u64>().unwrap();
        let start=Instant::now();
        CLOCK.set(start).unwrap();
        let before=stats(&a);
        let mut tick=tokio::time::interval(Duration::from_millis(20));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut times=vec![];
        let mut got=vec![];
        let mut last=[0u64;2];
        let mut gap=[0u64;2];
        let mut recovery=vec![];
        let mut ends=vec![];
        for t in (0..secs).step_by(600){
            for d in [10,19,28,33,45,2395]{
                if d==2395 && t%2400!=0 {continue}
                if t+d<secs {ends.push((t+d)*1000000);}
            }
        }
        ends.sort_unstable();
        recovery.resize(ends.len(),[None;2]);
        let mut delays=Vec::new();
        let mut next=60;
        let done=sleep(Duration::from_secs(secs)+Duration::from_millis(500));tokio::pin!(done);
        loop {
            let (d,k)=tokio::select!{
                biased;
                _=&mut done=>break,
                Some(d)=a_rx.recv()=>(d,0),
                Some(d)=b_rx.recv()=>(d,1),
                _=tick.tick()=>{
                    if start.elapsed().as_secs()>=secs{continue}
                    if start.elapsed().as_secs()>=next{println!("SOAK progress {next}s received={}",delays.len());next+=600;}
                    for (r,src,dst) in [(&a,1u8,2u8),(&b,2,1)]{
                        let mut d=vec![0u8;256];d[0]=0x45;d[2]=1;d[9]=17;
                        d[12..20].copy_from_slice(&[10,186,9,src,10,186,9,dst]);
                        d[24..26].copy_from_slice(&236u16.to_be_bytes());
                        d[248..].copy_from_slice(&(times.len() as u64).to_be_bytes());
                        times.push(start.elapsed().as_micros() as u64);got.push(false);
                        r.route(d,0);
                    }
                    continue
                }
            };
            let j=u64::from_be_bytes(d[248..256].try_into().unwrap()) as usize;
            if got[j]{continue}
            got[j]=true;
            let now=start.elapsed().as_micros() as u64;
            delays.push(now-times[j]);
            let full=(2389..2396).contains(&((now/1000000)%2400));
            gap[full as usize]=gap[full as usize].max(now-last[k]);last[k]=now;
            let n=ends.partition_point(|&e|e<=times[j]);
            if n>0 {recovery[n-1][k].get_or_insert(now-ends[n-1]);}
        }
        let after=stats(&a);
        delays.sort_unstable();
        let us=|pct:usize|delays[delays.len()*pct/100];
        let mut lost=[0usize;3];
        for (t,ok) in times.iter().zip(got){if !ok{
            let s=t/1000000;
            lost[if (2390..2395).contains(&(s%2400)){2}else if (5..45).contains(&(s%600)){1}else{0}]+=1;
        }}
        let mut max=[0;2];
        for (t,pair) in ends.iter().zip(recovery){let i=(t%2400000000==2395000000) as usize;for v in pair{max[i]=max[i].max(v.expect("unrecovered"));}}
        println!("SOAK result {} seconds={secs} sent={} received={} lost_background_faults_totaloutage={lost:?} p50us={} p95us={} p99us={} max_gap_us_normal_full={gap:?} recovery_us_normal_full={max:?} up={} down={} control={}",env!("CARGO_PKG_VERSION"),times.len(),delays.len(),us(50),us(95),us(99),after.up-before.up,after.down-before.down,after.control_up+after.control_down-before.control_up-before.control_down);
        assert!(delays.len()>times.len()*8/10);
        assert_eq!(jobs.len(),6);assert!(!sync.0.is_finished());
    }
}
