use crate::policy::{Policy,Request,hex};
type Keys=BTreeMap<usize,EndpointId>;
#[derive(Clone,Serialize,Deserialize)]
struct Entry { token:[u8;32], name:String, keys:Keys }
#[derive(Clone,Serialize,Deserialize)]
struct Hello { proof:[u8;32], preferred:u8, entry:Entry }
#[derive(Clone,Default,Serialize,Deserialize)]
struct Snapshot {
    leader:u8, members:BTreeMap<u8,Entry>,
    policy:Policy,pending:BTreeMap<String,String>,denied:String,
}
#[derive(Serialize,Deserialize)]
struct Envelope {hello:Hello,command:Option<Request>,signature:Vec<u8>}
fn signed_bytes(mut hello:Hello,cmd:Option<Request>,seed:&[u8;32])->Vec<u8>{
    hello.entry.token=crate::policy::public(seed);
    let bytes=serde_json::to_vec(&(&hello,&cmd)).unwrap();
    let signature=crate::policy::device_key(seed).sign(&bytes).as_ref().to_vec();
    serde_json::to_vec(&Envelope{hello,command:cmd,signature}).unwrap()
}
fn verified(bytes:&[u8])->Res<Envelope>{
    let e:Envelope=serde_json::from_slice(bytes)?;
    let message=serde_json::to_vec(&(&e.hello,&e.command))?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519,e.hello.entry.token)
        .verify(&message,&e.signature).map_err(|_|"Device signature mismatch")?;
    Ok(e)
}
#[derive(Default)]
struct Registry {
    attempts:BTreeMap<EndpointId,(Instant,u16)>,
    snapshot:Snapshot,
    seen:BTreeMap<u8,Instant>,
    reserved:BTreeMap<u8,([u8;32],Instant)>,
}
impl Registry {
    fn admit(&mut self,id:EndpointId)->bool{
        self.attempts.retain(|_,(t,_)|t.elapsed().as_secs()<60);
        if self.attempts.len()>=1024&&!self.attempts.contains_key(&id){return false}
        let counter=self.attempts.entry(id).or_insert((Instant::now(),0));
        counter.1=counter.1.saturating_add(1);counter.1<=40
    }
    fn process(&mut self,h:Hello,k:&[u8;32],cmd:Option<&Request>)->Res<Snapshot>{
        if h.proof!=proof(k) || !(3..=24).contains(&h.entry.name.trim().chars().count())
            || h.entry.name.chars().any(char::is_control) || h.entry.keys.is_empty()
            || h.entry.keys.keys().any(|&i|i>=4){return Err("Bad join".into())}
        let id=hex(&h.entry.token);
        self.snapshot.policy.kicked.retain(|_,t|*t>crate::policy::now());
        if let Some(request)=cmd{
            let mut known=self.snapshot.pending.clone();
            for entry in self.snapshot.members.values(){known.insert(hex(&entry.token),entry.name.clone());}
            if self.snapshot.policy.change(&id,request,&known){
                
                if let crate::policy::Op::Ban(t)=&request.op {self.snapshot.policy.leases.remove(t);}
                let policy=&self.snapshot.policy;
                self.snapshot.pending.retain(|token,_|!policy.permits(token)&&!policy.denied(token));
                self.snapshot.members.retain(|_,entry|policy.permits(&hex(&entry.token)));
            }
        }
        let p=&self.snapshot.policy;
        if !p.permits(&id){
            let reason=if p.banned.contains_key(&id){"Устройство заблокировано"}else if p.denied(&id){"Исключён на 60 секунд"}else{
                if self.snapshot.pending.len()<128{self.snapshot.pending.insert(id.clone(),h.entry.name);}
                "Ожидаем подтверждения устройства"
            };
            return Ok(Snapshot{denied:reason.into(),..Default::default()})
        }
        self.snapshot.pending.remove(&id);
        self.join(h,k)?;
        let mut reply=self.snapshot.clone();
        if !reply.policy.manager(&id){
            reply.pending.clear();
            if reply.policy.isolated {
                let rules=&reply.policy;
                reply.members.retain(|_,entry|{let token=hex(&entry.token);token==id||rules.manager(&token)});
            }
        }
        Ok(reply)
    }
    fn join(&mut self,h:Hello,k:&[u8;32])->Res<u8>{
        let e=h.entry;
        if h.proof!=proof(k) || !(3..=24).contains(&e.name.trim().chars().count())
            || e.name.chars().any(char::is_control) || e.keys.is_empty() || e.keys.keys().any(|&i|i>=4) {
            return Err("Invalid hub membership".into());
        }
        let now=Instant::now();
        self.seen.retain(|_,t|t.elapsed()<Duration::from_secs(40));
        self.snapshot.members.retain(|id,_|self.seen.contains_key(id));
        self.reserved.retain(|_,(_,t)|t.elapsed()<Duration::from_secs(180));
        let who=hex(&e.token);
        let leases=&mut self.snapshot.policy.leases;
        let preferred=leases.get(&who).copied().unwrap_or(h.preferred);
        let id=self.reserved.iter().find(|(_,v)|v.0==e.token).map(|(&id,_)|id)
            .or_else(||std::iter::once(preferred).chain(1..=254).find(|i|(1..=254).contains(i)&&!self.reserved.contains_key(i)&&!leases.iter().any(|(t,v)|t!=&who&&v==i)))
            .ok_or("Hub full")?;
        leases.retain(|t,v|*v!=id||*t==who);
        leases.insert(who,id);
        self.seen.insert(id,now);
        self.reserved.insert(id,(e.token,now));
        self.snapshot.members.insert(id,e);
        Ok(id)
    }
    fn refresh(&mut self,hello:Hello,k:&[u8;32])->Res<Snapshot>{
        let id=self.join(hello,k)?;
        self.snapshot.leader=id;
        Ok(self.snapshot.clone())
    }
    fn inherit(snapshot:Snapshot)->Self{
        let now=Instant::now();
        Self{attempts:Default::default(),seen:snapshot.members.keys().map(|&id|(id,now)).collect(),
            reserved:snapshot.members.iter().map(|(&id,e)|(id,(e.token,now))).collect(),snapshot}
    }
}

