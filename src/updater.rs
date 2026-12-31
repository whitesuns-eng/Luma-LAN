use super::*;
use sha2::{Digest,Sha256};
use std::{path::Path, sync::mpsc, time::Instant, io::Write};
use std::os::windows::{ffi::OsStrExt,fs::OpenOptionsExt};

pub const VERSION:&str=env!("CARGO_PKG_VERSION");
const API:&str="https://api.github.com/repos/whitesuns-eng/Luma-LAN/releases/latest";
const ROOT:&str="https://github.com/whitesuns-eng/Luma-LAN/releases/download";
const MAX:usize=80*1024*1024;
type ResultT<T>=Result<T,&'static str>;

#[derive(Deserialize)]
struct Release { tag_name:String, draft:bool, prerelease:bool, assets:Vec<Asset> }
#[derive(Deserialize)]
struct Asset { name:String, size:usize, digest:Option<String>, state:String, browser_download_url:String }
struct Package { previous:Vec<u8>, version:String, data:Vec<u8>, digest:String }
fn version(s:&str)->Option<[u32;3]> {
    let mut nums=[0;3];
    let mut parts=s.split('.');
    for n in &mut nums {
        let p=parts.next()?;
        if !p.bytes().all(|c|c.is_ascii_digit()) || (p.len()>1 && p.starts_with('0')) {return None}
        *n=p.parse().ok()?;
    }
    parts.next().is_none().then_some(nums)
}

