use super::{
    collect::{self, Sampler, Snapshot},
    model::{Key, Model, Page},
    system,
    view::{self, Action, View},
    CLASS,
};
use crate::{decode, dock, paint::Fonts, wide};
use anyhow::{ensure, Context, Result};
use std::{
    cell::RefCell,
    collections::VecDeque,
    io,
    mem::size_of,
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{Dialogs::*, EM_SETLIMITTEXT, EM_SETSEL},
        HiDpi::*,
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::*,
    },
};

// A modal Win32 handler can re-enter the window procedure. Only immutable
// pixels and a short queue cross that boundary, never the live model.
type Event = (u32, usize, isize);
thread_local! {
    static EVENTS:RefCell<VecDeque<Event>>=const{RefCell::new(VecDeque::new())};
    static FRAME:RefCell<Option<tiny_skia::Pixmap>>=const{RefCell::new(None)};
}
fn scale(h: HWND) -> f32 {
    unsafe { GetDpiForWindow(h).max(96) as f32 / 96. }
}
unsafe extern "system" fn procedure(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            FRAME.with_borrow(|frame| {
                if let Some(p) = frame {
                    let (w, h) = (p.width() as i32, p.height() as i32);
                    let mut info = BITMAPINFO::default();
                    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                    info.bmiHeader.biWidth = w;
                    info.bmiHeader.biHeight = -h;
                    info.bmiHeader.biPlanes = 1;
                    info.bmiHeader.biBitCount = 32;
                    StretchDIBits(
                        dc,
                        0,
                        0,
                        w,
                        h,
                        0,
                        0,
                        w,
                        h,
                        p.data().as_ptr().cast(),
                        &info,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                }
            });
            EndPaint(h, &ps);
            return 0;
        }
        WM_CTLCOLOREDIT => {
            let dc = w as HDC;
            let col = view::EDIT_BG.swap_bytes() >> 8;
            SetTextColor(dc, 0x00f6f6f6);
            SetBkColor(dc, col);
            SetDCBrushColor(dc, col);
            return GetStockObject(DC_BRUSH) as isize;
        }
        WM_GETMINMAXINFO => {
            let dims = &mut *(l as *mut MINMAXINFO);
            dims.ptMinTrackSize = POINT { x: 850, y: 486 };
            return 0;
        }
        WM_DPICHANGED => {
            let b = *(l as *const RECT);
            SetWindowPos(
                h,
                null_mut(),
                b.left,
                b.top,
                b.right - b.left,
                b.bottom - b.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            return 0;
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return 0;
        }
        WM_COMMAND if (w >> 16) as u32 != EN_CHANGE => return 0,
        WM_SIZE | WM_COMMAND | WM_MOUSEWHEEL | WM_MOUSEMOVE | WM_CAPTURECHANGED
        | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONUP | WM_CLOSE => {
            EVENTS.with_borrow_mut(|q| {
                if msg == WM_MOUSEMOVE && q.back().is_some_and(|e| e.0 == msg) {
                    q.pop_back();
                }
                q.push_back((msg, w, l));
            });
            return 0;
        }
        _ => (),
    }
    DefWindowProcW(h, msg, w, l)
}

enum Request {
    Sample(Page),
    Service(system::Service),
}
enum Reply {
    Sample(Page, Result<Box<Snapshot>>),
    Service(Result<()>),
}
fn worker() -> (Sender<Request>, Receiver<Reply>) {
    let (tx, jobs) = mpsc::channel();
    let (out, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut sampler = Sampler::new();
        for job in jobs {
            let result = match job {
                Request::Sample(p) => Reply::Sample(
                    p,
                    sampler
                        .sample(p == Page::Services, p == Page::Startup)
                        .map(Box::new),
                ),
                Request::Service(s) => Reply::Service(system::change_service(&s)),
            };
            if out.send(result).is_err() {
                break;
            }
        }
    });
    (tx, rx)
}