#[cfg(test)]
#[test]
fn signed_device_rejects_modified_membership(){
    let h=Hello{proof:[4;32],preferred:2,entry:Entry{token:[0;32],name:"one".into(),keys:Default::default()}};
    let raw=signed_bytes(h,None,&[8;32]);
    let mut e=verified(&raw).unwrap();
    e.hello.entry.name="tampered".into();
    assert!(verified(&serde_json::to_vec(&e).unwrap()).is_err());
}

#[cfg(test)]
#[test]
fn approval_then_kick_ban_and_failover(){
    let k=[1;32];
    let member=|i:u8|Hello{proof:proof(&k),preferred:i,entry:Entry{
        token:[i;32],name:format!("user{i}"),keys:BTreeMap::from([(0,iroh::SecretKey::from_bytes(&[i;32]).public())])}};
    let mut reg=Registry::default();
    reg.snapshot.policy.owner=hex(&[1;32]);reg.snapshot.policy.approval=true;
    let user=hex(&[2;32]);
    assert!(!reg.process(member(2),&k,None).unwrap().denied.is_empty());
    let approve=Request{rev:0,op:crate::policy::Op::Approve(user.clone())};
    reg.process(member(1),&k,Some(&approve)).unwrap();
    assert!(reg.process(member(2),&k,None).unwrap().members.contains_key(&2));
    let ban=Request{rev:1,op:crate::policy::Op::Ban(user.clone())};
    reg.process(member(1),&k,Some(&ban)).unwrap();
    let mut inherited=Registry::inherit(reg.snapshot);
    assert!(!inherited.process(member(2),&k,None).unwrap().denied.is_empty());
    assert!(!inherited.snapshot.members.contains_key(&2));
}

#[cfg(test)]
#[test]
fn persistent_addresses_and_budget(){
    let mut reg=Registry::default();let k=[2;32];
    let h=|i:u8|Hello{proof:proof(&k),preferred:5,entry:Entry{token:[i;32],name:"tester".into(),keys:BTreeMap::from([(0,iroh::SecretKey::from_bytes(&[i;32]).public())])}};
    assert_eq!(reg.join(h(2),&k).unwrap(),5);
    reg=Registry{snapshot:Snapshot{policy:reg.snapshot.policy.clone(),..Default::default()},..Default::default()};
    assert_ne!(reg.join(h(3),&k).unwrap(),5);
    assert_eq!(reg.join(h(2),&k).unwrap(),5);
    let id=h(2).entry.keys[&0];
    for _ in 0..40{assert!(reg.admit(id));}assert!(!reg.admit(id));
}
