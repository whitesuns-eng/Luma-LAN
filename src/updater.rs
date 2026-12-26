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
struct Package { version:String, data:Vec<u8>, digest:String }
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
    if a.browser_download_url!=format!("{ROOT}/v{v}/{name}") || a.state!="uploaded" || !(1024..=MAX).contains(&a.size) {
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
async fn fetch(client:&reqwest::Client,url:&str,limit:usize)->ResultT<Vec<u8>>{
    let mut r=client.get(url).send().await.map_err(|_|"Нет соединения с GitHub")?;
    if r.status()!=reqwest::StatusCode::OK {return Err("GitHub временно недоступен")}
    if r.content_length().is_some_and(|n|n>limit as u64){return Err("Слишком большой ответ")}
    let mut bytes=Vec::new();
    while let Some(c)=r.chunk().await.map_err(|_|"Загрузка прервана")?{
        if c.len()>limit-bytes.len(){return Err("Превышен размер файла")}
        bytes.extend_from_slice(&c);
    }
    Ok(bytes)
}
fn client()->ResultT<reqwest::Client>{
    reqwest::Client::builder().https_only(true).user_agent(concat!("LumaLAN/",env!("CARGO_PKG_VERSION")))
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
async fn check(current:&str)->ResultT<Option<Package>>{
    let client=client()?;
    let meta=fetch(&client,API,1024*1024).await?;
    let release=serde_json::from_slice(&meta).map_err(|_|"Неверный ответ GitHub")?;
    let Some((version,a))=select(release,current)? else{return Ok(None)};
    let digest=a.digest.ok_or("Нет SHA-256")?;
    let data=fetch(&client,&a.browser_download_url,a.size).await?;
    if data.len()!=a.size{return Err("Неполная загрузка")}
    validate(&data,&digest)?;
    let public=option_env!("LUMA_SIGNING_PUBLIC_KEY").unwrap_or("");
    if public.is_empty(){return Err("Для этой сборки нет ключа издателя. Автоустановка отключена")}
    let signature=fetch(&client,&format!("{}.sig",a.browser_download_url),64).await?;
    verify_update(public,&version,&data,&signature)?;
    Ok(Some(Package{version,data,digest}))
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
        Ok(())
    })();
    if result.is_err(){let _=fs::remove_file(&staging);}
    result.map(|_|backup)
}

#[derive(Default)]
pub struct Updater{
    next:Option<Instant>,
    rx:Option<mpsc::Receiver<ResultT<Option<Package>>>>,
    ready:Option<Package>,
    note:String,
}
impl Updater{
    fn start(&mut self){
        if self.rx.is_some(){return}
        let (tx,rx)=mpsc::channel();
        self.rx=Some(rx);
        self.next=Some(Instant::now()+Duration::from_secs(6*3600));
        self.note="Проверяю GitHub Releases…".into();
        std::thread::spawn(move||{
            let result=tokio::runtime::Builder::new_current_thread().enable_all().build()
                .map_err(|_|"Ошибка запуска проверки").and_then(|rt|rt.block_on(check(VERSION)));
            let _=tx.send(result);
        });
    }
    fn receive(&mut self){
        let Some(rx)=&self.rx else{return};
        let res=match rx.try_recv(){
            Ok(v)=>v,
            Err(mpsc::TryRecvError::Empty)=>return,
            Err(_)=>Err("Проверка прервана"),
        };
        self.rx=None;
        match res{
            Ok(Some(p))=>{
                self.note=format!("Версия {} проверена. Установится при выходе через трей.",p.version);
                self.ready=Some(p);
            }
            Ok(None)=>self.note="Установлена актуальная версия".into(),
            Err(e)=>{self.note=e.into();self.next=Some(Instant::now()+Duration::from_secs(1800));}
        }
    }
    pub fn tick(&mut self,disabled:bool){
        self.receive();
        if !disabled && self.ready.is_none() && self.next.is_none_or(|t|t<=Instant::now()){self.start();}
    }
    pub fn ui(&mut self,ui:&mut egui::Ui,disabled:&mut bool)->bool{
        ui.strong("Обновления");
        let mut enabled=!*disabled;
        let changed=ui.checkbox(&mut enabled,"Автообновление через GitHub").changed();
        if changed{
            *disabled=!enabled;
            self.ready=None;self.rx=None;self.note.clear();self.next=None;
        }
        ui.small("При запуске и каждые 6 часов. Крестик оставляет Luma в трее. Для установки выбери «Выход» и запусти Luma снова.");
        if self.ready.is_some(){
            if ui.button("Отложить до следующего запуска").clicked(){
                self.ready=None;self.note="Установка отложена".into();
                self.next=Some(Instant::now()+Duration::from_secs(365*86400));
            }
        }else if ui.add_enabled(self.rx.is_none(),egui::Button::new("Проверить и скачать")).clicked(){self.start();}
        if !self.note.is_empty(){ui.label(&self.note);}
        changed
    }
    pub fn finish(&mut self){
        self.receive();
        let Some(p)=self.ready.take() else{return};
        let result=std::env::current_exe().map_err(|_|"Неизвестная папка приложения").and_then(|exe|install(&exe,&p));
        if let Err(e)=result {
            use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW,MB_ICONWARNING,MB_OK};
            let msg:Vec<u16>=format!("Обновление не установлено. {e}\0").encode_utf16().collect();
            // SAFETY: the UTF-16 text and caption are terminated and valid for this call.
            unsafe{MessageBoxW(std::ptr::null_mut(),msg.as_ptr(),windows_sys::core::w!("Luma LAN"),MB_OK|MB_ICONWARNING);}
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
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
        let data=fs::read("scan/LumaLAN.exe").unwrap();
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
        let mut r=release();r.assets[0].digest=None;assert!(select(r,VERSION).is_err());
        let mut r=release();r.assets[0].browser_download_url.push_str("?override");assert!(select(r,VERSION).is_err());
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
        let mut package=Package{version:"9.0.0".into(),digest:hash(b"wrong"),data};
        assert!(install(&exe,&package).is_err());
        assert_eq!(fs::read(&exe).unwrap(),b"previous");
        package.digest=hash(&package.data);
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
        let p=Package{version:"9.0.0".into(),digest:hash(&data),data};
        let backup=install(&exe,&p).unwrap();
        assert_eq!(hash(&fs::read(backup).unwrap()),p.digest);
        assert_eq!(hash(&fs::read(exe).unwrap()),p.digest);
    }
    #[tokio::test]
    #[ignore]
    async fn live_release_download(){
        let p=check("1.2.1").await.unwrap().unwrap();
        assert_eq!(p.version,VERSION);
        println!("{} {}",p.version,p.digest);
    }
}
