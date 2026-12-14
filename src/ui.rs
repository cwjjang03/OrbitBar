use crate::{
    agenda::Agenda,
    dock::{self, Group, Pin, Window},
    metrics::{self, Metrics, Settings},
    net::{self, Network},
    now,
    paint::*,
    shell::{Audio, Jump},
    store, time, tray,
};
use chrono::{Datelike, Days, Local, NaiveDate};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Panel {
    #[default]
    None,
    System,
    Audio,
    Calendar,
    Tray,
    Metrics,
    Network,
    Menu,
    Preview,
}
use Panel::*;
#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    Show(Panel),
    System(i32),
    Mute,
    Volume,
    Ime,
    Notify,
    Launch(String),
    Tray(String),
    TraySet(String, i32),
    Limit(i32),
    Date(NaiveDate),
    Month(i32),
    Refresh,
    Rule(usize, i32),
    Adjust(bool, i32),
    Precise(bool),
    Focus(isize, bool),
    Run,
    Restart,
    Terminate,
    Pin,
    Add,
    Taskbar,
    Transparency(i8),
    Jump(usize),
    Scroll(i32),
    Exit,
}
pub struct Frame<'a> {
    pub c: Canvas<'a>,
    pub hits: Vec<(R, Act)>,
    pub mouse: (i32, i32),
    pub thumbs: Vec<(isize, R)>,
    pub dock_icons: HashMap<String, R>,
    light_menu: bool,
}
impl<'a> Frame<'a> {
    pub fn new(fonts: &'a Fonts, w: i32, h: i32, scale: f32, mouse: (i32, i32)) -> Self {
        Self {
            c: Canvas::new(fonts, w, h, scale),
            hits: vec![],
            mouse,
            thumbs: vec![],
            dock_icons: HashMap::new(),
            light_menu: false,
        }
    }
    fn hit(&mut self, b: R, a: Act) {
        if b.hit(self.mouse) {
            self.c
                .rect(b, 6, if self.light_menu { 0xa6ffffff } else { HIGH })
        }
        self.hits.push((b, a))
    }
    fn button(&mut self, b: R, a: Act, s: &str, sel: bool) {
        self.c.rect(b, 7, if sel { 0x2cffffff } else { TILE });
        self.hit(b, a);
        self.c.mid(b, s, 12, if sel { BLUE } else { WHITE });
    }
    fn symbol(&mut self, b: R, a: Act, id: u32) {
        self.hit(b, a);
        self.c
            .icon(b, id, 15, if self.light_menu { 0xff23262b } else { WHITE })
    }
    fn header(&mut self, name: &str, sub: &str) {
        let w = self.c.w;
        self.c.title(r(20, 13, w - 60, 24), name, 17, WHITE);
        self.c.txt(r(20, 39, w - 40, 20), sub, 12, DIM);
        self.symbol(r(w - 42, 12, 28, 28), Act::Show(Panel::None), 0xe711);
    }
    fn footer(&mut self, n: usize, offset: usize, limit: usize) {
        if n == 0 {
            return;
        }
        let y = self.c.h - 39;
        let w = self.c.w;
        self.c.mid(
            r(55, y, w - 110, 25),
            &format!("{} – {}   /   {}", offset + 1, n.min(offset + limit), n),
            11,
            if self.light_menu { 0xff333333 } else { DIM },
        );
        if offset > 0 {
            self.symbol(r(16, y, 32, 26), Act::Scroll(-(limit as i32)), 0xe76b)
        }
        if n > offset + limit {
            self.symbol(r(w - 48, y, 32, 26), Act::Scroll(limit as i32), 0xe76c)
        }
    }
}
pub struct Model {
    pub pins: Vec<Pin>,
    pub order: Vec<String>,
    pub groups: Vec<Group>,
    pub icons: HashMap<String, IconImage>,
    shadows: HashMap<String, IconImage>,
    pub attention: HashSet<isize>,
    pub full: bool,
    pub start: bool,
    pub dock_settings: dock::Settings,
    pub tray: Vec<tray::Icon>,
    pub prefs: tray::Prefs,
    pub data: Metrics,
    pub rules: Settings,
    pub network: Network,
    pub seen: u64,
    pub audio: Audio,
    pub ime: String,
    pub panel: Panel,
    pub scroll: usize,
    pub day: NaiveDate,
    pub agenda: Agenda,
    pub cal_state: String,
    holidays: HashMap<String, String>,
    pub selected: Option<String>,
    pub keyboard: Option<usize>,
    pub offset: usize,
    pub drag: Option<usize>,
    pub jumps: Vec<Jump>,
    pub error: String,
    pub jump_pending: bool,
}
impl Model {
    pub fn load(dir: &Path) -> Self {
        let mut rules: Settings = store::get(dir.join("thresholds.json")).unwrap_or_default();
        for (k, v) in Settings::default().metrics {
            rules.metrics.entry(k).or_insert(v);
        }
        let mut prefs: tray::Prefs = store::get(dir.join("tray.json")).unwrap_or_default();
        prefs.visible_limit = prefs.visible_limit.min(12);
        let mut data: Metrics = store::get(dir.join("metrics.json")).unwrap_or_default();
        data.samples
            .retain(|s| (0..=600000).contains(&(now() - s.at)));
        let mut pins: Vec<Pin> = store::get(dir.join("dock-pins.json")).unwrap_or_default();
        pins.retain(|p| p.key.len() == 32 && p.key.bytes().all(|b| b.is_ascii_hexdigit()));
        Self {
            pins,
            order: store::get(dir.join("order.json")).unwrap_or_default(),
            groups: vec![],
            icons: HashMap::new(),
            shadows: HashMap::new(),
            attention: HashSet::new(),
            full: false,
            start: false,
            dock_settings: dock::Settings::load(dir),
            tray: vec![],
            prefs,
            data,
            rules,
            network: Network::default(),
            seen: store::get(dir.join("seen.json")).unwrap_or_default(),
            audio: Audio::default(),
            ime: "한/영".into(),
            panel: Panel::None,
            scroll: 0,
            day: Local::now().date_naive(),
            agenda: Agenda::default(),
            cal_state: "iCloud 연결 확인 중".into(),
            holidays: serde_json::from_str(include_str!("../assets/holidays.json")).unwrap(),
            selected: Option::None,
            keyboard: Option::None,
            offset: 0,
            drag: Option::None,
            jumps: vec![],
            error: String::new(),
            jump_pending: false,
        }
    }
    pub fn refresh(&mut self, dir: &Path, screen: windows_sys::Win32::Foundation::RECT) {
        let focus = self
            .keyboard
            .and_then(|i| self.groups.get(i))
            .map(|g| g.pin.key.clone());
        (self.groups, self.full) =
            dock::collect(&self.pins, &self.order, &mut self.attention, screen);
        if let Some(k) = focus {
            self.keyboard = self
                .groups
                .iter()
                .position(|g| g.pin.key == k)
                .or_else(|| (!self.groups.is_empty()).then_some(0))
        }
        for g in &self.groups {
            if !self.icons.contains_key(&g.pin.key) {
                if let Some(img) = app_icon(dir, &g.pin) {
                    self.shadows.insert(g.pin.key.clone(), shadow(&img).into());
                    self.icons.insert(g.pin.key.clone(), img.into());
                }
            }
        }
        self.icons
            .retain(|k, _| self.groups.iter().any(|g| g.pin.key == *k));
        self.shadows.retain(|k, _| self.icons.contains_key(k));
    }
    pub fn group(&self) -> Option<&Group> {
        self.groups
            .iter()
            .find(|g| Some(&g.pin.key) == self.selected.as_ref())
    }
    pub fn window(&self, id: isize) -> Option<&Window> {
        self.groups
            .iter()
            .flat_map(|g| g.windows.iter())
            .find(|w| w.id == id)
    }
    pub fn size(&self, width: i32, height: i32) -> (i32, i32) {
        let n = self.group().map_or(0, |g| g.windows.len());
        let (w, h) = match self.panel {
            System => (222, 242),
            Audio => (294, 190),
            Calendar => (352, 548),
            Tray => (478, 508),
            Metrics => (610, 726),
            Network => (540, 654),
            Menu => {
                if self.group().is_some() {
                    (316, ((n + self.jumps.len() + 5) as i32 * 33 + 94).min(555))
                } else {
                    (275, 176)
                }
            }
            Preview => ((n.clamp(1, 4) as i32 * 230 + 20).min(width - 32), 218),
            Panel::None => (1, 1),
        };
        (w.min(width - 12), h.min(height - 48))
    }
    pub fn dock_w(&self, width: i32) -> i32 {
        (self.groups.len() as i32 * 58 + 42).clamp(92, width - 48)
    }
    pub fn top(&self, f: &mut Frame) {
        let w = f.c.w;
        let h = TOP_HEIGHT;
        let roomy = w >= 1560;

        let show_rates = w >= 930;
        let show_temps = w >= 1020;
        let show_bars = w >= 1200;
        let s = self.data.samples.last().cloned().unwrap_or_default();
        let primary = 0xffffffff;
        let secondary = 0xffe5e5e5;
        let divider = 0x50ffffff;
        f.c.rect(r(0, 0, w, h), 0, TOP_TINT);
        f.c.rect(r(0, h - 1, w, 1), 0, 0x32ffffff);
        f.hit(r(7, 2, 35, h - 4), Act::Show(System));
        f.c.rect(r(14, 6, 20, 20), 10, primary);
        f.c.rect(r(19, 11, 10, 10), 5, 0xff101010);
        let mut x = 53;
        if show_rates {
            let width = if roomy { 94 } else { 88 };
            f.hit(r(x - 4, 1, width + 8, h - 2), Act::Show(Network));
            for i in 0..2 {
                let y = 2 + i * 14;
                f.c.icon(
                    r(x, y, 14, 14),
                    if i == 0 { 0xe74b } else { 0xe74a },
                    11,
                    if i == 0 { MINT } else { primary },
                );
                f.c.right_title(
                    r(x + 16, y, width - 16, 14),
                    &metrics::rate(s.rates[i as usize]),
                    11,
                    primary,
                );
            }
            x += width + 12;
            f.c.rect(r(x, 7, 1, 18), 0, divider);
            x += 13;
        }
        let label_size = 12;
        let number_size = 13;
        let gap = if roomy { 20 } else { 14 };
        for (name, i) in [("CPU", 0), ("GPU", 2), ("VRAM", 5), ("RAM", 4)] {
            let from = x;
            if w < 800 {
                break;
            }
            let label = if i == 5 { 40 } else { 29 };
            f.c.title(r(x, 0, label, h), name, label_size, secondary);
            x += label + 4;
            let warn = s.val(i).is_some_and(|v| v >= 90.);
            if show_bars {
                let len = if roomy { 44 } else { 31 };
                f.c.rect(r(x, 13, len, 5), 3, 0x55ffffff);
                if let Some(v) = s.val(i) {
                    let filled = (len as f32 * v.clamp(0., 100.) / 100.).round() as i32;
                    f.c.rect(r(x, 13, filled, 5), 3, if warn { WARN } else { MINT });
                }
                x += len + 3;
            }
            let value_width = 39;
            f.c.right_title(
                r(x, 0, value_width, h),
                &s.fmt(i),
                number_size,
                if warn { WARN } else { primary },
            );
            x += value_width;
            if i < 4 && show_temps {
                let temp_width = 47;
                f.c.right_title(
                    r(x, 0, temp_width, h),
                    &s.fmt(i + 1),
                    label_size,
                    if s.val(i + 1).unwrap_or(0.) >= 85. {
                        WARN
                    } else {
                        secondary
                    },
                );
                x += temp_width;
            }
            f.hit(r(from - 4, 2, x - from + 8, h - 4), Act::Show(Metrics));
            if i != 4 {
                f.c.rect(r(x + gap / 2, 9, 1, 14), 0, divider);
            }
            x += gap;
        }
        let graph = r(x, 2, 31, h - 4);
        f.hit(graph, Act::Show(Metrics));
        f.c.icon(graph, 0xe9d2, 16, primary);
        let alerts = self
            .data
            .active
            .iter()
            .enumerate()
            .filter(|(i, b)| **b && s.val(*i).is_some())
            .count();
        if alerts > 0 {
            f.c.rect(r(x + 19, 1, 13, 13), 8, WARN);
            f.c.center_title(r(x + 19, 1, 13, 13), &alerts.to_string(), 10, 0xff181818);
        }
        x += 38;

        let t = Local::now();
        let day = format!("{} ({})", t.format("%Y.%m.%d"), weekday(t.date_naive()));
        let time = t.format("%H:%M").to_string();
        let mut end = w - if roomy { 172 } else { 111 };
        f.hit(r(end, 1, w - end - 5, h - 2), Act::Show(Calendar));
        if roomy {
            f.c.center_title(r(end, 0, 99, h), &day, 12, secondary);
            f.c.rect(r(end + 103, 9, 1, 14), 0, divider);
            f.c.center_title(r(end + 107, 0, 56, h), &time, 14, primary);
        } else {
            f.c.center_title(r(end, 1, 104, 14), &day, 11, secondary);
            f.c.center_title(r(end, 14, 104, 17), &time, 13, primary);
        }
        end -= 34;
        let notify = r(end, 2, 33, h - 4);
        f.hit(notify, Act::Notify);
        f.c.icon(notify, 0xea8f, 16, primary);
        end -= 37;
        let ime = r(end, 2, 36, h - 4);
        f.hit(ime, Act::Ime);
        f.c.center_title(ime, &self.ime, 12, primary);

        let show_ping = w >= 1280;
        let net_width = if show_ping { 86 } else { 36 };
        end -= net_width;
        f.hit(r(end, 2, net_width - 2, h - 4), Act::Show(Network));
        f.c.icon(
            r(end, 2, 33, h - 4),
            if self.network.route.wifi {
                0xe701
            } else {
                0xe839
            },
            16,
            primary,
        );
        let tone = self.network.status(now()).1;
        let fresh = self.network.events.iter().any(|e| e.revision > self.seen);
        let dot = if fresh { WARN } else { TONES[tone as usize] };
        f.c.rect(r(end + 19, 17, 10, 10), 5, 0xff121212);
        f.c.rect(r(end + 20, 18, 8, 8), 4, dot);
        if show_ping {
            let delay = self
                .network
                .latency(now())
                .map_or_else(|| "—".into(), |v| format!("{v} ms"));
            f.c.title(
                r(end + 33, 0, 53, h),
                &delay,
                12,
                if tone == 0 { primary } else { dot },
            );
        }
        end -= 37;
        let audio = r(end, 2, 34, h - 4);
        f.hit(audio, Act::Show(Audio));
        f.c.icon(
            audio,
            if self.audio.muted { 0xe74f } else { 0xe767 },
            17,
            primary,
        );
        end -= 9;
        f.c.rect(r(end, 7, 1, 18), 0, divider);
        end -= 40;
        let tray = r(end, 2, 35, h - 4);
        f.hit(tray, Act::Show(Tray));
        f.c.icon(tray, 0xe70d, 15, primary);
        let count = self
            .tray
            .iter()
            .enumerate()
            .take_while(|(i, ic)| match self.prefs.mode(&ic.key) {
                0 => true,
                1 => *i < self.prefs.visible_limit,
                _ => false,
            })
            .count()
            .min(((end - x) / 28).max(0) as usize);
        for i in self.tray.iter().take(count).rev() {
            end -= 28;
            f.hit(r(end, 2, 27, h - 4), Act::Tray(i.id.clone()));
            f.c.image(&i.gray, r(end + 5, 7, 18, 18));
        }
    }
    pub fn dock(&self, f: &mut Frame, zoom: f32, bounce: Option<(&str, f32)>) {
        let w = f.c.w;
        f.c.dock_glass(self.dock_settings.transparency);
        if self.groups.is_empty() {
            f.c.mid(r(1, 1, w - 2, 80), "＋", 23, WHITE)
        }
        for (i, g) in self
            .groups
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(((w - 34) / 58).max(1) as usize)
        {
            let mid = 50 + (i - self.offset) as i32 * 58;
            let is_key = self.keyboard == Some(i);
            if is_key || self.drag == Some(i) {
                f.c.rect(r(mid - 27, 5, 54, 72), 14, 0x32ffffff)
            }
            let d = (f.mouse.0 - mid).abs() as f32;
            let delta = (14. * zoom * (1. - d / 95.).max(0.)).round() as i32;
            let lift = bounce
                .filter(|(k, _)| *k == g.pin.key)
                .map_or(0, |(_, t)| (10. * (t * std::f32::consts::PI).sin()) as i32);
            let sz = 44 + delta;
            let b = r(mid - sz / 2, 63 - sz - lift - delta / 7, sz, sz);
            f.dock_icons
                .insert(g.pin.key.clone(), b.physical(f.c.scale));
            if let Some(icon) = self.icons.get(&g.pin.key) {
                if let Some(shadow) = self.shadows.get(&g.pin.key) {
                    let mut area = b.inset(-((sz * 12 + 32) / 64));
                    area.y += 2;
                    f.c.image(shadow, area);
                }
                f.c.image(icon, b)
            } else {
                f.c.rect(b, 11, 0xff555555);
                f.c.mid(
                    b,
                    &g.pin.name.chars().take(1).collect::<String>(),
                    19,
                    WHITE,
                )
            }
            if !g.windows.is_empty() {
                let len = if g.windows.iter().any(|w| w.active) {
                    14
                } else {
                    4
                };
                f.c.rect(r(mid - len / 2 - 1, 70, len + 2, 6), 3, 0x52000000);
                f.c.rect(
                    r(mid - len / 2, 70, len, 4),
                    2,
                    if g.attention { WARN } else { WHITE },
                )
            }
            if g.attention {
                f.c.rect(r(mid + 16, 14, 9, 9), 5, WARN);
            }
            f.hits
                .push((r(mid - 29, 0, 58, 82), Act::Launch(g.pin.key.clone())));
        }
    }
    pub fn popup(&self, f: &mut Frame) {
        let (w, h) = (f.c.w, f.c.h);
        f.light_menu = self.panel == Menu;
        let tint = match self.panel {
            Menu => 0xb8fafbfd,
            Preview => 0x50000000,
            _ => 0xc9000000,
        };
        f.c.rect(r(0, 0, w, h), 9, tint);
        match self.panel {
            System => {
                for (i, (name, id)) in [
                    ("시스템 종료", 0xe7e8),
                    ("다시 시작", 0xe777),
                    ("작업 관리자", 0xe9d2),
                    ("절전", 0xe708),
                    ("OrbitBar 종료", 0xe711),
                ]
                .iter()
                .enumerate()
                {
                    let b = r(10, 10 + i as i32 * 44, w - 20, 42);
                    f.hit(
                        b,
                        if i == 4 {
                            Act::Exit
                        } else {
                            Act::System(i as i32)
                        },
                    );
                    f.c.icon(
                        r(18, b.y, 30, 42),
                        *id,
                        16,
                        if i == 4 { DIM } else { WHITE },
                    );
                    f.c.txt(
                        r(59, b.y, 145, 42),
                        name,
                        14,
                        if i == 4 { DIM } else { WHITE },
                    );
                    if i == 3 {
                        f.c.rect(r(15, b.y + 43, w - 30, 1), 0, LINE);
                    }
                }
            }
            Audio => {
                let a = &self.audio;
                f.header(
                    "사운드",
                    if a.name.is_empty() {
                        "출력 장치 연결 대기"
                    } else {
                        &a.name
                    },
                );
                let l = w - 88;
                let x = (l * a.volume / 100).clamp(0, l);
                f.c.rect(r(22, 82, l, 5), 3, LINE);
                f.c.rect(r(22, 82, x, 5), 3, BLUE);
                f.c.rect(r(15 + x, 77, 15, 15), 8, WHITE);
                f.hits.push((r(15, 66, l + 14, 35), Act::Volume));
                f.c.right(r(w - 63, 67, 43, 33), &format!("{}%", a.volume), 14, WHITE);
                f.button(
                    r(18, 106, w - 36, 29),
                    Act::Mute,
                    if a.muted {
                        "음소거 해제"
                    } else {
                        "음소거"
                    },
                    a.muted,
                );
                for (i, (name, uri)) in [("볼륨 믹서", "apps-volume"), ("사운드 설정", "sound")]
                    .iter()
                    .enumerate()
                {
                    f.button(
                        r(18 + i as i32 * 132, 143, 126, 29),
                        Act::Launch(format!("ms-settings:{uri}")),
                        name,
                        false,
                    )
                }
            }
            Tray => {
                f.header(
                    "트레이 아이콘",
                    &format!(
                        "상단 표시  {}개   ·   고정한 아이콘 우선 표시",
                        self.prefs.visible_limit
                    ),
                );
                f.button(r(w - 128, 20, 32, 27), Act::Limit(-1), "−", false);
                f.button(r(w - 91, 20, 32, 27), Act::Limit(1), "+", false);
                let cap = ((h - 110) / 44) as usize;
                for (j, i) in self.tray.iter().skip(self.scroll).take(cap).enumerate() {
                    let y = 65 + j as i32 * 44;
                    let m = self.prefs.mode(&i.key);
                    f.hit(r(12, y, w - 215, 40), Act::Tray(i.id.clone()));
                    f.c.image(&i.icon, r(22, y + 9, 22, 22));
                    f.c.txt(
                        r(55, y, w - 263, 40),
                        &i.name,
                        13,
                        if m == 2 { SUB } else { WHITE },
                    );
                    for (k, name) in ["고정", "숨김", "↑", "↓"].into_iter().enumerate() {
                        let x = [190, 134, 78, 45][k];
                        f.button(
                            r(w - x, y + 6, if k < 2 { 50 } else { 28 }, 28),
                            Act::TraySet(i.key.clone(), k as i32),
                            name,
                            (k == 0 && m == 0) || (k == 1 && m == 2),
                        )
                    }
                }
                if self.tray.is_empty() {
                    f.c.mid(r(0, 196, w, 40), "트레이 아이콘을 기다리는 중", 14, DIM)
                }
                f.footer(self.tray.len(), self.scroll, cap);
            }
            Calendar => self.calendar(f),
            Network => self.connection(f),
            Metrics => self.details(f),
            Menu | Preview => self.context(f),
            Panel::None => (),
        }
        if !self.error.is_empty() {
            let b = r(12, h - 43, w - 24, 32);
            f.c.rect(b, 8, 0xff482930);
            f.c.mid(b.inset(3), &self.error, 12, RED)
        }
    }
    fn calendar(&self, f: &mut Frame) {
        let d = self.day;
        let today = Local::now().date_naive();
        let w = f.c.w;
        f.c.title(
            r(20, 15, 138, 30),
            &format!("{}년 {}월", d.year(), d.month()),
            19,
            WHITE,
        );
        f.button(r(w - 173, 16, 55, 29), Act::Date(today), "오늘", false);
        f.symbol(r(w - 110, 16, 28, 29), Act::Month(-1), 0xe76b);
        f.symbol(r(w - 77, 16, 28, 29), Act::Month(1), 0xe76c);
        f.symbol(r(w - 43, 16, 28, 29), Act::Show(Panel::None), 0xe711);
        let first = d.with_day(1).unwrap();
        let first = first - Days::new(first.weekday().num_days_from_sunday() as u64);
        let cell = (w - 30) / 7;
        for i in 0..42 {
            let day = first + Days::new(i);
            let col = i as i32 % 7;
            let x = 15 + col * cell;
            if i < 7 {
                f.c.mid(
                    r(x, 55, cell, 24),
                    weekday(day),
                    12,
                    match col {
                        0 => RED,
                        6 => BLUE,
                        _ => DIM,
                    },
                )
            }
            let b = r(x, 81 + i as i32 / 7 * 37, cell, 36);
            let mark = b.inset(2);
            let holiday = self.holidays.contains_key(&day.to_string());
            if day == d {
                f.c.rect(mark, 10, BLUE)
            } else if day == today {
                f.c.rect(mark, 10, 0x406cb6ff)
            }
            let color = if day == d {
                0xff102338
            } else if d.month() != day.month() {
                SUB
            } else if holiday || col == 0 {
                RED
            } else if col == 6 {
                BLUE
            } else {
                WHITE
            };
            f.hit(b, Act::Date(day));
            f.c.mid(r(x, b.y - 1, cell, 34), &day.day().to_string(), 14, color);
            if self.agenda.events.iter().any(|e| e.on(day)) {
                f.c.rect(
                    r(b.center() - 2, b.y + 27, 4, 4),
                    2,
                    if day == d { 0xff113d43 } else { MINT },
                )
            }
        }
        f.c.rect(r(17, 312, w - 34, 1), 0, LINE);
        f.c.title(
            r(20, 322, 143, 24),
            &format!("{}월 {}일 {}요일", d.month(), d.day(), weekday(d)),
            15,
            WHITE,
        );
        if let Some(s) = self.holidays.get(&d.to_string()) {
            f.c.right(r(151, 322, w - 172, 24), s, 12, RED)
        } else if !(2026..=2027).contains(&d.year()) {
            f.c.right(r(151, 322, w - 172, 24), "공휴일 자료 없음", 11, SUB)
        }
        f.c.txt(r(20, 349, w - 74, 24), &self.cal_state, 11, DIM);
        f.symbol(r(w - 48, 347, 30, 28), Act::Refresh, 0xe72c);
        let list: Vec<_> = self.agenda.events.iter().filter(|e| e.on(d)).collect();
        if list.is_empty() {
            f.c.mid(
                r(20, 398, w - 40, 62),
                if self.cal_state.starts_with("iCloud  ·") {
                    "선택한 날짜에 일정이 없습니다"
                } else {
                    &self.cal_state
                },
                13,
                DIM,
            )
        }
        for (i, e) in list.iter().skip(self.scroll).take(3).enumerate() {
            let y = 381 + i as i32 * 40;
            f.c.rect(r(19, y + 4, 3, 29), 2, MINT);
            f.c.txt(
                r(32, y, 56, 35),
                &if e.all {
                    "종일".into()
                } else if e.start.date_naive() < d {
                    "계속".into()
                } else {
                    e.start.format("%H:%M").to_string()
                },
                12,
                DIM,
            );
            f.c.title(r(91, y, w - 111, 20), &e.title, 13, WHITE);
            f.c.txt(r(91, y + 19, w - 111, 16), &e.calendar, 11, SUB);
        }
        if list.len() > 3 {
            f.footer(list.len(), self.scroll, 3)
        }
    }

