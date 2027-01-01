#![windows_subsystem = "windows"]
use eframe::egui::{self, Color32 as C, RichText as R};
use serde::{Deserialize, Serialize};
use std::{
    fs, io, os::windows::process::CommandExt, path::PathBuf, process::Command, time::Duration,
};
mod updater;
mod policy;
mod manage;
mod device;
mod hud;
mod ink;
mod pulse;
mod fps;
mod tray;
use std::collections::BTreeMap;
mod advanced;
mod fec;
mod network;
mod packets;
mod profile;
use ink::*;
use network::*;
const GREEN: C = RED;
const DIM: C = C::from_rgb(92, 92, 89);
#[derive(Default, Serialize, Deserialize, Clone)]
struct Room {
    #[serde(default)] quality:BTreeMap<String,[u16;4]>,
    #[serde(default)] cache:network::PeerCache,
    #[serde(default)] ticket:String,
    #[serde(default)] seen:BTreeMap<String,(String,u64)>,
    #[serde(default)] policy:policy::Policy,
    #[serde(default)] favorite:bool,
    #[serde(default)] aliases:BTreeMap<String,String>,
    #[serde(default)] events:Vec<String>,
    #[serde(default)]
    identity: String,
    #[serde(default)]
    relays: String,
    #[serde(default)]
    directory_id: String,
    name: String,
    password: String,
    nick: String,
    host: bool,
    preferred: u8,
    #[serde(default)]
    history: BTreeMap<String, String>,
    #[serde(default)]
    collapsed: bool,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    last_used: u64,
}
#[derive(Serialize, Deserialize)]
struct Settings {
    #[serde(default)] developer:bool,
    #[serde(default)] aero:bool,
    #[serde(default)]
    updates_disabled: bool,
    #[serde(default)] mirror:String,
    #[serde(default)]
    advanced: advanced::Options,
    rooms: Vec<Room>,
    index: usize,
    #[serde(skip)]
    paused: bool,
    #[serde(skip_deserializing)]
    hud: bool,
    #[serde(default)]
    locked: bool,

    opacity: u8,
    x: f32,
    y: f32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            developer:false,aero:false,updates_disabled:false,mirror:String::new(),
            rooms: vec![],
            advanced: Default::default(),
            index: 0,

            paused: false,
            hud: false,
            locked: false,

