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
    pub fps:Option<u32>, pub at:Instant, pub utc:u64, pub lanes:[Lane;4], pub active:Option<usize>,
    pub bytes:(u64,u64), pub saved:u64, pub copies:u64, pub local:u64,
}
impl Sample {
    pub fn new(at:Instant,bytes:(u64,u64))->Self{
        Self{fps:None,at,utc:policy::now(),lanes:[Lane::default();4],active:None,bytes,saved:0,copies:0,local:0}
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
    let mut out=String::from("unix_s,lane,rtt_ms,probe_loss_pct,jitter_ms,room_tx_bytes,room_rx_bytes,local_drops,fec_recovered,copies,fps\n");
    for r in data{
        let _=write!(out,"{},",r.utc);
        if let Some(l)=r.best(){
            let _=write!(out,"{},{},{:.2},{},",letter(r.active),l.ms,l.loss,l.jitter);
        }else{out.push_str("offline,,,,");}
        let _=writeln!(out,"{},{},{},{},{},{}",r.bytes.0,r.bytes.1,r.local,r.saved,r.copies,r.fps.map(|v|v.to_string()).unwrap_or_default());
    }
    out
}
fn letter(i:Option<usize>)->&'static str{i.and_then(|i|["A","B","C","D"].get(i).copied()).unwrap_or("—")}
#[derive(Default)]
pub struct Center{
    pub room:Option<usize>,pub peer:u8,
    metric:usize,tab:usize,range:u64,session:u64,token:String,
    test:Option<Instant>,finished:Option<Stats>,baseline:Option<Stats>,
    focus:Option<Instant>,notice:String,
}
impl Center{
    pub fn open(&mut self,room:usize,id:u8){
        if self.room!=Some(room)||self.peer!=id{*self=Self{room:Some(room),peer:id,range:300,..Default::default()};}
    }
    pub fn show(&mut self,ui:&mut egui::Ui,name:&str,s:&Status,dev:bool){
        ui.horizontal_wrapped(|ui|{
            ui.strong("ЦЕНТР СВЯЗИ");
            ui.colored_label(DIM, name);
        });
        if s.error||!s.blocked.is_empty(){ui.colored_label(RED,&s.note);return;}
        if s.history.peers.is_empty(){
            ui.label("Ждём участника. Замеры появятся после подключения друга.");
            ui.small(&s.note);
            return
        }
        let items=&s.history.peers;
        let display=|id:u8|s.peers.get(&id).map(|p|format!("{}  ·  .{id}",p.name)).unwrap_or_else(||format!(".{id}  ·  история"));
        if !items.contains_key(&self.peer){self.peer=*items.keys().next().unwrap();}
        let old=self.peer;
        egui::ComboBox::from_id_salt("pulse-peer").selected_text(display(self.peer)).show_ui(ui,|ui|{
            for &id in items.keys(){ui.selectable_value(&mut self.peer,id,display(id));}
        });
        if self.tab==1 {
            ui.small("Связи с этого ПК · выбери участника");
            let cols=(ui.available_width()/58.).floor().clamp(1.,8.) as usize;
            for group in items.keys().copied().collect::<Vec<_>>().chunks(cols){
                let (area,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),74.),egui::Sense::hover());
                let root=area.center_top()+egui::vec2(0.,10.);
                let painter=ui.painter();
                painter.text(root,egui::Align2::CENTER_CENTER,"Вы",egui::FontId::proportional(13.),ui.visuals().text_color());
                for (i,&id) in group.iter().enumerate(){
                    let node=egui::pos2(area.left()+area.width()*(i as f32+0.5)/group.len() as f32,area.bottom()-19.);
                    let live=items[&id].1.back().filter(|r|r.at.elapsed().as_secs()<3&&s.peers.contains_key(&id)&&!s.recovering.contains_key(&id)).and_then(|r|r.best());
                    let color=match live{Some(l) if l.relay=>C::from_rgb(50,139,220),Some(_)=>C::from_rgb(40,161,118),None=>DIM};
                    let rect=egui::Rect::from_center_size(node,egui::vec2(53.,32.));
                    painter.line_segment([root+egui::vec2(0.,9.),rect.center_top()],(if id==self.peer{2.5}else{1.},color));
                    painter.rect_filled(rect,4.,if self.peer==id{color}else{C::from_rgb(39,48,57)});
                    painter.text(node,egui::Align2::CENTER_CENTER,format!(".{id}"),egui::FontId::monospace(14.),C::WHITE);
                    if ui.interact(rect,ui.id().with(("map",id)),egui::Sense::click()).on_hover_text(display(id)).clicked(){self.peer=id;}
                }
            }
            ui.small("Зелёный — канал · синий — Relay · серый — нет данных");
        }
        let (token,records)=&items[&self.peer];
        if old!=self.peer||self.session!=s.session||self.token!=*token{
            self.token=token.clone();self.session=s.session;
            self.focus=None;self.test=None;self.finished=None;self.baseline=None;self.notice.clear();
        }
        let now=Instant::now();
        let data:Vec<_>=records.iter().copied().filter(|x|now.saturating_duration_since(x.at).as_secs()<self.range).collect();
        let fresh=records.back().is_some_and(|x|x.at.elapsed().as_secs()<3)&&s.peers.contains_key(&self.peer)&&!s.recovering.contains_key(&self.peer);
        ui.horizontal_wrapped(|ui|{
            for (i,t) in ["Обзор","Пути","События","Проверка"].iter().enumerate(){
                if ui.selectable_label(self.tab==i,*t).clicked(){self.tab=i;self.notice.clear();}
            }
        });
        ui.separator();
        if self.tab!=3{
            ui.horizontal_wrapped(|ui|{
                for (n,title) in [(60,"1 мин"),(300,"5 мин"),(900,"15 мин"),(3600,"1 час")]{
                    if ui.selectable_value(&mut self.range,n,title).changed(){self.focus=None;}
                }
            });
        }
        if !fresh{ui.colored_label(RED,"Нет свежих данных · показана история");}
        let z=stats(&data);
        let accent=if aero(ui){C::from_rgb(0,104,161)}else{RED};
        if let Some(start)=self.test{
            if start.elapsed()>=Duration::from_secs(30){
                let rows:Vec<_>=records.iter().copied().filter(|x|x.at>=start&&x.at.duration_since(start)<Duration::from_secs(30)).collect();
                self.finished=Some(stats(&rows));self.test=None;
            }
        }
        match self.tab{
            0=>{
                card(ui).show(ui,|ui|{
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui|{
                        let value=if z.count>=5{format!("{} / 100",z.score)}else{"— / 100".into()};
                        ui.label(R::new(value).monospace().strong().color(accent).size(22.));
                        ui.label(format!("{} замеров",data.len()));
                    });
                    if fresh{ui.label(insight(z));}
                    metrics(ui,z);
                });
                ui.horizontal_wrapped(|ui|{
                    for (i,title) in ["Пинг","Джиттер","Потери"].iter().enumerate(){ui.selectable_value(&mut self.metric,i,*title);}
                });
                chart(ui,&data,&mut self.focus,self.metric);
                if ui.button("Проверить связь за 30 с").clicked(){self.tab=3;if fresh&&self.test.is_none(){self.test=Some(now);self.finished=None;}}
                ui.collapsing("Как считается оценка",|ui|{
                    ui.label("От 100 вычитаются штрафы за P95 выше 55 мс, джиттер, потери контрольных пакетов и замеры без активного пути. Это ориентир, а не процент доставленных игровых пакетов.");
                    ui.label("P95 — задержка, которую не превысили 95% замеров. История остаётся в памяти до отключения комнаты.");
                });
            }
            1=>{
                if let Some(r)=data.last(){
                    ui.strong("Маршруты до игрока");
                    for (i,l) in r.lanes.iter().enumerate(){
                        let kind=if l.relay{"Relay"}else{"Канал"};
                        let label=if !l.live{"Нет ответа"}else if r.active==Some(i){"Основной"}else{"Резерв"};
                        card(ui).show(ui,|ui|{
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui|{
                                ui.label(R::new(format!("{}  {kind}",letter(Some(i)))).strong());
                                ui.colored_label(if l.live&&r.active==Some(i){accent}else{DIM},label);
                                if l.live{ui.strong(format!("{} мс",l.ms));}
                            });
                            if l.live{
                                ui.small(format!("Разброс {} мс   /   потери проб {:.1}%",l.jitter,l.loss));
                                if dev{
                                    ui.monospace(format!("Эхо {}   фрагмент {} Б",l.echo.map(|v|format!("{v} мс")).unwrap_or_else(||"—".into()),l.mtu));
                                }
                            }
                        });
                    }
                    if dev{
                        if let Some(order)=s.regions{ui.small(format!("Приоритет Relay · {}",order.map(|i|["euc1","use1","usw1","aps1"][i]).join(" → ")));}
                    }
                    ui.small("Каналы могут идти через один и тот же роутер. При полном обрыве интернета резерв тоже недоступен.");
                }
            }
            2=>{
                ui.strong("Изменения состояния · UTC");
                let mut events=Vec::new();
                for pair in data.windows(2){
                    let (a,b)=(pair[0],pair[1]);
                    if b.at.duration_since(a.at).as_secs()>2 {events.push((b,"Пробел в замерах".to_owned()));}
                    if let (Some(x),Some(y))=(a.fps,b.fps){
                        if b.at.duration_since(a.at).as_secs()<=2&&x.abs_diff(y)>=10.max(x/4){
                            events.push((b,format!("FPS {x} → {y} · {}",b.why())));
                        }
                    }
                    if a.active!=b.active{events.push((b,format!("Путь {} → {}",letter(a.active),letter(b.active))));}
                    if a.why()!=b.why(){events.push((b,b.why().to_owned()));}
                    if b.local>a.local{events.push((b,format!("Локальные потери +{}",b.local-a.local)));}
                }
                if events.is_empty(){ui.label("Изменений за выбранный период нет.");}
                for (row,msg) in events.iter().rev().take(100){
                    if ui.selectable_label(false,format!("{}   {msg}",iso(row.utc))).clicked(){
                        self.focus=Some(row.at);self.tab=0;
                    }
                }
                ui.small("Выбери событие, чтобы найти его на графике. Показаны последние 100 изменений с шагом около секунды.");
            }
            _=>{
                ui.strong("Перед игрой");
                for (ok,t) in [(s.my!=0,"Виртуальный адрес получен"),(!s.directory_down&&s.coordinator!=0,"Координатор отвечает"),(fresh,"Участник на связи"),(fresh&&data.last().is_some_and(|x|x.lanes.iter().filter(|l|l.live).count()>1),"Есть запасной путь")]{
                    ui.colored_label(if ok{C::from_rgb(15,117,73)}else{DIM},format!("{}  {t}",if ok{"ДА"}else{"—"}));
                }
                ui.label("За 30 секунд оценим доступные пути по текущим контрольным пакетам. Игровой сервер и скорость интернета отдельно не проверяются.");
                if let Some(t)=self.test{
                    let elapsed=t.elapsed().as_secs_f32();
                    ui.add(egui::ProgressBar::new((elapsed/30.).min(1.)).text(format!("{:.0} / 30 с",elapsed)));
                    if ui.button("Остановить").clicked(){self.test=None;}
                }else if ui.add_enabled(fresh,egui::Button::new("Начать проверку")).clicked(){
                    self.test=Some(now);self.finished=None;self.notice.clear();
                }
                if let Some(done)=self.finished{
                    card(ui).show(ui,|ui|{
                        if done.count+done.offline<27{ui.colored_label(RED,"Недостаточно замеров. Повтори проверку.");}
                        else{ui.strong(insight(done));}
                        metrics(ui,done);
                        if let Some(old)=self.baseline{
                            ui.separator();
                            ui.strong("Изменения к сохранённой проверке");
                            ui.label(format!("P95 {:+} мс  /  потери {:+.2} п.п.  /  оценка {:+}",done.p95 as i32-old.p95 as i32,done.loss-old.loss,done.score as i32-old.score as i32));
                        }
                        if done.count>=27&&ui.button("Запомнить для сравнения").clicked(){self.baseline=Some(done);}
                    });
                }
            }
        }
        if self.tab!=3&&!data.is_empty(){
            ui.separator();
            ui.small(format!("Трафик комнаты   ↑ {:.2}   ↓ {:.2} МиБ",z.sent as f64/1048576.,z.received as f64/1048576.));
            ui.small(format!("Для игрока · восстановлено FEC {}  /  копий {}",z.saved,z.copies));
            ui.horizontal_wrapped(|ui|{
                if ui.button("Копировать отчёт").clicked(){
                    ui.ctx().copy_text(format!("Luma LAN {} | UTC {}–{} | n={} | RTT median/P95/max={}/{}/{} ms | probe loss avg={:.2}% | jitter avg={:.1} ms | route changes={} | no path samples={} | room drops={} | FEC recovered={} | copies={}",updater::VERSION,iso(data[0].utc),iso(data.last().unwrap().utc),data.len(),z.median,z.p95,z.peak,z.loss,z.jitter,z.changes,z.offline,z.local,z.saved,z.copies));
                    self.notice="Отчёт скопирован без имён и IP".into();
                }
                if ui.button("Копировать CSV").clicked(){
                    ui.ctx().copy_text(csv(&data));self.notice="CSV скопирован".into();
                }
            });
        }
        if !self.notice.is_empty(){ui.small(&self.notice);}
    }
}
fn metrics(ui:&mut egui::Ui,z:Stats){
    if z.count==0{ui.label("Нет замеров с активным маршрутом");return}
    ui.horizontal_wrapped(|ui|{
        for (t,x) in [("Медиана",z.median),("P95",z.p95),("Пик",z.peak)]{
            ui.vertical(|ui|{ui.small(t);ui.label(R::new(format!("{x} мс")).strong().monospace().size(16.));});
            ui.add_space(5.);
        }
    });
    ui.small(format!("Потери проб {:.2}%  /  джиттер {:.1} мс",z.loss,z.jitter));
    ui.small(format!("Смен пути {}  /  без ответа {} замеров",z.changes,z.offline));
}
fn chart(ui:&mut egui::Ui,data:&[Sample],focus:&mut Option<Instant>,metric:usize){
    if data.is_empty(){return}
    let (area,res)=ui.allocate_exact_size(egui::vec2(ui.available_width(),106.),egui::Sense::click_and_drag());
    let p=ui.painter();
    p.rect_filled(area,6.,C::from_rgb(16,25,32));
    let rect=area.shrink(8.);
    let value=|l:Lane|match metric{1=>l.jitter as f32,2=>l.loss,_=>l.ms as f32};
    let ceiling=data.iter().filter_map(|x|x.best().map(value)).fold(match metric{1=>10.,2=>1.,_=>100.},f32::max);
    let left=data[0].at;
    let span=data.last().unwrap().at.duration_since(left).as_secs_f32().max(1.);
    let x=|t:Instant|rect.left()+rect.width()*t.saturating_duration_since(left).as_secs_f32()/span;
    for k in 1..4{p.hline(rect.x_range(),rect.top()+rect.height()*k as f32/4.,(1.,C::from_white_alpha(30)));}
    let mut prev:Option<(Instant,egui::Pos2)>=None;
    for row in data {
        let xpos=x(row.at);
        if let Some(l)=row.best(){
            let pt=egui::pos2(xpos,rect.bottom()-rect.height()*(value(l)/ceiling));
            let color=if l.loss>=3.||l.ms>=150{C::from_rgb(255,155,70)}else{C::from_rgb(87,223,199)};
            if let Some((t,last))=prev{
                if row.at.duration_since(t).as_secs()<3{p.line_segment([last,pt],(1.6,color));}
            }else{p.circle_filled(pt,2.,color);}
            prev=Some((row.at,pt));
        }else{p.vline(xpos,rect.y_range(),(2.,C::from_rgb(244,81,75)));prev=None;}
    }
    if res.clicked()||res.dragged(){
        if let Some(pos)=res.interact_pointer_pos(){
            *focus=data.iter().min_by_key(|r|((x(r.at)-pos.x).abs()*100.) as u32).map(|r|r.at);
        }
    }
    if focus.is_some_and(|t|t<left){*focus=None;}
    let point=focus.and_then(|t|data.iter().find(|r|r.at==t)).unwrap_or_else(||data.last().unwrap());
    p.vline(x(point.at),rect.y_range(),(1.,C::WHITE));
    ui.horizontal_wrapped(|ui|{
        ui.monospace(format!("{} UTC · {} · {}",iso(point.utc),letter(point.active),point.best().map(|l|format!("{} мс · ±{} мс · {:.1}%",l.ms,l.jitter,l.loss)).unwrap_or_else(||"нет пути".into())));
        if let Some(f)=point.fps{ui.small(format!("{f} FPS"));}
        if focus.is_some()&&ui.small_button("Сейчас").clicked(){*focus=None;}
    });
    ui.small("Нажми на график для разбора. Оранжевый — скачок или потери, красный — нет активного пути.");
}
#[cfg(test)]
mod tests{
    use super::*;
    fn row(ms:u16)->Sample{
        let mut r=Sample::new(Instant::now(),(12,13));
        r.active=Some(0);r.lanes[0]=Lane{live:true,ms,..Default::default()};r
    }
    #[test]fn percentiles_and_outage(){
        let mut v=vec![row(40);19];v.push(row(200));
        assert_eq!(stats(&v).p95,40);
        v.push(Sample::new(Instant::now(),(17,18)));
        let z=stats(&v);assert_eq!((z.median,z.peak,z.offline,z.sent),(40,200,1,5));assert!(z.score<100);
        assert!(csv(&v).lines().all(|l|l.split(',').count()==11));
    }
    #[test]fn history_is_bounded_and_isolates_reassigned_slots(){
        let mut h=History::default();
        for _ in 0..4000{h.push(1,"a",row(40));}
        assert_eq!(h.peers[&1].1.len(),3600);
        h.push(1,"b",row(12));assert_eq!(h.peers[&1].1.len(),1);
        for id in 2..80{h.push(id,"c",row(40));}
        assert_eq!(h.peers.len(),32);
    }
    #[test]fn all_tabs_render(){
        let ctx=egui::Context::default();
        let mut state=Status::default();
        let mut panel=Center::default();panel.open(0,1);
        for _ in 0..60{state.history.push(1,"a",row(48));}
        state.peers.insert(1,Peer::default());
        for i in 0..4{
            panel.tab=i;
            let out=ctx.run(Default::default(),|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{
                    ui.set_max_width(348.);panel.show(ui,"Test",&state,true);
                });
            });
            assert!(!out.shapes.is_empty());
        }
    }
}
