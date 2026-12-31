use super::*;
use crate::policy::{self,Op,Request};
use base64::{Engine,engine::general_purpose::URL_SAFE_NO_PAD as B64};
#[derive(Default)]
pub(super) struct Panel{
    pub invite:String, issued:Option<(String,String)>, custom:BTreeMap<String,String>,
    last:BTreeMap<String,BTreeMap<u8,String>>,
    key:String, rev:Option<u64>,ports:String,approve:bool,isolate:bool,
    confirm:Option<Op>,message:String,
}
pub(super) fn fingerprint(room:&Room)->String{policy::hex(&policy::public(&policy::device_seed(&room.identity)))}
fn link(r:&Room)->String{
    let data=serde_json::to_vec(&(&r.name,&r.relays,&r.directory_id)).unwrap();
    format!("pepsa://join/{}",B64.encode(data))
}
pub(super) fn import(input:&str,room:&mut Room)->Result<(),()>{
    if input.len()>2048{return Err(())}
    let raw=input.trim().strip_prefix("pepsa://join/").or_else(||input.trim().strip_prefix("lumalan://join/")).ok_or(())?;
    let (encoded,code)=raw.split_once('#').unwrap_or((raw,""));
    if !code.is_empty() && (code.len()!=64||!code.bytes().all(|x|x.is_ascii_hexdigit())){return Err(())}
    let data=B64.decode(encoded).map_err(|_|())?;
    let (name,urls,id):(String,String,String)=serde_json::from_slice(&data).map_err(|_|())?;
    if !(3..=40).contains(&name.trim().chars().count())||name.chars().any(char::is_control){return Err(())}
    check_servers(&urls,&id).map_err(|_|())?;
    room.ticket=code.into();room.name=name;room.relays=urls;room.directory_id=id;room.host=false;room.password.clear();Ok(())
}
pub(super) fn observe(p:&mut Panel,r:&mut Room,s:&Status)->bool{
    let prev=p.last.entry(r.identity.clone()).or_default();
    let live:BTreeMap<u8,String>=s.peers.iter().filter(|(id,peer)|peer.ready&&(peer.gap<4||s.recovering.get(*id).is_some_and(|t|t.elapsed().as_secs()<8)))
        .map(|(&id,peer)|(id,format!("{} · .{} · {}",peer.name,id,s.devices.get(&id).and_then(|x|x.get(..12)).unwrap_or("")))).collect();
    let mut dirty=false;
    let now=policy::now();
    for (&id,name) in &live{
        if let Some(key)=s.devices.get(&id){
            if r.seen.get(key).is_none_or(|(_,t)|now.saturating_sub(*t)>=60){
                r.seen.insert(key.clone(),(name.clone(),now));dirty=true;
            }
        }
    }
    if *prev==live{return dirty}
    let t=policy::now();
    for (id,name) in prev.iter(){if live.get(id)!=Some(name){r.events.push(format!("{t}  − {name}"));}}
    for (id,name) in &live{if prev.get(id)!=Some(name){if s.notify{tray::message(&format!("{} · подключился {}",r.name,name));}r.events.push(format!("{t}  + {name}"));}}
    let n=r.events.len().saturating_sub(150);r.events.drain(..n);*prev=live;true
}
fn qr(ui:&mut egui::Ui,text:&str){
    use qrcodegen::{QrCode,QrCodeEcc};
    let Ok(code)=QrCode::encode_text(text,QrCodeEcc::Medium) else{ui.label("Слишком длинная ссылка");return};
    let scale=(ui.available_width().min(300.)/(code.size()+8)as f32).floor().max(1.);
    let (rect,_)=ui.allocate_exact_size(egui::Vec2::splat(scale*(code.size()+8)as f32),egui::Sense::hover());
    ui.painter().rect_filled(rect,0.,C::WHITE);
    for y in 0..code.size(){for x in 0..code.size(){
        if code.get_module(x,y){ui.painter().rect_filled(egui::Rect::from_min_size(rect.min+egui::vec2((x+4)as f32,(y+4)as f32)*scale,egui::Vec2::splat(scale)),0.,C::BLACK);}
    }}
}
pub(super) fn controls(ui:&mut egui::Ui,p:&mut Panel,r:&mut Room,s:&Status,net:&Network,dirty:&mut bool){
    let me=fingerprint(r);let rules=&s.policy;
    if p.key!=me||p.rev!=Some(rules.rev){
        if p.key!=me{p.issued=None;} p.custom.clear();
        p.key=me.clone();p.rev=Some(rules.rev);p.confirm=None;p.message.clear();
        p.approve=rules.approval;p.isolate=rules.isolated;
        p.ports=rules.ports.iter().map(u16::to_string).collect::<Vec<_>>().join(", ");
    }
    let owner=me==rules.owner;
    let manager=rules.manager(&me);
    let mut op=None;
    ui.collapsing("Управление сетью и безопасность",|ui|{
        ui.label(if owner{"Владелец"}else if manager{"Администратор"}else{"Участник"});
        if ui.button("Копировать мой отпечаток").clicked(){ui.ctx().copy_text(me.clone());}
        if !s.blocked.is_empty(){ui.label(&s.blocked);}
        ui.collapsing("Приглашение · ссылка и QR",|ui|{
            let url=link(r);
            ui.small("Пароля в ссылке нет. Вставь её через «Войти в сеть» и передай пароль отдельно.");
            if ui.button("Копировать ссылку").clicked(){ui.ctx().copy_text(url.clone());}
            qr(ui,&url);
            if owner && rules.approval {
                ui.label("Одноразовый пропуск · одобряет одно устройство");
                for (title,ttl) in [("На 15 минут",900),("На 24 часа",86400)]{
                    if ui.button(title).clicked(){
                        let secret=format!("{}{}",device::code(),&device::code()[..16]);
                        let key=policy::ticket(&secret);
                        p.issued=Some((key.clone(),secret));op=Some(Op::Issue(key,policy::now()+ttl));
                    }
                }
                if let Some((key,secret))=&p.issued{
                    if rules.tickets.get(key).is_some_and(|t|*t>policy::now()){
                        let once=format!("{url}#{secret}");
                        if ui.button("Копировать одноразовую ссылку").clicked(){ui.ctx().copy_text(once.clone());}
                        qr(ui,&once);
                    }
                }
            }else if owner{ui.small("Включи подтверждение устройств для одноразовых приглашений.");}
        });
        if owner{
            ui.checkbox(&mut p.approve,"Подтверждать новые устройства");
            ui.checkbox(&mut p.isolate,"Изолировать обычных участников друг от друга");
            ui.label("Входящие TCP и UDP · порты через запятую");
            ui.text_edit_singleline(&mut p.ports);
            ui.small("Пусто — без фильтра. Список действует на всех, включая владельца. Ответы на исходящие подключения разрешены 120 с.");
            if ui.button("Применить правила").clicked(){
                if let Some(ports)=policy::parse_ports(&p.ports){op=Some(Op::Rules(p.approve,p.isolate,ports));}
                else{p.message="До 128 портов в диапазоне 1–65535".into();}
            }
        }
        ui.small(format!("Фильтр · отклонено пакетов {}",s.filtered));
        if manager{
            for (id,name) in &s.pending{
                ui.group(|ui|{
                    ui.label(format!("Запрос · {name}"));ui.monospace(id);
                    if ui.button("Одобрить устройство").clicked(){op=Some(Op::Approve(id.clone()));}
                    if ui.button("Заблокировать").clicked(){op=Some(Op::Ban(id.clone()));}
                });
            }
        }
        for (&slot,id) in &s.devices{
            if id==&me {continue}
            let name=s.roster.iter().find(|x|x.0==slot).map(|x|x.1.as_str()).unwrap_or("Участник");
            let role=if id==&rules.owner{"владелец"}else if rules.manager(id){"админ"}else{"участник"};
            ui.push_id(id,|ui|{
                ui.collapsing(format!("{name} · .{slot} · {role}"),|ui|{
                    ui.monospace(id);
                    if ui.button("Копировать отпечаток").clicked(){ui.ctx().copy_text(id.clone());}
                    if owner{
                        let bits=rules.rights.get(id).copied().unwrap_or_default();
                        for (mask,label) in [(1,"Отправка файлов"),(2,"Ретрансляция")]{
                            let mut yes=bits&mask!=0;
                            if ui.checkbox(&mut yes,label).changed(){op=Some(Op::Rights(id.clone(),bits^mask));}
                        }
                        let custom=p.custom.entry(id.clone()).or_insert_with(||rules.access.get(id).into_iter().flatten().map(u16::to_string).collect::<Vec<_>>().join(","));
                        ui.small("Входящие порты от участника вместо общих · пусто для сброса");
                        ui.text_edit_singleline(custom);
                        if ui.button("Назначить порты").clicked(){
                            if let Some(ports)=policy::parse_ports(custom).filter(|s|s.len()<=32){op=Some(Op::Access(id.clone(),ports));}
                            else{p.message="Укажи до 32 портов через запятую".into();}
                        }
                    }
                    let alias=r.aliases.entry(id.clone()).or_default();
                    *dirty|=ui.add(egui::TextEdit::singleline(alias).hint_text("Личное имя").char_limit(24)).changed();
                    ui.horizontal_wrapped(|ui|{
                        if manager && id!=&rules.owner && (owner||!rules.manager(id)){
                            if ui.button("Исключить на 60 с").clicked(){op=Some(Op::Kick(id.clone()));}
                            if ui.button("Бан").clicked(){op=Some(Op::Ban(id.clone()));}
                        }
                        if owner{
                            if ui.button(if rules.manager(id){"Снять админа"}else{"Назначить админом"}).clicked(){op=Some(Op::Admin(id.clone()));}
                            if ui.button("Передать владение").clicked(){op=Some(Op::Transfer(id.clone()));}
                        }
                    });
                });
            });
        }
        if manager{
            for (id,name) in &rules.banned{
                if ui.button(format!("Снять бан · {name} · {}",id.get(..12).unwrap_or(""))).clicked(){op=Some(Op::Restore(id.clone()));}
            }
        }
        if let Some(action)=op{p.confirm=Some(action);p.message.clear();}
        if let Some(action)=p.confirm.clone(){
            let description=match &action{
                Op::Rights(..)=>"Изменить права",Op::Issue(..)=>"Создать пропуск",Op::Redeem(_)=>"Использовать",Op::Access(..)=>"Изменить порты",
                Op::Ban(_)=>"Заблокировать",Op::Approve(_)=>"Одобрить",Op::Transfer(_)=>"Передать права владельца",
                Op::Admin(_)=>"Изменить роль",Op::Restore(_)=>"Разблокировать",Op::Kick(_)=>"Исключить",Op::Rules(..)=>"Применить фильтр и правила входа",
            };
            let target=match &action{Op::Rights(t,_)|Op::Access(t,_)=>t.as_str(),Op::Issue(..)|Op::Redeem(_)|Op::Rules(..)=>"",Op::Ban(t)|Op::Approve(t)|Op::Transfer(t)|Op::Admin(t)|Op::Restore(t)|Op::Kick(t)=>t.as_str()};
            ui.label(format!("{description} {}?",target.get(..12).unwrap_or("")));
            ui.horizontal(|ui|{
                if ui.button("Подтвердить").clicked(){
                    net.view.lock().unwrap().command=Some(Request{rev:rules.rev,op:action});
                    p.confirm=None;p.message="Отправлено координатору".into();
                }
                if ui.button("Отмена").clicked(){p.confirm=None;}
            });
        }
        if !p.message.is_empty(){ui.small(&p.message);}
        if manager{ui.collapsing("Журнал администраторов · Unix",|ui|{
            for record in rules.audit.iter().rev(){ui.small(record);}
        });}
        ui.collapsing("Офлайн · последнее соединение",|ui|{
            for (key,(name,t)) in &r.seen{
                if !s.devices.iter().any(|(id,k)|k==key&&s.peers.get(id).is_some_and(|p|p.ready&&p.gap<4)){
                    ui.label(format!("{name} · {} мин назад",policy::now().saturating_sub(*t)/60));
                }
            }
        });
        ui.collapsing("История подключений · последние 150",|ui|{
            ui.small("Время Unix · вход (+) и выход (−)");
            for e in r.events.iter().rev(){ui.small(e);}
            if ui.button("Очистить историю").clicked(){r.events.clear();*dirty=true;}
        });
    });
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn invite_omits_password(){
        let a=Room{name:"Сеть".into(),password:"pass".into(),..Default::default()};
        let mut b=Room::default();import(&link(&a),&mut b).unwrap();assert_eq!(a.name,b.name);assert!(b.password.is_empty());
        let code="a".repeat(64);import(&format!("{}#{code}",link(&a)),&mut b).unwrap();assert_eq!(b.ticket,code);
    }
}
