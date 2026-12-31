use super::*;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy, Default)]
pub struct Lane {
    pub ms:u16, pub echo:Option<u16>, pub jitter:u16, pub loss:f32,
    pub live:bool, pub relay:bool, pub mtu:u16,
}
#[derive(Clone,Copy)]
pub struct Sample {
    pub at:Instant, pub utc:u64, pub lanes:[Lane;4], pub active:Option<usize>,
    pub bytes:(u64,u64), pub saved:u64, pub copies:u64, pub local:u64,
}
impl Sample {
    pub fn new(at:Instant,bytes:(u64,u64))->Self{
        Self{at,utc:policy::now(),lanes:[Lane::default();4],active:None,bytes,saved:0,copies:0,local:0}
    }
    fn best(&self)->Option<Lane>{self.active.and_then(|i|self.lanes.get(i)).copied().filter(|l|l.live)}
    fn why(&self)->&'static str{
        match self.best(){
            None if self.lanes.iter().any(|l|l.live)=>"Переход на резерв",
            None=>"Нет ответа",
            Some(l) if l.loss>=3.=>"Потери проб",
            Some(l) if l.ms>=150=>"Высокий пинг",
            Some(l) if l.jitter>=20=>"Скачки задержки",
            _=>"Стабильно"
        }
    }
}
#[derive(Default,Clone)]
pub struct History {
    peers:BTreeMap<u8,(String,Arc<VecDeque<Sample>>)>,
}
impl History {
    pub fn push(&mut self,id:u8,key:&str,row:Sample){
        if !self.peers.contains_key(&id)&&self.peers.len()>=32 {
            if let Some(old)=self.peers.iter().min_by_key(|(_,(_,v))|v.back().map(|x|x.at)).map(|(&id,_)|id){
                self.peers.remove(&old);
            }
        }
        let (token,history)=self.peers.entry(id).or_default();
        if !key.is_empty()&&key!=token{*token=key.to_owned();*history=Default::default();}
        let v=Arc::make_mut(history);
        while v.len()>=3600 || v.front().is_some_and(|x|row.at.saturating_duration_since(x.at).as_secs()>=3600){v.pop_front();}
        v.push_back(row);
    }
}
#[derive(Default,Clone,Copy)]
struct Stats {
    count:usize, offline:usize, changes:usize, slow:usize, mono:usize, peak:u16,
    median:u16,p95:u16,loss:f32,jitter:f32,score:u8, sent:u64,received:u64,local:u64,saved:u64,copies:u64
}
fn stats(data:&[Sample])->Stats{
    let mut z=Stats::default();
    let (Some(first),Some(last))=(data.first(),data.last())else{return z};
    let mut times=Vec::new();
    let mut prev=None;
    for row in data{
        if let Some(l)=row.best(){
            if prev.is_some() && prev!=row.active{z.changes+=1;}
            prev=row.active;
            times.push(l.ms);
            z.loss+=l.loss;
            z.jitter+=l.jitter as f32;
            z.slow+=usize::from(l.ms>=150);
            z.mono+=usize::from(row.lanes.iter().filter(|l|l.live).count()==1);
        }else{z.offline+=1;prev=None;}
    }
    z.sent=last.bytes.0.saturating_sub(first.bytes.0);
    z.received=last.bytes.1.saturating_sub(first.bytes.1);
    z.local=last.local.saturating_sub(first.local);
    z.saved=last.saved.saturating_sub(first.saved);
    z.copies=last.copies.saturating_sub(first.copies);
    z.count=times.len();
    if !times.is_empty(){
        times.sort_unstable();
        z.peak=*times.last().unwrap();
        z.median=times[(times.len()-1)/2];
        z.p95=times[(times.len()*95).div_ceil(100)-1];
        z.loss/=z.count as f32;
        z.jitter/=z.count as f32;
        let penalty=(z.p95.saturating_sub(55) as f32*0.22).min(35.)+(z.loss*6.).min(40.)
            +(z.jitter*0.8).min(20.)+(z.offline as f32*150./data.len() as f32).min(100.);
        z.score=(100.-penalty).clamp(0.,100.).round() as u8;
    }
    z
}
fn insight(z:Stats)->&'static str{
    if z.offline>0{"Часть замеров прошла без активного пути. Сравните время событий на обоих ПК."}
    else if z.count<5{"Идёт сбор данных. Подожди несколько секунд."}
    else if z.local>0{"Потери в локальной очереди или адаптере. Приостанови крупные передачи и повтори проверку."}
    else if z.loss>=2.{"Часть контрольных пакетов не вернулась. Проверь нагрузку на исходящий канал у обоих игроков."}
    else if z.p95>=150||z.jitter>=20.{"Задержка нестабильна. Сравни прямой маршрут с резервом на вкладке «Пути»."}
    else if z.mono>z.count/2{"Доступен только один путь. При его обрыве переключаться будет некуда."}
    else{"Связь выглядит стабильной. Доступность игрового сервера проверяется отдельно."}
}
fn iso(t:u64)->String{format!("{:02}:{:02}:{:02}",t/3600%24,t/60%60,t%60)}
fn csv(data:&[Sample])->String{
    use std::fmt::Write;
    let mut out=String::from("unix_s,lane,rtt_ms,probe_loss_pct,jitter_ms,room_tx_bytes,room_rx_bytes,local_drops,fec_recovered,copies\n");
    for r in data{
        let _=write!(out,"{},",r.utc);
        if let Some(l)=r.best(){
            let _=write!(out,"{},{},{:.2},{},",letter(r.active),l.ms,l.loss,l.jitter);
        }else{out.push_str("offline,,,,");}
        let _=writeln!(out,"{},{},{},{},{}",r.bytes.0,r.bytes.1,r.local,r.saved,r.copies);
    }
    out
}
fn letter(i:Option<usize>)->&'static str{i.and_then(|i|["A","B","C","D"].get(i).copied()).unwrap_or("—")}
