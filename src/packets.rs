const PART: usize = 1400;
#[derive(Default)]
struct Packet {
    seq: u32,
    parts: Vec<Option<Vec<u8>>>,
}
#[derive(Default)]
pub struct Inbox(std::collections::HashMap<u32, Packet>);
impl Inbox {
    pub fn push(&mut self, d: &[u8]) -> Option<Vec<u8>> {
        if d.len() < 7 || d.len() > PART + 6 {
            return None;
        }
        let seq = u32::from_be_bytes(d[..4].try_into().ok()?);
        let (n, i) = (d[4] as usize, d[5] as usize);
        if n > 96 || i >= n {
            return None;
        }
        if n == 1 {
            return Some(d[6..].to_vec());
        }
        let k = seq % 256;
        let entry = self.0.entry(k).or_default();
        if entry.seq != seq || entry.parts.len() != n {
            *entry = Packet {
                seq,
                parts: vec![None; n],
            };
        }
        entry.parts[i] = Some(d[6..].to_vec());
        if entry.parts.iter().any(Option::is_none) {
            return None;
        }
        Some(
            self.0
                .remove(&k)?
                .parts
                .into_iter()
                .flatten()
                .flatten()
                .collect(),
        )
    }
}
pub fn frames(b: &[u8], seq: u32) -> impl Iterator<Item = Vec<u8>> + '_ {
    sized_frames(b,seq,1060)
}
pub fn sized_frames(b:&[u8],seq:u32,size:usize)->impl Iterator<Item=Vec<u8>>+'_ {
    b.chunks(size).enumerate().map(move |(i, chunk)| {
        let mut d = Vec::with_capacity(chunk.len() + 6);
        d.extend_from_slice(&seq.to_be_bytes());
        d.push(b.len().div_ceil(size) as u8);
        d.push(i as u8);
        d.extend_from_slice(chunk);
        d
    })
}