            opacity: 80,
            x: 20.,
            y: 40.,
        }
    }
}
impl Settings {
    fn startup(&mut self) -> Option<usize> {
        self.paused = false;
        for r in &mut self.rooms {
            r.enabled = false;
        }
        if self.rooms.is_empty() {
            self.index = 0;
            return None;
        }
        self.index = self
            .rooms
            .iter()
            .enumerate()
            .filter(|(_, r)| r.last_used > 0)
            .max_by_key(|(_, r)| r.last_used)
            .map(|(i, _)| i)
            .unwrap_or_else(|| self.index.min(self.rooms.len() - 1));
        Some(self.index)
    }
    fn remember(&mut self, i: usize) {
        let n = self
            .rooms
            .iter()
            .map(|r| r.last_used)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        self.rooms[i].last_used = n;
    }
}
struct App {
    center:pulse::Center,
    history_save:Option<std::time::Instant>,
    frames:fps::Monitor,
    updates: updater::Updater,
    prefs: Settings,
    room: Room,
    nets: BTreeMap<usize, Network>,
    edit: Option<usize>,
    editing: bool,
    options: bool,
    search: bool,
    msg: String,
    selected: u8,
    panel: advanced::Panel,
    manage:manage::Panel,
    show: bool,
    confirm: Option<usize>,
    hud: Option<hud::Hud>,
    query: String,
}
impl App {
    fn save(&mut self) {
        let save = || -> io::Result<()> {
            let path = profile::file()?;
            fs::create_dir_all(path.parent().unwrap())?;
            let tmp = path.with_extension(device::code());
            fs::write(
                &tmp,
                profile::protect(serde_json::to_vec(&self.prefs)?, true)?,
            )?;
            fs::rename(tmp, path)
        };
        if let Err(e) = save() {
            self.msg = format!("Не удалось сохранить профиль: {e}")
        }
    }
    fn start() -> Self {
        let result = profile::file().and_then(|path|{
            match fs::read(&path) {
                Err(e) if e.kind()==io::ErrorKind::NotFound=>{
                    let base=path.parent().and_then(|p|p.parent()).ok_or(e)?;
                    fs::read(base.join("LumaLAN/profile.dat"))
                }
                other=>other
            }
        })
            .and_then(|v| profile::protect(v, false))
            .and_then(|d| Ok(serde_json::from_slice::<Settings>(&d)?));
        let msg = match &result {
            Err(e) if e.kind() != io::ErrorKind::NotFound => format!("Ошибка профиля: {e}"),
            _ => String::new(),
        };

        let mut prefs = result.unwrap_or_default();
        let active:Vec<_>=prefs.rooms.iter().enumerate().filter(|(_,r)|r.enabled).map(|(i,_)|i).collect();
        let target = prefs.startup();
        let mut a = Self {
            center:Default::default(),
            history_save:None,
            frames:Default::default(),
            updates:Default::default(),
            prefs,
            room: Room {
                host: true,
                ..Default::default()
            },
            nets: BTreeMap::new(),
            editing: false,
            options: false,
            search: false,
            edit: None,
            msg,
            selected: 1,
            panel: Default::default(),
            manage:Default::default(),
            show: false,
            confirm: None,
            hud: None,
            query: String::new(),
        };
        if let Some(i) = target {
            for other in active.into_iter().filter(|&j|j!=i){a.launch(other);}
            a.launch(i);
            a.save();
        }
        a
    }
    fn power(&mut self) {
        self.msg.clear();
        let last = self.prefs.rooms.iter().position(|r| {
            r.last_used > 0
                && self
                    .prefs
                    .rooms
                    .iter()
                    .all(|other| other.last_used <= r.last_used)
        });
        self.prefs.paused = !self.prefs.paused;
        if self.prefs.paused {
            self.nets.clear();
            self.hud = None;
        } else {
            for i in 0..self.prefs.rooms.len() {
                if self.prefs.rooms[i].enabled && Some(i) != last {
                    self.launch(i);
                }
            }
            if let Some(i) = last {
                if self.prefs.rooms[i].enabled {
                    self.launch(i);
                }
            }
            if !self.prefs.rooms.iter().any(|r| r.enabled) && !self.prefs.rooms.is_empty() {
                self.launch(self.prefs.index.min(self.prefs.rooms.len() - 1));
            }
        }
    }
    fn launch(&mut self, i: usize) {
        self.prefs.paused = false;

        if unsafe { device::IsUserAnAdmin() } == 0 {
            self.msg = "Запусти от имени администратора для работы Wintun.".into();
            return;
        }
        if let Some(message) = self.prefs.rooms[i].validation_error() {
            self.msg = format!("{} Измени сеть через меню.", message);
            return;
        }
        if self.prefs.rooms[i].identity.is_empty() {
            self.prefs.rooms[i].identity = device::code();
        }
        let room = self.prefs.rooms[i].clone();
        let net = subnet(&room);
        if self
            .nets
            .keys()
            .any(|k| subnet(&self.prefs.rooms[*k]) == net)
        {
            self.msg =
                "Подсеть занята другой комнатой. Отключи её или измени имя новой сети.".into();
            return;
        }
        match Network::start(room, self.prefs.advanced.clone()) {
            Ok(n) => {
                self.nets.insert(i, n);
                self.prefs.rooms[i].enabled = true;
                self.prefs.remember(i);
                self.msg.clear();
            }
            Err(e) => self.msg = e,
        }
    }
    fn begin(&mut self, host: bool) {
        self.editing = true;
        self.edit = None;
        self.msg.clear();
        self.show = false;
        let nick = self
            .prefs
            .rooms
            .get(self.prefs.index)
            .map(|r| r.nick.clone())
            .unwrap_or_default();
        self.manage.invite.clear();
        self.room = Room {
            host,
            nick,
            ..Default::default()
        };
    }
    fn submit(&mut self) {
        self.room.name = self.room.name.trim().to_owned();
        self.room.nick = self.room.nick.trim().to_owned();
        if let Some(message) = self.room.validation_error() {
            self.msg = message.into();
            return;
        }
        if self.prefs.rooms.iter().enumerate().any(|(i, r)| {
            Some(i) != self.edit && r.name.to_lowercase() == self.room.name.to_lowercase()
        }) {
            self.msg = "Сеть с таким именем уже сохранена. Используй её меню.".into();
            return;
        }
        let i = if let Some(i) = self.edit {
            let old = &self.prefs.rooms[i];
            if old.password != self.room.password
                || old.name != self.room.name
                || old.host != self.room.host
            {
                self.room.cache.clear();self.room.seen.clear();self.room.history.clear();
                self.room.preferred = 0;
            }
            if old.name!=self.room.name {self.room.ticket.clear();self.room.policy=Default::default();self.room.aliases.clear();}
            if old.password!=self.room.password && !old.policy.owner.is_empty(){
                self.room.host=old.policy.owner==manage::fingerprint(old);
            }
            self.prefs.rooms[i] = self.room.clone();
            i
        } else {
            self.prefs.rooms.push(self.room.clone());
            self.prefs.rooms.len() - 1
        };
        self.prefs.index = i;
        self.selected = 1;
        self.query.clear();
        self.editing = false;
        self.launch(i);
        self.save();
    }
    fn form(&mut self, ui: &mut egui::Ui) {
        card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.room.host, true, "Создать сеть");
                ui.selectable_value(&mut self.room.host, false, "Войти в сеть");
            });
            if !self.room.host && self.edit.is_none(){
                ui.collapsing("Вставить приглашение",|ui|{
                    ui.text_edit_singleline(&mut self.manage.invite);
                    if ui.button("Заполнить по ссылке").clicked(){
                        match manage::import(&self.manage.invite,&mut self.room){
                            Ok(())=>{self.msg="Проверь сеть и адрес VPS перед входом.".into();self.manage.invite.clear();}
                            Err(())=>self.msg="Неверная ссылка Pepsa".into(),
                        }
                    }
                });
            }
            if self.edit.is_some(){
                ui.small("Новый пароль меняет ключ и адрес сети. Передай его участникам отдельно. На VPS обнови настройки сервера.");
            }
            field(ui, "Ваш ник", &mut self.room.nick, 24, false);
            field(ui, "Имя сети", &mut self.room.name, 40, false);
            field(ui, "Пароль", &mut self.room.password, 96, !self.show);
            ui.checkbox(&mut self.show, "Показать пароль");
            ui.colored_label(
                DIM,
                if self.room.host {
                    "Передай имя и пароль друзьям. Сеть работает и после твоего выхода."
                } else {
                    "Введи имя сети и пароль. Ник выбери сам."
                },
            );
            ui.horizontal(|ui| {
                if action(
                    ui,
                    if self.edit.is_some() {
                        "Сохранить"
                    } else if self.room.host {
                        "Создать"
                    } else {
                        "Войти"
                    },
                ) {
                    self.submit()
                }
                if ui.button("Отмена").clicked() {
                    self.editing = false;
                    self.msg.clear();
                }
            });
        });
    }
    fn browser(&mut self, ui: &mut egui::Ui, states: &BTreeMap<usize, Status>, dirty: &mut bool) {
        if self.search {
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .desired_width(f32::INFINITY)
                    .hint_text("Сеть, ник или IP"),
            );
        }
        let q = self.query.to_lowercase();
        let mut cmd = None;
        let mut hits = 0;
        egui::ScrollArea::vertical()
            .id_salt("servers")
            .auto_shrink([false, false])
            .max_height(ui.available_height().max(85.))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 5.;
                let mut order:Vec<_>=(0..self.prefs.rooms.len()).collect();
                order.sort_by_key(|&i|!self.prefs.rooms[i].favorite);
                for i in order {
                    let r=&mut self.prefs.rooms[i];
                    let st = states.get(&i);
                    let active = st.is_some();
                    let members = rows(r, st);
                    let online = members.iter().filter(|x| x.on).count();
                    let match_room = q.is_empty() || r.name.to_lowercase().contains(&q);
                    let matches = |x: &Member| {
                        match_room || x.name.to_lowercase().contains(&q) || x.ip.contains(&q)
                    };
                    if !match_room && !members.iter().any(matches) {
                        continue;
                    }
                    hits += 1;
                    let selected = self.prefs.index == i;
                    card(ui).inner_margin(0).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 2.;
                        egui::Frame::new()
                            .fill(if aero(ui){if selected{C::from_rgb(0,109,166)}else{C::from_rgb(35,137,167)}}else if selected { INK } else { C::from_gray(52) })
                            .inner_margin(4)
                            .corner_radius(if aero(ui){9.}else{0.})
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let w = ui.available_width();
                                    let (arrow, _) = ui.allocate_exact_size(
                                        egui::vec2(15., 20.),
                                        egui::Sense::hover(),
                                    );
                                    let c = arrow.center();
                                    let pts = if r.collapsed {
                                        [(-2., -5.), (3., 0.), (-2., 5.)]
                                    } else {
                                        [(-5., -2.), (5., -2.), (0., 3.)]
                                    };
                                    ui.painter().add(egui::Shape::convex_polygon(
                                        pts.iter().map(|(x, y)| c + egui::vec2(*x, *y)).collect(),
                                        C::WHITE,
                                        egui::Stroke::NONE,
                                    ));
                                    let title = ui.allocate_ui_with_layout(
                                        egui::vec2(w - 166., 22.),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    R::new(&r.name).strong().size(14.).color(PAPER),
                                                )
                                                .truncate(),
                                            );
                                        },
                                    );
                                    if ui
                                        .interact(
                                            arrow.union(title.response.rect),
                                            ui.id().with(i),
                                            egui::Sense::click(),
                                        )
                                        .clicked()
                                    {
                                        r.collapsed = !r.collapsed;
                                        *dirty = true;
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.menu_button(R::new("•••").color(PAPER), |ui| {
                                                for (label, k) in [
                                                    ("Отключиться", 0),
                                                    ("Подключиться", 1),
                                                    ("Центр связи", 10),
                                                    ("Вывести в HUD", 2),
                                                    ("Копировать имя", 3),
                                                    (if r.favorite {"Убрать из избранного"}else{"В избранное"},9),
                                                    ("Изменить / пароль", 4),
                                                    ("Забыть сеть", 5),
                                                ] {
                                                    if active && matches!(k, 1 | 4 | 5)
                                                        || !active && matches!(k, 0 | 2 | 10)
                                                    {
                                                        continue;
                                                    }
                                                    if ui.button(label).clicked() {
                                                        cmd = Some((i, k));
                                                        ui.close_menu();
                                                    }
                                                }
                                            });
                                            ui.label(
                                                R::new(if active {
                                                    format!("{online} / {} онлайн", members.len())
                                                } else {
                                                    "Отключена".into()
                                                })
                                                .size(13.)
                                                .color(if active {
                                                    PAPER
                                                } else {
                                                    C::from_gray(194)
                                                }),
                                            );
                                        },
                                    );
                                });
                            });
                        if !r.collapsed || !q.is_empty() {
                            if let Some(s) = st {
                                if s.my == 0 || s.error || (!r.host && s.peers.is_empty()) {
                                    ui.colored_label(
                                        if s.error { RED } else { DIM },
                                        format!(
                                            "{}  ·  Узлы {}/4",
                                            s.note,
                                            self.nets
                                                .get(&i)
                                                .map(|net| net
                                                    .online
                                                    .load(std::sync::atomic::Ordering::Relaxed)
                                                    .count_ones())
                                                .unwrap_or_default()
                                        ),
                                    );
                                }
                            } else if ui.small_button("Подключиться").clicked() {
                                cmd = Some((i, 1));
                            }
                            for x in members.iter().filter(|x| matches(x)) {
                                let coordinator=st.map_or(0,|v|v.coordinator);
                                let (rect, res) = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), 23.),
                                    egui::Sense::click(),
                                );
                                let p = ui.painter();
                                let mid = rect.center().y;
                                let left = rect.left() + 13.;
                                if res.hovered() {
                                    p.rect_filled(rect, 5., C::from_black_alpha(14));
                                }
                                let col = if x.on && aero(ui){C::from_rgb(24,136,54)}else if x.on { GREEN } else { DIM };
                                for b in 0..3 {
                                    let h = 5. + 4. * b as f32;
                                    p.rect_filled(
                                        egui::Rect::from_min_size(
                                            egui::pos2(left + 5. * b as f32, mid + 6. - h),
                                            egui::vec2(3., h),
                                        ),
                                        1.,
                                        if b < x.bars {
                                            col
                                        } else {
                                            C::from_black_alpha(65)
                                        },
                                    );
                                }
                                let text = if x.on { INK } else { DIM };
                                let tag = if x.me {
                                    ""
                                } else if coordinator!=0 && x.id==coordinator {
                                    "  ·  координатор"
                                } else if coordinator==0 && x.id == 1 {
                                    ""
                                } else {
                                    ""
                                };
                                p.with_clip_rect(rect.intersect(egui::Rect::from_min_max(
                                    rect.min,
                                    egui::pos2(rect.right() - 170., rect.bottom()),
                                )))
                                .text(
                                    egui::pos2(left + 23., mid),
                                    egui::Align2::LEFT_CENTER,
                                    format!("{}{tag}", x.name),
                                    egui::FontId::proportional(13.),
                                    text,
                                );
                                p.text(
                                    egui::pos2(rect.right() - 116., mid),
                                    egui::Align2::RIGHT_CENTER,
                                    &x.state,
                                    egui::FontId::proportional(12.),
                                    col,
                                );
                                p.text(
                                    egui::pos2(rect.right() - 7., mid),
                                    egui::Align2::RIGHT_CENTER,
                                    &x.ip,
                                    egui::FontId::monospace(13.),
                                    text,
                                );
                                if res.clicked() {
                                    if x.on {
                                        ui.ctx().copy_text(x.ip.clone());
                                        self.msg = format!("IP {} скопирован", x.ip);
                                    }
                                    if x.on && !x.me {
                                        self.prefs.index = i;
                                        self.selected = x.id;
                                        *dirty = true;
                                    }
                                }
                                res.on_hover_text(if x.on {
                                    format!("{}  ·  Клик — копировать IP и выбрать для HUD", x.name)
                                } else {
                                    "Последний известный адрес".into()
                                });
                            }
                        }
                        if self.confirm == Some(i) {
                            ui.horizontal(|ui| {
                                if ui.button("Удалить с этого ПК").clicked() {
                                    cmd = Some((i, 6));
                                }
                                if ui.button("Отмена").clicked() {
                                    self.confirm = None;
                                }
                            });
                        }
                    });
                }
                if hits == 0 {
                    ui.add_space(13.);
                    if self.prefs.rooms.is_empty() {
                        ui.label(R::new("Нет сохранённых сетей").size(18.).strong());
                        ui.colored_label(DIM, "Начни с новой сети или войди по паролю.");
                        ui.horizontal(|ui| {
                            if action(ui, "Создать сеть") {
                                cmd = Some((0, 7));
                            }
                            if ui.button("Войти в сеть").clicked() {
                                cmd = Some((0, 8));
                            }
                        });
                    } else {
                        ui.label("Совпадений нет");
                    }
                }
            });
        if let Some((i, k)) = cmd {
            self.msg.clear();
            match k {
                10 => {self.center.open(i,self.selected);}
                9 => {self.prefs.rooms[i].favorite^=true;*dirty=true;}
                7 => self.begin(true),
                8 => self.begin(false),
                0 => {
                    self.nets.remove(&i);
                    self.prefs.rooms[i].enabled = false;
                }
                1 => {
                    self.prefs.index = i;
                    self.launch(i)
                }
                2 => {
                    self.prefs.index = i;
                    self.selected = 1;
                    self.prefs.hud = true;
                }
                3 => {
                    ui.ctx().copy_text(self.prefs.rooms[i].name.clone());
                    self.msg = "Имя сети скопировано".into();
                }
                4 => {
                    self.room = self.prefs.rooms[i].clone();
                    self.edit = Some(i);
                    self.editing = true;
                    self.show = false;
                }
                5 => self.confirm = Some(i),
                6 => {
                    self.confirm = None;
                    self.manage=Default::default();
                    self.panel=Default::default();
                    self.prefs.rooms.remove(i);
                    self.nets = std::mem::take(&mut self.nets)
                        .into_iter()
                        .map(|(j, n)| (if j > i { j - 1 } else { j }, n))
                        .collect();
                    self.prefs.index = self
                        .prefs
                        .index
                        .saturating_sub((self.prefs.index >= i) as usize);
                }
                _ => {}
            }
            *dirty = true;
        }
    }
}
struct Member {
    name: String,
    id: u8,
    ip: String,
    on: bool,
    bars: i32,
    state: String,
    me: bool,
}
fn rows(r: &Room, st: Option<&Status>) -> Vec<Member> {
    let mut out = vec![];
    if let Some(s) = st {
        let mut add = |id: u8, name: String, p: Option<&Peer>| {
            let me = id == s.my;
            let recovering=s.recovering.get(&id).is_some_and(|t|t.elapsed().as_secs()<8);
            let on = me || recovering || p.is_some_and(|p| p.ready && p.gap < 4);
            let state = if me {
                "Вы".into()
            } else if recovering {"Восстановление".into()} else if let Some(p) = p {
                if on {
                    format!("{} мс", p.ms)
                } else {
                    "Ждём".into()
                }
            } else {
                "Нет связи".into()
            };
            let name=s.devices.get(&id).and_then(|k|r.aliases.get(k)).filter(|n|!n.is_empty()).cloned().unwrap_or(name);
            out.push(Member {
                name,
                id,
                ip: format!("10.186.{}.{id}", s.subnet),
                on,
                me,
                state,
                bars: if !on || recovering {
                    0
                } else if let Some(p) = p {
                    if p.ms > 180 {
                        1
                    } else if p.ms > 80 {
                        2
                    } else {
                        3
                    }
                } else {
                    3
                },
            });
        };
        if s.my != 0 && !s.error {
            add(s.my, r.nick.clone(), None);
            for (&id, p) in &s.peers {
                add(id, p.name.clone(), Some(p));
            }
            for (id, name) in &s.roster {
                if (s.coordinator!=0 || *id != 1) && *id != s.my && !s.peers.contains_key(id) {
                    add(*id, name.clone(), None);
                }
            }
        }
    }
    for (name, ip) in &r.history {
        if !out.iter().any(|x| &x.name == name || &x.ip == ip) {
            out.push(Member {
                name: name.clone(),
                id: 0,
                ip: ip.clone(),
                on: false,
                bars: 0,
                state: if st
                    .is_some_and(|v| v.my != 0 && !v.error && (r.host || !v.peers.is_empty()))
                {
                    "Офлайн".into()
                } else {
                    "—".into()
                },
                me: false,
            });
        }
    }
    out
}
fn card(ui:&egui::Ui) -> egui::Frame {
    if aero(ui){return egui::Frame::new().inner_margin(9).fill(C::from_white_alpha(220)).corner_radius(10.).stroke(egui::Stroke::new(1.,C::WHITE))}
    egui::Frame::new()
        .stroke(egui::Stroke::new(1_f32, INK))
        .inner_margin(10)
        .fill(PAPER)
}
fn action(ui: &mut egui::Ui, t: &str) -> bool {
    ui.add(egui::Button::new(R::new(t).color(PAPER).strong()).fill(INK))
        .clicked()
}
fn field(ui: &mut egui::Ui, title: &str, v: &mut String, n: usize, hide: bool) {
    ui.horizontal(|ui| {
        ui.add_sized([84., 28.], egui::Label::new(title));
        ui.add(
            egui::TextEdit::singleline(v)
                .char_limit(n)
                .password(hide)
                .margin(6)
                .desired_width(ui.available_width() - 22.),
        );
    });
}

