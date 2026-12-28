//! Read only the timing fields for the foreground application in RTSSSharedMemoryV2.
use std::time::{Duration,Instant};
use std::ffi::c_void;
type Handle=*mut c_void;
#[link(name="kernel32")]
unsafe extern "system" {
    fn OpenFileMappingW(access:u32,inherit:i32,name:*const u16)->Handle;
    fn MapViewOfFile(h:Handle,access:u32,hi:u32,lo:u32,size:usize)->*const u8;
    fn UnmapViewOfFile(view:*const u8)->i32;
    fn CloseHandle(h:Handle)->i32;
}
#[link(name="user32")]
unsafe extern "system" {
    fn GetForegroundWindow()->Handle;
    fn GetWindowThreadProcessId(window:Handle,pid:*mut u32)->u32;
}
struct Map(Handle);
impl Drop for Map {fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
struct View(*const u8);
impl Drop for View {fn drop(&mut self){unsafe{UnmapViewOfFile(self.0);}}}
impl Map {
    fn view(&self,n:usize)->Option<View>{
        let p=unsafe{MapViewOfFile(self.0,4,0,0,n)};
        (!p.is_null()).then_some(p).map(View)
    }
}
fn sample()->Option<(u32,u32,u32)>{
    let mut pid=0;
    unsafe{GetWindowThreadProcessId(GetForegroundWindow(),&mut pid);}
    if pid==0||pid==std::process::id(){return None}
    let name:Vec<u16>="RTSSSharedMemoryV2".encode_utf16().chain([0]).collect();
    let h=unsafe{OpenFileMappingW(4,0,name.as_ptr())};
    if h.is_null(){return None}
    let map=Map(h);
    let header=map.view(20)?;
    // Views have explicit lengths. Validate all shared offsets before reading.
    let get=|v:&View,i:usize|unsafe{v.0.add(i).cast::<u32>().read_volatile()};
    if get(&header,0)!=0x52545353||get(&header,4)>>16!=2{return None}
    let stride=get(&header,8) as usize;
    let base=get(&header,12) as usize;
    let count=get(&header,16) as usize;
    if !(280..=1048576).contains(&stride)||!(20..=16777216).contains(&base)||count>4096||(stride|base)&3!=0{return None}
    let size=base.checked_add(count.checked_mul(stride)?)?;
    if size>128*1024*1024{return None}
    let v=map.view(size)?;
    for i in 0..count {
        let o=base+i*stride;
        if get(&v,o)!=pid{continue}
        let start=get(&v,o+268);
        let end=get(&v,o+272);
        let frames=get(&v,o+276);
        let dt=end.wrapping_sub(start);
        if !(100..=5000).contains(&dt)||frames>20000||get(&v,o)!=pid||get(&v,o+272)!=end{continue}
        return Some((pid,end,frames*1000/dt))
    }
    None
}
#[derive(Default)]
pub struct Monitor{
    poll:Option<Instant>,last:Option<(u32,u32,u32)>,fresh:Option<Instant>,pub current:Option<u32>
}
fn change(a:u32,b:u32)->bool{a.abs_diff(b)>=10 && a.abs_diff(b)>=a/4}
impl Monitor{
    pub fn tick(&mut self)->Option<(u32,u32)>{
        if self.poll.is_some_and(|t|t.elapsed()<Duration::from_millis(900)){return None}
        self.poll=Some(Instant::now());
        if self.fresh.is_none_or(|t|t.elapsed().as_secs()>=4){self.current=None;}
        let now=sample()?;
        if self.last.is_some_and(|prev|prev.0==now.0&&prev.1==now.1){return None}
        let old=self.last.replace(now);
        let valid=self.current.is_some();
        self.current=Some(now.2);self.fresh=self.poll;
        let prev=old?;
        (valid&&prev.0==now.0&&change(prev.2,now.2)).then_some((prev.2,now.2))
    }
}
#[test]
fn fps_thresholds(){assert!(change(60,80));assert!(change(100,70));assert!(!change(60,65));}
