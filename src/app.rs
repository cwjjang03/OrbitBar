use crate::{
    agenda::{self, Agenda},
    dock, metrics,
    native::{self, Message, Surface},
    net, now,
    paint::*,
    shell, store, sys,
    transition::{Activation, Animator},
    tray::{self, Action},
    ui::{Act, Frame, Model, Panel},
    wide,
};
use anyhow::{ensure, Context, Result};
use chrono::{Datelike, Local, NaiveDate};
use std::{
    collections::HashMap,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    ptr::null_mut,
    sync::mpsc::{self, Receiver, Sender},
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::Power::SetSuspendState,
    UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};
enum Reply {
    Agenda(NaiveDate, Result<Agenda>),
    Jumps(i64, Vec<shell::Jump>),
    Error(String),
}
pub struct App {
    dir: PathBuf,
    m: Model,
    fonts: Fonts,
    top: Surface,
    dock: Surface,
    animator: Animator,
    origins: HashMap<String, R>,
    pop: Surface,
    tip: Surface,
    tip_at: i64,
    screen: RECT,
    s: f32,
    top_y: i32,
    old: (i32, i32),
    reveal: i64,
    alpha: f32,
    want: bool,
    fade_from: f32,
    fade_start: i64,
    zoom: f32,
    hover: String,
    hover_at: i64,
    preview_until: i64,
    bounce: Option<(String, i64)>,
    drag: Option<(String, i32)>,
    moving_volume: bool,
    last_selected: HashMap<String, isize>,
    tray_hover: Option<String>,
    tray_tx: tray::Sender,
    trays: Receiver<Vec<tray::Icon>>,
    metric_rx: Receiver<metrics::Sample>,
    net_tx: Sender<bool>,
    net_rx: Receiver<net::Network>,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
    cal_busy: bool,
    cal_next: i64,
    day: NaiveDate,
    menu_at: i64,
    anchor: i32,
    keyboard_origin: HWND,
    previous: HWND,
    focused_at: i64,
    focus_row: Option<usize>,
    notify_at: i64,
    err_at: i64,
    dirty: bool,
    quit: bool,
    hotkey: bool,
    hook: u32,
    taskbar_created: u32,
    refresh_at: i64,
    device_at: i64,
    health_at: i64,
    shell_at: i64,
    launcher: Option<windows::Win32::UI::Shell::IAppVisibility>,
    reserve: bool,
}
impl App {
    unsafe fn new(dir: PathBuf) -> Result<Self> {
        let top = Surface::new("OrbitBar · 상단바", native::Glass::Blur)?;
        let dock = Surface::new("OrbitBar · Dock", native::DOCK_GLASS)?;
        let pop = Surface::new("OrbitBar · 패널", native::Glass::Acrylic)?;
        let (screen, s) = native::monitor();
        let mut m = Model::load(&dir);
        m.refresh(&dir, screen);
        let (tx, rx) = mpsc::channel();
        let (net_tx, net_rx) = net::start(dir.clone());
        let metric_rx = metrics::start();
        let (tray_tx, _) = tokio::sync::mpsc::unbounded_channel();
        let (_, trays) = mpsc::channel();
        let hook = RegisterWindowMessageW(wide("SHELLHOOK").as_ptr());
        RegisterShellHookWindow(top.h);
        let taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        let hotkey = RegisterHotKey(top.h, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x44) != 0;
        DragAcceptFiles(dock.h, 1);
        Ok(Self {
            dir,
            m,
            top,
            dock,
            animator: Animator::default(),
            origins: HashMap::new(),
            pop,
            tip: Surface::new("OrbitBar · 도움말", native::Glass::None)?,
            tip_at: 0,
            screen,
            s,
            fonts: Fonts::new(),
            top_y: 0,
            old: native::cursor(),
            reveal: 0,
            alpha: 0.,
            want: false,
            fade_from: 0.,
            fade_start: 0,
            zoom: 0.,
            hover: String::new(),
            hover_at: 0,
            preview_until: 0,
            bounce: None,
            drag: None,
            moving_volume: false,
            last_selected: HashMap::new(),
            tray_hover: None,
            tray_tx,
            trays,
            metric_rx,
            net_tx,
            net_rx,
            tx,
            rx,
            cal_busy: false,
            cal_next: 0,
            day: Local::now().date_naive(),
            menu_at: 0,
            anchor: 0,
            keyboard_origin: null_mut(),
            previous: GetForegroundWindow(),
            focused_at: 0,
            focus_row: None,
            notify_at: 0,
            err_at: 0,
            dirty: true,
            quit: false,
            hotkey,
            hook,
            taskbar_created,
            refresh_at: 0,
            device_at: 0,
            health_at: 0,
            shell_at: 0,
            launcher: shell::launcher(),
            reserve: true,
        })
    }
    fn px(&self, n: i32) -> i32 {
        (self.s * n as f32).round() as _
    }
    fn width(&self) -> i32 {
        ((self.screen.right - self.screen.left) as f32 / self.s).round() as i32
    }
    fn height(&self) -> i32 {
        ((self.screen.bottom - self.screen.top) as f32 / self.s).round() as i32
    }
    fn capacity(&self) -> usize {
        ((self.m.dock_w(self.width()) - 34) / 58).max(1) as usize
    }
    fn keep_visible(&mut self, i: usize) {
        let cap = self.capacity();
        if i < self.m.offset {
            self.m.offset = i
        } else if i >= self.m.offset + cap {
            self.m.offset = i + 1 - cap
        }
    }
    fn other(&self, h: HWND) -> bool {
        !h.is_null() && h != self.pop.h && h != self.top.h && h != self.dock.h
    }
    fn error(&mut self, error: impl ToString) {
        self.err_at = now() + 4500;
        self.m.error = error.to_string();
        self.dirty = true;
        if self.m.panel == Panel::None {
            unsafe {
                MessageBoxW(
                    null_mut(),
                    wide(&self.m.error).as_ptr(),
                    wide("OrbitBar").as_ptr(),
                    MB_OK | MB_ICONINFORMATION | MB_TOPMOST,
                );
            }
        }
    }
    fn fetch(&mut self) {
        if self.cal_busy {
            self.cal_next = 0;
            return;
        }
        let d = self.m.day;
        self.cal_busy = true;
        self.cal_next = now() + 300000;
        self.m.cal_state = "iCloud 일정을 가져오는 중…".into();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let _ = tx.send(Reply::Agenda(d, agenda::fetch(d)));
        });
    }
    fn select_day(&mut self, d: NaiveDate) {
        if !(1900..=2199).contains(&d.year()) {
            return;
        }
        let changed = d.month() != self.m.day.month() || d.year() != self.m.day.year();
        self.m.day = d;
        self.m.scroll = 0;
        if changed {
            self.m.agenda = Agenda::default();
            self.fetch()
        }
        self.dirty = true;
    }
    unsafe fn dismiss(&mut self, restore: bool) {
        let owned = !self.other(GetForegroundWindow());
        self.pop.show(false);
        self.m.panel = Panel::None;
        self.m.selected = None;
        self.focus_row = None;
        self.m.agenda = Agenda::default();
        self.m.jumps.clear();
        self.m.keyboard = None;
        self.m.jump_pending = false;
        self.hover_at = now();
        self.moving_volume = false;
        self.dirty = true;
        if restore && owned && IsWindow(self.keyboard_origin) != 0 {
            SetForegroundWindow(self.keyboard_origin);
        }
        self.keyboard_origin = null_mut();
    }
    unsafe fn open(&mut self, p: Panel, anchor: i32, selected: Option<String>) {
        if p == Panel::None
            || (p == self.m.panel && selected == self.m.selected && p != Panel::Preview)
        {
            self.dismiss(true);
            return;
        }
        if self.m.panel == Panel::Calendar {
            self.m.agenda = Agenda::default()
        }
        if p != Panel::Preview && self.keyboard_origin.is_null() {
            self.keyboard_origin = self.previous;
        }
        self.anchor = anchor;
        self.m.panel = p;
        self.m.scroll = 0;
        self.m.selected = selected;
        self.m.error.clear();
        self.m.jumps.clear();
        self.focus_row = None;
        self.dirty = true;
        self.menu_at = now();
        if p == Panel::Calendar {
            self.m.day = Local::now().date_naive();
            self.fetch()
        }
        if p == Panel::Network {
            self.mark_seen();
        }
        if p == Panel::Menu {
            self.m.jump_pending = false;
            if let Some(g) = self.m.group().cloned() {
                self.m.jump_pending = true;
                let tx = self.tx.clone();
                let token = self.menu_at;
                thread::spawn(move || {
                    let _ = tx.send(Reply::Jumps(token, shell::jumps(&g)));
                });
            }
        }
        if p == Panel::Preview {
            self.preview_until = now() + 450;
        }
        self.focused_at = 0;
    }
    fn mark_seen(&mut self) {
        if self.m.seen != self.m.network.revision {
            self.m.seen = self.m.network.revision;
            let _ = store::save(self.dir.join("seen.json"), &self.m.seen);
        }
    }
    fn receive(&mut self, t: i64) {
        while let Ok(mut list) = self.trays.try_recv() {
            self.m.prefs.sort(&mut list);
            self.m.tray = list;
            self.dirty = true;
        }
        while let Ok(sample) = self.metric_rx.try_recv() {
            let before = self.m.data.events.first().cloned();
            self.m.data.push(sample, &self.m.rules);
            if let Some(alert) = self
                .m
                .data
                .events
                .first()
                .filter(|x| Some(*x) != before.as_ref())
            {
                shell::announce(self.top.h, alert);
            }
            let _ = store::save(self.dir.join("metrics.json"), &self.m.data);
            self.dirty = true;
        }
        while let Ok(net) = self.net_rx.try_recv() {
            self.m.network = net;
            if self.m.panel == Panel::Network {
                self.mark_seen()
            }
            self.dirty = true;
        }
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Reply::Agenda(d, result) => {
                    self.cal_busy = false;
                    if self.m.panel == Panel::Calendar && self.m.day.with_day(1) == d.with_day(1) {
                        match result {
                            Ok(a) => {
                                self.m.cal_state = format!(
                                    "iCloud  ·  캘린더 {}개  ·  {} 갱신{}",
                                    a.count,
                                    Local::now().format("%H:%M"),
                                    if a.omitted > 0 {
                                        format!("  ·  {}건 해석 실패", a.omitted)
                                    } else {
                                        String::new()
                                    }
                                );
                                self.m.agenda = a;
                            }
                            Err(e) => {
                                self.m.cal_state = e.to_string();
                                self.m.agenda = Agenda::default();
                            }
                        }
                    }
                }
                Reply::Jumps(token, items) => {
                    if token == self.menu_at && self.m.panel == Panel::Menu {
                        self.m.jumps = items;
                        self.m.jump_pending = false;
                    }
                }
                Reply::Error(s) => self.error(s),
            }
            self.dirty = true;
        }
        if self.m.jump_pending && self.menu_at + 5000 < t {
            self.m.jump_pending = false;
            self.dirty = true
        }
        if self.m.panel == Panel::Calendar && !self.cal_busy && t >= self.cal_next {
            self.fetch()
        }
        if !self.m.error.is_empty() && t > self.err_at {
            self.m.error.clear();
            self.dirty = true;
        }
    }
    fn save_order(&mut self) -> Result<()> {
        let mut keys: Vec<_> = self.m.groups.iter().map(|g| g.pin.key.clone()).collect();
        for k in &self.m.order {
            if !keys.contains(k) {
                keys.push(k.clone())
            }
        }
        self.m.order = keys;
        store::save(self.dir.join("order.json"), &self.m.order)
    }
    unsafe fn launch(&mut self, g: &dock::Group, files: &[String]) -> Result<()> {
        let origin = self.origins.get(&g.pin.key).copied();
        let previous = self.previous;
        self.animator.expect(g, origin, previous);
        if let Err(e) = dock::launch(&g.pin, files) {
            self.animator.cancel();
            return Err(e);
        }
        self.bounce = Some((g.pin.key.clone(), now()));
        self.refresh_at = 0;
        Ok(())
    }
    unsafe fn select_window(
        &mut self,
        w: &dock::Window,
        origin: Option<R>,
        close: bool,
        toggle: bool,
    ) -> Result<()> {
        let front = GetForegroundWindow();
        // The cached fullscreen flag only describes the primary monitor.
        let external = self.other(front).then_some(front);
        let full = self.m.full || external.is_some_and(|h| dock::is_fullscreen(h));
        let activation = Activation::for_selection(full, self.m.start, external, self.previous);
        let result = self.animator.raise(w, origin, close, toggle, activation);
        self.dismiss(false);
        self.refresh_at = 0;
        result
    }
    unsafe fn activate(&mut self, key: &str, button: u32) -> Result<()> {
        let Some(g) = self.m.groups.iter().find(|g| g.pin.key == key).cloned() else {
            return Ok(());
        };
        let launch = button == WM_MBUTTONUP || native::key(VK_SHIFT) || g.windows.is_empty();
        let cycle = native::key(VK_CONTROL);
        if launch {
            self.dismiss(false);
            return self.launch(&g, &[]);
        }
        let w = if cycle {
            dock::cycle(&g, self.last_selected.get(key).copied())
        } else {
            g.windows
                .iter()
                .find(|w| w.active)
                .or_else(|| {
                    g.windows
                        .iter()
                        .find(|w| Some(&w.id) == self.last_selected.get(key))
                })
                .unwrap_or(&g.windows[0])
        };
        self.last_selected.insert(key.into(), w.id);
        self.select_window(w, self.origins.get(key).copied(), false, !cycle)
    }
    fn scroll(&mut self, amount: i32) {
        let n = match self.m.panel {
            Panel::Preview => self.m.group().map_or(0, |g| g.windows.len()),
            Panel::Menu => self
                .m
                .group()
                .map_or(0, |g| g.windows.len() + 5 + self.m.jumps.len()),
            Panel::Calendar => self
                .m
                .agenda
                .events
                .iter()
                .filter(|e| e.on(self.m.day))
                .count(),
            Panel::Tray => self.m.tray.len(),
            Panel::Network => self.m.network.events.len(),
            Panel::Metrics => self.m.data.events.len(),
            _ => 0,
        };
        self.m.scroll = self
            .m
            .scroll
            .saturating_add_signed(amount as isize)
            .min(n.saturating_sub(1));
        self.dirty = true;
    }
    fn volume(&mut self, x: i32) -> Result<()> {
        let x = ((x - self.pop.bounds.x) as f32 / self.s - 22.)
            / (self.pop.bounds.w as f32 / self.s - 88.);
        self.m.audio = shell::audio(Some((x * 100.).round() as i32), false)?;
        self.dirty = true;
        Ok(())
    }
    unsafe fn dispatch(&mut self, act: Act, msg: u32, x: i32) -> Result<()> {
        self.dirty = true;
        if msg != WM_LBUTTONUP
            && !matches!(act,Act::Tray(_)|Act::Launch(_)|Act::Focus(_,_) if msg==WM_MBUTTONUP || msg==WM_RBUTTONUP || msg==WM_LBUTTONDBLCLK)
        {
            return Ok(());
        }
        match act {
            Act::Show(p) => self.open(p, x, None),
            Act::Launch(k) if k.starts_with("ms-settings:") => {
                self.dismiss(false);
                dock::execute(&k, "", "")?
            }
            Act::Launch(k) => {
                if msg == WM_RBUTTONUP {
                    self.open(Panel::Menu, x, Some(k))
                } else if msg != WM_LBUTTONDBLCLK {
                    self.activate(&k, msg)?
                }
            }
            Act::Tray(id) => {
                let a = match msg {
                    WM_RBUTTONUP => Action::RightClick,
                    WM_MBUTTONUP => Action::MiddleClick,
                    WM_LBUTTONDBLCLK => Action::LeftDoubleClick,
                    _ => Action::LeftClick,
                };
                let _ = self.tray_tx.send((id, a));
            }
            Act::TraySet(k, c) => {
                self.m.prefs.change(&self.m.tray, k, c);
                self.m.prefs.sort(&mut self.m.tray);
                store::save(self.dir.join("tray.json"), &self.m.prefs)?
            }
            Act::Limit(d) => {
                self.m.prefs.visible_limit =
                    (self.m.prefs.visible_limit as i32 + d).clamp(0, 12) as usize;
                store::save(self.dir.join("tray.json"), &self.m.prefs)?;
            }
            Act::Mute => self.m.audio = shell::audio(None, true)?,
            Act::Volume => self.volume(x)?,
            Act::Notify => {
                self.dismiss(true);
                if now() - self.notify_at > GetDoubleClickTime() as i64 {
                    self.notify_at = now();
                    native::keys(&[VK_LWIN, 0x4e])?;
                }
            }
            Act::Ime => {
                self.dismiss(true);
                native::ime(true)?;
                self.device_at = 0;
            }
            Act::System(i) => {
                self.dismiss(false);
                if i == 2 {
                    dock::execute(&sys("Taskmgr.exe").to_string_lossy(), "", "")?;
                } else if dock::confirm(
                    [
                        "컴퓨터를 종료할까요?",
                        "컴퓨터를 다시 시작할까요?",
                        "",
                        "절전 모드로 전환할까요?",
                    ][i as usize],
                ) {
                    if i == 3 {
                        ensure!(SetSuspendState(false, false, false), "절전 실패")
                    } else {
                        Command::new(sys("shutdown.exe"))
                            .args([if i == 0 { "/s" } else { "/r" }, "/t", "0"])
                            .creation_flags(0x08000000)
                            .spawn()?;
                    }
                }
            }
            Act::Date(d) => self.select_day(d),
            Act::Month(delta) => self.select_day(agenda::shifted(self.m.day, delta)),
            Act::Refresh => self.fetch(),
            Act::Rule(i, d) => {
                let rule = self.m.rules.metrics.get_mut(metrics::KEYS[i]).unwrap();
                if d == 0 {
                    rule.enabled = !rule.enabled
                } else {
                    rule.threshold = (rule.threshold + d).clamp(1, metrics::max(i))
                }
                self.m.data.active[i] = false;
                store::save(self.dir.join("thresholds.json"), &self.m.rules)?
            }
            Act::Adjust(cool, d) => {
                let cfg = &mut self.m.rules;
                if cool {
                    cfg.cooldown_seconds = (cfg.cooldown_seconds + d * 30).clamp(30, 3600)
                } else {
                    cfg.hysteresis = (cfg.hysteresis + d).clamp(1, 20)
                }
                store::save(self.dir.join("thresholds.json"), cfg)?
            }
            Act::Precise(b) => {
                self.net_tx.send(b)?;
            }
            Act::Scroll(d) => self.scroll(d),
            Act::Focus(id, close) => {
                if msg == WM_RBUTTONUP {
                    return Ok(());
                }
                let w = self
                    .m
                    .window(id)
                    .cloned()
                    .context("창을 찾을 수 없습니다")?;
                if let Some(k) = &self.m.selected {
                    self.last_selected.insert(k.clone(), id);
                }
                let origin = self
                    .m
                    .selected
                    .as_ref()
                    .and_then(|k| self.origins.get(k))
                    .copied();
                self.select_window(&w, origin, close || msg == WM_MBUTTONUP, false)?;
            }
            Act::Run | Act::Restart | Act::Terminate | Act::Pin => {
                let g = self.m.group().cloned().context("앱이 닫혔습니다")?;
                self.dismiss(false);
                match act {
                    Act::Run => self.launch(&g, &[])?,
                    Act::Pin => {
                        if g.pinned {
                            self.m.pins.retain(|p| p.key != g.pin.key)
                        } else {
                            self.m.pins.push(g.pin)
                        }
                        self.save_order()?;
                        store::save(self.dir.join("dock-pins.json"), &self.m.pins)?;
                        self.refresh_at = 0;
                    }
                    _ => {
                        let tx = self.tx.clone();
                        thread::spawn(move || {
                            shell::init();
                            if let Err(e) = dock::terminate(&g, act == Act::Restart) {
                                let _ = tx.send(Reply::Error(e.to_string()));
                            }
                        });
                    }
                }
            }
            Act::Add => {
                self.dismiss(false);
                for pin in dock::choose()? {
                    if !self.m.pins.iter().any(|p| p.key == pin.key) {
                        self.m.pins.push(pin)
                    }
                }
                store::save(self.dir.join("dock-pins.json"), &self.m.pins)?;
                self.refresh_at = 0;
            }
            Act::Transparency(step) => {
                self.m.dock_settings.adjust_transparency(&self.dir, step)?;
            }
            Act::Taskbar => {
                self.m.dock_settings.toggle_taskbar(&self.dir)?;
                self.shell_at = 0;
                self.dismiss(false);
            }
            Act::Jump(i) => {
                let j = self
                    .m
                    .jumps
                    .get(i)
                    .cloned()
                    .context("목록이 변경되었습니다")?;
                let group = self.m.group().cloned();
                self.dismiss(false);
                j.open()?;
                if let Some(g) = group {
                    self.animator
                        .expect(&g, self.origins.get(&g.pin.key).copied(), self.previous);
                    self.refresh_at = 0;
                }
            }
            Act::Exit => {
                if dock::confirm("OrbitBar를 종료하고 Windows 작업표시줄을 복원할까요?")
                {
                    self.quit = true;
                }
            }
        }
        Ok(())
    }
    unsafe fn keyboard(&mut self, k: u16) -> Result<()> {
        if k == VK_ESCAPE {
            self.dismiss(true);
            return Ok(());
        }
        if self.m.panel == Panel::Calendar {
            let d = self.m.day;
            let dow = d.weekday().num_days_from_sunday() as i64;
            let shift = match k {
                VK_LEFT => -1,
                VK_RIGHT => 1,
                VK_UP => -7,
                VK_DOWN => 7,
                VK_HOME => -dow,
                VK_END => 6 - dow,
                _ => 0,
            };
            if shift != 0 {
                self.select_day(d + chrono::Duration::days(shift));
                return Ok(());
            }
            if k == VK_PRIOR || k == VK_NEXT {
                self.select_day(agenda::shifted(d, if k == VK_PRIOR { -1 } else { 1 }));
                return Ok(());
            }
        }
        if self.m.panel != Panel::None {
            let n = self.pop.hits.len();
            if n > 0 {
                match k {
                    VK_UP | VK_DOWN | VK_TAB => {
                        let back = k == VK_UP || (k == VK_TAB && native::key(VK_SHIFT));
                        self.focus_row =
                            Some(self.focus_row.map_or(if back { n - 1 } else { 0 }, |i| {
                                if back {
                                    (i + n - 1) % n
                                } else {
                                    (i + 1) % n
                                }
                            }));
                        self.dirty = true;
                    }
                    VK_RETURN | VK_SPACE => {
                        if let Some((b, a)) =
                            self.focus_row.and_then(|i| self.pop.hits.get(i)).cloned()
                        {
                            self.dispatch(a, WM_LBUTTONUP, self.pop.bounds.x + self.px(b.center()))?
                        }
                    }
                    VK_NEXT | VK_PRIOR => self.scroll(if k == VK_NEXT { 1 } else { -1 }),
                    _ => (),
                }
            }
            return Ok(());
        }
        let n = self.m.groups.len();
        if n == 0 {
            return Ok(());
        }
        let Some(i) = self.m.keyboard else {
            return Ok(());
        };
        let i = i.min(n - 1);
        let next = match k {
            VK_HOME => 0,
            VK_END => n - 1,
            VK_LEFT => (i + n - 1) % n,
            VK_RIGHT => (i + 1) % n,
            VK_TAB => {
                if native::key(VK_SHIFT) {
                    (i + n - 1) % n
                } else {
                    (i + 1) % n
                }
            }
            VK_RETURN | VK_SPACE => {
                return self.activate(&self.m.groups[i].pin.key.clone(), WM_LBUTTONUP)
            }
            VK_F10 | VK_APPS if k == VK_APPS || native::key(VK_SHIFT) => {
                let x =
                    self.dock.bounds.x + self.px(50 + 58 * i.saturating_sub(self.m.offset) as i32);
                self.open(Panel::Menu, x, Some(self.m.groups[i].pin.key.clone()));
                return Ok(());
            }
            _ => i,
        };
        self.m.keyboard = Some(next);
        self.keep_visible(next);
        self.dirty = true;
        Ok(())
    }

    unsafe fn event(&mut self, ev: Message) -> Result<()> {
        let Message { h, msg, w, l } = ev;
        let t = now();
        let win = if h == self.top.h {
            &self.top
        } else if h == self.dock.h {
            &self.dock
        } else {
            &self.pop
        };
        let x = (l as i16) as i32 + win.bounds.x;
        let y = ((l >> 16) as i16) as i32 + win.bounds.y;
        let action = win.at((x, y));
        match msg {
            WM_CLOSE | WM_ENDSESSION => {
                if h == self.pop.h {
                    self.dismiss(true)
                } else if msg == WM_CLOSE || w != 0 {
                    self.quit = true
                }
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                self.animator.cancel();
                self.reserve = true;
                self.dirty = true;
                self.refresh_at = 0;
            }
            native::CALLBACK if w == ABN_POSCHANGED as usize => self.reserve = true,
            WM_HOTKEY => {
                if self.m.keyboard.is_some() {
                    self.dismiss(true);
                    return Ok(());
                }
                self.dismiss(false);
                self.keyboard_origin = GetForegroundWindow();
                let i = self
                    .m
                    .groups
                    .iter()
                    .position(|g| g.windows.iter().any(|w| w.active))
                    .unwrap_or(0);
                self.m.keyboard = Some(i);
                self.keep_visible(i);
                self.reveal = t + 500;
                self.focused_at = 0;
                self.dirty = true;
            }
            WM_KEYDOWN if l & (1 << 30) == 0 || !matches!(w as u16, VK_SPACE | VK_RETURN) => {
                self.keyboard(w as u16)?
            }
            WM_DROPFILES => {
                let (files, p) = native::drop_files(w);
                ensure!(!files.is_empty(), "한 번에 32개까지 놓을 수 있습니다");
                if let Some(Act::Launch(k)) = self
                    .dock
                    .at((self.dock.bounds.x + p.x, self.dock.bounds.y + p.y))
                {
                    let group = self
                        .m
                        .groups
                        .iter()
                        .find(|g| g.pin.key == k)
                        .cloned()
                        .context("앱이 닫혔습니다")?;
                    self.launch(&group, &files)?;
                    self.dismiss(false);
                }
            }
            WM_MOUSEWHEEL => {
                let dy = if (w >> 16) as i16 > 0 { -1 } else { 1 };
                if h == self.dock.h {
                    self.m.offset = self
                        .m
                        .offset
                        .saturating_add_signed(dy)
                        .min(self.m.groups.len().saturating_sub(self.capacity()));
                    self.dirty = true;
                } else if h == self.pop.h {
                    self.scroll(dy as i32)
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if let Some(Act::Launch(k)) = &action {
                    if h == self.dock.h {
                        self.drag = Some((k.clone(), x));
                        SetCapture(h);
                        self.preview_until = 0;
                    }
                }
                if action == Some(Act::Volume) {
                    self.moving_volume = true;
                    SetCapture(h);
                    self.volume(x)?;
                }
                if msg == WM_LBUTTONDBLCLK && matches!(action, Some(Act::Tray(_))) {
                    self.dispatch(action.unwrap(), msg, x)?
                }
            }
            WM_RBUTTONUP | WM_MBUTTONUP | WM_LBUTTONUP => {
                if msg == WM_LBUTTONUP {
                    if self.drag.take().is_some() {
                        ReleaseCapture();
                        if self.m.drag.take().is_some() {
                            self.save_order()?;
                            self.dirty = true;
                            return Ok(());
                        }
                    }
                    if self.moving_volume {
                        ReleaseCapture();
                        self.moving_volume = false;
                        self.volume(x)?;
                        return Ok(());
                    }
                }
                if let Some(a) = action {
                    self.dispatch(a, msg, x)?
                } else if h == self.dock.h && msg == WM_RBUTTONUP {
                    self.open(Panel::Menu, x, None)
                } else if h != self.pop.h {
                    self.dismiss(false)
                }
            }
            _ if msg == self.hook => {
                if w == 0x8006 {
                    self.m.attention.insert(l);
                } else if matches!(w, 1 | 2 | 4 | 6 | 0x8004) {
                    self.m.attention.remove(&l);
                }
                if matches!(w, 1 | 2 | 4 | 0x8004 | 0x8006) {
                    self.refresh_at = 0
                }
            }
            _ if msg == self.taskbar_created => {
                self.shell_at = 0;
                self.reserve = true;
                self.launcher = shell::launcher();
            }
            _ => (),
        }
        Ok(())
    }
    unsafe fn update(&mut self, t: i64, pos: (i32, i32)) -> Result<()> {
        let front = GetForegroundWindow();
        if self.other(front) {
            if self.animator.waiting() && self.previous != front {
                self.refresh_at = 0;
            }
            self.previous = front
        }
        if self.m.keyboard.is_some()
            && self.focused_at != 0
            && self.other(front)
            && t - self.focused_at > 220
        {
            self.dismiss(false)
        }
        let inside = self.pop.visible && self.pop.bounds.hit(pos);
        if !matches!(self.m.panel, Panel::None | Panel::Preview)
            && self.focused_at != 0
            && t - self.focused_at > 160
            && !inside
            && !self.top.bounds.hit(pos)
            && !self.dock.bounds.hit(pos)
            && (self.other(front)
                || (!self.moving_volume && (native::key(VK_LBUTTON) || native::key(VK_RBUTTON))))
        {
            self.dismiss(false)
        }
        self.receive(t);
        if t >= self.refresh_at && self.drag.is_none() {
            self.m.refresh(&self.dir, self.screen);
            self.animator.observe(&self.m.groups);
            self.refresh_at = t + 450;
            self.m.offset = self
                .m
                .offset
                .min(self.m.groups.len().saturating_sub(self.capacity()));
            let old = self.m.start;
            self.m.start = self
                .launcher
                .as_ref()
                .and_then(|l| l.IsLauncherVisible().ok())
                .is_some_and(|r| r.as_bool());
            if !old && self.m.start {
                self.top.raise();
                self.dock.raise();
            }
            if self.m.full
                && !self.m.start
                && self.m.keyboard.is_none()
                && self.m.panel != Panel::None
            {
                self.dismiss(false)
            }
            if self.m.selected.is_some() && self.m.group().is_none() {
                self.dismiss(false)
            }
            self.dirty |= self.dock.visible
                || old != self.m.start
                || self.top.visible == (self.m.full && !self.m.start);
        }
        if t >= self.device_at {
            self.m.ime = native::ime(false).unwrap_or("한/영".into());
            if !self.moving_volume {
                self.m.audio = shell::audio(None, false).unwrap_or_default()
            }
            let day = Local::now().date_naive();
            if day != self.day {
                if self.m.panel == Panel::Calendar && self.m.day == self.day {
                    self.select_day(day)
                }
                self.day = day;
            }
            self.device_at = t + 1000;
            self.dirty = true;
        }
        if self.moving_volume && pos != self.old {
            if native::key(VK_LBUTTON) {
                self.volume(pos.0)?
            } else {
                self.moving_volume = false;
                ReleaseCapture();
            }
        }
        if let Some((k, x)) = &self.drag {
            if native::key(VK_LBUTTON) {
                if (pos.0 - x).abs() >= self.px(5) || self.m.drag.is_some() {
                    if let Some(i) = self.m.groups.iter().position(|g| g.pin.key == *k) {
                        let b = self.dock.bounds;
                        let index = ((((pos.0 - b.x) as f32 / self.s - 21.) / 58.)
                            .floor()
                            .max(0.) as usize
                            + self.m.offset)
                            .min(self.m.groups.len() - 1);
                        if i != index {
                            let group = self.m.groups.remove(i);
                            self.m.groups.insert(index, group);
                        }
                        self.m.drag = Some(index);
                        self.dirty = true;
                    }
                }
            } else {
                self.drag = None;
                self.m.drag = None;
                ReleaseCapture();
            }
        }
        let top = self.top.at(pos);
        let pop = self.pop.at(pos);
        let icon = match top.or(pop) {
            Some(Act::Tray(k)) => Some(k),
            _ => None,
        };
        if self.tray_hover != icon {
            if let Some(k) = self.tray_hover.take() {
                let _ = self.tray_tx.send((k, Action::HoverLeave));
            }
            if let Some(k) = icon.clone() {
                let _ = self.tray_tx.send((k, Action::HoverEnter));
            }
            self.tray_hover = icon;
        }
        if pos != self.old {
            if let Some(k) = self.tray_hover.clone() {
                let _ = self.tray_tx.send((k, Action::HoverMove));
            }
        }
        let d = self.dock_rect();
        let over = self.dock.visible && d.hit(pos);
        if pos != self.old
            && (over
                || inside
                || self.top.bounds.hit(pos)
                || d.hit(self.old)
                || self.pop.bounds.hit(self.old)
                || self.top.bounds.hit(self.old))
        {
            self.dirty = true;
            self.focus_row = None;
        }
        let hover = match self.dock.at(pos) {
            Some(Act::Launch(k)) => k,
            _ => String::new(),
        };
        if hover != self.hover {
            self.hover = hover;
            self.hover_at = t;
            self.dirty = true;
        }
        if self.m.panel == Panel::Preview {
            if inside || (!self.hover.is_empty() && self.m.selected.as_deref() == Some(&self.hover))
            {
                self.preview_until = t + 370
            }
            if t > self.preview_until || self.drag.is_some() {
                self.dismiss(false)
            }
        }
        if self.drag.is_none()
            && !self.animator.playing()
            && self.m.keyboard.is_none()
            && matches!(self.m.panel, Panel::None | Panel::Preview)
            && !self.hover.is_empty()
            && self.m.selected.as_ref() != Some(&self.hover)
        {
            let dragging = native::key(VK_LBUTTON);
            if t - self.hover_at > if dragging { 650 } else { 320 } {
                if let Some(g) = self
                    .m
                    .groups
                    .iter()
                    .find(|g| g.pin.key == self.hover && !g.windows.is_empty())
                {
                    if dragging && g.windows.len() == 1 {
                        let _ = dock::window(&g.windows[0], false, false);
                        self.hover_at = t + 1500
                    } else {
                        self.open(Panel::Preview, pos.0, Some(self.hover.clone()));
                    }
                }
            }
        }
        let near = pos.0 >= d.x - 12
            && pos.0 <= d.x + d.w + 12
            && pos.1 < self.screen.bottom
            && (pos.1 >= self.screen.bottom - 24 || (self.dock.visible && pos.1 >= d.y - 8));
        let crossed = crossed(self.old, pos, self.screen, d);
        let blocked = self.m.full && !self.m.start;
        if blocked {
            self.reveal = 0
        } else if crossed {
            self.reveal = t + 1300
        } else if near {
            self.reveal = self.reveal.max(t + 450)
        }
        let want = self.m.keyboard.is_some()
            || (!blocked
                && (self.m.start
                    || self.drag.is_some()
                    || near
                    || t < self.reveal
                    || matches!(self.m.panel, Panel::Preview | Panel::Menu)));
        if self.want != want {
            self.want = want;
            self.fade_from = self.alpha;
            self.fade_start = t;
            self.dirty = true;
        }
        let target = if want { 1. } else { 0. };
        if self.alpha != target {
            let dt = ((t - self.fade_start) as f32 / 240.).clamp(0., 1.);
            self.alpha = if blocked || self.m.keyboard.is_some() || dt >= 1. {
                target
            } else {
                self.fade_from + (target - self.fade_from) * (1. - (1. - dt).powi(3))
            };
            self.dirty = true;
        }
        if self.bounce.as_ref().is_some_and(|(_, at)| t - *at > 500) {
            self.bounce = None;
            self.dirty = true
        }
        if self.bounce.is_some() {
            self.dirty = true
        }
        let zoom = if over { 1. } else { 0. };
        if self.zoom != zoom {
            self.zoom += (zoom - self.zoom).clamp(-0.18, 0.18);
            self.dirty = true
        }
        if pos != self.old || self.m.panel != Panel::None {
            self.tip_at = t + 520;
            self.tip.show(false);
        } else if t >= self.tip_at
            && !self.tip.visible
            && self.m.keyboard.is_none()
            && self.drag.is_none()
        {
            self.tooltip(pos)?;
        }
        self.old = pos;
        Ok(())
    }
    unsafe fn tooltip(&mut self, pos: (i32, i32)) -> Result<()> {
        let top = self.top.at(pos);
        let above = top.is_none();
        let act = top.or_else(|| self.dock.at(pos));
        let text = match act {
            Some(Act::Launch(k)) => self
                .m
                .groups
                .iter()
                .find(|g| g.pin.key == k)
                .map(|g| g.pin.name.clone())
                .unwrap_or_default(),
            Some(Act::Tray(id)) => self
                .m
                .tray
                .iter()
                .find(|i| i.id == id)
                .map(|i| i.name.clone())
                .unwrap_or_default(),
            Some(Act::Show(Panel::System)) => "시스템 메뉴".into(),
            Some(Act::Show(Panel::Tray)) => {
                format!("트레이 아이콘 정리  ·  전체 {}개", self.m.tray.len())
            }
            Some(Act::Show(Panel::Network)) => {
                format!("{}  ·  연결 기록 보기", self.m.network.status(now()).0)
            }
            Some(Act::Show(Panel::Audio)) => {
                format!("{}  ·  {}%", self.m.audio.name, self.m.audio.volume)
            }
            Some(Act::Show(Panel::Metrics)) => {
                let mut hits = self
                    .top
                    .hits
                    .iter()
                    .filter(|(_, a)| *a == Act::Show(Panel::Metrics));
                let p = self.top.local(pos);
                let s = self.m.data.samples.last().cloned().unwrap_or_default();
                match hits.position(|(b, _)| b.hit(p)) {
                    Some(0) => format!("CPU 패키지  {}   ·   사용률  {}", s.fmt(1), s.fmt(0)),
                    Some(1) => format!("GPU 코어  {}   ·   핫스폿  {}", s.fmt(3), s.fmt(6)),
                    Some(2) => format!(
                        "그래픽 메모리  {:.1} / {:.1} GiB   ·   온도  {}",
                        s.vram[0],
                        s.vram[1],
                        s.fmt(7)
                    ),
                    Some(3) => format!("물리 메모리  {:.1} / {:.1} GiB", s.ram[0], s.ram[1]),
                    _ => "시스템 상세  ·  최근 10분 그래프와 임계값 설정".into(),
                }
            }
            Some(Act::Ime) => "한영 전환".into(),
            Some(Act::Notify) => "Windows 알림 센터".into(),
            Some(Act::Show(Panel::Calendar)) => "달력 및 iCloud 일정".into(),
            _ => return Ok(()),
        };
        if text.is_empty() {
            return Ok(());
        }
        let width = (text
            .chars()
            .map(|c| if c.is_ascii() { 7 } else { 12 })
            .sum::<i32>()
            + 30)
            .clamp(66, 404);
        let mut f = Frame::new(&self.fonts, width, 30, self.s, (-1, -1));
        let b = r(0, 0, width, 30);
        f.c.rect(b, 8, 0xe6151515);
        f.c.mid(b.inset(4), &text, 12, WHITE);
        let x = (pos.0 - self.px(width) / 2)
            .clamp(self.screen.left + 4, self.screen.right - self.px(width) - 4);
        let y = if above {
            self.dock_rect().y - self.px(37)
        } else {
            self.top_y + self.px(TOP_HEIGHT + 5)
        };
        self.tip.draw(f, x, y, 255)
    }
    fn dock_rect(&self) -> R {
        let w = self.px(self.m.dock_w(self.width()));
        r(
            self.screen.left + (self.screen.right - self.screen.left - w) / 2,
            self.screen.bottom - self.px(95),
            w,
            self.px(82),
        )
    }
    unsafe fn paint(&mut self, pos: (i32, i32)) -> Result<()> {
        let w = self.width();
        let h = self.height();
        let d = self.dock_rect();
        if self.m.full && !self.m.start {
            self.top.show(false);
            self.tip.show(false)
        } else {
            let mut f = Frame::new(&self.fonts, w, TOP_HEIGHT, self.s, self.top.local(pos));
            self.m.top(&mut f);
            self.top.draw(f, self.screen.left, self.top_y, 255)?;
        }
        let opacity = (self.alpha * 255.).round() as u8;
        if opacity == 0 {
            self.dock.show(false)
        } else {
            let mut f = Frame::new(
                &self.fonts,
                self.m.dock_w(w),
                82,
                self.s,
                self.dock.local(pos),
            );
            self.m.dock(
                &mut f,
                self.zoom,
                self.bounce
                    .as_ref()
                    .map(|(k, t)| (k.as_str(), ((now() - t) as f32 / 500.).clamp(0., 1.))),
            );
            self.origins = std::mem::take(&mut f.dock_icons);
            for b in self.origins.values_mut() {
                b.x += d.x;
                b.y += d.y;
            }
            self.dock.draw(f, d.x, d.y, opacity)?;
            if self.m.keyboard.is_some() && self.m.panel == Panel::None && self.focused_at == 0 {
                self.dock.focus();
                self.focused_at = now();
            }
        }
        if self.m.panel != Panel::None {
            let (wp, hp) = self.m.size(w, h);
            let side = self.px(12);
            let x = match self.m.panel {
                Panel::System => self.screen.left + side,
                Panel::Calendar | Panel::Tray => self.screen.right - self.px(wp) - side,
                Panel::Metrics => self.screen.left + self.px(154),
                _ => self.anchor - self.px(wp) / 2,
            };
            let x = x.clamp(
                self.screen.left + side,
                (self.screen.right - self.px(wp) - side).max(self.screen.left + side),
            );
            let y = if matches!(self.m.panel, Panel::Preview | Panel::Menu) {
                d.y - self.px(hp + 8)
            } else {
                self.top_y + self.px(TOP_HEIGHT + 4)
            };
            let mut f = Frame::new(&self.fonts, wp, hp, self.s, self.pop.local(pos));
            self.m.popup(&mut f);
            if let Some((b, _)) = self.focus_row.and_then(|i| f.hits.get(i)) {
                f.c.rect(*b, 6, 0x30ffffff)
            }
            self.pop
                .draw(f, x, y.max(self.screen.top + self.px(TOP_HEIGHT + 2)), 255)?;
            if self.focused_at == 0 {
                if self.m.panel != Panel::Preview {
                    self.pop.focus()
                } else {
                    self.pop.raise()
                }
                self.focused_at = now();
            }
        }
        self.dirty = false;
        Ok(())
    }
    unsafe fn health(&self) -> Result<()> {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as _,
            ..Default::default()
        };
        GetMonitorInfoW(
            MonitorFromWindow(self.top.h, MONITOR_DEFAULTTOPRIMARY),
            &mut info,
        );
        let n = &self.m.network;
        let s = self.m.data.samples.last();
        // A fullscreen startup reserves the work area before the first top bar paint.
        let top_height = if self.top.visible {
            self.top.bounds.h
        } else {
            self.px(TOP_HEIGHT)
        };
        store::save(
            self.dir.join("status.json"),
            &serde_json::json!({"pid":std::process::id(),"at":now(),"top":self.top.visible,"topHeight":top_height,"workTop":info.rcWork.top,"workBottom":info.rcWork.bottom,"screenBottom":self.screen.bottom,"dock":self.dock.visible,"dockWidth":self.dock_rect().w,"dockTransparency":self.m.dock_settings.transparency,"full":self.m.full,"start":self.m.start,"keyboard":self.m.keyboard.is_some(),"hotkey":self.hotkey,"taskbarHidden":self.m.dock_settings.hide_taskbar,"taskbarsVisible":native::taskbars().into_iter().filter(|&h|IsWindowVisible(h)!=0).count(),"panel":format!("{:?}",self.m.panel),"thumbnails":self.pop.thumb_count(),"tray":self.m.tray.len(),"pins":self.m.pins.len(),"apps":self.m.groups.len(),"icons":self.m.icons.len(),"sensors":s.map(|s|s.values.map(|v|v.is_some())),"audio":!self.m.audio.name.is_empty(),"network":n.status(now()).0,"pingTarget":net::TARGET,"pingMs":n.latency(now()),"networkHistory":n.events.len(),"probes":n.probes,"precise":n.precise(now()),"historyRevision":n.revision,"samples":self.m.data.samples.len(),"calendarConnected":self.m.agenda.count>0,"jumpItems":self.m.jumps.len()}),
        )
    }
    unsafe fn run(&mut self, bar: &mut native::Appbar) -> Result<()> {
        let mut last = 0;
        let mut tray_started = false;
        let mut explorer = GetShellWindow();
        let mut recover = 0;
        loop {
            let ms = if self.animator.playing() {
                6
            } else if self.animator.waiting()
                || self.alpha > 0. && self.alpha < 1.
                || self.drag.is_some()
                || self.bounce.is_some()
                || self.zoom != 0.
            {
                14
            } else {
                34
            };
            for ev in native::pump(ms) {
                if let Err(e) = self.event(ev) {
                    self.error(e)
                }
            }
            if self.quit {
                break;
            }
            let t = now();
            if t < last || t - last > 3000 {
                self.device_at = 0;
                self.refresh_at = 0;
                self.health_at = 0;
                self.shell_at = 0;
                self.reserve = true;
                self.reveal = 0;
            }
            last = t;
            if t >= self.shell_at && GetShellWindow() != explorer {
                let replacement = GetShellWindow();
                if !replacement.is_null() && !native::taskbars().is_empty() {
                    if let Ok(rebuilt) = native::Appbar::register(self.top.h) {
                        // The old Explorer no longer owns a registration. Dropping its token
                        // here would remove the new registration for this same HWND.
                        std::mem::forget(std::mem::replace(bar, rebuilt));
                        explorer = replacement;
                        self.reserve = true;
                        self.launcher = shell::launcher();
                    }
                }
            }
            if self.reserve {
                self.reserve = false;
                (self.screen, self.s) = native::monitor();
                if let Ok(y) = bar.reserve(self.screen, self.px(TOP_HEIGHT)) {
                    self.top_y = y;
                    recover = 0;
                } else {
                    recover += 1;
                    ensure!(recover < 150, "작업 영역 예약 실패");
                    self.reserve = true;
                    thread::sleep(std::time::Duration::from_millis(200));
                    continue;
                }
                self.dirty = true;
            }
            if self.animator.playing() {
                self.animator.tick();
                self.hover_at = t;
                self.tip_at = t + 520;
                self.tip.show(false);
            }
            let p = native::cursor();
            if let Err(e) = self.update(t, p) {
                self.error(e)
            }
            if self.dirty {
                self.paint(p)?
            }
            if t >= self.shell_at {
                self.shell_at = t + 1000;
                native::taskbar(&self.dir, self.m.dock_settings.hide_taskbar)?;
                if !tray_started {
                    (self.tray_tx, self.trays) = tray::start();
                    tray_started = true;
                }
                if !self.hotkey {
                    self.hotkey =
                        RegisterHotKey(self.top.h, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x44)
                            != 0;
                }
            }
            if t >= self.health_at {
                self.health_at = t + 1000;
                self.health()?;
            }
        }
        Ok(())
    }
}
impl Drop for App {
    fn drop(&mut self) {
        unsafe {
            if self.hotkey {
                UnregisterHotKey(self.top.h, 1);
            }
            DeregisterShellHookWindow(self.top.h);
            let _ = native::taskbar(&self.dir, false);
        }
    }
}
fn crossed(a: (i32, i32), b: (i32, i32), s: RECT, d: R) -> bool {
    if a.1 < s.top
        || a.1 >= s.bottom
        || a.0 < s.left
        || a.0 >= s.right
        || b.1 < s.bottom
        || b.1 <= a.1
    {
        return false;
    }
    let x = a.0 as f64 + (b.0 - a.0) as f64 * (s.bottom - a.1) as f64 / (b.1 - a.1) as f64;
    x >= (d.x - 12) as f64 && x <= (d.x + d.w + 12) as f64
}
pub fn start() -> Result<()> {
    unsafe {
        let mutex = windows_sys::Win32::System::Threading::CreateMutexW(
            std::ptr::null(),
            0,
            wide("Local\\OrbitBar.Single.1").as_ptr(),
        );
        if mutex.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        shell::init();
        native::setup()?;
        let dir = store::home();
        store::migrate(&dir)?;
        // Reserve the primary edge before the tray listener starts forwarding shell messages.
        let mut app = App::new(dir)?;
        app.paint(native::cursor())?;
        let mut bar = native::Appbar::register(app.top.h)?;
        Command::new(std::env::current_exe()?)
            .args(["--guard", &std::process::id().to_string()])
            .creation_flags(0x08000000)
            .spawn()?;
        app.run(&mut bar)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edge() {
        let s = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        let d = r(700, 1300, 1160, 120);
        assert!(crossed((1000, 1320), (1040, 1560), s, d));
        assert!(!crossed((20, 1300), (30, 1500), s, d));
    }
}
