#[cfg(test)]
mod outage_bench {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn repeated_five_second_loss() {
        for mode in ["control","primary","all"] {
            for duplicate in [false,true] {
                let mut opts=Options::default();
                opts.smart=true;
                opts.burst=true;
                opts.duplicate=duplicate;
                let r=Router::new(true,"bench".into(),Default::default(),mpsc::channel(256).0,Arc::new(Mutex::new(opts)));
                let mut rx=Vec::new();
                for i in 0..2 {
                    let (tx,q)=mpsc::channel(256);
                    rx.push(q);
                    r.board.lock().unwrap().lanes.insert((2,i),Path{
                        tx,remote:SecretKey::from_bytes(&[3;32]).public(),connection:i+1,
                        ack:Instant::now(),name:"peer".into(),h:Health{rtt:30+20*i as u64,ready:true,..Default::default()}
                    });
                }
                let starts=[120005,240015,390025,570035];
                let (mut lost,mut streak,mut worst,mut extra,mut total)=(0,0,0,0,0);
                let mut recovery=vec![];
                let mut broken=0;
                let start=Instant::now();
                for t in (0..600000).step_by(5) {
                    if t>0 {tokio::time::advance(Duration::from_millis(5)).await;}
                    let outage=mode!="control" && starts.iter().any(|&s|t>=s && t<s+5000);
                    if mode=="primary" && starts.contains(&t) {broken=r.board.lock().unwrap().selected[&2];}
                    let blocked=|i:usize|outage && (mode=="all" || i==broken);
                    if t%40==0 {
                        let mut b=r.board.lock().unwrap();
                        for i in 0..2 {if !blocked(i){b.lanes.get_mut(&(2,i)).unwrap().ack=Instant::now();}}
                    }
                    if t%15==0 {r.maintenance();}
                    if t%20!=0 {continue}
                    total+=1;
                    r.board.lock().unwrap().forward(2,vec![42;256],duplicate);
                    let mut ok=false;
                    let mut copies=0;
                    for (i,q) in rx.iter_mut().enumerate(){
                        while q.try_recv().is_ok(){copies+=1;ok|= !blocked(i);}
                    }
                    if copies>1 {extra+=1;}
                    if ok {
                        if streak>0 {recovery.push((t,streak*20));}
                        streak=0;
                    } else {lost+=1;streak+=1;worst=worst.max(streak);}
                }
                assert_eq!(start.elapsed().as_millis(),599995);
                assert_eq!(total,30000);
                println!("BENCH {} {} dup={} lost={}/{} worst_ms={} extra={} recovered_at_and_gap_ms={:?}",env!("CARGO_PKG_VERSION"),mode,duplicate,lost,total,worst*20,extra,recovery);
                if mode=="control"{assert_eq!(lost,0);}
                if mode=="all"{assert!(lost>=1000);}
                if mode!="control"{assert_eq!(recovery.len(),4);}
            }
        }
    }
}