fn select(r:Release,current:&str)->ResultT<Option<(String,Asset)>>{
    if r.draft || r.prerelease {return Ok(None)}
    let v=r.tag_name.strip_prefix('v').ok_or("Неизвестный тег")?;
    if version(v).ok_or("Некорректный номер релиза")? <= version(current).ok_or("Ошибка версии")? {return Ok(None)}
    let name=format!("LumaLAN-{v}-windows-x64.exe");
    let a=r.assets.into_iter().find(|a|a.name==name).ok_or("В релизе отсутствует файл обновления")?;
    if ![ROOT,"https://github.com/whitesuns-eng/Pepsa/releases/download"].iter().any(|base|a.browser_download_url==format!("{base}/v{v}/{name}")) || a.state!="uploaded" || !(1024..=MAX).contains(&a.size) {
        return Err("Недопустимый файл релиза");
    }
    if !a.digest.as_deref().and_then(|d|d.strip_prefix("sha256:")).is_some_and(|s|s.len()==64&&s.bytes().all(|c|c.is_ascii_hexdigit())){
        return Err("Нет контрольной суммы GitHub");
    }
    Ok(Some((v.to_owned(),a)))
}
fn hash(data:&[u8])->String {
    let mut out=String::from("sha256:");
    for byte in Sha256::digest(data).iter(){use std::fmt::Write as _;let _=write!(out,"{byte:02x}");}
    out
}
fn validate(data:&[u8],digest:&str)->ResultT<()>{
    if hash(data)!=digest{return Err("SHA-256 не совпадает. Обновление отклонено")}
    let err="Неверный формат Windows x64";
    if !data.starts_with(b"MZ"){return Err(err)}
    let at=u32::from_le_bytes(data.get(60..64).ok_or(err)?.try_into().map_err(|_|err)?) as usize;
    if data.get(at..at+6)!=Some(&b"PE\0\0\x64\x86"[..]) || data.get(at+24..at+26)!=Some(&[11,2][..]) {return Err(err)}
    Ok(())
}
fn trusted(url:&reqwest::Url)->bool{
    url.scheme()=="https" && url.port_or_known_default()==Some(443) &&
    matches!(url.host_str(),Some("github.com"|"release-assets.githubusercontent.com"|"objects.githubusercontent.com"))
}
const PAGES:&str="https://whitesuns-eng.github.io/Luma-LAN/version.json";
type Progress=std::sync::Arc<std::sync::atomic::AtomicU8>;
use std::sync::atomic::Ordering as ProgressOrder;
#[derive(Debug)]
struct Failure { message:String, retry:u64 }
impl From<&str> for Failure {
    fn from(s:&str)->Self{Self{message:s.into(),retry:1800}}
}
fn http_error(stage:&str,status:u16,h:&reqwest::header::HeaderMap,now:u64)->Failure{
    let number=|k:&str| h.get(k)?.to_str().ok()?.parse::<u64>().ok();
    let after=number("retry-after");
    let reset=number("x-ratelimit-reset");
    if status==429 || (status==403 && (number("x-ratelimit-remaining")==Some(0)||after.is_some())) {
        let delay=reset.map(|t|t.saturating_sub(now)).unwrap_or(0)
            .max(after.unwrap_or(0));
        return Failure{message:format!("{stage}: HTTP {status}, исчерпан лимит запросов"),
            retry:if delay==0 {120} else {delay.saturating_add(5).clamp(10,86400)}};
    }
    let reason=match status {403=>"доступ запрещён",404=>"файл не найден",500..=599=>"ошибка сервера",
        300..=399=>"перенаправление отклонено",_=>"ошибка запроса"};
    Failure{message:format!("{stage}: HTTP {status}, {reason}"),retry:if status>=500 {120}else{1800}}
}
async fn fetch(client:&reqwest::Client,url:&str,limit:usize,stage:&str,progress:Option<&Progress>)->Result<Vec<u8>,Failure>{
    let mut request=client.get(url);
    if progress.is_none(){request=request.timeout(Duration::from_secs(15));}
    let mut r=request.send().await.map_err(|e|Failure{
        message:format!("{stage}: {}",if e.is_timeout(){"истекло время ожидания"}else{"не удалось подключиться"}),retry:120})?;
    if r.status()!=reqwest::StatusCode::OK {
        let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        return Err(http_error(stage,r.status().as_u16(),r.headers(),now));
    }
    if r.content_length().is_some_and(|n|n>limit as u64){return Err("Слишком большой ответ".into())}
    let mut bytes=Vec::new();
    if let Some(p)=progress{p.store(1,ProgressOrder::Relaxed);}
    while let Some(c)=r.chunk().await.map_err(|_|Failure{message:format!("{stage}: загрузка прервана"),retry:120})?{
        if c.len()>limit-bytes.len(){return Err("Превышен размер файла".into())}
        bytes.extend_from_slice(&c);
        if let Some(p)=progress{p.store(1+(bytes.len()*100/limit) as u8,ProgressOrder::Relaxed);}
    }
    Ok(bytes)
}
fn client()->ResultT<reqwest::Client>{
    reqwest::Client::builder().https_only(true).user_agent(concat!("Pepsa/",env!("CARGO_PKG_VERSION")))
      .connect_timeout(Duration::from_secs(12)).timeout(Duration::from_secs(150))
      .redirect(reqwest::redirect::Policy::custom(|p|{
        if p.previous().len()<4 && trusted(p.url()){p.follow()}else{p.stop()}
      })).build().map_err(|_|"Не удалось запустить HTTPS")
}
fn verify_update(pubhex:&str,version:&str,data:&[u8],sig:&[u8])->ResultT<()>{
    if pubhex.len()!=64 || !pubhex.bytes().all(|c|c.is_ascii_hexdigit()) {return Err("Нет ключа издателя. Автоустановка отключена")}
    let mut key=[0u8;32];
    for (i,b) in key.iter_mut().enumerate(){*b=u8::from_str_radix(&pubhex[2*i..2*i+2],16).map_err(|_|"Неверный ключ")?;}
    let message=format!("LumaLAN-{version}-windows-x64.exe\n{}",hash(data));
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519,key)
        .verify(message.as_bytes(),sig).map_err(|_|"Подпись обновления недействительна")
}
async fn source(client:&reqwest::Client,url:&str,stage:&str,current:&str)->Result<Option<(String,Asset)>,Failure>{
    let bytes=fetch(client,url,1024*1024,stage,None).await?;
    let release:Release=serde_json::from_slice(&bytes).map_err(|_|Failure{message:format!("{stage}: неверный JSON"),retry:1800})?;
    if release.draft || release.prerelease{return Err("Ожидался стабильный релиз".into())}
    Ok(select(release,current)?)
}
async fn lookup(client:&reqwest::Client,pages:&str,api:&str,current:&str)->Result<Option<(String,Asset)>,Failure>{
    match source(client,pages,"GitHub Pages",current).await {
        Ok(v)=>Ok(v),
        Err(first)=>source(client,api,"GitHub API",current).await.map_err(|mut e|{
            e.message=format!("{}. {}",first.message,e.message);e
        })
    }
}
pub fn mirror_url(input:&str)->Option<String>{
    let u=reqwest::Url::parse(input.trim()).ok()?;
    if u.scheme()!="https"||!u.username().is_empty()||u.password().is_some()||u.query().is_some()||u.fragment().is_some()||u.host().is_none(){return None}
    Some(u.as_str().trim_end_matches('/').to_owned())
}
async fn resume(c:&reqwest::Client,url:&str,size:usize,progress:&Progress)->Result<Vec<u8>,Failure>{
    let mut bytes=Vec::with_capacity(size);
    for attempt in 0..4 {
        if attempt>0{tokio::time::sleep(Duration::from_millis(300<<attempt)).await;}
        let offset=bytes.len();
        let mut req=c.get(url);
        if offset>0{req=req.header("Range",format!("bytes={offset}-"));}
        let Ok(mut r)=req.send().await else{continue};
        match r.status().as_u16(){
            200=>bytes.clear(),
            206 if offset>0=>{
                let expected=format!("bytes {offset}-{}/{}",size-1,size);
                if r.headers().get("content-range").and_then(|v|v.to_str().ok())!=Some(expected.as_str()){
                    return Err("Сервер вернул неверный диапазон".into())
                }
            }
            500..=599 if attempt<3=>continue,
            status=>return Err(http_error("Обновление",status,r.headers(),crate::policy::now()))
        }
        progress.store(1+(bytes.len()*100/size) as u8,ProgressOrder::Relaxed);
        while let Ok(Some(chunk))=r.chunk().await{
            if chunk.len()>size-bytes.len(){return Err("Размер обновления превышен".into())}
            bytes.extend_from_slice(&chunk);
            progress.store(1+(bytes.len()*100/size) as u8,ProgressOrder::Relaxed);
        }
        if bytes.len()==size{return Ok(bytes)}
    }
    Err(Failure{message:"Загрузка прервана после трёх повторов".into(),retry:120})
}
async fn package(c:&reqwest::Client,version:String,a:Asset,url:&str,progress:&Progress)->Result<Package,Failure>{
    let digest=a.digest.ok_or("Нет SHA-256")?;
    let public=option_env!("LUMA_SIGNING_PUBLIC_KEY").unwrap_or("");
    if public.is_empty(){return Err("Для этой сборки нет ключа издателя. Автоустановка отключена".into())}
    let signature=fetch(c,&format!("{url}.sig"),64,"Подпись",None).await?;
    let data=resume(c,url,a.size,progress).await?;
    validate(&data,&digest)?;
    verify_update(public,&version,&data,&signature)?;
    let mut previous=Vec::new();
    if version!=VERSION{
        let prior=format!("LumaLAN-{VERSION}-windows-x64.exe.sig");
        let prior_url=if url.starts_with(ROOT){format!("{ROOT}/v{VERSION}/{prior}")}else{format!("{}/{prior}",url.rsplit_once('/').unwrap().0)};
        if let Ok(sig)=fetch(c,&prior_url,64,"Подпись предыдущей версии",None).await{
            if let Some(old)=std::env::current_exe().ok().and_then(|f|fs::read(f).ok()){
                if verify_update(public,VERSION,&old,&sig).is_ok(){previous=sig;}
            }
        }
    }
    Ok(Package{version,data,digest,previous})
}
async fn mirror_package(c:&reqwest::Client,base:&str,current:&str,progress:&Progress)->Result<Option<Package>,Failure>{
    let Some((v,a))=source(c,&format!("{base}/version.json"),"VPS",current).await? else{return Ok(None)};
    let url=format!("{base}/{}",a.name);
    package(c,v,a,&url,progress).await.map(Some)
}
async fn configured(progress:Progress,mirror:String,repair:bool)->Result<Option<Package>,Failure>{
    let current=if repair{"0.0.0"}else{VERSION};
    let normal=check(current,progress.clone()).await;
    let result=match (normal,mirror_url(&mirror)){
        (Ok(Some(p)),_)=>Some(p),
        (other,Some(base))=>{
            progress.store(0,ProgressOrder::Relaxed);
            let c=client()?;
            match mirror_package(&c,&base,current,&progress).await{
                Ok(Some(p))=>Some(p),
                Ok(None)=>other?,
                Err(e)=>match other{
                    Err(f)=>return Err(Failure{message:format!("{} · VPS: {}",f.message,e.message),retry:f.retry}),
                    Ok(v)=>v,
                }
            }
        }
        (other,None)=>other?
    };
    if result.as_ref().is_some_and(|p|version(&p.version)<version(VERSION)){return Err("Откат на старый релиз запрещён".into())}
    if !repair && result.as_ref().is_some_and(|p|failed_build(&p.digest)){return Err("Проблемная сборка пропущена после отката".into())}
    Ok(result)
}
async fn check(current:&str,progress:Progress)->Result<Option<Package>,Failure>{
    check_using(current,progress,API).await
}
async fn check_using(current:&str,progress:Progress,api:&str)->Result<Option<Package>,Failure>{
    let client=client()?;
    let Some((version,a))=(match lookup(&client,PAGES,api,current).await{Ok(v)=>Ok(v),Err(_)=>lookup(&client,"https://whitesuns-eng.github.io/Pepsa/version.json",api,current).await})? else{return Ok(None)};
    let url=a.browser_download_url.clone();
    package(&client,version,a,&url,&progress).await.map(Some)
}