struct Window {
    h: HWND,
    edit: HWND,
    font: HFONT,
    fonts: Fonts,
    view: View,
    m: Model,
    w: i32,
    height: i32,
    dpi: f32,
    dirty: bool,
    drag: Option<i32>,
    wheel: i32,
    tx: Sender<Request>,
    rx: Receiver<Reply>,
    pending: bool,
    changing: bool,
    due: Instant,
    force: bool,
    switching: Option<dock::Switch>,
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(self.h) != 0 {
                DestroyWindow(self.h);
            }
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
            FRAME.set(None);
        }
    }
}
impl Window {
    unsafe fn resize(&mut self) {
        if IsIconic(self.h) != 0 {
            return;
        }
        let mut b = RECT::default();
        GetClientRect(self.h, &mut b);
        // Fit all columns on a small display even with large Windows text scaling.
        let s = scale(self.h)
            .min(b.right as f32 / 990.)
            .min(b.bottom as f32 / 500.)
            .max(0.5);
        if self.dpi != s {
            let font = CreateFontW(
                -(14. * s).round() as i32,
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as _,
                0,
                0,
                CLEARTYPE_QUALITY as _,
                0,
                wide("Malgun Gothic").as_ptr(),
            );
            SendMessageW(self.edit, WM_SETFONT, font as usize, 1);
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
            self.font = font;
            self.dpi = s;
        }
        self.w = ((b.right as f32 / s).ceil() as i32).max(1);
        self.height = ((b.bottom as f32 / s).ceil() as i32).max(1);
        self.m.capacity = view::capacity(self.height);
        self.m.offset = self
            .m
            .offset
            .min(self.m.rows.len().saturating_sub(self.m.capacity));
        let rect = view::input(self.w);
        let rect = crate::paint::r(rect.x + 33, rect.y + 7, rect.w - 61, 21).physical(s);
        SetWindowPos(
            self.edit,
            null_mut(),
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        self.dirty = true;
    }
    unsafe fn paint(&mut self) {
        if !self.dirty || IsIconic(self.h) != 0 || self.w < 640 || self.height < 400 {
            return;
        }
        let editing = self.m.run || !self.m.query.is_empty() || GetFocus() == self.edit;
        if self.view.editing != editing {
            ShowWindow(self.edit, if editing { SW_SHOWNOACTIVATE } else { SW_HIDE });
            self.view.editing = editing;
        }
        let mut pix = self
            .view
            .draw(&self.fonts, &self.m, self.w, self.height, self.dpi);
        for p in pix.data_mut().chunks_exact_mut(4) {
            p.swap(0, 2)
        }
        FRAME.set(Some(pix));
        InvalidateRect(self.h, null(), 0);
        UpdateWindow(self.h);
        self.dirty = false;
    }
    fn refresh(&mut self) -> Result<()> {
        while let Ok(reply) = self.rx.try_recv() {
            self.dirty = true;
            match reply {
                Reply::Sample(page, result) => {
                    self.pending = false;
                    self.due = Instant::now() + Duration::from_millis(self.m.interval);
                    if page != self.m.page {
                        self.force = true;
                        continue;
                    }
                    match result {
                        Ok(s) => self.m.update(*s),
                        Err(e) => self.m.snap.warning = e.to_string(),
                    }
                }
                Reply::Service(result) => {
                    self.changing = false;
                    self.m.message = match result {
                        Ok(()) => "서비스 변경을 요청했습니다.".into(),
                        Err(e) => e.to_string(),
                    };
                    self.force = true;
                }
            }
        }
        if !self.pending && (self.force || !self.m.paused && Instant::now() >= self.due) {
            self.tx
                .send(Request::Sample(self.m.page))
                .context("시스템 정보 수집이 중단됐습니다.")?;
            self.pending = true;
            self.force = false;
        }
        Ok(())
    }
    unsafe fn input(&self) -> String {
        let mut buf = vec![0u16; GetWindowTextLengthW(self.edit) as usize + 1];
        GetWindowTextW(self.edit, buf.as_mut_ptr(), buf.len() as _);
        decode(&buf)
    }
    unsafe fn set_text(&self, s: &str) {
        SetWindowTextW(self.edit, wide(s).as_ptr());
    }
    unsafe fn focus(&mut self) {
        ShowWindow(self.edit, SW_SHOWNOACTIVATE);
        self.view.editing = true;
        SetFocus(self.edit);
        SendMessageW(self.edit, EM_SETSEL, 0, -1);
    }
    unsafe fn navigate(&mut self, page: Page) {
        SetFocus(self.h);
        self.m.navigate(page);
        self.set_text("");
        self.force = true;
    }
    unsafe fn confirm(&self, text: &str) -> bool {
        MessageBoxW(
            self.h,
            wide(text).as_ptr(),
            wide("OrbitBar · 작업 관리자").as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    }
    unsafe fn change(&mut self, priority: Option<u32>) -> Result<()> {
        let Some(p) = self.m.process().filter(|p| p.mutable()) else {
            return Ok(());
        };
        let question = if let Some(v) = priority {
            format!(
                "우선순위를 ‘{}’(으)로 변경할까요?\n시스템 응답 속도에 영향을 줄 수 있습니다.",
                collect::priority_label(v)
            )
        } else {
            "이 작업을 강제로 끝낼까요?\n저장하지 않은 데이터가 손실될 수 있습니다.".into()
        };
        if self.confirm(&format!("{}  (PID {})\n\n{question}", p.name, p.id.pid)) {
            collect::change(p, priority)?;
            self.m.message = if priority.is_some() {
                "우선순위를 변경했습니다."
            } else {
                "작업 종료를 요청했습니다."
            }
            .into();
            self.force = true;
        }
        Ok(())
    }
    unsafe fn action(&mut self, a: Action) -> Result<()> {
        use Action::*;
        self.dirty = true;
        self.m.message.clear();
        match a {
            Nav(p) => self.navigate(p),
            Metric(i) => {
                self.navigate(Page::Performance);
                self.m.metric = i
            }
            Search => {
                if self.m.page == Page::Performance && !self.m.run {
                    self.navigate(Page::Processes);
                }
                self.focus()
            }
            Clear => {
                SetFocus(self.h);
                if self.m.run {
                    self.m.run = false;
                    self.set_text(&self.m.query)
                } else {
                    self.set_text("");
                    self.m.query.clear();
                    self.m.rebuild()
                }
            }
            Run => {
                self.m.run = true;
                self.set_text("");
                self.focus()
            }
            Browse => {
                let mut buf = vec![0u16; 32768];
                let filter = wide("프로그램 및 바로가기\0*.exe;*.lnk;*.msc\0모든 파일\0*.*\0");
                let mut f = OPENFILENAMEW {
                    lStructSize: size_of::<OPENFILENAMEW>() as u32,
                    hwndOwner: self.h,
                    lpstrFilter: filter.as_ptr(),
                    lpstrFile: buf.as_mut_ptr(),
                    nMaxFile: buf.len() as u32,
                    Flags: OFN_EXPLORER
                        | OFN_FILEMUSTEXIST
                        | OFN_NOCHANGEDIR
                        | OFN_NODEREFERENCELINKS,
                    ..Default::default()
                };
                if GetOpenFileNameW(&mut f) != 0 {
                    self.set_text(&format!("\"{}\"", decode(&buf)))
                }
                self.focus();
            }
            Execute => {
                ensure!(self.m.run, "새 작업을 선택하세요.");
                let cmd = self.input();
                let (path, args) = split_command(&cmd)?;
                dock::execute(path, args, "")?;
                self.action(Clear)?;
                self.force = true;
            }
            Pause => {
                self.m.paused = !self.m.paused;
                self.force = !self.m.paused
            }
            Options => self.options()?,
            Sort(i) => self.m.sort_by(i),
            Select(i) => self.m.select(i),
            Scroll => (),
            Apps => {
                self.m.apps = !self.m.apps;
                self.m.offset = 0;
                self.m.rebuild()
            }
            All => {
                self.m.session = None;
                self.m.offset = 0;
                self.m.rebuild()
            }
            Switch => {
                if let Some(p) = self.m.process().filter(|p| p.window != 0) {
                    self.switching = collect::bring_forward(p)?;
                }
            }
            Location => {
                if let Some(p) = self.m.process().filter(|p| !p.path.is_empty()) {
                    dock::execute(
                        &std::env::var_os("SystemRoot")
                            .map(std::path::PathBuf::from)
                            .context("Windows 경로 확인 필요")?
                            .join("explorer.exe")
                            .to_string_lossy(),
                        &format!("/select,\"{}\"", p.path),
                        "",
                    )?;
                }
            }
            End => self.change(None)?,
            Service => {
                ensure!(!self.changing, "이전 요청을 처리하고 있습니다.");
                if let Some(s) = self.m.service() {
                    if let Some(action) = s.action() {
                        if self.confirm(&format!("{} ({})\n\n서비스를 {action}할까요?\n연결된 프로그램에 영향을 줄 수 있습니다.",s.label,s.name)){
                            self.tx.send(Request::Service(s.clone())).context("서비스 요청 실패")?;
                            self.changing=true;
                            self.m.message="서비스 요청 처리 중…".into();
                        }
                    }
                }
            }
            Session => {
                if let Some(Key::Session(id)) = self.m.selected {
                    self.navigate(Page::Processes);
                    self.m.session = Some(id);
                    self.m.rebuild()
                }
            }
            Settings => dock::execute("ms-settings:startupapps", "", "")?,
        }
        Ok(())
    }

    unsafe fn menu(&self, items: &[(usize, &str, bool, bool)]) -> i32 {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return 0;
        }
        for &(id, text, enabled, checked) in items {
            if id == 0 {
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
                continue;
            }
            let flags =
                if enabled { MF_STRING } else { MF_GRAYED } | if checked { MF_CHECKED } else { 0 };
            AppendMenuW(menu, flags, id, wide(text).as_ptr());
        }
        let mut pt = POINT::default();
        GetCursorPos(&mut pt);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            self.h,
            null(),
        );
        DestroyMenu(menu);
        cmd
    }
    unsafe fn options(&mut self) -> Result<()> {
        match self.menu(&[
            (1, "지금 새로 고침\tF5", true, false),
            (2, "항상 위에 표시", true, self.m.topmost),
            (0, "", false, false),
            (500, "0.5초마다 갱신", true, self.m.interval == 500),
            (1000, "1초마다 갱신", true, self.m.interval == 1000),
            (2000, "2초마다 갱신", true, self.m.interval == 2000),
            (5000, "5초마다 갱신", true, self.m.interval == 5000),
        ]) {
            1 => self.force = true,
            2 => {
                let z = if self.m.topmost {
                    HWND_NOTOPMOST
                } else {
                    HWND_TOPMOST
                };
                ensure!(
                    SetWindowPos(
                        self.h,
                        z,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE
                    ) != 0,
                    "창 위치 변경 실패"
                );
                self.m.topmost = !self.m.topmost;
            }
            n @ (500 | 1000 | 2000 | 5000) => {
                self.m.interval = n as u64;
                self.m.paused = false;
                self.force = true;
            }
            _ => (),
        }
        Ok(())
    }
    unsafe fn context(&mut self) -> Result<()> {
        self.paint();
        if let Some(p) = self.m.process() {
            let mut items = vec![
                (1, "창 전환", p.window != 0, false),
                (2, "파일 위치 열기", !p.path.is_empty(), false),
                (3, "작업 끝내기\tDel", p.mutable(), false),
                (0, "", false, false),
                (4, "우선순위 변경", false, false),
            ];
            for (i, &(v, label)) in collect::PRIORITIES.iter().enumerate() {
                items.push((
                    10 + i,
                    label,
                    p.mutable() && v != p.priority,
                    p.priority == v,
                ))
            }
            match self.menu(&items) {
                1 => self.action(Action::Switch)?,
                2 => self.action(Action::Location)?,
                3 => self.action(Action::End)?,
                n @ 10..=14 => self.change(Some(collect::PRIORITIES[n as usize - 10].0))?,
                _ => (),
            }
        } else if let Some(action) = self.m.service().and_then(|s| s.action()) {
            if self.menu(&[(1, action, true, false)]) == 1 {
                self.action(Action::Service)?
            }
        } else if self.m.page == Page::Users && self.menu(&[(1, "프로세스 보기", true, false)]) == 1
        {
            self.action(Action::Session)?
        }
        self.dirty = true;
        Ok(())
    }
    unsafe fn key(&mut self, v: u16) -> Result<bool> {
        let editing = GetFocus() == self.edit;
        let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
        match v {
            VK_F if ctrl => self.action(Action::Search)?,
            VK_N if ctrl => self.action(Action::Run)?,
            VK_A if ctrl && editing => {
                SendMessageW(self.edit, EM_SETSEL, 0, -1);
            }
            VK_F5 => self.force = true,
            VK_ESCAPE => self.action(Action::Clear)?,
            VK_RETURN if self.m.run => self.action(Action::Execute)?,
            VK_RETURN if editing => {
                SetFocus(self.h);
                self.m.select(0);
                self.dirty = true;
            }
            _ if editing => return Ok(false),
            VK_RETURN if self.m.page == Page::Users => self.action(Action::Session)?,
            VK_RETURN => self.action(Action::Switch)?,
            VK_DELETE if self.m.page.processes() => self.action(Action::End)?,
            VK_APPS => self.context()?,
            VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT | VK_HOME | VK_END if !self.m.rows.is_empty() => {
                let last = self.m.rows.len() - 1;
                let index = self.m.index();
                let i = index.unwrap_or(self.m.offset);
                let next = match v {
                    VK_HOME => 0,
                    VK_END => last,
                    VK_PRIOR => i.saturating_sub(self.m.capacity),
                    VK_NEXT => i + self.m.capacity,
                    VK_UP => i.saturating_sub(1),
                    _ => i + usize::from(index.is_some()),
                };
                self.action(Action::Select(next.min(last)))?
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
    unsafe fn event(&mut self, (msg, w, l): Event) -> Result<()> {
        let pt = (
            ((l as i16) as f32 / self.dpi) as i32,
            (((l >> 16) as i16) as f32 / self.dpi) as i32,
        );
        let hit = view::hit(&self.view.hits, pt);
        let max = self.m.rows.len().saturating_sub(self.m.capacity);
        match msg {
            WM_SIZE => self.resize(),
            WM_COMMAND if !self.m.run => {
                let q = self.input();
                if q != self.m.query {
                    self.m.query = q;
                    self.m.offset = 0;
                    self.m.rebuild();
                    self.dirty = true;
                }
            }
            WM_MOUSEWHEEL => {
                self.wheel += (w >> 16) as i16 as i32;
                let jump = self.wheel / 120;
                self.wheel %= 120;
                self.m.offset = (self.m.offset as i32 - jump * 3).clamp(0, max as i32) as usize;
                self.dirty = true;
            }
            WM_MOUSEMOVE if self.drag.is_some() => {
                let t = view::track(self.w, self.height);
                let b = view::thumb(&self.m, t);
                let pos = pt.1 - t.y - self.drag.unwrap_or(0);
                let span = (t.h - b.h).max(1);
                self.m.offset = ((pos.clamp(0, span) * max as i32 + span / 2) / span) as usize;
                self.dirty = true;
            }
            WM_MOUSEMOVE => {
                if self.view.hover != hit {
                    self.view.hover = hit;
                    self.dirty = true
                }
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED => {
                if self.drag.take().is_some() {
                    ReleaseCapture();
                }
            }
            WM_RBUTTONUP | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if hit != Some(Action::Search) {
                    SetFocus(self.h);
                    self.dirty = true
                }
                match hit {
                    Some(Action::Select(i)) => {
                        if msg == WM_LBUTTONDBLCLK {
                            if self.m.index() == Some(i) {
                                self.action(if self.m.page == Page::Users {
                                    Action::Session
                                } else {
                                    Action::Switch
                                })?
                            }
                        } else {
                            self.action(Action::Select(i))?;
                            if msg == WM_RBUTTONUP {
                                self.context()?
                            }
                        }
                    }
                    Some(Action::Scroll) if msg == WM_LBUTTONDOWN => {
                        let b = view::thumb(&self.m, view::track(self.w, self.height));
                        self.drag = Some(if b.hit(pt) { pt.1 - b.y } else { b.h / 2 });
                        SetCapture(self.h);
                        self.event((WM_MOUSEMOVE, w, l))?;
                    }
                    Some(a) if msg == WM_LBUTTONDOWN => self.action(a)?,
                    _ => (),
                }
            }
            _ => (),
        }
        Ok(())
    }
    fn error(&mut self, e: anyhow::Error) {
        self.m.message = e.to_string();
        self.dirty = true;
    }
    unsafe fn pump(&mut self) -> Result<()> {
        self.resize();
        self.paint();
        ShowWindow(self.h, SW_SHOWNORMAL);
        loop {
            let mut msg = MSG::default();
            loop {
                // PeekMessage can deliver synchronous notifications without
                // dequeuing a posted message (e.g. EDIT changes and resizing).
                let next = PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE);
                while let Some(e) = EVENTS.with_borrow_mut(|q| q.pop_front()) {
                    if e.0 == WM_CLOSE {
                        return Ok(());
                    }
                    if matches!(e.0, WM_LBUTTONDOWN | WM_RBUTTONUP | WM_LBUTTONDBLCLK) {
                        self.paint()
                    }
                    if let Err(e) = self.event(e) {
                        self.error(e)
                    }
                }
                if next == 0 {
                    break;
                }
                if msg.message == WM_QUIT {
                    return Ok(());
                }
                if msg.message == WM_KEYDOWN {
                    match self.key(msg.wParam as u16) {
                        Ok(true) => continue,
                        Ok(false) => (),
                        Err(e) => {
                            self.error(e);
                            continue;
                        }
                    }
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if self.switching.as_mut().is_some_and(|s| !s.tick()) {
                self.switching = None;
            }
            self.refresh()?;
            self.paint();
            MsgWaitForMultipleObjectsEx(
                0,
                null(),
                if self.switching.is_some() { 16 } else { 60 },
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
        }
    }
}
pub(super) fn split_command(s: &str) -> Result<(&str, &str)> {
    let s = s.trim();
    let (target, args) = if let Some(s) = s.strip_prefix('"') {
        s.split_once('"')
            .context("경로의 닫는 따옴표를 입력하세요.")?
    } else if std::path::Path::new(s).is_file() {
        (s, "")
    } else {
        s.split_once(char::is_whitespace).unwrap_or((s, ""))
    };
    ensure!(!target.is_empty(), "실행할 프로그램을 입력하세요.");
    Ok((target, args.trim_start()))
}
pub unsafe fn run() -> Result<()> {
    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let class = wide(CLASS);
    let inst = GetModuleHandleW(null());
    let mut icon = crate::paint::manager_icon();
    for px in icon.data_mut().chunks_exact_mut(4) {
        px.swap(0, 2)
    }
    let mask = vec![0u8; (icon.width() * icon.height() / 8) as usize];
    let wc = WNDCLASSW {
        hIcon: CreateIcon(
            inst,
            icon.width() as i32,
            icon.height() as i32,
            1,
            32,
            mask.as_ptr(),
            icon.data().as_ptr(),
        ),
        hInstance: inst,
        lpszClassName: class.as_ptr(),
        style: CS_DBLCLKS,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpfnWndProc: Some(procedure),
        ..Default::default()
    };
    ensure!(RegisterClassW(&wc) != 0, "작업 관리자 창 등록 실패");
    let (b, s) = crate::native::monitor();
    let w = ((1138. * s) as i32).min(b.right - b.left);
    let h = ((774. * s) as i32).min(b.bottom - b.top - (36. * s) as i32);
    let handle = CreateWindowExW(
        WS_EX_APPWINDOW,
        class.as_ptr(),
        wide("작업 관리자  ·  OrbitBar").as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        b.left + (b.right - b.left - w) / 2,
        b.top + (b.bottom - b.top - h) / 2 + (16. * s) as i32,
        w,
        h,
        null_mut(),
        null_mut(),
        inst,
        null(),
    );
    if handle.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let dark = 1i32;
    DwmSetWindowAttribute(
        handle,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&dark as *const i32).cast(),
        4,
    );
    let edit = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        null(),
        WS_CHILD | ES_AUTOHSCROLL as u32,
        0,
        0,
        1,
        1,
        handle,
        null_mut(),
        inst,
        null(),
    );
    if edit.is_null() {
        let e = io::Error::last_os_error();
        DestroyWindow(handle);
        return Err(e.into());
    }
    SendMessageW(edit, EM_SETLIMITTEXT, 4096, 0);
    let (tx, rx) = worker();
    let mut win = Window {
        h: handle,
        edit,
        font: null_mut(),
        fonts: Fonts::new(),
        view: View::default(),
        m: Model::default(),
        w: 0,
        height: 0,
        dpi: 0.,
        dirty: true,
        drag: None,
        wheel: 0,
        tx,
        rx,
        pending: false,
        changing: false,
        due: Instant::now(),
        force: true,
        switching: None,
    };
    let result = win.pump();
    drop(win);
    UnregisterClassW(class.as_ptr(), inst);
    if !wc.hIcon.is_null() {
        DestroyIcon(wc.hIcon);
    }
    result
}
