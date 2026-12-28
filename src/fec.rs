// Systematic XOR parity. Never hold ordinary data waiting for the end of a block.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
const MAX: usize = 1406;
fn xor(acc: &mut Vec<u8>, b: &[u8]) {
    if b.len() > acc.len() {
        acc.resize(b.len(), 0);
    }
    for (a, x) in acc.iter_mut().zip(b) {
        *a ^= *x;
    }
}
pub fn width(rate: f32) -> u8 {
    if rate >= 8. {
        3
    } else if rate >= 3. {
        4
    } else if rate >= 1. {
        6
    } else {
        10
    }
}
#[derive(Default)]
pub struct Stripe {
    group: u32,
    index: u8,
    parity: Vec<u8>,
    start: Option<Instant>,
}
impl Stripe {
    pub fn encode(&mut self, frame: &[u8], width: u8) -> (Vec<u8>, Option<Vec<u8>>) {
        let mut d = Vec::with_capacity(frame.len() + 7);
        d.extend(self.group.to_be_bytes());
        d.push(self.index);
        d.extend((frame.len() as u16).to_be_bytes());
        d.extend(frame);
        self.start.get_or_insert_with(Instant::now);
        if width != 0 {
            xor(&mut self.parity, &d[5..]);
        }
        self.index += 1;
        let parity = if self.index >= width {
            self.finish(width != 0)
        } else {
            None
        };
        (d, parity)
    }
    pub fn flush(&mut self, enabled: bool) -> Option<Vec<u8>> {
        if self
            .start
            .is_some_and(|t| t.elapsed() >= Duration::from_millis(125))
        {
            self.finish(enabled)
        } else {
            None
        }
    }
    fn finish(&mut self, enabled: bool) -> Option<Vec<u8>> {
        let p = if enabled && self.index >= 2 {
            let mut d = self.group.to_be_bytes().to_vec();
            d.push(128 + self.index);
            d.extend(&self.parity);
            Some(d)
        } else {
            None
        };
        self.group = self.group.wrapping_add(1);
        self.index = 0;
        self.start = None;
        self.parity.clear();
        p
    }
}
#[derive(Default)]
struct Group {
    mask: u16,
    count: u8,
    acc: Vec<u8>,
    done: bool,
}
#[derive(Default)]
pub struct Decoder {
    blocks: BTreeMap<u32, Group>,
    latest: Option<u32>,
    pub recovered: u64,
}
impl Decoder {
    pub fn receive(&mut self, d: &[u8]) -> Vec<Vec<u8>> {
        let mut out = vec![];
        if d.len() < 13 || d.len() > MAX + 7 {
            return out;
        }
        let seq = u32::from_be_bytes(d[..4].try_into().unwrap());
        if let Some(last) = self.latest {
            if (seq.wrapping_sub(last) as i32) < -127 {
                return out;
            }
            if (seq.wrapping_sub(last) as i32) > 0 {
                self.latest = Some(seq);
            }
        } else {
            self.latest = Some(seq)
        }
        if self.blocks.len() >= 128 {
            let top = self.latest.unwrap();
            self.blocks.retain(|i, _| top.wrapping_sub(*i) < 128);
        }
        let g = self.blocks.entry(seq).or_default();
        if g.done {
            return out;
        }
        let i = d[4];
        if i < 10 {
            if g.mask & (1 << i) != 0 || u16::from_be_bytes([d[5], d[6]]) as usize != d.len() - 7 {
                return out;
            }
            g.mask |= 1 << i;
            out.push(d[7..].to_vec());
        } else if (130..=138).contains(&i) && g.count == 0 {
            g.count = i - 128;
        } else {
            return out;
        }
        xor(&mut g.acc, &d[5..]);
        if g.count != 0 {
            let missing = ((1u16 << g.count) - 1) & !g.mask;
            if missing.count_ones() == 1 && g.mask >> g.count == 0 {
                let len = u16::from_be_bytes([g.acc[0], g.acc[1]]) as usize;
                if (6..=MAX).contains(&len) && len + 2 <= g.acc.len() {
                    out.push(g.acc[2..2 + len].to_vec());
                    self.recovered += 1;
                }
                g.done = true;
            } else if missing == 0 {
                g.done = true;
            }
        }
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_erasure() {
        for n in [3, 4, 6, 10] {
            let mut e = Stripe::default();
            let mut b = vec![];
            let mut src = vec![];
            for i in 0..n {
                let v = vec![i; 37 + i as usize * 113];
                src.push(v.clone());
                let (d, p) = e.encode(&v, n);
                b.push(d);
                b.extend(p)
            }
            for lost in 0..n as usize {
                let mut r = Decoder::default();
                let mut got = vec![];
                for (i, d) in b.iter().enumerate().rev() {
                    if i != lost {
                        got.extend(r.receive(d))
                    }
                }
                assert_eq!(r.recovered, 1);
                assert!(r.receive(&b[lost]).is_empty());
                got.sort();
                assert_eq!(got, src);
            }
        }
    }
    #[test]
    fn two_missing_do_not_block() {
        let mut e = Stripe::default();
        let mut r = Decoder::default();
        let (a, _) = e.encode(&[1; 100], 3);
        e.encode(&[2; 100], 3);
        let (_, p) = e.encode(&[3; 100], 3);
        assert_eq!(r.receive(&a).len(), 1);
        assert!(r.receive(&p.unwrap()).is_empty());
        let (d, _) = e.encode(&[4; 100], 0);
        assert_eq!(r.receive(&d)[0], [4; 100]);
        assert!(width(12.) < width(1.));
    }
}

// Keep parity at least four data frames away from the last protected frame.
pub struct Encoder {
    stripes: [Stripe; 5],
    next_group: u32,
    sent: u64,
    queue: std::collections::VecDeque<(u64, Instant, Vec<u8>)>,
}
impl Default for Encoder {
    fn default() -> Self {
        Self {
            stripes: std::array::from_fn(|_|Stripe::default()),
            next_group: 0,
            sent: 0,
            queue: Default::default(),
        }
    }
}
impl Encoder {
    pub fn encode(&mut self, frame: &[u8], width: u8) -> (Vec<u8>, Option<Vec<u8>>) {
        let lane = (self.sent % 5) as usize;
        // Decoder has one 128-group window across all five stripes. Allocate
        // IDs in opening order even when stripes time out at different rates.
        if self.stripes[lane].index == 0 {
            self.stripes[lane].group = self.next_group;
            self.next_group = self.next_group.wrapping_add(1);
        }
        self.sent += 1;
        let (d, p) = self.stripes[lane].encode(frame, width);
        if let Some(p) = p {
            self.queue.push_back((self.sent + 4, Instant::now(), p));
        }
        let extra = if self.queue.front().is_some_and(|x| x.0 <= self.sent) {
            self.queue.pop_front().map(|x| x.2)
        } else {
            None
        };
        (d, extra)
    }
    pub fn flush_all(&mut self, enabled: bool) -> Vec<Vec<u8>> {
        let mut out = vec![];
        while self
            .queue
            .front()
            .is_some_and(|x| x.1.elapsed() >= Duration::from_millis(45))
        {
            out.push(self.queue.pop_front().unwrap().2);
        }
        for s in &mut self.stripes {
            if let Some(p) = s.flush(enabled) {
                out.push(p);
            }
        }
        out
    }
}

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

#[test]
fn staggered_flush_preserves_data(){assert_eq!(drift_sample(),2000);}
#[test]
fn shared_group_wrap(){
    let mut e=Encoder{next_group:u32::MAX-2,..Default::default()};
    let mut d=Decoder::default();
    for i in 0..300u32 {
        let data=vec![i as u8;32];
        assert_eq!(d.receive(&e.encode(&data,0).0),vec![data]);
    }
}
