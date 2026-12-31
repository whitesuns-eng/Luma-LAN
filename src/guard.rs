use super::*;

#[derive(Default)]
pub(super) struct Guard {
    pub(super) startup:BTreeMap<u8,Instant>,
    pub(super) memory:BTreeMap<u8,[u16;4]>,
    trend:BTreeMap<Lane,(f32,f32,u8)>,
    pub(super) pins: BTreeMap<u8,usize>,
    pub(super) spare: BTreeMap<u8,usize>,
    pub(super) arrivals:BTreeMap<u8,Instant>,
    drops:(u64,u64),
    second: BTreeMap<u8,usize>,
    pub(super) delayed:Option<Instant>,
    pub(super) restart:BTreeMap<u8,Instant>,
    pub(super) refresh:BTreeMap<u8,Instant>,
    pub(super) incidents: BTreeMap<u8,(Instant,bool)>,
    stalled: std::collections::BTreeSet<Lane>,
    pub(super) warm:BTreeMap<Lane,Instant>,
    pub(super) healthy: BTreeMap<Lane,Instant>,
    pub(super) boost: BTreeMap<u8,Instant>,
    pub(super) copies: BTreeMap<u8,u64>,
    records: VecDeque<(Instant,String)>,
}
impl Guard {
    pub(super) fn save(&self){
        #[cfg(not(test))]
        {
            static WRITER:std::sync::OnceLock<std::sync::mpsc::SyncSender<String>>=std::sync::OnceLock::new();
            let tx=WRITER.get_or_init(||{
                let (tx,rx)=std::sync::mpsc::sync_channel::<String>(16);
                std::thread::spawn(move||{
                    let Ok(file)=crate::profile::file() else{return};
                    let dir=file.with_file_name("Incidents");
                    if std::fs::create_dir_all(&dir).is_err(){return}
                    for data in rx {
                        let slot=(0..16).map(|i|dir.join(format!("snapshot-{i:02}.log"))).min_by_key(|f|f.metadata().and_then(|m|m.modified()).ok()).unwrap();
                        let _=std::fs::write(slot,data);
                    }
                });
                tx
            });
            let data=self.records.iter().rev().take(512).collect::<Vec<_>>().into_iter().rev().map(|x|x.1.as_str()).collect::<Vec<_>>().join("\n");
            let _=tx.try_send(data);
        }
    }
    pub(super) fn anomaly(&mut self,id:u8,msg:String,record:bool){
        self.note(id,msg);
        if !record{return}
        #[cfg(not(test))]
        {
            static WRITER:std::sync::OnceLock<std::sync::mpsc::SyncSender<String>>=std::sync::OnceLock::new();
            let tx=WRITER.get_or_init(||{
                let (tx,rx)=std::sync::mpsc::sync_channel::<String>(2048);
                std::thread::spawn(move||{
                    use std::io::Write;
                    let Ok(file)=crate::profile::file() else{return};
                    let dir=file.with_file_name("Incidents");
                    if std::fs::create_dir_all(&dir).is_err(){return}
                    let path=dir.join("events.log");
                    for line in rx {
                        if path.metadata().is_ok_and(|m|m.len()>=8*1024*1024){
                            for i in (1..=7).rev(){
                                let from=if i==1{path.clone()}else{dir.join(format!("events-{}.log",i-1))};
                                let _=std::fs::rename(from,dir.join(format!("events-{i}.log")));
                            }
                        }
                        if let Ok(mut f)=std::fs::OpenOptions::new().create(true).append(true).open(&path){let _=writeln!(f,"{line}");}
                    }
                });
                tx
            });
            if let Some((_,line))=self.records.back(){let _=tx.try_send(line.clone());}
        }
    }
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
    // Each lane is bound to a distinct regional relay. Direct lanes can still share a path.
    pub(super) fn cost(&self,lane:Lane,p:&Path)->u32{
        let now=p.h.score(p.ack.elapsed().as_secs());
        let past=self.guard.memory.get(&lane.0).and_then(|m|m.get(lane.1)).copied().unwrap_or_default();
        let recent=self.guard.trend.get(&lane).map(|t|t.1 as u32).unwrap_or(now);
        let penalty=if past==0{0}else{(past as u32).saturating_sub(now).min(120)/6};
        now.saturating_add(penalty+recent.saturating_sub(now).min(120)/4)
    }
    pub(super) fn backups(&self,id:u8,exclude:usize)->[Option<usize>;2] {
        let kind=self.lanes.get(&(id,exclude)).map(|p|p.h.kind).unwrap_or("");
        let mut candidates=[None,None];
        for (&(who,i),p) in &self.lanes {
            if who!=id || i==exclude || !p.h.ready || Self::stale(p) || p.tx.is_closed() || p.tx.capacity()<64 {continue}
            let verified=self.guard.warm.get(&(id,i)).is_some_and(|t|t.elapsed()<Duration::from_secs(3));
            let penalty=if matches!(kind,"P2P"|"RELAY") && kind==p.h.kind {8} else {0};
            let rank=(self.cost((id,i),p).saturating_add(penalty+if verified{0}else{12}),i);
            if candidates[0].is_none_or(|v|rank<v) {candidates[1]=candidates[0];candidates[0]=Some(rank);}
            else if candidates[1].is_none_or(|v|rank<v){candidates[1]=Some(rank);}
        }
        candidates.map(|entry|entry.map(|(_,i)|i))
    }
    pub(super) fn warming(&self,id:u8,i:usize)->bool{
        self.guard.spare.get(&id)==Some(&i)||self.guard.second.get(&id)==Some(&i)
    }
    pub(super) fn restart_due(&self,id:u8,i:usize,tag:usize)->bool{
        let Some(p)=self.lanes.get(&(id,i)) else{return false};
        if p.connection!=tag || !p.h.ready {return false}
        let healthy=self.lanes.iter().any(|(&(who,j),alt)|who==id&&j!=i&&alt.h.ready&&!Self::stale(alt)&&!alt.tx.is_closed());
        let limit=if healthy {(1650+100*i as u64).max(Self::limit(p)*3)} else {6500+350*i as u64};
        p.ack.elapsed()>=Duration::from_millis(limit)
    }
    pub(super) fn watch(&mut self,id:u8,opts:&Options,sample:bool,s:&mut Status){
        let old=self.selected.get(&id).copied();
        let [backup,mut second]=self.backups(id,old.unwrap_or(usize::MAX));
        // Keep a different transport hot even when two faster lanes share a path.
        if let Some(i)=backup {
            let first=self.lanes[&(id,i)].h.kind;
            if let Some(((_,j),_))=self.lanes.iter().filter(|((who,j),p)|*who==id&&Some(*j)!=old&&p.h.ready&&!Self::stale(p)&&!p.tx.is_closed()&&p.tx.capacity()>=64&&matches!((first,p.h.kind),("P2P","RELAY")|("RELAY","P2P"))).min_by_key(|(_,p)|p.h.score(0)){
                second=Some(*j);
            }
        }
        if let Some(j)=second {self.guard.second.insert(id,j);}else{self.guard.second.remove(&id);}
        let mut bad_count=0;
        let mut good_count=0;
        for (&(who,i),p) in &self.lanes { let lane=(who,i);
            if who!=id || !p.h.ready {continue}
            let age=p.ack.elapsed().as_millis();
            let bad=Self::stale(p);
            if bad {
                bad_count+=1;
                self.guard.healthy.remove(&lane);
                if self.guard.stalled.insert(lane){
                    self.guard.anomaly(id,format!("stall {} gap_ms={age}",REG[i]),opts.record);
                    if old==Some(i){
                        event(s,format!(".{id} · {} нет ответа {age} мс",REG[i]));
                        if opts.burst {self.guard.burst(id);}
                    }
                }
            }else{
                self.guard.healthy.entry(lane).or_insert_with(Instant::now);
                if self.guard.stalled.remove(&lane){
                    self.guard.anomaly(id,format!("recovered {}",REG[i]),opts.record);
                }
                good_count+=1;
            }
            if sample{
                let quality=p.h.score(0) as f32;
                let t=self.guard.trend.entry(lane).or_insert((quality,quality,0));
                t.2=if quality>t.0+8. && quality>t.1+15.{t.2.saturating_add(1)}else{0};
                t.0=quality;t.1=0.8*t.1+0.2*quality;
                if old==Some(i)&&t.2>=2&&opts.burst{self.guard.burst(id);}
                self.guard.note(id,format!("sample {} {} active={} rtt_ms={} loss_pct={:.2} jitter_ms={:.1} gap_ms={age} queue={} fec={} warm={}",REG[i],p.h.kind,old==Some(i),p.h.rtt,p.h.loss,p.h.jitter,256-p.tx.capacity(),p.h.block,self.guard.warm.get(&lane).is_some_and(|t|t.elapsed()<Duration::from_secs(3))));
            }
        }
        let all=good_count==0;
        if bad_count>0 || (all && old.is_some()) {
            let cause=if all{"all_routes_unresponsive"}else{"isolated_route_stall"};
            if self.guard.incidents.get(&id).is_none_or(|v|v.1!=all) {
                if let Some((start,_))=self.guard.incidents.insert(id,(Instant::now(),all)){
                    self.guard.note(id,format!("incident_phase_ms={}",start.elapsed().as_millis()));
                }
                s.incident=if self.guard.delayed.is_some_and(|t|t.elapsed().as_secs()<2){"Пауза обработчика"}else if all{"Все маршруты без ответа"}else{"Потерян отдельный маршрут"}.into();
                self.guard.anomaly(id,format!("incident likely={cause} responsive={good_count} stalled={bad_count} observed={}",s.incident),opts.record);
                if opts.record {self.guard.save();}
            }
        } else if good_count>0 {
            if let Some((start,all_down))=self.guard.incidents.remove(&id) {
                self.guard.anomaly(id,format!("incident_end duration_ms={} all_down={all_down}",start.elapsed().as_millis()),opts.record);
            }
        }
        let prev=self.guard.spare.remove(&id);
        if let Some(i)=backup {self.guard.spare.insert(id,i);}
        if prev!=backup {self.guard.note(id,format!("standby {}",label(backup)));}
        if self.guard.boost.contains_key(&id)&&(!opts.burst||!self.guard.active(id)){
            self.guard.boost.remove(&id);self.guard.note(id,"burst_end".into());
        }
        if sample {
            let (queue,adapter)=self.guard.drops;
            if s.congested>queue || s.injection_drops>adapter {
                s.incident=if s.injection_drops>adapter{"Потери на виртуальном адаптере"}else{"Переполнение очереди"}.into();
                self.guard.anomaly(0,format!("incident local queue_drops={} adapter_drops={}",s.congested.saturating_sub(queue),s.injection_drops.saturating_sub(adapter)),opts.record);
                if opts.record {self.guard.save();}
            }
            self.guard.drops=(s.congested,s.injection_drops);
            let r=s.diag.entry(id).or_default();
            self.guard.note(id,format!("traffic tx={} rx={} recovered={} copies={} queue_drops_total={} switches_total={} adapter_drops_total={}",r.tx,r.rx,r.saved,self.guard.copies.get(&id).copied().unwrap_or_default(),s.congested,s.switches,s.injection_drops));
        }
    }
    pub(super) fn guarded(&self,id:u8,smart:bool)->Option<usize>{
        let current=self.selected.get(&id).copied();
        if let Some(&i)=self.guard.pins.get(&id){
            if self.lanes.get(&(id,i)).is_some_and(|p|p.h.ready&&!Self::stale(p)) &&
                (current==Some(i)||current.is_none()||self.guard.healthy.get(&(id,i)).is_some_and(|t|t.elapsed()>=Duration::from_millis(300))){
                return Some(i);
            }
        }
        // Only accelerate when independent active probes agree. A single
        // quiet or slow path still uses the normal RTT-dependent limit.
        if smart && self.changed.get(&id).is_none_or(|t|t.elapsed()>=Duration::from_millis(300)) && current.is_some_and(|i|i!=3) && !self.guard.pins.contains_key(&id) {
            if let Some(d)=self.lanes.get(&(id,3)){
                if d.h.ready && !d.h.idle && d.h.rtt>0 && d.h.rtt<=180 && d.ack.elapsed().as_millis()<85
                    && !d.tx.is_closed() && d.tx.capacity()>=96 {
                    let mut paths=0;
                    let mut quiet=true;
                    let mut gap=false;
                    let mut youngest=u128::MAX;
                    let mut oldest=0u128;
                    let mut stalled=self.activity.get(&id).is_some_and(|t|t.elapsed()<Duration::from_secs(1));
                    for (&(who,j),p) in &self.lanes {
                        if who!=id||j==3||!p.h.ready||p.h.idle||p.tx.is_closed(){continue}
                        if p.h.rtt==0||p.h.rtt>90 {
                            if current==Some(j){
                                let silent=p.h.progress.is_some_and(|(_,t)|t.elapsed().as_millis()>=22);
                                quiet &= silent;
                                stalled &= silent;
                            }
                            continue
                        }
                        paths+=1;
                        let age=p.ack.elapsed().as_millis();
                        youngest=youngest.min(age);
                        oldest=oldest.max(age);
                        gap |= age>=30;
                        stalled &= p.h.progress.is_some_and(|(_,t)|t.elapsed().as_millis()>=34)
                            && (age>=22 || p.h.progress.is_some_and(|(_,t)|t.elapsed().as_millis()>=46));
                        // Late probe replies alone do not imply a silent tunnel.
                        quiet &= p.ack.elapsed().as_millis()>=40 &&
                            p.h.inbound.is_some_and(|t|t.elapsed().as_millis()>=40);
                    }
                    if paths>=2 && oldest.saturating_sub(youngest)<=56 && (quiet||(stalled&&gap)){return Some(3)}
                }
            }
        }
        // Avoid hopping between a single recovering path and a working relay.
        if smart && current==Some(3) && !self.guard.pins.contains_key(&id) &&
            self.lanes.get(&(id,3)).is_some_and(|d|d.h.ready&&!d.tx.is_closed()&&d.tx.capacity()>=96 &&
                d.h.rtt<=150 && d.h.routing_loss()<3. && !Self::stale(d)) &&
            self.changed.get(&id).is_some_and(|t|t.elapsed()<Duration::from_secs(8)) &&
            self.lanes.iter().filter(|&(&(who,j),p)|who==id&&j!=3&&p.h.ready&&!p.tx.is_closed()&&
                p.h.rtt>0&&p.h.rtt<=100&&!Self::stale(p)&&p.h.recovered_window).count()<2 {
            return current;
        }
        if current==Some(3)&&self.changed.get(&id).is_some_and(|t|t.elapsed().as_millis()<850)
            &&self.lanes.get(&(id,3)).is_some_and(|p|p.h.ready&&!p.tx.is_closed()&&!Self::stale(p)){return current}
        if let Some(i)=current{
            if self.lanes.get(&(id,i)).is_none_or(|p|!p.h.ready||Self::stale(p)){
                if let Some(&j)=self.guard.spare.get(&id){return Some(j);}
            }else if self.guard.pins.contains_key(&id){return current;}
        }
        // Ignore small differences in historical scores between responsive lanes.
        if smart && !self.guard.pins.contains_key(&id) && current.is_some_and(|i|i!=3 &&
            self.lanes.get(&(id,i)).is_some_and(|p|p.h.ready && !p.tx.is_closed() && p.tx.capacity()>=96 &&
            p.h.rtt>0 && p.h.rtt<=85 && p.h.routing_loss()<3. && p.h.jitter<18. && !Self::stale(p)) &&
            !self.lanes.iter().any(|(&(who,j),alt)|who==id && j!=i && alt.h.ready && alt.h.rtt>0 &&
                alt.h.rtt+30<self.lanes[&(id,i)].h.rtt && !Self::stale(alt))) { return current; }
        if smart && !self.guard.pins.contains_key(&id) {
            if let (Some(i),Some(&j))=(current,self.guard.spare.get(&id)){
                let p=self.lanes.get(&(id,i))?;
                let alt=&self.lanes[&(id,j)];
                let rising=self.guard.trend.get(&(id,i)).is_some_and(|t|t.2>=2);
                let unstable=rising||p.h.jitter>=14. || p.h.routing_loss()>=2.5 || p.tx.capacity()<96;
                if !alt.h.ready || Self::stale(alt) || alt.tx.is_closed() || alt.tx.capacity()<96{return self.pick(id,smart);}
                if unstable && self.changed.get(&id).is_none_or(|t|t.elapsed().as_secs()>=8) && alt.h.score(0).saturating_add(30)<p.h.score(0)
                    && self.guard.healthy.get(&(id,j)).is_some_and(|t|t.elapsed()>=Duration::from_millis(600)){
                    return Some(j);
                }
            }
        }
        self.pick(id,smart)
    }
}
pub(super) fn label(i:Option<usize>)->&'static str{
    i.and_then(|n|REG.get(n).copied()).unwrap_or("—")
}
impl Network{
    pub fn fps_event(&self,a:u32,b:u32){
        let enabled=self.opts.lock().unwrap().record;
        if enabled{self.board.lock().unwrap().guard.anomaly(0,format!("fps_{} from={a} to={b}",if b>a{"up"}else{"down"}),true);}
    }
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
#[test]
fn two_warm_reserves_and_adaptive_copies(){
    let mut b=Board::default();let mut queues=Vec::new();
    for i in 0..3 {
        let (mut p,q)=path(20+i as u64);
        p.h.kind=if i==2 {"RELAY"}else{"P2P"};
        b.lanes.insert((1,i),p);queues.push(q);
    }
    b.selected.insert(1,0);b.watch(1,&Options::default(),false,&mut Status::default());
    assert_eq!(b.guard.spare[&1],1); // prefer the lower latency direct backup
    assert_eq!(b.guard.second[&1],2); // relay remains warm
    assert!(b.warming(1,1)&&b.warming(1,2));
    b.lanes.get_mut(&(1,0)).unwrap().h.loss=10.;
    assert!(b.forward(1,vec![42;64],true));
    let frame=queues[0].try_recv().unwrap();
    assert_eq!(queues[1].try_recv().unwrap(),frame);
    assert_eq!(queues[2].try_recv().unwrap(),frame);
    b.forward(1,vec![42;64],false);
    assert_eq!(queues[1].len()+queues[2].len(),0);
    assert!(queues[0].try_recv().is_ok());
    b.lanes.get_mut(&(1,1)).unwrap().h.progress=Some((5,Instant::now()));
    assert!(b.forward(1,vec![42;64],true));
    assert_eq!(queues[0].len(),1);
    assert_eq!(queues[1].len(),1);
    assert_eq!(queues[2].len(),0);
}
#[test]
fn watchdog_and_incident_phases(){
    let mut b=Board::default();let mut s=Status::default();
    let (a,_a)=path(15);let (c,_c)=path(25);
    b.lanes.insert((1,0),a);b.lanes.insert((1,1),c);b.selected.insert(1,0);
    b.lanes.get_mut(&(1,0)).unwrap().ack=Instant::now()-Duration::from_secs(2);
    assert!(b.restart_due(1,0,1));assert!(!b.restart_due(1,0,2));
    b.watch(1,&Options::default(),false,&mut s);
    assert!(!b.guard.incidents[&1].1);
    b.lanes.get_mut(&(1,1)).unwrap().ack=Instant::now()-Duration::from_secs(2);
    assert!(!b.restart_due(1,0,1));b.watch(1,&Options::default(),false,&mut s);
    assert!(b.guard.incidents[&1].1);
    b.lanes.get_mut(&(1,0)).unwrap().ack=Instant::now()-Duration::from_secs(8);
    assert!(b.restart_due(1,0,1));
    for p in b.lanes.values_mut(){p.ack=Instant::now();}
    b.watch(1,&Options::default(),false,&mut s);
    assert!(b.guard.incidents.is_empty());
    assert!(b.guard.records.iter().any(|r|r.1.contains("incident_end")));
}
#[test]
fn pulse_budget_and_recent_udp(){
    let mut b=Board::default();let (mut p,mut q)=path(30);
    assert_eq!(pulse_ms(&p.h,5,true),20);
    assert_eq!(pulse_ms(&p.h,35,true),10);
    assert_eq!(pulse_ms(&p.h,35,false),40);
    p.ack=Instant::now()-Duration::from_secs(5);
    b.lanes.insert((1,0),p);b.selected.insert(1,0);
    assert!(b.silent(1));assert_eq!(b.pick(1,true),Some(0));
    let mut d=vec![0;32];d[0]=0x45;d[9]=6;
    b.hold_recent(1,&d);assert!(b.pending.is_empty());
    d[9]=17;
    for i in 1..=8 {d[31]=i;b.hold_recent(1,&d);}
    assert_eq!(b.pending[&1].len(),4);
    b.pending.get_mut(&1).unwrap()[0].0=Instant::now()-Duration::from_millis(55);
    b.lanes.get_mut(&(1,0)).unwrap().ack=Instant::now();
    b.resume_recent(1,false);
    assert_eq!(q.len(),3);
    assert_eq!(q.try_recv().unwrap().last(),Some(&6));
}
#[test]
fn correlated_stalls_need_independent_confirmation(){
    let mut b=Board::default();let mut queues=vec![];
    for i in [1,2,3]{
        let(mut p,q)=path(if i==3{95}else{47});
        if i!=3{p.ack=Instant::now()-Duration::from_millis(65);p.h.inbound=Some(p.ack);}
        b.lanes.insert((1,i),p);queues.push(q);
    }
    b.selected.insert(1,1);
    assert_eq!(b.guarded(1,true),Some(3));
    b.lanes.get_mut(&(1,2)).unwrap().h.inbound=Some(Instant::now());
    assert_eq!(b.guarded(1,true),Some(1));
    let lane=b.lanes.get_mut(&(1,2)).unwrap();
    lane.h.inbound=Some(lane.ack);
    lane.ack=Instant::now();
    assert_eq!(b.guarded(1,true),Some(1));
}
#[test]
fn direct_path_tolerates_brief_ack_gap(){
    let mut b=Board::default();let (mut p,_p)=path(47);let(mut d,_d)=path(418);
    p.h.kind="P2P";d.h.kind="RELAY";
    p.ack=Instant::now()-Duration::from_millis(60);
    b.lanes.insert((1,2),p);b.lanes.insert((1,3),d);b.selected.insert(1,2);
    b.watch(1,&Options::default(),false,&mut Status::default());
    assert_eq!(b.guarded(1,true),Some(2));
    b.lanes.get_mut(&(1,2)).unwrap().ack=Instant::now()-Duration::from_millis(400);
    assert_eq!(b.guarded(1,true),Some(3));
}
#[test]
fn predictive_switch_avoids_jitter_before_timeout(){
    let mut b=Board::default();let (mut a,_a)=path(30);let(c,_c)=path(55);
    a.h.jitter=25.;
    b.lanes.insert((1,0),a);b.lanes.insert((1,1),c);b.selected.insert(1,0);
    b.changed.insert(1,Instant::now());
    b.watch(1,&Options::default(),false,&mut Status::default());
    b.guard.healthy.insert((1,1),Instant::now()-Duration::from_millis(700));
    assert_eq!(b.guarded(1,true),Some(0));
    b.changed.insert(1,Instant::now()-Duration::from_secs(9));
    assert_eq!(b.guarded(1,true),Some(1));
    b.guard.pins.insert(1,0);assert_eq!(b.guarded(1,true),Some(0));
}
#[test]
fn multipath_preserves_small_packets_and_uses_both_bulk_lanes(){
    let mut b=Board::default();let (a,qa)=path(20);let (c,qc)=path(24);
    b.lanes.insert((1,0),a);b.lanes.insert((1,1),c);b.selected.insert(1,0);
    for _ in 0..10 {assert!(b.forward(1,vec![1;1200],false));}
    assert_eq!((qa.len(),qc.len()),(5,5));
    for _ in 0..10 {assert!(b.forward(1,vec![1;128],false));}
    assert_eq!((qa.len(),qc.len()),(15,5));
}
}