// MoveFileW never replaces an existing destination. No shell, installer or elevated child.
fn move_new(from:&Path,to:&Path)->io::Result<()>{
    use std::iter::once;
    #[link(name="kernel32")]
    unsafe extern "system" { fn MoveFileW(from:*const u16,to:*const u16)->i32; }
    let from:Vec<u16>=from.as_os_str().encode_wide().chain(once(0)).collect();
    let to:Vec<u16>=to.as_os_str().encode_wide().chain(once(0)).collect();
    // SAFETY: both owned NUL-terminated buffers live through the synchronous call.
    if unsafe{MoveFileW(from.as_ptr(),to.as_ptr())}==0 {Err(io::Error::last_os_error())}else{Ok(())}
}
fn install(exe:&Path,p:&Package)->ResultT<PathBuf>{
    swap_checked(exe,p,|path|fs::read(path).is_ok_and(|v|validate(&v,&p.digest).is_ok()))
}
fn swap_checked(exe:&Path,p:&Package,verify:impl FnOnce(&Path)->bool)->ResultT<PathBuf>{
    validate(&p.data,&p.digest)?;
    let id=device::code();
    let staging=exe.with_file_name(format!(".luma-{id}.tmp"));
    let backup=exe.with_file_name(format!("LumaLAN-{VERSION}-{}.bak",&id[..8]));
    let mut file=fs::OpenOptions::new().create_new(true).write(true).share_mode(0).open(&staging)
        .map_err(|_|"Нет доступа к папке приложения")?;
    let result=(||->ResultT<()>{
        file.write_all(&p.data).and_then(|_|file.sync_all()).map_err(|_|"Не удалось записать файл")?;
        drop(file);
        let mut reader=fs::OpenOptions::new().read(true).share_mode(1|4).open(&staging).map_err(|_|"Файл недоступен")?;
        let mut bytes=Vec::new();
        use std::io::Read as _;
        (&mut reader).take((MAX+1) as u64).read_to_end(&mut bytes).map_err(|_|"Ошибка чтения")?;
        validate(&bytes,&p.digest)?;
        move_new(exe,&backup).map_err(|_|"Не удалось сохранить предыдущую версию")?;
        if move_new(&staging,exe).is_err(){
            move_new(&backup,exe).map_err(|_|"Восстанови файл LumaLAN-*.bak в папке приложения")?;
            return Err("Обновление отменено, предыдущая версия сохранена");
        }
        if !verify(exe){
            drop(reader);
            if exe.exists(){move_new(exe,&staging).map_err(|_|"Не удалось убрать повреждённое обновление")?;}
            move_new(&backup,exe).map_err(|_|"Восстанови файл LumaLAN-*.bak")?;
            return Err("Проверка после установки не пройдена. Возвращена предыдущая версия")
        }
        Ok(())
    })();
    if result.is_err(){let _=fs::remove_file(&staging);}
    result.map(|_|backup)
}

