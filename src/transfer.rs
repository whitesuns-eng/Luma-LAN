//! File offers travel only on the already authenticated peer QUIC connection.
use super::*;
use tokio::sync::oneshot;
const MAX_FILE:u64=128*1024*1024;
#[derive(Default)]
pub(super) struct Files{
    pub(super) links:BTreeMap<Lane,Connection>,
    pub(super) inbox:Option<(String,oneshot::Sender<bool>)>,
    last:BTreeMap<u8,Instant>,
    sending:bool,
    receiving:bool,
    pub(super) note:String,
}
type Shared=Arc<Mutex<Files>>;
#[derive(Serialize,Deserialize)]
struct Offer{name:String,len:u64}
fn allowed(v:&Status,id:u8)->bool{
    let Some(who)=v.devices.get(&id)else{return false};
    let Some(me)=v.devices.get(&v.my)else{return false};
    v.blocked.is_empty() && v.policy.permits(me) && v.policy.permits(who)
        && (!v.policy.isolated || v.policy.manager(me)||v.policy.manager(who))
}
fn current(r:&Router,id:u8,i:usize,c:&Connection)->bool{
    r.board.lock().unwrap().directory.get(&id).and_then(|e|e.1.get(&i))==Some(&c.remote_id())
}
pub(super) async fn receive_loop(c:Connection,r:Router,id:u8,i:usize){
    while let Ok((mut tx,mut rx))=c.accept_bi().await{
        if !current(&r,id,i,&c){break}
        let authorized={
            let v=r.view.lock().unwrap();
            allowed(&v,id)&&v.devices.get(&id).is_some_and(|k|v.policy.can(k,1))
        };
        if !authorized{continue}
        {
            let mut f=r.files.lock().unwrap();
            if f.receiving||f.last.get(&id).is_some_and(|t|t.elapsed().as_secs()<10){continue}
            f.last.insert(id,Instant::now());
        }
        let offer=timeout(Duration::from_secs(5),async{
            let mut n=[0;2];rx.read_exact(&mut n).await.ok()?;
            let n=u16::from_be_bytes(n) as usize;if n>1024{return None}
            let mut buf=vec![0;n];rx.read_exact(&mut buf).await.ok()?;
            serde_json::from_slice::<Offer>(&buf).ok()
        }).await.ok().flatten();
        let Some(offer)=offer else{continue};
        if offer.len>MAX_FILE||offer.name.len()>512||offer.name.chars().any(|ch|ch.is_control()||matches!(ch,'/'|'\\'|'\u{202e}')){continue}
        let (yes,answer)=oneshot::channel();
        {
            let mut f=r.files.lock().unwrap();
            if f.receiving || f.inbox.is_some(){continue}
            f.receiving=true;f.inbox=Some((format!("От .{id} · {} · {} Б",offer.name,offer.len),yes));
        }
        crate::tray::message("Входящий файл · открой «Дополнительно»");
        let ok=matches!(timeout(Duration::from_secs(60),answer).await,Ok(Ok(true)));
        {let mut f=r.files.lock().unwrap();f.inbox=None;f.receiving=ok;}
        if !ok{continue}
        let result=timeout(Duration::from_secs(360),async{
            if !current(&r,id,i,&c){return Err("Устройство отключено".into())}
            tx.write_all(b"Y").await?;
            let bytes=rx.read_to_end(offer.len as usize+32).await?;
            r.view.lock().unwrap().traffic.record(false,bytes.len(),32);
            if bytes.len()!=offer.len as usize+32 || blake3::hash(&bytes[32..]).as_bytes()[..]!=bytes[..32]{return Err("Файл повреждён".into())}
            if !current(&r,id,i,&c){return Err("Устройство изменилось".into())}
            {
                let v=r.view.lock().unwrap();
                if !allowed(&v,id)||!v.devices.get(&id).is_some_and(|k|v.policy.can(k,1)){return Err("Права изменились".into())}
            }
            #[cfg(not(test))]
            let folder=crate::profile::file()?.with_file_name("Received");
            #[cfg(test)]
            let folder=std::env::temp_dir().join("LumaTestReceived");
            tokio::fs::create_dir_all(&folder).await?;
            let path=folder.join(format!("{}.bin",crate::device::code()));
            let mut out=tokio::fs::OpenOptions::new().create_new(true).write(true).open(&path).await?;
            tokio::io::AsyncWriteExt::write_all(&mut out,&bytes[32..]).await?;
            out.sync_all().await?;
            let _=tx.write_all(b"K").await;let _=tx.finish();
            Ok::<_,Box<dyn std::error::Error+Send+Sync>>(path)
        }).await;
        let mut f=r.files.lock().unwrap();f.receiving=false;
        f.note=match result{Ok(Ok(p))=>format!("Сохранено: {}",p.display()),_=>"Получение прервано".into()};
    }
}
pub(super) async fn send_file(c:Connection,path:PathBuf,view:View)->Res<()>{
    let meta=tokio::fs::metadata(&path).await?;
    if !meta.is_file()||meta.len()>MAX_FILE{return Err("Нужен файл до 128 МиБ".into())}
    let name=path.file_name().ok_or("Нет имени")?.to_string_lossy().to_string();
    let mut data=Vec::new();
    use tokio::io::AsyncReadExt;
    tokio::fs::File::open(path).await?.take(MAX_FILE+1).read_to_end(&mut data).await?;
    if data.len()>MAX_FILE as usize{return Err("Файл слишком большой".into())}
    let offer=serde_json::to_vec(&Offer{name,len:data.len()as u64})?;
    let(mut tx,mut rx)=c.open_bi().await?;
    tx.write_all(&(offer.len()as u16).to_be_bytes()).await?;tx.write_all(&offer).await?;
    let mut result=[0];rx.read_exact(&mut result).await?;
    if result!=*b"Y"{return Err("Отклонено".into())}
    tx.write_all(blake3::hash(&data).as_bytes()).await?;
    for chunk in data.chunks(32768){tx.write_all(chunk).await?;view.lock().unwrap().traffic.record(true,chunk.len(),0);sleep(Duration::from_millis(4)).await;}
    tx.finish()?;rx.read_exact(&mut result).await?;
    if result!=*b"K"{return Err("Не подтверждено".into())}Ok(())
}
impl Network{
    pub(crate) fn file_ui(&self,ui:&mut egui::Ui,id:u8,path:&mut String){
        ui.collapsing("Передача файлов · до 128 МиБ",|ui|{
            let mut f=self.files.lock().unwrap();
            if let Some((info,_))=&f.inbox{
                ui.label(info);
                ui.small("Только от доверенных людей. Файл сохранится в LocalAppData/LumaLAN/Received с расширением .bin.");
                let ok=ui.button("Принять").clicked();
                if ok||ui.button("Отклонить").clicked(){if let Some((_,tx))=f.inbox.take(){let _=tx.send(ok);}}
            }
            if !f.note.is_empty(){ui.label(&f.note);if ui.button("Копировать результат").clicked(){ui.ctx().copy_text(f.note.clone());}}
            drop(f);
            let Some((lane,name))=self.board.lock().unwrap().selected.get(&id).copied().map(|lane|(lane,id)) else{ui.small("Выбери подключённого участника в диагностике.");return};
            let v=self.view.lock().unwrap();
            if !allowed(&v,id)||!v.devices.get(&v.my).is_some_and(|k|v.policy.can(k,1)){ui.label("Нет права отправки. Владелец может выдать его в управлении сетью.");return}
            let token=v.devices[&id].clone();drop(v);
            ui.add(egui::TextEdit::singleline(path).hint_text("Полный путь к локальному файлу"));
            let mut f=self.files.lock().unwrap();
            if ui.add_enabled(!f.sending,egui::Button::new(format!("Отправить .{name} · {}",token.get(..12).unwrap_or("")))).clicked(){
                let file=PathBuf::from(path.trim().trim_matches('"'));
                if !file.is_absolute()||!matches!(file.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_))){f.note="Укажи абсолютный путь на диске".into();return}
                let Some(c)=f.links.get(&(id,lane)).cloned()else{return};
                let shared=self.files.clone();drop(f);
                let valid=self.board.lock().unwrap().directory.get(&id).and_then(|e|e.1.get(&lane))==Some(&c.remote_id());
                if !valid||self.view.lock().unwrap().devices.get(&id)!=Some(&token){return}
                let Some(rt)=&self.rt else{return};
                {let mut f=shared.lock().unwrap();f.sending=true;f.note="Ожидание согласия или отправка…".into();}
                let view=self.view.clone();rt.spawn(async move{
                    let ok=matches!(timeout(Duration::from_secs(425),send_file(c,file,view)).await,Ok(Ok(())));
                    let mut f=shared.lock().unwrap();f.sending=false;
                    f.note=if ok{"Получатель подтвердил сохранение"}else{"Проверь путь, права и согласие получателя"}.into();
                });
            }
        });
    }
}