impl eframe::App for App {
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) { self.updates.finish(); }
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.prefs.advanced.record && !self.nets.is_empty(){
            if let Some((a,b))=self.frames.tick(){
                if let Some(n)=self.nets.values().next(){n.fps_event(a,b);}
            }
        }else{self.frames=Default::default();}
        for n in self.nets.values(){n.view.lock().unwrap().fps=self.frames.current.map(|v|v as u32);}
        self.updates.mirror.clone_from(&self.prefs.mirror);
        self.updates.tick(self.prefs.updates_disabled);
        let idle=ctx.input(|i|!i.focused)&&self.hud.is_none();
        ctx.request_repaint_after(Duration::from_millis(if idle{1500}else if self.center.room.is_some()||self.hud.is_some(){300}else{650}));
        let changes:Vec<_>=self.nets.iter().filter_map(|(&i,n)|n.view.lock().unwrap().reassign.map(|ip|(i,ip))).collect();
        for (i,ip) in changes{
            self.nets.remove(&i);self.prefs.rooms[i].preferred=ip;self.launch(i);
        }
        let mut dirty = false;
        let mut reset = false;
        let states: BTreeMap<usize, Status> = self
            .nets
            .iter()
            .map(|(&i, n)| (i, n.view.lock().unwrap().clone()))
            .collect();
        let remember=self.history_save.is_none_or(|t|t.elapsed().as_secs()>=60);
        if remember{self.history_save=Some(std::time::Instant::now());}
        for (&i, s) in &states {
            let room = &mut self.prefs.rooms[i];
            if remember && self.prefs.advanced.record && !s.memory.is_empty() && room.quality!=s.memory{
                room.quality=s.memory.clone();dirty=true;
            }
            if s.blocked.is_empty() && s.coordinator!=0 && s.cache!=room.cache {room.cache=s.cache.clone();dirty=true;}
            if !s.policy.owner.is_empty() && s.policy!=room.policy {
                room.policy=s.policy.clone();dirty=true;
            }
            if s.my!=0 && s.blocked.is_empty() && !room.ticket.is_empty(){room.ticket.clear();dirty=true;}
            if manage::observe(&mut self.manage,room,s){dirty=true;}
            if (s.my > 1 || (s.my==1 && s.coordinator!=0)) && s.my != room.preferred {
                room.preferred = s.my;
                dirty = true;
            }
            for x in rows(room, Some(s)) {
                if x.on && room.history.get(&x.name) != Some(&x.ip) {
                    room.history.retain(|_,ip|ip!=&x.ip);
                    room.history.insert(x.name, x.ip);
                    dirty = true;
                }
            }
        }
        let online = states.values().filter(|s| s.my != 0 && !s.error).count();

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(PAPER).inner_margin(12))
            .show(ctx, |ui| {
                if self.prefs.aero{sky(ui);}
                ui.spacing_mut().item_spacing = egui::vec2(6., 6.);
                ui.horizontal(|ui| {
                    let on = !self.prefs.paused;
                    if tool(
                        ui,
                        0,
                        on,
                        if on {
                            "Отключить все сети"
                        } else {
                            "Включить сети"
                        },
                    ) {
                        self.power();
                        dirty = true;
                    }
                    title(ui, on, online);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.editing || self.options || self.center.room.is_some() {
                        
                            if tool(ui, 4, false, "Закрыть") {
                                self.editing = false;
                                self.options = false;
                                self.center.room=None;
                                self.msg.clear();
                            }
                        } else {
                            if tool(ui, 3, false, "Настройки") {
                                self.options = true;
                                self.msg.clear();
                            }
                            if tool(ui, 2, self.search, "Поиск") {
                                self.search = !self.search;
                                if !self.search {
                                    self.query.clear()
                                }
                            }
                            if tool(ui, 1, false, "Создать сеть или войти") {
                                self.begin(true)
                            }
                            ui.menu_button(R::new("Aa").strong(),|ui|{
                                ui.label("Тема");
                                for (value,name) in [(false,"Классическая"),(true,"Frutiger Aero")]{
                                    if ui.selectable_label(self.prefs.aero==value,name).clicked(){
                                        self.prefs.aero=value;dirty=true;ui.close_menu();
                                    }
                                }
                            }).response.on_hover_text("Тема оформления");
                        }
                    });
                });
                let (r, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 3.),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(r, 1., if aero(ui){C::from_white_alpha(190)}else{INK});
                if !self.msg.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("×").clicked() {
                            self.msg.clear();
                        }
                        ui.colored_label(RED, &self.msg);
                    });
                }
                if let Some(idx)=self.center.room {
                    if let (Some(s),Some(room))=(states.get(&idx),self.prefs.rooms.get(idx)){
                        egui::ScrollArea::vertical().id_salt("center").show(ui,|ui|{
                            self.center.show(ui,&room.name,s,self.prefs.developer);
                        });
                    }else{self.center.room=None;}
                } else if self.options {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.label(R::new("НАСТРОЙКИ").strong().size(18.));
                        ui.separator();
                        ui.label(R::new("СТАТИСТИКА").strong().monospace());
                        dirty |= ui
                            .checkbox(&mut self.prefs.hud, "Оверлей поверх игры")
                            .changed();
                        if self.prefs.hud { dirty |= ui.checkbox(&mut self.prefs.locked, "Закрепить и пропускать клики")
                            .changed();
                        let mut alpha = 100 - self.prefs.opacity.min(100);
                        if ui
                            .add(
                                egui::Slider::new(&mut alpha, 0..=95)
                                    .suffix("%")
                                    .text("Прозрачность"),
                            )
                            .changed()
                        {
                            self.prefs.opacity = 100 - alpha;
                            dirty = true;
                        }
                        if ui.button("Вернуть в угол").clicked() {
                            reset = true;
                            self.prefs.x = 16.;
                            self.prefs.y = 16.;
                            dirty = true;
                        }
                        ui.colored_label(
                            DIM,
                            if self.prefs.paused {
                                "Оверлей скрыт, пока сеть выключена."
                            } else {
                                "Перетащи строку мышью, затем закрепи для игры."
                            },
                        );
                        if let Some((&idx, _)) = self
                            .nets
                            .get_key_value(&self.prefs.index)
                            .or_else(|| self.nets.first_key_value())
                        {
                            if let Some(s) = states.get(&idx) {
                                let p = s
                                    .peers
                                    .get(&self.selected)
                                    .or_else(|| s.peers.values().next());
                                ui.label(format!(
                                    "HUD  /  {}  /  {}",
                                    self.prefs.rooms[idx].name,
                                    p.map(|x| x.name.as_str()).unwrap_or("ожидание")
                                ));
                            }
                        }
                        }
                        ui.separator();
                        let o=&mut self.prefs.advanced;
                        let mut changed=ui.checkbox(&mut o.notify,"Уведомления о подключении друзей").changed();
                        changed|=ui.checkbox(&mut o.record,"Сохранять журнал сети и FPS").changed();
                        if changed {dirty=true;for n in self.nets.values(){n.options(o.clone());}}
                        dirty|=ui.checkbox(&mut self.prefs.developer,"Включить режим разработчика").changed();
                        if self.prefs.developer {ui.label(self.frames.current.map_or_else(||"FPS · нет данных RTSS".to_string(),|n|format!("FPS · {n}")));
                        ui.small("Для записи скачков FPS запусти RTSS и оставь игру активной. Порог — 25% и минимум 10 кадров/с.");
                        }
                        if self.prefs.developer || !states.is_empty(){
                            let label=if self.prefs.developer{"Сеть и диагностика"}else{"Файлы и управление сетью"};
                            egui::CollapsingHeader::new(R::new(label).strong()).show(ui,|ui|self.diagnostics(ui,&states,&mut dirty));
                        }
                        ui.separator();
                        dirty |= self.updates.ui(ui, &mut self.prefs.updates_disabled);
                        ui.separator();
                        ui.colored_label(DIM, format!("Pepsa    /    {}",updater::VERSION));
                    });
                } else if self.editing {
                    egui::ScrollArea::vertical().show(ui, |ui| self.form(ui));
                } else {
                    self.browser(ui, &states, &mut dirty);
                }
            });
        if self.prefs.hud && !self.prefs.paused {
            let h = self
                .hud
                .get_or_insert_with(|| hud::Hud::start(self.prefs.x as i32, self.prefs.y as i32));
            let v = self
                .nets
                .get(&self.prefs.index)
                .or_else(|| self.nets.values().next())
                .map(|n| n.view.clone());
            match h.update(
                v,
                self.selected,
                self.prefs.opacity,
                self.prefs.locked,
                reset,
            ) {
                Ok(Some((x, y))) => {
                    self.prefs.x = x as f32;
                    self.prefs.y = y as f32;
                    dirty = true;
                }
                Err(()) => {
                    self.msg = "Windows не смогла показать HUD".into();
                    self.prefs.hud = false;
                    dirty = true;
                }
                _ => {}
            }
        } else {
            self.hud = None;
        }
        if dirty {
            self.save();
        }
    }
}
fn main() -> eframe::Result {
    if tray::existing() {
        return Ok(());
    }
    if updater::startup(){return Ok(())}
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(egui::IconData {
                rgba: include_bytes!(concat!(env!("OUT_DIR"), "/mark.rgba")).to_vec(),
                width: 64,
                height: 64,
            })
            .with_inner_size([410., 468.])
            .with_min_inner_size([380., 308.]),
        ..Default::default()
    };
    eframe::run_native(
        "Pepsa",
        opts,
        Box::new(|cc| {
            let mut style = egui::Style::default();
            style.visuals = egui::Visuals::light();
            style.visuals.override_text_color = Some(INK);
            style.visuals.selection.bg_fill = C::from_gray(190);
            for f in style.text_styles.values_mut() {
                f.size += 0.5;
            }
            style.spacing.button_padding = egui::vec2(9., 5.);
            for w in [
                &mut style.visuals.widgets.inactive,
                &mut style.visuals.widgets.hovered,
                &mut style.visuals.widgets.active,
            ] {
                w.corner_radius = egui::CornerRadius::ZERO;
                w.bg_stroke = egui::Stroke::new(1_f32, C::from_black_alpha(70));
            }
            style.visuals.widgets.inactive.weak_bg_fill = C::from_black_alpha(12);
            style.visuals.widgets.hovered.weak_bg_fill = C::from_black_alpha(35);
            style.visuals.extreme_bg_color = C::from_gray(252);
            cc.egui_ctx.set_style(style);
            let mut app = App::start();
            if !tray::attach(cc) {
                app.msg = "Трей недоступен. Крестик закроет программу.".into();
            }
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn last_only() {
        let mut p = Settings::default();
        assert_eq!(p.startup(), None);
        p.rooms = vec![Room::default(); 3];
        p.remember(2);
        p.remember(0);
        p.index = 1;
        p.paused = true;
        for r in &mut p.rooms {
            r.enabled = true;
        }
        let mut restored: Settings =
            serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(restored.startup(), Some(0));
        assert!(!restored.paused);
        assert_eq!(restored.rooms.len(), 3);
        assert!(!restored.rooms.iter().any(|r| r.enabled));
        restored.rooms.remove(0);
        assert_eq!(restored.startup(), Some(1));
    }
    #[test]
    fn old_profile() {
        let old = r#"{"rooms":[{"name":"Net","password":"testingpass","nick":"Test","host":true,"preferred":0}],"index":0,"auto":true,"hud":true,"opacity":70,"x":12,"y":54}"#;
        let p: Settings = serde_json::from_str(old).unwrap();
        assert!(!p.paused);
        assert!(!p.hud);
        assert!(p.rooms[0].history.is_empty());
        assert_eq!(p.opacity, 70);
    }
    #[test]
    fn roster() {
        let mut r = Room {
            host: true,
            nick: "Me".into(),
            ..Default::default()
        };
        r.history.insert("Away".into(), "10.186.9.4".into());
        let mut s = Status {
            my: 1,
            subnet: 9,
            ..Default::default()
        };
        s.peers.insert(
            2,
            Peer {
                name: "Friend".into(),
                ready: true,
                ..Default::default()
            },
        );
        let l = rows(&r, Some(&s));
        assert_eq!(l.len(), 3);
        assert_eq!(l.iter().filter(|x| x.on).count(), 2);
        assert!(!l[2].on);
        s.peers.get_mut(&2).unwrap().gap = 6;
        assert!(!rows(&r, Some(&s))[1].on);
        s.recovering.insert(2,std::time::Instant::now());
        let recovering=rows(&r,Some(&s));
        assert!(recovering[1].on);
        assert_eq!(recovering[1].state,"Восстановление");
        assert_eq!(recovering[1].bars,0);
        s.recovering.insert(2,std::time::Instant::now()-std::time::Duration::from_secs(9));
        assert!(!rows(&r,Some(&s))[1].on);
        s.peers.clear();
        s.roster.push((2,"Friend".into()));
        assert!(!rows(&r,Some(&s))[1].on);
        assert!(!rows(&r, None)[0].on);
    }
}

impl Room {
    fn validation_error(&self) -> Option<&'static str> {
        if self.nick.trim().chars().count() < 3 {
            Some("Ник должен содержать минимум 3 символа.")
        } else if self.name.trim().chars().count() < 3 {
            Some("Имя сети должно содержать минимум 3 символа.")
        } else if self.password.is_empty() {
            Some("Введи пароль из хотя бы одного символа.")
        } else {
            None
        }
    }
}
#[test]
fn minimum_room_fields() {
    let mut r = Room {
        nick: "Лис".into(),
        name: "Юг1".into(),
        password: "1".into(),
        ..Default::default()
    };
    assert_eq!(r.validation_error(), None);
    r.nick = " аб ".into();
    assert!(r.validation_error().is_some());
    r.nick = "abc".into();
    r.name = "аб".into();
    assert!(r.validation_error().is_some());
    r.name = "abc".into();
    r.password.clear();
    assert!(r.validation_error().is_some());
}
