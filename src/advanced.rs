use super::*;
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub duplicate: bool,
    pub burst:bool,
    pub smooth: bool,
    #[serde(skip)]
    pub mesh: bool,
    pub smart: bool,
    pub fec: bool,
    pub eco:bool,
    pub record:bool,pub shield:bool,pub notify:bool,pub relay:bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            mesh: true,
            duplicate: true,
            burst:true,
            smooth: true,
            smart: true,
            fec: true,eco:false,record:true,shield:true,notify:true,relay:false,
        }
    }
}
#[derive(Default)]
pub struct Panel {
    lab:network::Lab,file_path:String,
    room: usize,
    peer: u8,
    relay_room:Option<usize>,
    urls:String,
    directory:String,
    feedback:String,
    trial: Option<(usize, u8, std::time::Instant)>,
}
fn chart(ui: &mut egui::Ui, title: &str, values: Vec<f32>, unit: &str) {
    let max = values.iter().copied().fold(0., f32::max);
    ui.horizontal_wrapped(|ui| {
        ui.strong(title);
        ui.label(format!(
            "{:.1} {}   /   пик {:.1}",
            values.last().unwrap_or(&0.),
            unit,
            max
        ));
    });
    let (area, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 36.), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(area, 0., INK);
    for i in 1..6 {
        let x = area.left() + area.width() * i as f32 / 6.;
        p.vline(x, area.y_range(), (1., C::from_gray(60)));
    }
    let points: Vec<_> = values
        .iter()
        .rev()
        .enumerate()
        .map(|(i, x)| {
            egui::pos2(
                area.right() - 2. - i as f32 * (area.width() - 4.) / values.len().saturating_sub(1).max(1) as f32,
                area.bottom() - 3. - x / max.max(1.) * 30.,
            )
        })
        .collect();
    if let Some(&v) = points.first() {
        p.circle_filled(v, 2.4, RED);
    }
    if points.len() > 1 {
        p.add(egui::Shape::line(points, (1.4, PAPER)));
    }
}
impl App {
    pub(super) fn diagnostics(
        &mut self,
        ui: &mut egui::Ui,
        states: &BTreeMap<usize, Status>,
        dirty: &mut bool,
    ) {
        if self.prefs.developer {
        ui.collapsing("Обновления · зеркало и восстановление",|ui|{
            ui.small("HTTPS-адрес папки на твоём VPS. Без логина и пароля. Оставь пустым для GitHub.");
            *dirty|=ui.add(egui::TextEdit::singleline(&mut self.prefs.mirror).char_limit(512).hint_text("https://example.org/Pepsa")).changed();
            if !self.prefs.mirror.trim().is_empty() && updater::mirror_url(&self.prefs.mirror).is_none(){
                ui.colored_label(RED,"Неверный HTTPS-адрес · зеркало отключено");
            }
            ui.small("Заново скачать стабильный EXE с проверкой подписи. Установка при выходе через трей. Профиль и драйвер сохраняются.");
            if ui.button("Восстановить приложение").clicked(){
                self.updates.mirror.clone_from(&self.prefs.mirror);self.updates.repair();
            }
            ui.small(self.updates.status());
        });
        self.panel.lab.ui(ui,self.prefs.advanced.duplicate);
        let o = &mut self.prefs.advanced;
        let mut changed=false;
        changed |= ui
            .checkbox(&mut o.smart, "Smart Routing · выбор маршрута")
            .changed();
        changed |= ui
            .checkbox(&mut o.fec, "FEC · адаптивное восстановление")
            .changed();
        changed |= ui
            .checkbox(&mut o.duplicate, "Дублировать при сбоях")
            .changed();
        changed |= ui
            .checkbox(&mut o.smooth, "Адаптивный буфер джиттера")
            .changed();
        changed |= ui.checkbox(&mut o.burst,"Burst Protection · защита на 5 с").changed();
        ui.small("При простое проверки реже. Резервные маршруты используют короткие пробы и периодически проверяются полным пакетом.");


        changed|=ui.checkbox(&mut o.shield,"Блокировать службы Windows в туннеле").changed();
        changed|=ui.checkbox(&mut o.relay,"Резерв через доверенного участника").changed();
        ui.small("Узел видит пересылаемые UDP-пакеты. Включай только в доверенных комнатах. Для пересылки нужны права владельца сети.");
        changed|=ui.checkbox(&mut o.eco,"Мобильная сеть · экономить трафик").changed();
        ui.small("Реже обновляет состав хаба и проверяет резерв. На стабильной линии приостанавливает FEC.");
        if changed {
            *dirty = true;
            for n in self.nets.values() {
                n.options(o.clone());
            }
        }
        ui.small("Хаб работает автоматически. Все участники могут принимать соединения.");
        if !self.prefs.rooms.is_empty() {
            ui.collapsing("Свой ретранслятор / VPS",|ui|{
                let p=&mut self.panel;
                let mut index=p.relay_room.unwrap_or(self.prefs.index).min(self.prefs.rooms.len()-1);
                egui::ComboBox::from_id_salt("relay-room").selected_text(&self.prefs.rooms[index].name).show_ui(ui,|ui|{
                    for (i,room) in self.prefs.rooms.iter().enumerate(){ui.selectable_value(&mut index,i,&room.name);}
                });
                let room=&mut self.prefs.rooms[index];
                if p.relay_room!=Some(index){
                    p.relay_room=Some(index);p.urls=room.relays.clone();
                    p.directory=room.directory_id.clone();p.feedback.clear();
                }
                ui.label("Адреса Iroh Relay · до четырёх через пробел");
                ui.add(egui::TextEdit::singleline(&mut p.urls).desired_width(f32::INFINITY).hint_text("https://relay.example.org"));
                ui.label("Публичный ID постоянного координатора · необязательно");
                ui.add(egui::TextEdit::singleline(&mut p.directory).desired_width(f32::INFINITY).hint_text("Пусто — выбор среди участников"));
                ui.small("Одинаковые адреса и порядок на всех ПК. Пустые поля возвращают стандартные серверы.");
                let validation=check_servers(&p.urls,&p.directory);
                if let Err(e)=&validation{ui.colored_label(RED,e);}
                ui.horizontal_wrapped(|ui|{
                    if ui.add_enabled(validation.is_ok(),egui::Button::new("Сохранить")).clicked(){
                        room.relays=p.urls.trim().to_owned();room.directory_id=p.directory.trim().to_owned();
                        *dirty=true;p.feedback="Сохранено. Переподключись к сети.".into();
                    }
                    if ui.button("Сбросить поля").clicked(){p.urls.clear();p.directory.clear();p.feedback="Нажми «Сохранить» для сброса.".into();}
                    if ui.button("Копировать ID для VPS").clicked(){
                        if room.identity.is_empty(){room.identity=device::code();*dirty=true;}
                        let mut draft=room.clone();draft.directory_id=p.directory.clone();
                        ui.ctx().copy_text(public_ids(&draft));p.feedback="Публичные ID скопированы для members.txt".into();
                    }
                    ui.hyperlink_to("Инструкция","https://github.com/whitesuns-eng/Luma-LAN/tree/main/vps");
                });
                if !p.feedback.is_empty(){ui.small(&p.feedback);}
            });
        }
        ui.separator();
        }
        let p = &mut self.panel;
        if !states.contains_key(&p.room) {
            p.room = states.keys().copied().next().unwrap_or_default();
        }
        let Some(_) = states.get(&p.room) else {
            ui.label("Диагностика появится после подключения.");
            return;
        };
        egui::ComboBox::from_id_salt("network")
            .selected_text(&self.prefs.rooms[p.room].name)
            .show_ui(ui, |ui| {
                for &i in states.keys() {
                    ui.selectable_value(&mut p.room, i, &self.prefs.rooms[i].name);
                }
            });
        let s = &states[&p.room];
        if !self.prefs.developer {
            if !s.peers.contains_key(&p.peer){p.peer=s.peers.keys().copied().next().unwrap_or_default();}
            if let Some(peer)=s.peers.get(&p.peer){
                egui::ComboBox::from_id_salt("recipient").selected_text(&peer.name).show_ui(ui,|ui|{
                    for (&id,v) in &s.peers{ui.selectable_value(&mut p.peer,id,format!("{} · .{}",v.name,id));}
                });
            }
        }
        if let Some(net)=self.nets.get(&p.room){
            net.file_ui(ui,p.peer,&mut p.file_path);
            manage::controls(ui,&mut self.manage,&mut self.prefs.rooms[p.room],s,net,dirty);
        }
        for (id,(at,hits)) in &s.alerts{
            if *hits>=10 && policy::now().saturating_sub(*at)<60{ui.colored_label(RED,format!("Участник .{id} · {hits} блокировок за минуту. Проверь правила."));}
        }
        if !self.prefs.developer{return}
        if s.relayed>0{ui.label(format!("Резерв через участников · {} пакетов · последний узел .{}",s.relayed,s.last_relay));}
        let t=&s.traffic;
        if s.coordinator==255 {ui.small("Постоянный координатор · VPS");}else if s.coordinator!=0 {ui.small(format!("Координатор 10.186.{}.{} · игровые пакеты идут напрямую",s.subnet,s.coordinator));}
        ui.small(format!("Smart MTU · фрагмент {} Б   /   смен сети {}",s.mtu,s.roams));
        if !s.discovery.is_empty(){
            ui.collapsing("LAN Discovery · рассылки за 30 с",|ui|{
                for &(id,port) in s.discovery.keys(){ui.label(format!("10.186.{}.{} → UDP {}",s.subnet,id,port));}
                ui.small("Это порты рассылки. Порт игрового сервера может отличаться.");
            });
        }
        let mib=|v:u64|v as f64/1048576.;
        ui.group(|ui|{
            ui.strong("Трафик сети за сеанс");
            ui.label(format!("Входящий {:.3} МиБ   /   Исходящий {:.3} МиБ",mib(t.down),mib(t.up)));
            ui.label(format!("Из них служебный ↓ {:.3} МиБ   ↑ {:.3} МиБ",mib(t.control_down),mib(t.control_up)));
            ui.small("Уровень Pepsa, без заголовков транспорта. FEC и копии входят в данные.");
        });
        ui.label(format!(
            "Смен маршрута {} · обрывов {} · восстановлений {}",
            s.switches, s.drops, s.restored
        ));
        ui.small(format!("Потери в очереди отправки  {}", s.congested));
        if ui.button("Black Box · скопировать 15 минут").clicked(){
            if let Some(net)=self.nets.get(&p.room){
                ui.ctx().copy_text(net.export());self.msg="Диагностика скопирована. Вставь в текстовый файл.".into();
            }
        }
        if !s.incident.is_empty(){ui.label(format!("Последний сбой · {}",s.incident));}
        ui.small("В памяти 15 минут. Снимки и журнал · %LOCALAPPDATA%\\LumaLAN\\Incidents\\events.log");
        if !s.peers.contains_key(&p.peer) {
            p.peer = s.peers.keys().copied().next().unwrap_or_default();
        }
        if let Some(peer) = s.peers.get(&p.peer) {
            egui::ComboBox::from_id_salt("link")
                .selected_text(&peer.name)
                .show_ui(ui, |ui| {
                    for (&id, v) in &s.peers {
                        ui.selectable_value(&mut p.peer, id, format!("{}  /  .{}", v.name, id));
                    }
                });
            if let Some(v) = s.diag.get(&p.peer) {
                ui.strong(&v.path);ui.label(&v.fault);
                ui.label(format!("Резерв {} · копий {} · защита {}",v.backup,v.copies,if v.burst{"активна"}else{"ожидает"}));
                let pin=v.pin.is_some();
                if ui.button(if pin{"Снять закрепление"}else{"Закрепить текущий маршрут"}).clicked(){
                    if let Some(net)=self.nets.get(&p.room){net.pin(p.peer,!pin);}
                }
                if let Some(i)=v.pin{ui.small(format!("Закреплён {} до отключения. При сбое доступен резерв.",["EU","US-E","US-W","AP"][i]));}
                ui.small("До 30 минут активной связи · контрольные пакеты");
                chart(
                    ui,
                    "Пинг",
                    v.samples.iter().map(|x| x.0 as f32).collect(),
                    "мс",
                );
                chart(ui, "Потери", v.samples.iter().map(|x| x.1).collect(), "%");
                chart(ui, "Джиттер", v.samples.iter().map(|x| x.2).collect(), "мс");
                ui.label(format!(
                    "Отдано {:.2} МиБ   /   {:.1} КиБ/с",
                    v.tx as f64 / 1048576.,
                    v.speed.0 as f64 / 1024.
                ));
                ui.label(format!(
                    "Принято {:.2} МиБ   /   {:.1} КиБ/с",
                    v.rx as f64 / 1048576.,
                    v.speed.1 as f64 / 1024.
                ));
                ui.small(format!(
                    "FEC · блок до {} · восстановлено {} фр. · избыточность {:.1} КиБ",
                    v.block,
                    v.saved,
                    v.overhead as f64 / 1024.
                ));
                let elapsed = p
                    .trial
                    .filter(|(i, id, _)| (*i, *id) == (p.room, p.peer))
                    .map(|(_, _, t)| t.elapsed().as_secs());
                if ui
                    .add_enabled(
                        !p.trial.is_some_and(|(_, _, t)| t.elapsed().as_secs() < 5),
                        egui::Button::new("Тест связи · 2 с до 8 Мбит/с"),
                    )
                    .clicked()
                {
                    if let Some(net) = self.nets.get(&p.room) {
                        net.measure(p.peer);
                        p.trial = Some((p.room, p.peer, std::time::Instant::now()));
                    }
                }
                if let Some(x) = v.measured {
                    ui.label(format!("Доставлено {:.2} Мбит/с · тест ограничен 8 Мбит/с", x));
                } else if let Some(t) = elapsed {
                    ui.label(if t < 6 {
                        "Измерение…"
                    } else {
                        "Нет ответа. Повтори тест."
                    });
                }
            }
        } else {
            ui.small("Ожидание соединения…");
        }
        ui.collapsing("Маршруты и NAT", |ui| {
            ui.small("* активный маршрут. NAT, зависящий от адреса, может мешать прямой связи. Знак ? означает, что прохождение UDP не подтверждено.");
            for line in &s.routes {
                ui.monospace(line);
            }
            for (region, line) in ["EU", "US-E", "US-W", "AP"].iter().zip(&s.nat) {
                if !line.is_empty() {
                    ui.small(format!("{region}   {line}"));
                }
            }
        });
        ui.collapsing("Журнал сети · UTC", |ui| {
            if s.log.is_empty() {
                ui.small("Событий пока нет");
            }
            for line in s.log.iter().rev() {
                ui.small(line);
            }
        });
    }
}