// An install receipt is tied to this executable, its hash and the previous signed image.
// Renames advance the startup counter without writing through an existing filesystem link.
#[derive(Serialize,Deserialize)]
struct Receipt{old:String,new:String,backup:String,digest:String,signature:Vec<u8>}
fn marker(exe:&Path,n:u8)->PathBuf{
    exe.with_extension(format!("luma-boot-{n}"))
}
fn acknowledge(exe:&Path){
    for n in 0..=2{let _=fs::remove_file(marker(exe,n));}
}
fn arm(exe:&Path,backup:&Path,p:&Package)->io::Result<()>{
    if p.previous.len()!=64||p.version==VERSION{return Ok(())}
    let receipt=Receipt{old:VERSION.into(),new:p.version.clone(),digest:p.digest.clone(),
        backup:backup.file_name().unwrap().to_string_lossy().to_string(),signature:p.previous.clone()};
    let raw=profile::protect(serde_json::to_vec(&receipt)?,true)?;
    let mut f=fs::OpenOptions::new().create_new(true).write(true).open(marker(exe,0))?;
    f.write_all(&raw)?;f.sync_all()
}
fn boot(exe:&Path,public:&str,current:&str)->Option<bool>{
    let n=(0..=2).rev().find(|&n|marker(exe,n).is_file())?;
    let path=marker(exe,n);
    if fs::metadata(&path).ok()?.len()>8192{return None}
    let r:Receipt=serde_json::from_slice(&profile::protect(fs::read(&path).ok()?,false).ok()?).ok()?;
    if r.new!=current||version(&r.old)?>=version(current)?||hash(&fs::read(exe).ok()?)!=r.digest{return None}
    let id=r.backup.strip_prefix(&format!("LumaLAN-{}-",r.old))?.strip_suffix(".bak")?;
    if id.len()!=8||!id.bytes().all(|c|c.is_ascii_hexdigit()){return None}
    if n<2 {move_new(&path,&marker(exe,n+1)).ok()?;return Some(false)}
    let backup=exe.with_file_name(&r.backup);
    if fs::metadata(&backup).ok()?.len()>MAX as u64{return None}
    let data=fs::read(&backup).ok()?;
    verify_update(public,&r.old,&data,&r.signature).ok()?;
    let digest=hash(&data);
    install(exe,&Package{data,digest,version:r.old,previous:vec![]}).ok()?;
    let _=fs::remove_file(exe.with_extension("luma-failed"));
    let _=move_new(&path,&exe.with_extension("luma-failed"));
    Some(true)
}
fn failed_build(digest:&str)->bool{
    let Ok(exe)=std::env::current_exe() else{return false};
    let path=exe.with_extension("luma-failed");
    if !fs::metadata(&path).is_ok_and(|v|v.len()<=8192){return false}
    fs::read(path).ok().and_then(|b|profile::protect(b,false).ok())
        .and_then(|data|serde_json::from_slice::<Receipt>(&data).ok()).is_some_and(|r|r.digest==digest)
}
pub fn startup()->bool{
    let Ok(exe)=std::env::current_exe() else{return false};
    if boot(&exe,option_env!("LUMA_SIGNING_PUBLIC_KEY").unwrap_or(""),VERSION)!=Some(true){return false}
    unsafe{windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(std::ptr::null_mut(),
        windows_sys::core::w!("После двух неудачных запусков восстановлена подписанная версия. Запусти Pepsa снова."),
        windows_sys::core::w!("Pepsa"),0);}
    true
}
#[test]
fn signed_crash_recovery(){
    use ring::signature::KeyPair;
    let dir=std::env::temp_dir().join(device::code());
    fs::create_dir(&dir).unwrap();
    let exe=dir.join("LumaLAN.exe");
    let old=fs::read(std::env::current_exe().unwrap()).unwrap();
    let mut data=old.clone();data.push(0);
    let key=crate::policy::device_key(&[70;32]);
    let public=crate::policy::hex(key.public_key().as_ref());
    let sig=key.sign(format!("LumaLAN-{VERSION}-windows-x64.exe\n{}",hash(&old)).as_bytes());
    fs::write(&exe,&old).unwrap();
    let p=Package{version:"99.0.0".into(),digest:hash(&data),data,previous:sig.as_ref().to_vec()};
    let backup=install(&exe,&p).unwrap();arm(&exe,&backup,&p).unwrap();
    for _ in 0..2{assert_eq!(boot(&exe,&public,"99.0.0"),Some(false));}
    assert_eq!(boot(&exe,"","99.0.0"),None);
    assert_eq!(boot(&exe,&public,"99.0.0"),Some(true));
    assert_eq!(hash(&fs::read(&exe).unwrap()),hash(&old));
    for f in fs::read_dir(&dir).unwrap(){fs::remove_file(f.unwrap().path()).unwrap();}
    fs::remove_dir(dir).unwrap();
}

