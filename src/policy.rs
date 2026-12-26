use serde::{Deserialize,Serialize};
use std::collections::{BTreeMap,BTreeSet};
use ring::signature::{Ed25519KeyPair,KeyPair};
pub fn device_seed(identity:&str)->[u8;32]{
    blake3::derive_key("Luma LAN 1.5 device signing key",identity.as_bytes())
}
pub fn device_key(seed:&[u8;32])->Ed25519KeyPair{
    Ed25519KeyPair::from_seed_unchecked(seed).expect("32 byte seed")
}
pub fn public(seed:&[u8;32])->[u8;32]{
    device_key(seed).public_key().as_ref().try_into().unwrap()
}
pub fn hex(bytes:&[u8])->String{bytes.iter().map(|b|format!("{b:02x}")).collect()}
pub fn now()->u64{std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()}
#[derive(Serialize,Deserialize,Clone,Default,PartialEq,Eq)]
pub struct Policy{
    pub owner:String,
    pub admins:BTreeSet<String>,
    pub allowed:BTreeSet<String>,
    pub banned:BTreeMap<String,String>,
    pub kicked:BTreeMap<String,u64>,
    pub approval:bool,
    pub isolated:bool,
    pub ports:BTreeSet<u16>,
    pub rev:u64,
}
#[derive(Clone,Serialize,Deserialize,Debug,PartialEq,Eq)]
pub enum Op{
    Approve(String),Kick(String),Ban(String),Restore(String),Admin(String),Transfer(String),
    Rules(bool,bool,BTreeSet<u16>),
}
#[derive(Clone,Serialize,Deserialize)]
pub struct Request {pub rev:u64,pub op:Op}
impl Policy{
    pub fn manager(&self,id:&str)->bool{!id.is_empty()&&(id==self.owner||self.admins.contains(id))}
    pub fn denied(&self,id:&str)->bool{self.banned.contains_key(id)||self.kicked.get(id).is_some_and(|&until|until>now())}
    pub fn permits(&self,id:&str)->bool{!self.denied(id)&&(!self.approval||self.manager(id)||self.allowed.contains(id))}
    pub fn change(&mut self,actor:&str,cmd:&Request,known:&BTreeMap<String,String>)->bool{
        if !self.manager(actor)||self.denied(actor)||cmd.rev!=self.rev{return false}
        let owner=self.owner==actor;
        match &cmd.op {
            Op::Rules(approval,isolate,ports)=>{
                if !owner||ports.len()>128||ports.contains(&0){return false}
                self.approval=*approval;self.isolated=*isolate;self.ports=ports.clone();
            }
            Op::Restore(id)=>{if self.banned.remove(id).is_none(){return false}}
            Op::Approve(id)=>{
                if !known.contains_key(id)||self.denied(id)||self.allowed.len()>=512{return false}
                self.allowed.insert(id.clone());
            }
            Op::Admin(id)|Op::Transfer(id)=>{
                if !owner||actor==id||!known.contains_key(id)||!self.permits(id){return false}
                if matches!(&cmd.op,Op::Transfer(_)){
                    self.admins.remove(id);self.allowed.insert(actor.to_owned());self.owner=id.clone();
                }else if !self.admins.remove(id){self.admins.insert(id.clone());}
            }
            Op::Kick(id)|Op::Ban(id)=>{
                if !known.contains_key(id)||self.owner==*id||(!owner&&self.manager(id)){return false}
                self.admins.remove(id);self.allowed.remove(id);
                if matches!(&cmd.op,Op::Kick(_)){self.kicked.insert(id.clone(),now()+60);}
                else{self.banned.insert(id.clone(),known[id].clone());}
            }
        }
        self.rev+=1;true
    }
}
pub fn parse_ports(input:&str)->Option<BTreeSet<u16>>{
    if input.trim().is_empty(){return Some(Default::default())}
    let mut ports=BTreeSet::new();
    for piece in input.split(','){
        let port=piece.trim().parse::<u16>().ok()?;
        if port==0{return None}
        ports.insert(port);if ports.len()>128{return None}
    }
    Some(ports)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn roles_approval_and_revocation(){
        let mut p=Policy{owner:"owner".into(),..Default::default()};
        let known=BTreeMap::from([("dev".to_owned(),"name".into()),("two".into(),"second".into())]);
        let run=|p:&mut Policy,who:&str,op|p.change(who,&Request{rev:p.rev,op},&known);
        assert!(!run(&mut p,"dev",Op::Admin("dev".into())));
        assert!(run(&mut p,"owner",Op::Rules(true,true,parse_ports("6969,25565").unwrap())));
        assert!(!p.permits("dev"));
        assert!(run(&mut p,"owner",Op::Approve("dev".into())));
        assert!(run(&mut p,"owner",Op::Admin("dev".into())));
        assert!(run(&mut p,"dev",Op::Ban("two".into())));
        assert!(!p.permits("two"));assert!(run(&mut p,"owner",Op::Restore("two".into())));
        assert!(run(&mut p,"owner",Op::Transfer("dev".into())));
        assert!(!p.manager("owner"));assert!(p.manager("dev"));
        assert!(run(&mut p,"dev",Op::Kick("two".into())));assert!(p.denied("two"));
        assert!(parse_ports("0,123").is_none());
    }
}
