use super::*;
// Query the route chosen by the OS. UDP connect selects a source without sending traffic.
pub(super) fn source_ip()->Option<std::net::IpAddr>{
    let s=std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    Some(s.local_addr().ok()?.ip())
}
pub(super) fn part(max:Option<usize>,modern:bool)->usize {
    // Room for the sequence, fragment header, parity and optional heartbeat.
    max.unwrap_or(1100).saturating_sub(24).clamp(128,if modern{1400}else{1060})
}
fn fast(d:&[u8])->bool{
    d.len()<=512 && d.get(9)==Some(&17)
}
pub(super) async fn schedule(r:Router,mut rx:mpsc::Receiver<Vec<u8>>){
    let (mut urgent,mut regular)=(VecDeque::new(),VecDeque::new());
    let mut budget=0;
    while let Some(d)=rx.recv().await{
        for packet in std::iter::once(d).chain(std::iter::from_fn(||rx.try_recv().ok()).take(63)){
            if fast(&packet){urgent.push_back(packet)}else{regular.push_back(packet)}
        }
        // No batching delay. Bulk traffic gets at least every fifth turn.
        while !urgent.is_empty()||!regular.is_empty(){
            for _ in 0..4 {if let Some(d)=urgent.pop_front(){r.route(d,0)}else{break}}
            if let Some(d)=regular.pop_front(){budget+=d.len();r.route(d,0)}
            if budget>=65536{budget=0;sleep(Duration::from_millis(1)).await;}
        }
        tokio::task::yield_now().await;
    }
}
pub(super) fn discovery(d:&[u8])->Option<u16>{
    let h=(*d.first()? as usize&15)*4;
    if h<20||d.len()<h+8||d[9]!=17||d[6]&31!=0||d[7]!=0{return None}
    Some(u16::from_be_bytes([d[h+2],d[h+3]]))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[tokio::test]
    async fn latency_queue_is_bounded_and_fair(){
        let (tx,mut rx)=mpsc::channel(32);
        let r=Router::new(true,"test".into(),Arc::new(Mutex::new(Status{my:1,subnet:9,..Default::default()})),mpsc::channel(1).0,Default::default());
        {
            let mut b=r.board.lock().unwrap();
            b.selected.insert(2,0);
            b.lanes.insert((2,0),Path{tx,remote:SecretKey::from_bytes(&[9;32]).public(),connection:1,
                ack:Instant::now(),name:"peer".into(),h:Health{ready:true,..Default::default()}});
        }
        let (q,input)=mpsc::channel(32);
        for size in [1200,64,64,64,64,64,64] {
            let mut d=vec![0u8;size];d[0]=0x45;d[9]=17;
            d[2..4].copy_from_slice(&(size as u16).to_be_bytes());
            d[12..20].copy_from_slice(&[10,186,9,1,10,186,9,2]);
            q.try_send(d).unwrap();
        }
        drop(q);
        schedule(r,input).await;
        assert_eq!((0..7).map(|_|rx.try_recv().unwrap().len()-12).collect::<Vec<_>>(),[64,64,64,64,1200,64,64]);
    }
    #[test]
    fn adaptive_fragments(){
        for n in [980,1200,1430]{
            let d=vec![5;4080];
            let mut rx=Inbox::default();
            let parts:Vec<_>=packets::sized_frames(&d,11,part(Some(n),true)).collect();
            assert!(parts.iter().all(|p|p.len()+18<=n));
            assert_eq!(parts.into_iter().filter_map(|p|rx.push(&p)).next().unwrap(),d);
        }
    }
}
