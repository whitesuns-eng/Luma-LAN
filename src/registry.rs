type Keys=BTreeMap<usize,EndpointId>;
#[derive(Clone,Serialize,Deserialize)]
struct Entry { token:[u8;32], name:String, keys:Keys }
#[derive(Serialize,Deserialize)]
struct Hello { proof:[u8;32], preferred:u8, entry:Entry }
#[derive(Clone,Default,Serialize,Deserialize)]
struct Snapshot { leader:u8, members:BTreeMap<u8,Entry> }
#[derive(Default)]
struct Registry {
    snapshot:Snapshot,
    seen:BTreeMap<u8,Instant>,
    reserved:BTreeMap<u8,([u8;32],Instant)>,
}
impl Registry {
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
        let id=self.reserved.iter().find(|(_,v)|v.0==e.token).map(|(&id,_)|id)
            .or_else(||std::iter::once(h.preferred).chain(1..=254).find(|i|(1..=254).contains(i)&&!self.reserved.contains_key(i)))
            .ok_or("Hub full")?;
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
        Self{seen:snapshot.members.keys().map(|&id|(id,now)).collect(),
            reserved:snapshot.members.iter().map(|(&id,e)|(id,(e.token,now))).collect(),snapshot}
    }
}
