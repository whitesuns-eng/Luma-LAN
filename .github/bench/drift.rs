
// Model a slightly earlier timeout in one stripe, without losing any datagrams.
#[cfg(test)]
fn drift_sample()->usize {
    let mut enc=Encoder::default();
    let mut dec=Decoder::default();
    let mut count=0;
    for n in 0..2000u32 {
        if n%10==5 {
            enc.stripes[0].start=Some(Instant::now()-Duration::from_millis(130));
            enc.stripes[0].flush(true);
        }
        let (frame,_)=enc.encode(&[42;32],10);
        count+=dec.receive(&frame).len();
    }
    count
}
