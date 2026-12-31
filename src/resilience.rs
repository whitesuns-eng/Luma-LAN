use super::*;
#[derive(Default)]
pub(super) struct Buffer {
    seen: std::collections::BTreeSet<u64>,
    next: u64,
    pending: BTreeMap<u64, (Instant, Vec<u8>)>,
    jitter: f32,
    transit:f32,
}
impl Buffer {
    pub(super) fn receive(&mut self, mut frame: Vec<u8>, smooth: bool) -> Vec<Vec<u8>> {
        if frame.len() < 32 {
            return vec![];
        }
        let n = u64::from_be_bytes(frame[..8].try_into().unwrap());
        if n == u64::MAX
            || self
                .seen
                .last()
                .is_some_and(|&last| n.saturating_add(4096) < last)
            || !self.seen.insert(n)
        {
            return vec![];
        }
        while self.seen.len() > 4096 {
            self.seen.pop_first();
        }
        frame.drain(..12);
        if self.next == 0 {
            self.next = n;
        }
        if n < self.next {
            return vec![frame];
        }
        let gap = n != self.next;
        self.jitter = (self.jitter * 0.94 + if gap { 4. } else { 0. }).min(32.);
        // Don't compound a missing UDP datagram with another full timer tick.
        let realtime=frame.len()<=768 && frame.get(9)==Some(&17) && frame[0]==0x45 &&
            frame[6]&0x3f==0 && frame[7]==0;
        let hold = if realtime && (n.saturating_sub(self.next)>1 || self.transit>10.) {0} else if smooth {
            (3 + (self.jitter*0.55+self.transit*0.45) as u64).min(22)
        } else {
            0
        };
        self.pending
            .insert(n, (Instant::now() + Duration::from_millis(hold), frame));
        self.drain()
    }
    pub(super) fn drain(&mut self) -> Vec<Vec<u8>> {
        let mut out = vec![];
        while let Some((&n, (due, _))) = self.pending.first_key_value() {
            if self.pending.len() < 64 && n != self.next && Instant::now() < *due {
                break;
            }
            self.next = n + 1;
            out.push(self.pending.pop_first().unwrap().1.1);
        }
        out
    }
}
impl Router {
    pub(super) fn deliver(&self, id: u8, d: Vec<u8>) {
        if d.len() < 32 {
            return;
        }
        let epoch = u32::from_be_bytes(d[8..12].try_into().unwrap());
        let smooth = self.opts.lock().unwrap().smooth;
        let frames = {
            let mut b = self.board.lock().unwrap();
            let transit=b.selected.get(&id).and_then(|i|b.lanes.get(&(id,*i))).map(|p|p.h.jitter).unwrap_or_default();
            let (prev, buf) = b.buffers.entry(id).or_default();
            if *prev != epoch {
                *prev = epoch;
                *buf = Buffer::default();
            }
            buf.transit=0.75*buf.transit+0.25*transit;
            let frames=buf.receive(d, smooth);
            if !frames.is_empty() {
                if let Some(last)=b.guard.arrivals.insert(id,Instant::now()){
                    let ms=last.elapsed().as_millis();
                    if (300..=30000).contains(&ms){ b.guard.note(id,format!("data_gap_ms={ms}")); }
                }
            }
            frames
        };
        for d in frames {
            self.route(d, id);
        }
    }
    pub(super) fn drain_buffers(&self) {
        let mut ready = Vec::new();
        {
            let mut b = self.board.lock().unwrap();
            for (&id, (_, buf)) in &mut b.buffers {
                for d in buf.drain() {
                    ready.push((id, d));
                }
            }
        }
        for (id, d) in ready {
            self.route(d, id);
        }
    }
}
impl Board {
    pub(super) fn limit(p: &Path) -> u64 {
        let budget=(p.h.rtt.min(800)*2+45+(p.h.jitter as u64).min(100)*3).clamp(115,1800);
        if p.h.idle {budget.max(950)} else {budget}
    }
    pub(super) fn stale(p: &Path) -> bool {
        p.ack.elapsed().as_millis() >= Self::limit(p) as u128
    }
    pub(super) fn silent(&self,id:u8)->bool {
        !self.lanes.iter().any(|(&(who,_),p)|who==id&&p.h.ready&&!p.tx.is_closed()&&p.ack.elapsed()<Duration::from_millis(Self::limit(p).max(250)))
    }
    // Never replay a long outage. Only retain recent unfragmented unicast UDP.
    pub(super) fn hold_recent(&mut self,id:u8,d:&[u8]){
        if d.len()<28 || d[0]!=0x45 || d[9]!=17 || d[19]==255 || d[6]&0x3f!=0 || d[7]!=0 {return}
        let q=self.pending.entry(id).or_default();
        q.retain(|(t,_)|t.elapsed()<Duration::from_millis(45));
        if q.len()>=4 {q.pop_front();}
        q.push_back((Instant::now(),d.to_vec()));
    }
    pub(super) fn resume_recent(&mut self,id:u8,duplicate:bool){
        if let Some(q)=self.pending.remove(&id){
            for (t,d) in q {
                if t.elapsed()<Duration::from_millis(45){self.forward(id,d,duplicate);}
            }
        }
    }
    pub(super) fn forward(&mut self, id: u8, d: Vec<u8>, duplicate: bool) -> bool {
        self.activity.insert(id,Instant::now());
        let current=self.selected.get(&id).copied();
        let primary=current.and_then(|i|self.lanes.get(&(id,i)).map(|p|(i,p)));
        // Hand off to a confirmed warm path before the watchdog retires the primary.
        let early=primary.is_some_and(|(i,p)|!p.h.idle && !self.guard.pins.contains_key(&id)
            && p.ack.elapsed().as_millis()>=u128::from(Self::limit(p)*4/5)
            && self.guard.spare.get(&id).is_some_and(|&j|j!=i && self.lanes.get(&(id,j)).is_some_and(|a|
               a.h.ready&&a.h.rtt<=p.h.rtt.saturating_add(35)&&a.ack.elapsed().as_millis()<25&&a.tx.capacity()>=96&&!a.tx.is_closed())));
        let preferred=primary.filter(|(_,p)| p.h.ready&&!Self::stale(p)&&!p.tx.is_closed()&&p.tx.capacity()>=64);
        let chosen=if early{self.guard.spare.get(&id).copied()}else{preferred.map(|(i,_)|i)}
            .or_else(||self.backups(id,current.unwrap_or(usize::MAX))[0])
            .or(current);
        let Some(mut i)=chosen else {return false;};
        // Stripe bulk frames only. Real-time packets stay on the preferred lane.
        if d.len()>=900 && current==Some(i) && !self.guard.pins.contains_key(&id)
            && self.numbers.get(&id).copied().unwrap_or(0)%2==1 {
            let p=&self.lanes[&(id,i)];
            if !Self::stale(p) && p.h.loss<2. && p.h.jitter<12. {
                if let Some(((_,j),_))=self.lanes.iter().filter(|((who,j),alt)|
                    *who==id&&*j!=i&&alt.h.ready&&!Self::stale(alt)&&!alt.tx.is_closed()
                    &&alt.tx.capacity()>=128&&alt.h.loss<2.&&alt.h.jitter<12.
                    &&p.h.rtt.abs_diff(alt.h.rtt)<=10 && alt.tx.capacity()+24>=p.tx.capacity())
                    .min_by_key(|(key,alt)|self.cost(**key,alt)+((256-alt.tx.capacity()) as u32/4)){i=*j;}
            }
        }
        let Some(path)=self.lanes.get(&(id,i)) else {return false;};
        let age = path.ack.elapsed().as_millis();
        let deadline=if path.h.idle {520} else {30+(path.h.jitter as u128).min(25)};
        // Use a second copy for small datagrams while the active path is impaired.
        // Never change the selected route for a single late frame.
        let small=duplicate && (d.len()<=96 || (d.len()<=768&&d.get(9)==Some(&17)));
        let faster=small && !self.guard.pins.contains_key(&id) &&
            self.lanes.iter().any(|(&(who,j),alt)|who==id&&j!=i&&alt.h.ready
                && !Self::stale(alt)&&!alt.tx.is_closed()&&alt.tx.capacity()>=96
                &&alt.h.rtt.saturating_add(28)<path.h.rtt);
        let impaired=path.h.routing_loss()>=2. || path.h.jitter>=14. || faster;
        // A shared direct-path stall can leave two apparently fresh but
        // unreachable backups ahead of the independent relay in the ranking.
        let rescue=small && i!=3 && !path.h.idle && age>=20 &&
            path.h.progress.is_some_and(|(_,t)|t.elapsed().as_millis()>=22) &&
            self.lanes.iter().any(|(&(who,j),p)|who==id&&j!=i&&j!=3&&p.h.ready&&!p.h.idle&&
                p.h.progress.is_some_and(|(_,t)|(22..125).contains(&t.elapsed().as_millis()))) &&
            self.lanes.get(&(id,3)).is_some_and(|p|p.h.rtt>0&&p.h.rtt<160&&p.h.ready&&!Self::stale(p)&&!p.tx.is_closed());
        let shared=rescue || small && i!=3 && age>=36 && !path.h.idle &&
            !self.lanes.iter().any(|(&(who,j),p)|who==id&&j!=3&&p.h.ready&&!p.tx.is_closed()
                &&p.ack.elapsed().as_millis()<32);
        let risk = age >= deadline || impaired || shared;
        let window = self.protect.entry(id).or_insert(None);
        if risk && !rescue && window.is_none_or(|t| t.elapsed().as_secs() >= 6) {
            *window = Some(Instant::now());
        }
        let mirror =
            small && ((self.guard.active(id) && (i!=3 || age>=35)) || risk || window.is_some_and(|t| t.elapsed().as_millis() < 420));
        let counter = self.numbers.entry(id).or_default();
        *counter += 1;
        let mut packet = Vec::with_capacity(d.len() + 12);
        packet.extend(counter.to_be_bytes());
        packet.extend(self.origin.to_be_bytes());
        packet.extend(d);
        let packet=if !mirror{
            match path.tx.try_send(packet){Ok(())=>return true,Err(e)=>e.into_inner()}
        }else{packet};
        let sent=mirror && path.tx.try_send(packet.clone()).is_ok();
        if mirror || !sent {
            let severe=duplicate && (path.h.routing_loss()>=8. || path.h.jitter>=35. || (age>=100 && !Self::stale(path)));
            let mut delivered=sent;
            let mut copies=0;
            let mut ranked=self.backups(id,i);
            if shared && self.lanes.get(&(id,3)).is_some_and(|p|p.h.ready&&!Self::stale(p)&&p.tx.capacity()>=96&&!p.tx.is_closed()){
                ranked=[Some(3),ranked.into_iter().flatten().find(|&j|j!=3)];
            }
            for j in ranked.into_iter().flatten() {
                let alt=&self.lanes[&(id,j)];
                if alt.tx.try_send(packet.clone()).is_ok() {
                    if delivered {copies+=1;}
                    delivered=true;
                    // A confirmed healthy backup already carries a second copy.
                    if !severe || (alt.h.progress.is_some_and(|(_,t)|t.elapsed().as_millis()<55) && alt.h.loss<1. && alt.h.jitter<10. && alt.ack.elapsed().as_millis()<45) {break}
                }
            }
            if copies>0 {*self.guard.copies.entry(id).or_default()+=copies;}
            return delivered;
        }
        sent
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reorder() {
        let mut b = Buffer::default();
        let f = |i: u64| [i.to_be_bytes().to_vec(), vec![0; 4], vec![i as u8; 20]].concat();
        assert_eq!(b.receive(f(1), true).len(), 1);
        assert!(b.receive(f(3), true).is_empty());
        assert!(b.receive(f(3), true).is_empty());
        assert_eq!(b.receive(f(2), true), vec![vec![2; 20], vec![3; 20]]);
        assert!(b.receive(f(2), true).is_empty());
        assert_eq!(b.receive(f(5), false).len(), 1);
    }
}