    fn connection(&self, f: &mut Frame) {
        let w = f.c.w;
        let t = now();
        let n = &self.network;
        let (status, tone) = n.status(t);
        f.header("네트워크 연결 기록", &n.route.name);
        f.c.rect(r(20, 73, 9, 9), 5, TONES[tone as usize]);
        f.c.title(r(37, 65, w - 58, 25), status, 15, TONES[tone as usize]);
        f.c.txt(
            r(20, 94, w - 40, 17),
            "Cloudflare 핑에 응답이 없어도 인터넷이 연결되어 있을 수 있습니다.",
            12,
            DIM,
        );
        let delay = n.latency(t);
        let loss = if n.probes == 0 {
            "—".to_string()
        } else {
            format!("{:.1}%", 100. * n.misses as f64 / n.probes as f64)
        };
        let ping = delay.map_or_else(
            || {
                if tone == 1 {
                    "응답 없음".into()
                } else {
                    "—".into()
                }
            },
            |v| format!("{v} ms"),
        );
        let col = (w - 36) / 3;
        f.c.rect(r(18, 121, w - 36, 85), 11, 0x1affffff);
        for (i, (caption, value, color)) in [
            ("Cloudflare", net::TARGET.to_string(), WHITE),
            ("현재 핑", ping, TONES[tone as usize]),
            ("응답 실패율", loss, if n.misses > 0 { WARN } else { WHITE }),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 18 + i as i32 * col;
            if i > 0 {
                f.c.rect(r(x, 139, 1, 49), 0, 0x4cffffff);
            }
            f.c.mid(r(x, 130, col, 23), caption, 13, 0xffe2e2e2);
            f.c.center_title(r(x, 155, col, 35), &value, 21, color);
        }
        let precise = n.precise(t);
        f.button(
            r(18, 220, 132, 32),
            Act::Precise(false),
            "기본 0.5초",
            !precise,
        );
        f.button(
            r(156, 220, 162, 32),
            Act::Precise(true),
            &if precise {
                format!("정밀 0.1초 · {}초", (n.until - t + 999) / 1000)
            } else {
                "정밀 0.1초 · 10분".into()
            },
            precise,
        );
        f.button(
            r(324, 220, w - 342, 32),
            Act::Launch("ms-settings:network".into()),
            "Windows 네트워크 설정",
            false,
        );
        f.c.txt(
            r(20, 258, w - 40, 24),
            &format!(
                "시작 이후   검사 {}회    ·    응답 실패 {}회    ·    건너뜀 {}회",
                n.probes, n.misses, n.skipped
            ),
            12,
            DIM,
        );
        f.c.rect(r(20, 293, w - 40, 1), 0, LINE);
        f.c.title(
            r(20, 303, w - 40, 22),
            if n.error {
                "기록 저장 실패"
            } else {
                "Cloudflare 핑 기록"
            },
            14,
            if n.error { RED } else { WHITE },
        );
        let cap = ((f.c.h - 374) / 46).max(1) as usize;
        for (i, e) in n.events.iter().skip(self.scroll).take(cap).enumerate() {
            let y = 333 + 46 * i as i32;
            let end = e.ended_at.unwrap_or(n.at);
            let desc = match e.outcome.as_str() {
                "open" => format!("진행 중 · 약 {:.1}초", (n.at - e.at).max(0) as f64 / 1000.),
                "interrupted" => "감시 중단 · 길이 미확정".into(),
                "info" => String::new(),
                _ => format!(
                    "복구 · 약 {:.1}초",
                    e.duration_ms.unwrap_or(0) as f64 / 1000.
                ),
            };
            f.c.txt(r(20, y, w - 225, 21), &e.label, 13, WHITE);
            f.c.right(
                r(w - 221, y, 201, 21),
                &desc,
                12,
                if e.outcome == "open" { WARN } else { MINT },
            );
            let when = if e.failures == 0 {
                time(e.at)
            } else {
                format!(
                    "{}   ~   {}     ·    {}회",
                    time(e.at),
                    time(end),
                    e.failures
                )
            };
            f.c.txt(r(20, y + 20, w - 40, 18), &when, 11, SUB);
        }
        if n.events.is_empty() {
            f.c.mid(
                r(0, 372, w, 70),
                "기록된 Cloudflare 응답 실패가 없습니다",
                13,
                DIM,
            )
        }
        f.footer(n.events.len(), self.scroll, cap);
    }
    fn details(&self, f: &mut Frame) {
        let w = f.c.w;
        let t = now();
        let s = self.data.samples.last().cloned().unwrap_or_default();
        let last = if s.at > 0 {
            time(s.at)
        } else {
            "대기".into()
        };
        f.header(
            "시스템 상세",
            &format!("최근 10분    ·    3초 간격    ·    마지막 갱신  {last}"),
        );
        let span = (w - 46) / 2;
        let row = ((f.c.h - 267) / 3).clamp(55, 153);
        let with_charts = row >= 105;
        for (i, name) in metrics::NAMES.iter().enumerate() {
            let x = 18 + i as i32 % 2 * (span + 10);
            let y = 70 + i as i32 / 2 * row;
            let col = [BLUE, WARN, MINT, 0xffdda8ff, 0xffa1afef, 0xff86d7e4][i];
            let v = s.val(i);
            let rule = &self.rules.metrics[metrics::KEYS[i]];
            f.c.rect(
                r(x, y, span, row - if with_charts { 10 } else { 4 }),
                11,
                TILE,
            );
            let text_y = if with_charts { y + 6 } else { y };
            f.c.title(r(x + 13, text_y, span - 100, 23), name, 13, WHITE);
            f.c.right(
                r(x + span - 83, text_y, 70, 23),
                &s.fmt(i),
                15,
                if self.data.active[i] && v.is_some() {
                    WARN
                } else {
                    col
                },
            );
            if with_charts {
                let max = metrics::max(i) as f32;
                let h = (row - 95) as f32;
                let bottom = (y + row - 59) as f32;
                let width = (span - 26) as f32;
                for u in [0., 0.5, 1.] {
                    f.c.rect(r(x + 13, (bottom - h * u) as _, span - 26, 1), 0, LINE);
                }
                if rule.enabled {
                    f.c.rect(
                        r(
                            x + 13,
                            (bottom - h * rule.threshold as f32 / max) as _,
                            span - 26,
                            1,
                        ),
                        0,
                        0x81ffc788,
                    );
                }
                let mut line = vec![];
                let mut previous = 0;
                for snap in &self.data.samples {
                    let val = snap.values[i].filter(|_| (0..=600000).contains(&(t - snap.at)));
                    if val.is_none() || snap.at - previous > 4500 {
                        f.c.line(&line, 1.6, col);
                        line.clear()
                    }
                    if let Some(v) = val {
                        line.push((
                            (x + 13) as f32 + width * (1. - (t - snap.at) as f32 / 600000.),
                            bottom - h * v / max,
                        ))
                    }
                    previous = snap.at;
                }
                f.c.line(&line, 1.6, col);
                if let Some(&(x, y)) = line.last() {
                    f.c.rect(r(x as i32 - 2, y as i32 - 2, 4, 4), 2, col)
                }
            }
            let y = y + row - if with_charts { 46 } else { 33 };
            f.button(
                r(x + 12, y, 83, 26),
                Act::Rule(i, 0),
                if rule.enabled {
                    "경고 켜짐"
                } else {
                    "경고 꺼짐"
                },
                rule.enabled,
            );
            f.button(r(x + span - 132, y, 27, 26), Act::Rule(i, -1), "−", false);
            f.c.mid(
                r(x + span - 104, y, 63, 26),
                &format!("{}{}", rule.threshold, metrics::unit(i)),
                12,
                WHITE,
            );
            f.button(r(x + span - 40, y, 27, 26), Act::Rule(i, 1), "+", false);
        }
        let y = 3 * row + 71;
        for (i, v) in [s.ram, s.vram].iter().enumerate() {
            let name = if i == 0 { "RAM" } else { "VRAM" };
            let b = r(20 + i as i32 * (span + 10), y, span, 20);
            f.c.txt(
                b,
                &if s.val(i + 4).is_some() {
                    format!("{name}    {:.1} / {:.1} GiB", v[0], v[1])
                } else {
                    format!("{name}    센서 대기")
                },
                12,
                DIM,
            );
        }
        f.c.txt(
            r(20, y + 22, w - 40, 20),
            &format!(
                "GPU 핫스폿  {}      ·      VRAM 온도  {}      ·      온도 센서  {}",
                s.fmt(6),
                s.fmt(7),
                if s.val(1).is_some() {
                    "연결됨"
                } else {
                    "연결 대기"
                }
            ),
            12,
            DIM,
        );
        for i in 0..2 {
            let x = 20 + i * (span + 10);
            let y = y + 52;
            f.c.txt(
                r(x, y, 125, 26),
                if i == 0 {
                    "재알림 간격"
                } else {
                    "해제 여유값"
                },
                12,
                WHITE,
            );
            f.button(
                r(x + span - 135, y, 27, 26),
                Act::Adjust(i == 0, -1),
                "−",
                false,
            );
            f.button(
                r(x + span - 43, y, 27, 26),
                Act::Adjust(i == 0, 1),
                "+",
                false,
            );
            f.c.mid(
                r(x + span - 107, y, 63, 26),
                &if i == 0 {
                    format!("{}초", self.rules.cooldown_seconds)
                } else {
                    self.rules.hysteresis.to_string()
                },
                12,
                WHITE,
            );
        }
        f.c.rect(r(20, y + 90, w - 40, 1), 0, LINE);
        f.c.title(r(20, y + 96, w - 40, 22), "경고 기록", 13, WHITE);
        let list = &self.data.events;
        if list.is_empty() {
            f.c.txt(r(20, y + 120, w - 40, 24), "최근 경고가 없습니다", 12, SUB)
        }
        for (i, v) in list.iter().skip(self.scroll).take(2).enumerate() {
            f.c.txt(r(20, y + 120 + i as i32 * 18, w - 40, 18), v, 11, WARN)
        }
        if list.len() > 2 {
            f.footer(list.len(), self.scroll, 2)
        }
    }
    fn context(&self, f: &mut Frame) {
        let w = f.c.w;
        if self.panel == Preview {
            if let Some(g) = self.group() {
                let n = g.windows.len();
                let cap = ((w - 20) / 230).clamp(1, 4) as usize;
                let cell = (w - 20) / cap as i32;
                for (j, item) in g.windows.iter().skip(self.scroll).take(cap).enumerate() {
                    let x = 10 + j as i32 * cell;
                    f.hit(r(x, 10, cell, 164), Act::Focus(item.id, false));
                    f.c.txt(r(x + 10, 12, cell - 44, 24), &item.title, 12, WHITE);
                    f.symbol(
                        r(x + cell - 32, 10, 26, 26),
                        Act::Focus(item.id, true),
                        0xe711,
                    );
                    let b = r(x + 8, 43, cell - 16, 126);
                    f.c.rect(b, 7, 0xff131313);
                    f.thumbs.push((item.id, b));
                }
                f.footer(n, self.scroll, cap);
            }
            return;
        }
        let mut rows = vec![];
        let title;
        if let Some(g) = self.group() {
            title = g.pin.name.clone();
            for item in &g.windows {
                rows.push((item.title.clone(), Act::Focus(item.id, false)))
            }
            rows.extend([
                (
                    if g.windows.is_empty() {
                        "열기"
                    } else {
                        "새로 실행"
                    }
                    .into(),
                    Act::Run,
                ),
                ("다시 실행".into(), Act::Restart),
                ("종료 (프로세스 완전 종료)".into(), Act::Terminate),
                (
                    if g.pinned {
                        "Dock에서 고정 해제"
                    } else {
                        "Dock에 고정"
                    }
                    .into(),
                    Act::Pin,
                ),
            ]);
        } else {
            title = "Dock".into();
            rows.push((
                if self.dock_settings.hide_taskbar {
                    "Windows 작업표시줄 복원"
                } else {
                    "Windows 작업표시줄 숨기기"
                }
                .into(),
                Act::Taskbar,
            ));
        }
        rows.push(("앱 추가…".into(), Act::Add));
        for (j, item) in self.jumps.iter().enumerate() {
            rows.push((
                format!("{}   ·   {}", item.category, item.label),
                Act::Jump(j),
            ))
        }
        f.c.title(r(20, 11, w - 65, 26), &title, 15, 0xff23262b);
        f.hit(r(w - 43, 10, 28, 28), Act::Show(Panel::None));
        f.c.icon(r(w - 43, 10, 28, 28), 0xe711, 14, 0xff23262b);
        f.c.rect(r(16, 43, w - 32, 1), 0, 0x29000000);
        let cap = ((f.c.h - 88) / 33).max(1) as usize;
        for (i, (s, act)) in rows.iter().skip(self.scroll).take(cap).enumerate() {
            let y = 49 + i as i32 * 33;
            let mut width = w - 24;
            if let Act::Focus(id, _) = act {
                width -= 32;
                f.hit(r(w - 43, y, 29, 30), Act::Focus(*id, true));
                f.c.icon(r(w - 43, y, 29, 30), 0xe711, 13, 0xff23262b)
            }
            f.hit(r(12, y, width, 31), act.clone());
            f.c.txt(
                r(21, y, width - 18, 31),
                s,
                13,
                match act {
                    Act::Terminate => 0xff762525,
                    Act::Jump(_) => 0xff343434,
                    _ => 0xff23262b,
                },
            );
        }
        if self.group().is_none() {
            let value = self.dock_settings.transparency;
            f.c.rect(r(16, 119, w - 32, 1), 0, 0x24000000);
            f.c.txt(r(21, 129, 105, 30), "배경 투명도", 13, 0xff23262b);
            f.c.mid(
                r(w - 113, 129, 61, 30),
                &format!("{value}%"),
                14,
                0xff23262b,
            );
            for (x, label, step, enabled) in [
                (w - 143, "−", -5, value > dock::MIN_TRANSPARENCY),
                (w - 52, "+", 5, value < dock::MAX_TRANSPARENCY),
            ] {
                let b = r(x, 129, 30, 30);
                f.c.rect(b, 8, 0x18000000);
                if enabled {
                    f.hit(b, Act::Transparency(step));
                }
                f.c.mid(b, label, 18, if enabled { 0xff23262b } else { 0x5523262b });
            }
        }
        if self.jump_pending {
            f.c.txt(
                r(20, f.c.h - 35, w - 40, 20),
                "점프 목록 조회 중…",
                11,
                0xff383838,
            )
        } else if rows.len() > cap {
            f.footer(rows.len(), self.scroll, cap)
        }
    }
}
pub fn weekday(d: NaiveDate) -> &'static str {
    ["일", "월", "화", "수", "목", "금", "토"][d.weekday().num_days_from_sunday() as usize]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Renders local Dock icons at normal size and at maximum hover zoom"]
    fn dock_icon_preview() {
        let dir = store::home();
        let mut m = Model::load(&dir);
        m.refresh(&dir, Default::default());
        m.groups.retain(|g| g.pinned);
        m.groups.truncate(9);
        assert!(!m.groups.is_empty());
        for g in &mut m.groups {
            g.windows.clear();
            g.attention = false;
        }
        let fonts = Fonts::new();
        let w = m.dock_w(2048);
        let mid = 50 + 58 * (m.groups.len() as i32 - 1).min(7);
        std::fs::create_dir_all("review").unwrap();
        for (name, zoom, mouse) in [("normal", 0., (-100, -100)), ("zoom", 1., (mid, 40))] {
            let render = || {
                let mut f = Frame::new(&fonts, w, 82, 1.25, mouse);
                f.c.rect(r(0, 0, w, 82), 0, 0xff343434);
                m.dock(&mut f, zoom, Option::None);
                f.c.pix
            };
            let start = std::time::Instant::now();
            let sample = render();
            let first = start.elapsed();
            let start = std::time::Instant::now();
            for _ in 0..15 {
                std::hint::black_box(render());
            }
            println!("{name} first {first:?}, repeat {:?}", start.elapsed() / 15);
            sample.save_png(format!("review/icons-{name}.png")).unwrap();
        }
    }

    #[test]
    fn dock_body_is_clear_neutral_and_clickable() {
        let fonts = Fonts::new();
        for scale in [1., 1.25, 1.5, 2.] {
            let mut c = Canvas::new(&fonts, 560, 82, scale);
            c.dock_glass(dock::DEFAULT_TRANSPARENCY);
            assert_eq!(c.pix.pixel(0, 0).unwrap().alpha(), 0);
            let mid = c.pix.width() / 2;
            for y in 2..c.pix.height() - 2 {
                let p = c.pix.pixel(mid, y).unwrap();
                assert!((101..=117).contains(&p.alpha()));
                assert_eq!(p.red(), p.green());
                assert_eq!(p.green(), p.blue());
            }
        }
    }

    #[test]
    fn layout_at_desktop_scales() {
        let dir = tempfile::tempdir().unwrap();
        let mut m = Model::load(dir.path());
        let font = Fonts::new();
        for (width, height, scale) in [
            (2048, 1152, 1.25),
            (1920, 1080, 1.0),
            (1280, 720, 1.5),
            (1024, 768, 1.0),
            (1560, 900, 1.25),
            (1280, 720, 1.),
            (1200, 720, 1.),
            (1020, 720, 1.),
            (930, 720, 1.),
            (800, 600, 1.),
            (720, 540, 1.5),
            (640, 480, 2.),
        ] {
            let mut top = Frame::new(&font, width, TOP_HEIGHT, scale, (-1, -1));
            m.top(&mut top);
            let graph = top
                .hits
                .iter()
                .filter(|(_, a)| *a == Act::Show(Metrics))
                .map(|(b, _)| b.x + b.w)
                .max()
                .unwrap();
            let tray = top
                .hits
                .iter()
                .find(|(_, a)| *a == Act::Show(Tray))
                .unwrap()
                .0;
            assert!(graph < tray.x, "width {width}: {graph} vs {}", tray.x);
            for (i, (b, a)) in top.hits.iter().enumerate() {
                assert!(
                    b.x >= 0 && b.x + b.w <= width && b.y >= 0 && b.y + b.h <= TOP_HEIGHT,
                    "{width} {b:?} {a:?}"
                );
                for (other, action) in &top.hits[..i] {
                    assert!(
                        b.x + b.w <= other.x || other.x + other.w <= b.x,
                        "{width} {a:?} overlaps {action:?}"
                    );
                }
            }
            for p in [System, Audio, Tray, Metrics, Network, Calendar, Menu] {
                m.panel = p;
                let (w, h) = m.size(width, height);
                let mut f = Frame::new(&font, w, h, scale, (-1, -1));
                m.popup(&mut f);
                assert!(!f.hits.is_empty());
                for (b, a) in f.hits {
                    assert!(
                        b.x >= 0 && b.y >= 0 && b.x + b.w <= w && b.y + b.h <= h,
                        "{a:?} {b:?} {p:?}"
                    );
                }
            }
        }
    }
    #[test]
    fn holidays() {
        let dir = tempfile::tempdir().unwrap();
        let m = Model::load(dir.path());
        assert_eq!(m.holidays.len(), 46);
        assert_eq!(m.holidays["2026-12-25"], "성탄절");
        assert!(m.holidays["2027-12-27"].starts_with("대체공휴일"));
    }
}