#[derive(Default)]
pub struct Updater{
    started:Option<Instant>,acknowledged:bool,
    pub mirror:String,
    next:Option<Instant>,
    progress:Progress,
    rx:Option<mpsc::Receiver<Result<Option<Package>,Failure>>>,
    ready:Option<Package>,
    note:String,
}
impl Updater{
    pub fn status(&self)->&str{&self.note}
    pub fn repair(&mut self){
        if self.rx.is_none(){self.ready=None;self.start(true);}
    }
    fn start(&mut self,repair:bool){
        let mirror=self.mirror.clone();
        if self.rx.is_some(){return}
        let (tx,rx)=mpsc::channel();
        self.rx=Some(rx);
        self.next=Some(Instant::now()+Duration::from_secs(6*3600));
        self.progress=Progress::default();
        let progress=self.progress.clone();
        self.note="Проверяю обновления…".into();
        std::thread::spawn(move||{
            let result=tokio::runtime::Builder::new_current_thread().enable_all().build()
                .map_err(|_|Failure::from("Ошибка запуска проверки")).and_then(|rt|rt.block_on(configured(progress,mirror,repair)));
            let _=tx.send(result);
        });
    }
    fn receive(&mut self){
        let Some(rx)=&self.rx else{return};
        let res=match rx.try_recv(){
            Ok(v)=>v,
            Err(mpsc::TryRecvError::Empty)=>return,
            Err(_)=>Err("Проверка прервана".into()),
        };
        self.rx=None;
        match res{
            Ok(Some(p))=>{
                self.note=format!("Версия {} проверена. Установится при выходе через трей.",p.version);
                self.ready=Some(p);
            }
            Ok(None)=>self.note="Установлена актуальная версия".into(),
            Err(e)=>{self.note=e.message;self.next=Some(Instant::now()+Duration::from_secs(e.retry));}
        }
    }
    pub fn tick(&mut self,disabled:bool){
        if !self.acknowledged && self.started.get_or_insert_with(Instant::now).elapsed()>=Duration::from_secs(30){
            if let Ok(exe)=std::env::current_exe(){acknowledge(&exe);}
            self.acknowledged=true;
        }
        self.receive();
        if !disabled && self.ready.is_none() && self.next.is_none_or(|t|t<=Instant::now()){self.start(false);}
    }
    pub fn ui(&mut self,ui:&mut egui::Ui,disabled:&mut bool)->bool{
        ui.strong("Обновления");
        let mut enabled=!*disabled;
        let changed=ui.checkbox(&mut enabled,"Автообновление через GitHub").changed();
        if changed{
            *disabled=!enabled;
            self.ready=None;self.rx=None;self.note.clear();self.next=None;
        }
        ui.small("При запуске и каждые 6 часов. Крестик оставляет Pepsa в трее. Для установки выбери «Выход» и запусти Pepsa снова.");
        if self.ready.is_some(){
            if ui.button("Отложить до следующего запуска").clicked(){
                self.ready=None;self.note="Установка отложена".into();
                self.next=Some(Instant::now()+Duration::from_secs(365*86400));
            }
        }else if ui.add_enabled(self.rx.is_none(),egui::Button::new("Проверить и скачать")).clicked(){self.start(false);}
        let n=self.progress.load(ProgressOrder::Relaxed);
        if self.rx.is_some() && n>0 {
            ui.add(egui::ProgressBar::new((n-1) as f32/100.0).text(format!("Загрузка {}%",n-1)));
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }else if !self.note.is_empty(){
            ui.label(&self.note);
            if !*disabled && self.rx.is_none() && self.ready.is_none() && self.note!="Установка отложена" {
                if let Some(t)=self.next{
                    let seconds=t.saturating_duration_since(Instant::now()).as_secs();
                    ui.small(format!("Следующая проверка через {} мин {:02} сек",seconds/60,seconds%60));
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
            }
        }
        changed
    }
    pub fn finish(&mut self){
        if !std::thread::panicking(){if let Ok(exe)=std::env::current_exe(){acknowledge(&exe);}}else{return}
        self.receive();
        let Some(p)=self.ready.take() else{return};
        let result=std::env::current_exe().map_err(|_|"Неизвестная папка приложения").and_then(|exe|{
            let backup=install(&exe,&p)?;
            arm(&exe,&backup,&p).map_err(|_|"Обновление установлено без контроля запуска")?;
            Ok(backup)
        });
        if let Err(e)=result {
            use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW,MB_ICONWARNING,MB_OK};
            let msg:Vec<u16>=format!("Обновление не установлено. {e}\0").encode_utf16().collect();
            // SAFETY: the UTF-16 text and caption are terminated and valid for this call.
            unsafe{MessageBoxW(std::ptr::null_mut(),msg.as_ptr(),windows_sys::core::w!("Pepsa"),MB_OK|MB_ICONWARNING);}
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[tokio::test]
    async fn interrupted_range(){
        use std::io::Read;
        assert!(mirror_url("http://server.test").is_none());
        assert!(mirror_url("https://a:b@server.test").is_none());
        assert_eq!(mirror_url("https://server.test/luma/").unwrap(),"https://server.test/luma");
        let socket=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url=format!("http://{}/",socket.local_addr().unwrap());
        let job=std::thread::spawn(move||{
            for i in 0..2{
                let (mut stream,_)=socket.accept().unwrap();
                let mut buf=[0;4096];let n=stream.read(&mut buf).unwrap();
                if i==0{stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nabcd").unwrap();}
                else{
                    assert!(String::from_utf8_lossy(&buf[..n]).to_lowercase().contains("range: bytes=4-"));
                    stream.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 4-7/8\r\nContent-Length: 4\r\nConnection: close\r\n\r\nefgh").unwrap();
                }
            }
        });
        let c=reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(3)).build().unwrap();
        assert_eq!(resume(&c,&url,8,&Progress::default()).await.unwrap(),b"abcdefgh");
        job.join().unwrap();
    }
    fn mock(reply:String)->String{
        use std::io::Read;
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url=format!("http://{}/",listener.local_addr().unwrap());
        std::thread::spawn(move||{
            let (mut stream,_)=listener.accept().unwrap();
            let mut buf=[0;4096];let _=stream.read(&mut buf).unwrap();
            stream.write_all(reply.as_bytes()).unwrap();
        });
        url
    }
    fn limited()->String{
        mock("HTTP/1.1 403 Forbidden\r\nX-RateLimit-Remaining: 0\r\nRetry-After: 65\r\nContent-Length: 0\r\n\r\n".into())
    }
    #[tokio::test]
    async fn fallback_and_rate_limit(){
        let c=reqwest::Client::builder().no_proxy().build().unwrap();
        let bad=||mock("HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\n\r\n".into());
        let err=lookup(&c,&bad(),&limited(),"1.5.0").await.err().unwrap();
        assert_eq!(err.retry,70);
        assert!(err.message.contains("503") && err.message.contains("403"));
        let mut h=reqwest::header::HeaderMap::new();
        h.insert("x-ratelimit-remaining","0".parse().unwrap());
        h.insert("x-ratelimit-reset","1798327719".parse().unwrap());
        assert_eq!(http_error("API",403,&h,1798326248).retry,1476);
        let body=r#"{"draft":false,"prerelease":false,"tag_name":"v1.5.0","assets":[]}"#;
        let api=mock(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",body.len()));
        assert!(lookup(&c,&bad(),&api,"1.5.0").await.unwrap().is_none());
    }
    #[tokio::test]
    #[ignore]
    async fn pages_with_exhausted_api(){
        let api=limited();
        let c=reqwest::Client::builder().no_proxy().build().unwrap();
        let err=source(&c,&api,"API","1.2.2").await.err().unwrap();
        assert!(err.message.contains("403"));
        let progress=Progress::default();
        let p=check_using("1.2.2",progress.clone(),&api).await.unwrap().unwrap();
        assert_eq!(progress.load(ProgressOrder::Relaxed),101);
        println!("HTTP 403 simulated. Pages download verified: {} bytes, version {}, Ed25519 OK, {}",p.data.len(),p.version,p.digest);
    }
    fn release()->Release{
        Release{draft:false,prerelease:false,tag_name:"v1.10.0".into(),assets:vec![Asset{
            name:"LumaLAN-1.10.0-windows-x64.exe".into(),state:"uploaded".into(),size:1200,
            browser_download_url:format!("{ROOT}/v1.10.0/LumaLAN-1.10.0-windows-x64.exe"),digest:Some(hash(b"test"))
        }]}
    }
    #[test]
    fn signatures_bind_content_and_version(){
        use ring::signature::KeyPair;
        let key=crate::policy::device_key(&[42;32]);let public=crate::policy::hex(key.public_key().as_ref());
        let signed=key.sign(format!("LumaLAN-1.5.0-windows-x64.exe\n{}",hash(b"payload")).as_bytes());
        assert!(verify_update(&public,"1.5.0",b"payload",signed.as_ref()).is_ok());
        assert!(verify_update(&public,"1.5.1",b"payload",signed.as_ref()).is_err());
        assert!(verify_update(&public,"1.5.0",b"altered",signed.as_ref()).is_err());
        assert!(verify_update("","1.5.0",b"payload",signed.as_ref()).is_err());
    }
    #[test]
    #[ignore]
    fn verify_release_fixture(){
        let key=std::env::var("TEST_SIGNING_PUBLIC").unwrap();
        let data=fs::read("scan/Pepsa.exe").unwrap();
        let signature=fs::read("smoke.sig").unwrap();
        verify_update(&key,VERSION,&data,&signature).unwrap();
        assert!(verify_update(&key,"99.0.0",&data,&signature).is_err());
    }
    #[test]
    fn stable_versions_only(){
        assert!(select(release(),"1.9.9").unwrap().is_some());
        assert!(select(release(),"1.10.0").unwrap().is_none());
        assert!(select(release(),"2.0.0").unwrap().is_none());
        let mut r=release();r.prerelease=true;assert!(select(r,"1.0.0").unwrap().is_none());
        assert!(version("2.0.0-beta").is_none());
    }
    #[test]
    fn reject_untrusted_assets(){
        let mut r=release();r.assets[0].digest=None;assert!(select(r,"1.9.9").is_err());
        let mut r=release();r.assets[0].browser_download_url.push_str("?override");assert!(select(r,"1.9.9").is_err());
        assert!(!trusted(&reqwest::Url::parse("https://github.com.invalid/").unwrap()));
        assert!(!trusted(&reqwest::Url::parse("http://github.com").unwrap()));
        assert!(validate(b"not an executable",&hash(b"not an executable")).is_err());
    }
    #[test]
    fn staged_update_and_backup(){
        let dir=std::env::temp_dir().join(device::code());
        fs::create_dir(&dir).unwrap();
        let exe=dir.join("LumaLAN.exe");
        fs::write(&exe,b"previous").unwrap();
        let data=fs::read(std::env::current_exe().unwrap()).unwrap();
        let mut package=Package{previous:vec![],version:"9.0.0".into(),digest:hash(b"wrong"),data};
        assert!(install(&exe,&package).is_err());
        assert_eq!(fs::read(&exe).unwrap(),b"previous");
        package.digest=hash(&package.data);
        assert!(swap_checked(&exe,&package,|_|false).is_err());
        assert_eq!(fs::read(&exe).unwrap(),b"previous");
        let old=install(&exe,&package).unwrap();
        assert_eq!(fs::read(&old).unwrap(),b"previous");
        assert_eq!(fs::read(&exe).unwrap(),package.data);
        fs::remove_file(exe).unwrap();fs::remove_file(old).unwrap();fs::remove_dir(dir).unwrap();
    }
    #[test]
    #[ignore]
    fn running_image_swap(){
        // CI runs this single test in a disposable copy of the test executable.
        assert_eq!(std::env::var("LUMA_SWAP_TEST").as_deref(),Ok("disposable"));
        let exe=std::env::current_exe().unwrap();
        assert_eq!(exe.file_name().unwrap(),"swap-test.exe");
        let data=fs::read(&exe).unwrap();
        let p=Package{previous:vec![],version:"9.0.0".into(),digest:hash(&data),data};
        let backup=install(&exe,&p).unwrap();
        assert_eq!(hash(&fs::read(backup).unwrap()),p.digest);
        assert_eq!(hash(&fs::read(exe).unwrap()),p.digest);
    }
    #[tokio::test]
    #[ignore]
    async fn live_release_download(){
        let p=check("1.2.1",Progress::default()).await.unwrap().unwrap();
        assert_eq!(p.version,VERSION);
        println!("{} {}",p.version,p.digest);
    }
}
