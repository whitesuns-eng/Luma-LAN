//! Single hop for small UDP packets. Each connected user must opt in.
//! The intermediary can see the payload. Origin signatures are checked at the destination.
use super::*;
#[derive(Default)]
pub(super) struct RelayState{
    offers:BTreeMap<u8,(Instant,BTreeMap<u8,u16>)>,
    recent:BTreeMap<(u8,u64),Instant>,
    budget:BTreeMap<u8,(Instant,u16)>,
}
fn may(v:&Status,who:u8)->bool{
    !v.policy.isolated&&v.blocked.is_empty()&&v.devices.get(&who).is_some_and(|k|v.policy.can(k,2))
}
fn valid(v:&Status,who:u8)->bool{
    v.devices.get(&who).is_some_and(|k|v.policy.permits(k))
}
fn signed(data:&[u8],key:&str)->bool{
    if !key.is_ascii()||key.len()!=64||data.len()<103{return false}
    let mut bytes=[0u8;32];
    for (i,b) in bytes.iter_mut().enumerate(){let Ok(n)=u8::from_str_radix(&key[i*2..i*2+2],16)else{return false};*b=n;}
    let n=data.len()-64;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519,bytes).verify(&data[1..n],&data[n..]).is_ok()
}
fn wrap(seed:&[u8;32],pkt:&[u8])->Vec<u8>{
    let mut d=b"\x12LL17".to_vec();
    d.extend(crate::policy::now().to_be_bytes());d.extend(rand_epoch().to_be_bytes());
    d.extend_from_slice(pkt);
    let sig=crate::policy::device_key(seed).sign(&d[1..]);d.extend(sig.as_ref());d
}
impl Router{
    fn link_for(&self,b:&Board,id:u8)->Option<Connection>{
        let &i=b.selected.get(&id)?;
        let p=b.lanes.get(&(id,i))?;
        let c=self.files.lock().unwrap().links.get(&(id,i))?.clone();
        (c.stable_id()==p.connection && !Board::stale(p)&&p.h.ready).then_some(c)
    }
    pub(super) fn via_peer(&self,b:&Board,id:u8,pkt:&[u8])->bool{
        if pkt.len()>960||pkt.get(9)!=Some(&17)||!self.opts.lock().unwrap().relay{return false}
        let best={
            let v=self.view.lock().unwrap();
            if !valid(&v,id)||!valid(&v,v.my)||pkt[15]!=v.my||pkt[19]!=id{return false}
            let rel=self.relay.lock().unwrap();
            rel.offers.iter().filter_map(|(&via,(t,paths))|{
                if via==id||!may(&v,via)||t.elapsed().as_secs()>9{return None}
                let score=*paths.get(&id)? as u32+b.lanes.get(&(via,*b.selected.get(&via)?))?.h.score(0);
                Some((score,via,self.link_for(b,via)?))
            }).min_by_key(|e|e.0)
        };
        let Some((_,via,c))=best else{return false};
        if emit(&c,self,wrap(&self.seed,pkt)).is_err(){return false}
        let mut v=self.view.lock().unwrap();v.relayed+=1;v.last_relay=via;true
    }
    pub(super) fn announce(&self,c:&Connection,id:u8,i:usize){
        if !self.opts.lock().unwrap().relay{return}
        let b=self.board.lock().unwrap();
        if b.selected.get(&id)!=Some(&i){return}
        let v=self.view.lock().unwrap();
        if !may(&v,v.my){return}
        let mut d=b"\x11LL17".to_vec();
        for (&dst,&idx) in &b.selected{
            if id==dst||!valid(&v,dst){continue}
            if let Some(p)=b.lanes.get(&(dst,idx)).filter(|p|p.h.ready&&!Board::stale(p)){
                d.push(dst);d.extend((p.h.score(0).min(65535)as u16).to_be_bytes());
            }
        }
        drop(v);drop(b);let _=emit(c,self,d);
    }
    pub(super) fn relay_in(&self,via:u8,data:&[u8]){
        if data.len()<5||data.len()>1045||&data[1..5]!=b"LL17"||!self.opts.lock().unwrap().relay{return}
        let v=self.view.lock().unwrap();
        if !valid(&v,via)||!valid(&v,v.my)||!v.blocked.is_empty()||v.policy.isolated{return}
        let mut state=self.relay.lock().unwrap();
        let quota=state.budget.entry(via).or_insert((Instant::now(),0));
        if quota.0.elapsed().as_secs()>=1{*quota=(Instant::now(),0);}
        if quota.1>=250{return}quota.1+=1;
        if data[0]==17{
            if may(&v,via) && data.len()<=767{
                let map=data[5..].chunks_exact(3).map(|d|(d[0],u16::from_be_bytes([d[1],d[2]]))).collect();
                state.offers.insert(via,(Instant::now(),map));
            }
            return
        }
        if data.len()<113{return}
        let pkt=&data[21..data.len()-64];let src=pkt[15];let dst=pkt[19];
        if src==dst||src==v.my||dst==via||!valid(&v,src)||!valid(&v,dst)||pkt[9]!=17||destination(pkt,v.subnet,src)!=Some(dst){return}
        if crate::policy::now().abs_diff(u64::from_be_bytes(data[5..13].try_into().unwrap()))>5{return}
        let nonce=u64::from_be_bytes(data[13..21].try_into().unwrap());
        if data[0]==18 {
            if via!=src||dst==v.my||!may(&v,v.my){return}
        }else if dst!=v.my||!may(&v,via)||src==via{return}
        if state.recent.contains_key(&(src,nonce))||!signed(data,&v.devices[&src]){return}
        if state.recent.len()>=4096{state.recent.retain(|_,t|t.elapsed().as_secs()<12);if state.recent.len()>=4096{return}}
        state.recent.insert((src,nonce),Instant::now());drop(state);drop(v);
        if data[0]==18{
            let conn=self.link_for(&self.board.lock().unwrap(),dst);
            if let Some(c)=conn{let mut msg=data.to_vec();msg[0]=19;if emit(&c,self,msg).is_ok(){self.view.lock().unwrap().relayed+=1;}}
        }else{self.route(pkt.to_vec(),src);}
    }
}
#[test]
fn signed_forward_only_once(){
    let (tx,mut rx)=mpsc::channel(10);
    let mut r=Router::new(false,"dst".into(),Default::default(),tx,Default::default());
    r.hub=true;r.opts.lock().unwrap().relay=true;
    {let mut v=r.view.lock().unwrap();v.my=3;v.subnet=7;
     for i in 1..=3{v.devices.insert(i,crate::policy::hex(&crate::policy::public(&[i;32])));}
     v.policy.owner=v.devices[&2].clone();}
    let mut d=vec![0;32];d[0]=0x45;d[3]=32;d[9]=17;d[12..20].copy_from_slice(&[10,186,7,1,10,186,7,3]);
    let mut frame=wrap(&[1;32],&d);frame[0]=19;
    let mut bad=frame.clone();bad[50]^=1;r.relay_in(2,&bad);assert!(rx.try_recv().is_err());
    r.relay_in(2,&frame);assert_eq!(rx.try_recv().unwrap(),d);
    r.relay_in(2,&frame);assert!(rx.try_recv().is_err());
}
