#[cfg(test)]
mod wire_bench {
    use super::*;
    static REGION:std::sync::OnceLock<usize>=std::sync::OnceLock::new();
    const REGION_RTT:[u64;4]=[94,192,284,418];
    static CLEAN:std::sync::OnceLock<bool>=std::sync::OnceLock::new();
    static START:std::sync::OnceLock<Instant>=std::sync::OnceLock::new();
    pub(super) fn clock()->u64{START.get().map_or(0,|t|t.elapsed().as_millis() as u64)}
    pub(super) fn rtt(i:usize)->u64 {
        let t=if *CLEAN.get().unwrap(){0}else{clock()%60000};
        let base=[105,50,47,REGION_RTT[*REGION.get().unwrap()]][i];
        base+match (i,t){
            (1,15000..=21999)=>230,
            (2,18000..=22999)=>110,
            (3,35000..=39999)=>260,
            _=>0
        }
    }
    pub(super) fn delay(i:usize,id:u8)->Option<Duration>{
        let ms=if *CLEAN.get().unwrap(){0}else{clock()};let t=ms%60000;
        if (245000..252000).contains(&ms) || (i<3&&(43000..48000).contains(&t)) ||
            (i==2&&(28000..30700).contains(&t)) || (i==3&&(54000..56000).contains(&t)){return None}
        let hash=((ms/10)*7919+id as u64*277+i as u64*311)%997;
        if t>=10000&&t<40000&&hash<20{return None}
        let jitter=if t<10000{hash%4}else if hash%13==0{44}else{hash%9};
        Some(Duration::from_millis(rtt(i)/2+jitter))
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
        CLEAN.set(std::env::var_os("CLEAN_RUN").is_some()).unwrap();let samples=REGION_RTT.map(|ms|[Some(ms/2+45),Some(ms/2),Some(ms/2+1)]);
        let route=rank_relays(samples)[0];
        REGION.set(route).unwrap();
        println!("RESULT region={route} simulated_rtt_ms={}",REGION_RTT[route]);
        let init=Instant::now();let (mut a,mut a_rx)=node(1);let (mut b,mut b_rx)=node(2);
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
        timeout(Duration::from_secs(15),async{
            while ![&a,&b].iter().all(|r|!r.board.lock().unwrap().selected.is_empty()){
                sleep(Duration::from_millis(5)).await;
            }
        }).await.unwrap();
        println!("RESULT local_setup_ms={}",init.elapsed().as_millis());
        sleep(Duration::from_secs(5)).await;
        for r in [&a,&b] {assert_eq!(r.board.lock().unwrap().lanes.len(),4);}
        let secs=std::env::var("SOAK_SECS").unwrap().parse::<u64>().unwrap();
        let start=Instant::now();START.set(start).unwrap();
        let mut fallback=Vec::new();let mut direct=Vec::new();let mut ping=Vec::new();let mut ticks=0u64;
        
        let before=stats(&a);
        let mut tick=tokio::time::interval(Duration::from_millis(20));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut times=vec![];
        let mut got=vec![];
        let mut to_backup=[0u64;5];
        let mut stable_switches=[0u64;2];
        let mut stable_start=[0u64;2];
        let mut stable_sent=0usize;
        let mut stable_lost=0usize;
        let mut last=[0u64;2];
        let mut fail=[[None;2];5];
        let mut restored=[None;2];
        let mut gap=[0u64;2];
        let mut pauses=[0u64;2];
        let mut send_gap=0;
        let mut send_last=0;
        let mut delays=Vec::new();
        let mut next=60;
        let done=sleep(Duration::from_secs(secs)+Duration::from_millis(900));tokio::pin!(done);
        loop {
            let (d,k)=tokio::select!{
                biased;
                _=&mut done=>break,
                Some(d)=a_rx.recv()=>(d,0),
                Some(d)=b_rx.recv()=>(d,1),
                _=tick.tick()=>{
                    if start.elapsed().as_secs()>=secs{continue}
                    if start.elapsed().as_secs()>=next{println!("SOAK progress {next}s received={}",delays.len());next+=300;
                        println!("TRACE sent={} gap_us={gap:?} tx_gap_us={send_gap} reserved={}",times.len(),0);
                        for r in [&a,&b]{
                            let s=r.view.lock().unwrap();
                            println!("TRACE id={} switches={} drops={} filtered={} queue={} inject={}",s.my,s.switches,s.drops,s.filtered,s.congested,s.injection_drops);
                        }}
                    let wall=start.elapsed().as_millis() as usize;
                    if !*CLEAN.get().unwrap()&&(43000..48000).contains(&(wall%60000))&&wall/60000<5 && to_backup[wall/60000]==0{
                        if a.board.lock().unwrap().selected.get(&2)==Some(&3)&&b.board.lock().unwrap().selected.get(&1)==Some(&3){
                            to_backup[wall/60000]=(wall%60000-43000) as u64+1;
                        }
                    }
                    if ticks==0 || start.elapsed().as_secs()<9 || *CLEAN.get().unwrap(){
                        for (k,r) in [&a,&b].iter().enumerate(){
                            let x=r.view.lock().unwrap().switches;
                            if ticks==0 {stable_start[k]=x;}
                            stable_switches[k]=x-stable_start[k];
                        }
                    }
                    ticks+=1;
                    if ticks%10==0{
                        let mut d=vec![0u8;256];d[0]=0x45;d[2]=1;d[9]=17;
                        d[12..20].copy_from_slice(&[10,186,9,1,10,186,9,2]);
                        d[24..26].copy_from_slice(&236u16.to_be_bytes());
                        d[32]=77;d[248..].copy_from_slice(&(start.elapsed().as_micros() as u64).to_be_bytes());
                        a.route(d,0);
                    }
                    let sent_at=start.elapsed().as_micros() as u64;
                    send_gap=send_gap.max(sent_at-send_last);send_last=sent_at;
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
            if d[32]==77{
                if k==1{let mut reply=d;reply.swap(15,19);b.route(reply,0);}
                else{
                    let sent=u64::from_be_bytes(d[248..].try_into().unwrap());
                    let elapsed=start.elapsed().as_micros() as u64-sent;
                    ping.push(elapsed);
                    let t=sent/1000;
                    if !*CLEAN.get().unwrap() && (43500..47500).contains(&(t%60000)){fallback.push(elapsed);}
                    if !(43000..48000).contains(&(t%60000)) && !(245000..252000).contains(&t){direct.push(elapsed);}
                }
                continue
            }
            let j=u64::from_be_bytes(d[248..256].try_into().unwrap()) as usize;
            if got[j]{continue}
            got[j]=true;
            let now=start.elapsed().as_micros() as u64;
            delays.push(now-times[j]);
            let t=times[j];
            if !*CLEAN.get().unwrap() && (43000000..48000000).contains(&(t%60000000)){
                let idx=(t/60000000) as usize;
                if idx<5 {fail[idx][k].get_or_insert(now-(idx as u64*60000000+43000000));}
            }
            if t>=252000000 {restored[k].get_or_insert(now-252000000);}
            let delta=now-last[k];
            gap[k]=gap[k].max(delta);last[k]=now;
            if delta>=500000{
                pauses[k]+=1;
                println!("STALL at_us={now} dir={k} gap_us={delta} tx_gap_max={send_gap}");
                for r in [&a,&b]{println!("{}",format!("routes={} recovering={}",r.board.lock().unwrap().lanes.len(),r.view.lock().unwrap().recovering.len()));}
            }
        }
        fallback.sort_unstable();
        if secs>=60 && !*CLEAN.get().unwrap(){
            assert!(fallback.len()>=75);
            println!("RESULT reserve_only samples={} median_us={} p95_us={} peak_us={}",fallback.len(),fallback[fallback.len()/2],fallback[fallback.len()*95/100],fallback.last().unwrap());
        }
        direct.sort_unstable();
        println!("RESULT direct_available n={} p95us={} p99us={} over150={} total_over150={}",direct.len(),direct[direct.len()*95/100],direct[direct.len()*99/100],direct.iter().filter(|&&v|v>150000).count(),ping.iter().filter(|&&v|v>150000).count());
        ping.sort_unstable();
        let pct=|p:usize|ping[ping.len()*p/100];
        println!("RESULT {} ping_samples={} ping50us={} ping95us={} ping99us={} max_ping_us={}",env!("CARGO_PKG_VERSION"),ping.len(),pct(50),pct(95),pct(99),ping.last().unwrap());
        for r in [&a,&b]{
            let s=r.view.lock().unwrap();
            println!("RESULT peer={} switches={} drops={} restored={} queue={} inject={}",s.my,s.switches,s.drops,s.restored,s.congested,s.injection_drops);
        }
        let after=stats(&a);
        delays.sort_unstable();
        let us=|pct:usize|delays[delays.len()*pct/100];
        for k in 0..2{gap[k]=gap[k].max((secs*1000000).saturating_sub(last[k]));}
        for (&t,&ok) in times.iter().zip(&got){
            if t<9000000 || *CLEAN.get().unwrap() { stable_sent+=1;stable_lost+=usize::from(!ok); }
        }
        println!("RESULT both_selected_relay_ms={to_backup:?} clean_window sent={stable_sent} lost={stable_lost} switches={stable_switches:?} direct_outage_first_delivery_us={fail:?} restored_us={restored:?}");
        let lost=times.len()-delays.len();
        if !*CLEAN.get().unwrap(){
            let blackout=times.iter().zip(&got).filter(|&(t,ok)|(245000000..252000000).contains(t)&&!*ok).count();
            let cut=times.iter().zip(&got).filter(|&(t,ok)|(43000000..48000000).contains(&(*t%60000000))&&!*ok).count();
            println!("RESULT losses blackout={blackout} direct_cuts={cut} other={}",lost-blackout-cut);
        }
        println!("RESULT seconds={secs} sent={} received={} lost={lost} p50us={} p95us={} p99us={} max_gap_us={gap:?} over500ms={pauses:?} tx_gap_us={send_gap} reserved={} up={} down={} control={}",times.len(),delays.len(),us(50),us(95),us(99),0,after.up-before.up,after.down-before.down,after.control_up+after.control_down-before.control_up-before.control_down);
        assert!(delays.len()>times.len()*8/10);
        assert_eq!(jobs.len(),6);assert!(!sync.0.is_finished());
    }
}
