use super::*;

#[derive(Default)]
pub(super) struct Guard {
    pub(super) pins: BTreeMap<u8,usize>,
    pub(super) spare: BTreeMap<u8,usize>,
    pub(super) arrivals:BTreeMap<u8,Instant>,
    stalled: std::collections::BTreeSet<Lane>,
    pub(super) warm:BTreeMap<Lane,Instant>,
    pub(super) healthy: BTreeMap<Lane,Instant>,
    pub(super) boost: BTreeMap<u8,Instant>,
    pub(super) copies: BTreeMap<u8,u64>,
    records: VecDeque<(Instant,String)>,
}
impl Guard {
    fn prune(&mut self){
        while self.records.front().is_some_and(|x|x.0.elapsed()>=Duration::from_secs(900)){
            self.records.pop_front();
        }
    }
    pub(super) fn note(&mut self,id:u8,msg:String){
        self.prune();
        if self.records.len()>=65536 {self.records.pop_front();}
        let utc=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
        self.records.push_back((Instant::now(),format!("{utc}\t{id}\t{msg}")));
    }
    pub(super) fn active(&self,id:u8)->bool{
        self.boost.get(&id).is_some_and(|t|t.elapsed()<Duration::from_secs(5))
    }
    pub(super) fn burst(&mut self,id:u8){
        if !self.active(id){self.note(id,"burst_start".into());}
        self.boost.insert(id,Instant::now());
    }
}
impl Board{
    pub(super) fn watch(&mut self,id:u8,opts:&Options,sample:bool,s:&mut Status){
        let old=self.selected.get(&id).copied();
        let mut backup=None;
        let mut best=u32::MAX;
        for (&(who,i),p) in &self.lanes { let lane=(who,i);
            if who!=id || !p.h.ready {continue}
            let age=p.ack.elapsed().as_millis();
            let bad=Self::stale(p);
            if bad {
                self.guard.healthy.remove(&lane);
                if self.guard.stalled.insert(lane){
                    self.guard.note(id,format!("stall {} gap_ms={age}",REG[i]));
                    if old==Some(i){
                        event(s,format!(".{id} · {} нет ответа {age} мс",REG[i]));
                        if opts.burst {self.guard.burst(id);}
                    }
                }
            }else{
                self.guard.healthy.entry(lane).or_insert_with(Instant::now);
                if self.guard.stalled.remove(&lane){
                    self.guard.note(id,format!("recovered {}",REG[i]));
                }
                let verified=self.guard.warm.get(&lane).is_some_and(|t|t.elapsed()<Duration::from_secs(3));let score=p.h.score(0).saturating_add(if verified{0}else{200});
                if old!=Some(i)&&score<best&&p.tx.capacity()>0{backup=Some(i);best=score;}
            }
            if sample{
                self.guard.note(id,format!("sample {} {} active={} rtt_ms={} loss_pct={:.2} jitter_ms={:.1} gap_ms={age} queue={} fec={} warm={}",REG[i],p.h.kind,old==Some(i),p.h.rtt,p.h.loss,p.h.jitter,256-p.tx.capacity(),p.h.block,self.guard.warm.get(&lane).is_some_and(|t|t.elapsed()<Duration::from_secs(3))));
            }
        }
        let prev=self.guard.spare.remove(&id);
        if let Some(i)=backup {self.guard.spare.insert(id,i);}
        if prev!=backup {self.guard.note(id,format!("standby {}",label(backup)));}
        if self.guard.boost.contains_key(&id)&&(!opts.burst||!self.guard.active(id)){
            self.guard.boost.remove(&id);self.guard.note(id,"burst_end".into());
        }
        if sample {
            let r=s.diag.entry(id).or_default();
            self.guard.note(id,format!("traffic tx={} rx={} recovered={} copies={} queue_drops_total={} switches_total={} adapter_drops_total={}",r.tx,r.rx,r.saved,self.guard.copies.get(&id).copied().unwrap_or_default(),s.congested,s.switches,s.injection_drops));
        }
    }
    pub(super) fn guarded(&self,id:u8,smart:bool)->Option<usize>{
        let current=self.selected.get(&id).copied();
        if let Some(&i)=self.guard.pins.get(&id){
            if self.lanes.get(&(id,i)).is_some_and(|p|p.h.ready&&!Self::stale(p)) &&
                (current==Some(i)||current.is_none()||self.guard.healthy.get(&(id,i)).is_some_and(|t|t.elapsed()>=Duration::from_secs(2))){
                return Some(i);
            }
        }
        if let Some(i)=current{
            if self.lanes.get(&(id,i)).is_none_or(|p|!p.h.ready||Self::stale(p)){
                if let Some(&j)=self.guard.spare.get(&id){return Some(j);}
            }else if self.guard.pins.contains_key(&id){return current;}
        }
        self.pick(id,smart)
    }
}
pub(super) fn label(i:Option<usize>)->&'static str{
    i.and_then(|n|REG.get(n).copied()).unwrap_or("—")
}
impl Network{
    pub fn pin(&self,id:u8,on:bool){
        let mut b=self.board.lock().unwrap();
        if on{
            if let Some(i)=b.selected.get(&id).copied(){
                b.guard.pins.insert(id,i); b.guard.note(id,format!("lock {}",REG[i]));
            }
        }else{b.guard.pins.remove(&id);b.guard.note(id,"unlock".into());}
    }
    pub fn export(&self)->String{
        let mut b=self.board.lock().unwrap();
        b.guard.prune();
        let mut out=format!("Luma LAN {}\nUTC_unix_ms\tpeer_slot\tevent\n",env!("CARGO_PKG_VERSION"));
        for (_,line) in &b.guard.records{out.push_str(line);out.push('\n');}
        out
    }
}
#[cfg(test)]
mod tests{
use super::*;
fn path(rtt:u64)->(Path,mpsc::Receiver<Vec<u8>>){
    let (tx,rx)=mpsc::channel(256);
    (Path{tx,remote:SecretKey::from_bytes(&[3;32]).public(),connection:1,ack:Instant::now(),name:"test".into(),h:Health{rtt,ready:true,..Default::default()}},rx)
}
#[test]
fn pinned_route_has_emergency_failover_and_delayed_return(){
    let mut b=Board::default();let mut s=Status::default();
    let (a,_a)=path(90);let (c,_c)=path(5);
    b.lanes.insert((1,0),a);b.lanes.insert((1,1),c);b.selected.insert(1,0);b.guard.pins.insert(1,0);
    b.watch(1,&Options::default(),true,&mut s);
    assert_eq!(b.guarded(1,true),Some(0));
    b.lanes.get_mut(&(1,0)).unwrap().ack=Instant::now()-Duration::from_millis(500);
    b.watch(1,&Options::default(),false,&mut s);
    assert_eq!(b.guarded(1,true),Some(1));assert!(b.guard.active(1));
    b.selected.insert(1,1);b.lanes.get_mut(&(1,0)).unwrap().ack=Instant::now();
    b.watch(1,&Options::default(),false,&mut s);
    assert_eq!(b.guarded(1,true),Some(1));
    b.guard.healthy.insert((1,0),Instant::now()-Duration::from_secs(3));
    assert_eq!(b.guarded(1,true),Some(0));
}
#[test]
fn burst_copies_and_expires(){
    let mut b=Board::default();let (a,mut rx)=path(10);let (c,mut alt)=path(12);
    b.lanes.insert((1,0),a);b.lanes.insert((1,1),c);b.selected.insert(1,0);
    b.guard.burst(1);assert!(b.forward(1,vec![1;64],true));assert_eq!(rx.try_recv().unwrap(),alt.try_recv().unwrap());
    b.guard.boost.insert(1,Instant::now()-Duration::from_secs(6));
    assert!(!b.guard.active(1));b.forward(1,vec![2;64],true);assert!(alt.try_recv().is_err());
}
#[test]
fn black_box_expires_old_records(){
    let mut g=Guard::default();g.records.push_back((Instant::now()-Duration::from_secs(901),"old".into()));
    g.note(1,"current".into());assert_eq!(g.records.len(),1);assert!(g.records[0].1.ends_with("current"));
}
#[test]
fn missing_lane_before_next_tick(){
    let mut b=Board::default();let (c,mut rx)=path(10);
    b.selected.insert(1,0);b.lanes.insert((1,1),c);
    assert!(b.forward(1,vec![4;64],false));assert!(rx.try_recv().is_ok());
}
#[test]
fn bypass_backlog_without_duplicating_into_it(){
    let mut b=Board::default();let (a,rx)=path(10);let (c,mut alt)=path(12);
    for _ in 0..200 {a.tx.try_send(vec![1]).unwrap();}
    b.lanes.insert((1,0),a);b.lanes.insert((1,1),c);b.selected.insert(1,0);
    b.guard.burst(1);assert!(b.forward(1,vec![1;64],true));
    assert!(alt.try_recv().is_ok());assert_eq!(rx.len(),200);
}
}
