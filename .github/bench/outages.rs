#[cfg(test)]
mod outage_bench {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn repeated_five_second_loss() {
        for native in [false,true] {
        for mode in ["control","primary","all"] {
            for duplicate in [false,true] {
                let mut opts=Options::default();
                opts.smart=true;
                opts.burst=true;
                opts.duplicate=duplicate;
                let r=Router::new(true,"bench".into(),Default::default(),mpsc::channel(256).0,Arc::new(Mutex::new(opts)));
                let mut rx=Vec::new();
                r.view.lock().unwrap().my=1;
                r.board.lock().unwrap().lease([2;32],2);
                let mut next=[0u64;2];
                let mut pkt=vec![0u8;256];pkt[0]=0x45;pkt[2]=1;pkt[9]=17;
                pkt[12..20].copy_from_slice(&[10,186,0,1,10,186,0,2]);
                pkt[24..26].copy_from_slice(&236u16.to_be_bytes());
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
                let mut injected=[0;4];
                let mut affected=[0;4];
                let mut first_after=[None;4];
                let start=Instant::now();
                for t in (0u64..600000).step_by(5) {
                    if t>0 {tokio::time::advance(Duration::from_millis(5)).await;}
                    let outage=mode!="control" && starts.iter().any(|&s|t>=s && t<s+5000);
                    if mode=="primary" && starts.contains(&t) {broken=r.board.lock().unwrap().selected[&2];}
                    let blocked=|i:usize|outage && (mode=="all" || i==broken);
                    if native || t%40==0 {
                        let mut b=r.board.lock().unwrap();
                        for i in 0..2 {
                            if native && t<next[i]{continue}
                            let p=b.lanes.get_mut(&(2,i)).unwrap();
                            next[i]=t+pulse_ms(&p.h,p.ack.elapsed().as_millis() as u64,true);
                            if !blocked(i){p.ack=Instant::now();}
                        }
                    }
                    if t%(if native && env!("CARGO_PKG_VERSION")=="1.4.0" {10}else{15})==0 {r.maintenance();}
                    if t%20!=0 {continue}
                    total+=1;
                    if native {
                        pkt[248..].copy_from_slice(&t.to_be_bytes());
                        r.route(pkt.clone(),0);
                    } else {r.board.lock().unwrap().forward(2,vec![42;256],duplicate);}
                    let mut ok=false;
                    let mut copies=0;
                    for (i,q) in rx.iter_mut().enumerate(){
                        while let Ok(frame)=q.try_recv(){
                            if native && !frame.ends_with(&t.to_be_bytes()){continue}
                            copies+=1;ok|= !blocked(i);
                        }
                    }
                    if copies>1 {extra+=1;}
                    if mode!="control" {
                        for (idx,&s) in starts.iter().enumerate(){
                            if t>=s && t<s+5000 {
                                assert!(blocked(broken));
                                injected[idx]+=1;
                                if !ok {affected[idx]+=1;}
                            }
                            if t>=s+5000 && ok && first_after[idx].is_none(){first_after[idx]=Some(t-s-5000);}
                        }
                    }
                    if ok {
                        if streak>0 {recovery.push((t,streak*20));}
                        streak=0;
                    } else {lost+=1;streak+=1;worst=worst.max(streak);}
                }
                assert_eq!(start.elapsed().as_millis(),599995);
                assert_eq!(total,30000);
                println!("BENCH native={native} {} {} dup={} lost={}/{} worst_ms={} extra={} affected={affected:?} after_ms={first_after:?} gaps={:?}",env!("CARGO_PKG_VERSION"),mode,duplicate,lost,total,worst*20,extra,recovery);
                if mode=="control"{assert_eq!(lost,0);}
                if mode=="all"{assert!(lost>=1000);}
                if mode!="control"{
                    assert_eq!(injected,[250;4]);
                    assert!(first_after.iter().all(Option::is_some));
                    assert_eq!(streak,0);
                    if mode=="all"{assert_eq!(recovery.len(),4);assert_eq!(affected,[250;4]);}
                    if mode=="primary"{assert!(worst<=140);assert!(lost<=24);}
                }
            }
            }
        }
    }
}
