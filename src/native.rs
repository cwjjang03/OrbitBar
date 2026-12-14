use crate::{
    decode, dock,
    paint::*,
    store,
    ui::{Act, Frame},
    wide,
};
use anyhow::{ensure, Result};
use std::{
    cell::RefCell,
    collections::VecDeque,
    mem::size_of,
    path::Path,
    ptr::{null, null_mut},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::{LibraryLoader::GetModuleHandleW, Threading::*},
    UI::{
        Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
        HiDpi::*,
        Input::{Ime::*, KeyboardAndMouse::*},
        Shell::*,
        WindowsAndMessaging::*,
    },
};

pub const CLASS: &str = "OrbitBar.Window.1";
pub const CALLBACK: u32 = WM_APP + 1;
pub const TEST: u32 = WM_APP + 20;
pub struct Message {
    pub h: HWND,
    pub msg: u32,
    pub w: usize,
    pub l: isize,
}
thread_local! {static QUEUE:RefCell<VecDeque<Message>>=const{RefCell::new(VecDeque::new())};}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        WM_PAINT => {
            ValidateRect(h, null());
            return 0;
        }
        WM_QUERYENDSESSION => return 1,
        WM_LBUTTONDOWN
        | WM_LBUTTONDBLCLK
        | WM_LBUTTONUP
        | WM_RBUTTONUP
        | WM_MBUTTONUP
        | WM_MOUSEWHEEL
        | WM_KEYDOWN
        | WM_HOTKEY
        | WM_CLOSE
        | WM_ENDSESSION
        | WM_DISPLAYCHANGE
        | WM_DPICHANGED
        | WM_DROPFILES
        | CALLBACK
        | TEST
        | 0xc000..=0xffff => {
            QUEUE.with(|q| q.borrow_mut().push_back(Message { h, msg, w, l }));
            if msg < 0xc000 {
                return 0;
            }
        }
        _ => (),
    }
    DefWindowProcW(h, msg, w, l)
}
pub unsafe fn pump(ms: u32) -> VecDeque<Message> {
    MsgWaitForMultipleObjectsEx(0, null(), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
    let mut msg = MSG::default();
    while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    QUEUE.with(|q| q.take())
}
pub unsafe fn setup() -> Result<()> {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let class = wide(CLASS);
    let w = WNDCLASSW {
        lpfnWndProc: Some(proc),
        style: CS_DBLCLKS,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: class.as_ptr(),
        hInstance: GetModuleHandleW(null()),
        ..Default::default()
    };
    ensure!(RegisterClassW(&w) != 0, "창 클래스 등록 실패");
    Ok(())
}
#[repr(C)]
struct Accent {
    state: i32,
    flags: i32,
    color: u32,
    animation: i32,
}
#[repr(C)]
struct Composition {
    attribute: i32,
    data: *mut Accent,
    size: usize,
}
unsafe fn blur_window(h: HWND, d: *mut Composition) {
    if let Some(p) = windows_sys::Win32::System::LibraryLoader::GetProcAddress(
        GetModuleHandleW(wide("user32.dll").as_ptr()),
        c"SetWindowCompositionAttribute".as_ptr().cast(),
    ) {
        let set: unsafe extern "system" fn(HWND, *mut Composition) -> i32 = std::mem::transmute(p);
        set(h, d);
    }
}
#[derive(Clone, Copy, PartialEq)]
pub enum Glass {
    None,
    Blur,
    Acrylic,
}
// The Windows acrylic filter erases detail even at 1/255 tint.
// The Dock renders its own clear, per-pixel glass on a layered window.
pub const DOCK_GLASS: Glass = Glass::None;
pub struct Surface {
    glass: Glass,
    pub h: HWND,
    pub bounds: R,
    pub hits: Vec<(R, Act)>,
    pub visible: bool,
    thumbs: Vec<(isize, R, isize)>,
    pub scale: f32,
}
impl Surface {
    pub unsafe fn new(title: &str, glass: Glass) -> Result<Self> {
        let h = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            wide(CLASS).as_ptr(),
            wide(title).as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        ensure!(!h.is_null(), "창 생성 실패");
        Ok(Self {
            h,
            glass,
            bounds: R::default(),
            hits: vec![],
            visible: false,
            thumbs: vec![],
            scale: 1.,
        })
    }
    pub fn local(&self, p: (i32, i32)) -> (i32, i32) {
        if !self.visible || !self.bounds.hit(p) {
            return (-500, -500);
        }
        (
            ((p.0 - self.bounds.x) as f32 / self.scale) as i32,
            ((p.1 - self.bounds.y) as f32 / self.scale) as i32,
        )
    }
    pub fn at(&self, p: (i32, i32)) -> Option<Act> {
        let pt = self.local(p);
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.hit(pt))
            .map(|(_, a)| a.clone())
    }
    pub unsafe fn show(&mut self, visible: bool) {
        if visible != self.visible {
            ShowWindow(self.h, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
            self.visible = visible;
            if visible {
                self.raise();
                if self.glass != Glass::None {
                    let acrylic = self.glass == Glass::Acrylic;
                    let mut a = Accent {
                        state: if acrylic { 4 } else { 3 },
                        flags: 0,
                        color: if acrylic { 0x01000000 } else { 0 },
                        animation: 0,
                    };
                    let mut data = Composition {
                        attribute: 19,
                        data: &mut a,
                        size: size_of::<Accent>(),
                    };
                    blur_window(self.h, &mut data);
                    let corners: i32 = if acrylic { 2 } else { 1 };
                    DwmSetWindowAttribute(self.h, 33, (&corners as *const i32).cast(), 4);
                }
            } else {
                self.clear()
            }
        }
    }
    pub unsafe fn raise(&self) {
        SetWindowPos(
            self.h,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
    }
    pub unsafe fn focus(&self) {
        self.raise();
        SetForegroundWindow(self.h);
        SetFocus(self.h);
    }
    pub unsafe fn draw(&mut self, f: Frame, x: i32, y: i32, opacity: u8) -> Result<()> {
        let (w, h) = (f.c.pix.width() as i32, f.c.pix.height() as i32);
        let mut bits = null_mut();
        let bitmap = dib(w, h, &mut bits);
        ensure!(!bitmap.is_null(), "DIB 생성 오류");
        let dc = CreateCompatibleDC(null_mut());
        let prev = SelectObject(dc, bitmap);
        let bytes = std::slice::from_raw_parts_mut(bits as *mut u8, w as usize * h as usize * 4);
        for (out, rgb) in bytes
            .chunks_exact_mut(4)
            .zip(f.c.pix.data().chunks_exact(4))
        {
            out.copy_from_slice(&[rgb[2], rgb[1], rgb[0], rgb[3]])
        }
        let blend = BLENDFUNCTION {
            BlendOp: 0,
            BlendFlags: 0,
            SourceConstantAlpha: opacity,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let ok = UpdateLayeredWindow(
            self.h,
            null_mut(),
            &POINT { x, y },
            &SIZE { cx: w, cy: h },
            dc,
            &POINT::default(),
            0,
            &blend,
            ULW_ALPHA,
        );
        SelectObject(dc, prev);
        DeleteObject(bitmap);
        DeleteDC(dc);
        ensure!(ok != 0, "화면 갱신 실패");
        self.bounds = r(x, y, w, h);
        self.scale = f.c.scale;
        self.hits = f.hits;
        self.show(opacity != 0);
        if self
            .thumbs
            .iter()
            .map(|(id, b, _)| (*id, *b))
            .ne(f.thumbs.iter().copied())
        {
            self.clear();
            for (id, b) in f.thumbs {
                let mut thumb = 0;
                if DwmRegisterThumbnail(self.h, id as HWND, &mut thumb) != 0 {
                    continue;
                }
                let mut size = SIZE::default();
                DwmQueryThumbnailSourceSize(thumb, &mut size);
                let a = b.physical(self.scale);
                let ratio =
                    (a.w as f32 / size.cx.max(1) as f32).min(a.h as f32 / size.cy.max(1) as f32);
                let half_w = (size.cx as f32 * ratio / 2.) as i32;
                let half_h = (size.cy as f32 * ratio / 2.) as i32;
                let cy = a.y + a.h / 2;
                let rect = RECT {
                    left: a.center() - half_w,
                    right: a.center() + half_w,
                    top: cy - half_h,
                    bottom: cy + half_h,
                };
                let props = DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: 1 | 4 | 8,
                    rcDestination: rect,
                    opacity: 255,
                    fVisible: 1,
                    ..Default::default()
                };
                if DwmUpdateThumbnailProperties(thumb, &props) == 0 {
                    self.thumbs.push((id, b, thumb))
                } else {
                    DwmUnregisterThumbnail(thumb);
                }
            }
        }
        Ok(())
    }
    pub fn thumb_count(&self) -> usize {
        self.thumbs.len()
    }
    unsafe fn clear(&mut self) {
        for (_, _, t) in self.thumbs.drain(..) {
            DwmUnregisterThumbnail(t);
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            self.clear();
            DestroyWindow(self.h);
        }
    }
}
pub fn cursor() -> (i32, i32) {
    unsafe {
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        (p.x, p.y)
    }
}
pub fn key(k: u16) -> bool {
    unsafe { GetAsyncKeyState(k as i32) < 0 }
}
pub fn ime(toggle: bool) -> Result<String> {
    unsafe {
        let h = GetForegroundWindow();
        let thread = GetWindowThreadProcessId(h, null_mut());
        let lang = GetKeyboardLayout(thread) as usize & 0xffff;
        if toggle {
            ensure!(
                lang == 0x412 && h == GetForegroundWindow(),
                "한국어 입력기에서 사용할 수 있습니다"
            );
            keys(&[VK_HANGUL])?;
        }
        if lang != 0x412 {
            return Ok(if lang & 0x3ff == 9 { "영" } else { "한/영" }.into());
        }
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as _,
            ..Default::default()
        };
        GetGUIThreadInfo(thread, &mut gui);
        let target = ImmGetDefaultIMEWnd(if gui.hwndFocus.is_null() {
            h
        } else {
            gui.hwndFocus
        });
        let mut v = 0;
        Ok(if target.is_null()
            || SendMessageTimeoutW(target, 0x283, 1, 0, SMTO_ABORTIFHUNG, 80, &mut v) == 0
        {
            "한/영"
        } else if v & 1 == 1 {
            "한"
        } else {
            "영"
        }
        .into())
    }
}
pub fn keys(seq: &[u16]) -> Result<()> {
    ensure!(
        ![VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
            .iter()
            .chain(seq)
            .any(|k| key(*k)),
        "누르고 있는 키를 놓아 주세요"
    );
    let input: Vec<_> = seq
        .iter()
        .map(|k| (*k, 0))
        .chain(seq.iter().rev().map(|k| (*k, KEYEVENTF_KEYUP)))
        .map(|(k, f)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: k,
                    dwFlags: f,
                    ..Default::default()
                },
            },
        })
        .collect();
    unsafe {
        let n = SendInput(input.len() as _, input.as_ptr(), size_of::<INPUT>() as i32) as usize;
        if n > 0 && n < input.len() {
            SendInput(
                seq.len() as _,
                input.as_ptr().add(seq.len()),
                size_of::<INPUT>() as _,
            );
        }
        ensure!(n == input.len(), "키 입력 제한");
    }
    Ok(())
}
pub unsafe fn drop_files(w: usize) -> (Vec<String>, POINT) {
    let hd = w as HDROP;
    let n = DragQueryFileW(hd, u32::MAX, null_mut(), 0);
    let mut p = POINT::default();
    DragQueryPoint(hd, &mut p);
    let mut files = vec![];
    if n <= 32 {
        for i in 0..n {
            let mut b = vec![0u16; 32768];
            DragQueryFileW(hd, i, b.as_mut_ptr(), 32768);
            files.push(decode(&b));
        }
    }
    DragFinish(hd);
    (files, p)
}
pub fn monitor() -> (RECT, f32) {
    unsafe {
        let mut m = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as _,
            ..Default::default()
        };
        let mon = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        GetMonitorInfoW(mon, &mut m);
        let (mut x, mut y) = (96, 96);
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut x, &mut y) != 0 {
            x = GetDpiForSystem()
        }
        (m.rcMonitor, x.max(96) as f32 / 96.)
    }
}
fn taskbar_class(h: HWND) -> bool {
    unsafe {
        matches!(
            dock::class(h).as_str(),
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        )
    }
}

pub fn taskbars() -> Vec<HWND> {
    let explorer = format!("{}\\explorer.exe", std::env::var("SystemRoot").unwrap());
    dock::windows()
        .into_iter()
        .filter(|&h| unsafe {
            taskbar_class(h) && dock::path(dock::pid(h)).eq_ignore_ascii_case(&explorer)
        })
        .collect()
}

// Out-of-context hooks are delivered on the registering UI thread. Ignore
// queued callbacks once the user enables the Windows taskbar or OrbitBar exits.
thread_local! {
    static BAR_HOOK: std::cell::Cell<HWINEVENTHOOK> = const { std::cell::Cell::new(null_mut()) };
}

unsafe extern "system" fn shown(
    hook: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if event == EVENT_OBJECT_SHOW
        && object == OBJID_WINDOW
        && child == 0
        && !hook.is_null()
        && BAR_HOOK.get() == hook
        && taskbar_class(h)
    {
        ShowWindowAsync(h, SW_HIDE);
    }
}

#[derive(Default)]
pub struct TaskbarWatch {
    explorer: u32,
    bars: Vec<HWND>,
}

impl TaskbarWatch {
    pub fn watching(&self) -> bool {
        !BAR_HOOK.get().is_null()
    }

    pub unsafe fn stop(&mut self) {
        let hook = BAR_HOOK.replace(null_mut());
        if !hook.is_null() {
            UnhookWinEvent(hook);
        }
        self.explorer = 0;
        self.bars.clear();
    }

    pub unsafe fn sync(&mut self, dir: &Path, hide: bool) -> Result<()> {
        if !hide {
            self.stop();
            return taskbar(dir, false);
        }
        let bars = taskbars();
        let explorer = bars
            .iter()
            .copied()
            .find(|&h| dock::class(h) == "Shell_TrayWnd")
            .map_or(0, |h| dock::pid(h));
        self.listen(explorer);
        self.bars = bars;
        apply_taskbar(dir, true, &self.bars)
    }

    pub(crate) unsafe fn listen(&mut self, explorer: u32) {
        if self.explorer != explorer {
            self.stop();
            self.explorer = explorer;
        }
        if explorer != 0 && !self.watching() {
            BAR_HOOK.set(SetWinEventHook(
                EVENT_OBJECT_SHOW,
                EVENT_OBJECT_SHOW,
                null_mut(),
                Some(shown),
                explorer,
                0,
                WINEVENT_OUTOFCONTEXT,
            ));
        }
    }

    // IsWindowVisible is cheap for cached handles. This covers a missed show
    // event or an unavailable hook without enumerating the desktop each frame.
    pub unsafe fn enforce(&self) {
        for &h in &self.bars {
            if IsWindowVisible(h) != 0 && taskbar_class(h) && dock::pid(h) == self.explorer {
                ShowWindowAsync(h, SW_HIDE);
            }
        }
    }
}

pub unsafe fn taskbar(dir: &Path, hide: bool) -> Result<()> {
    if !hide && !dir.join("taskbar-restore.json").exists() {
        return Ok(());
    }
    apply_taskbar(dir, hide, &taskbars())
}

unsafe fn apply_taskbar(dir: &Path, hide: bool, bars: &[HWND]) -> Result<()> {
    let file = dir.join("taskbar-restore.json");
    let mut restored = false;
    for &h in bars {
        if dock::class(h) != "Shell_TrayWnd" {
            continue;
        }
        let mut d = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as _,
            hWnd: h,
            ..Default::default()
        };
        let state = SHAppBarMessage(ABM_GETSTATE, &mut d);
        let wanted = if hide {
            if !file.exists() {
                store::save(&file, &state)?;
            }
            state | 1
        } else {
            store::get::<usize>(&file).unwrap_or(0)
        };
        if wanted != state {
            d.lParam = wanted as _;
            SHAppBarMessage(ABM_SETSTATE, &mut d);
        }
        restored = true;
    }
    if !restored {
        return Ok(());
    }
    for &h in bars {
        if (IsWindowVisible(h) != 0) == hide {
            ShowWindow(h, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE });
        }
    }
    if !hide {
        let _ = std::fs::remove_file(file);
    }
    Ok(())
}
pub struct Appbar(pub APPBARDATA);
impl Appbar {
    pub unsafe fn register(h: HWND) -> Result<Self> {
        let mut rc = RECT::default();
        GetWindowRect(h, &mut rc);
        let mut d = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as _,
            hWnd: h,
            uCallbackMessage: CALLBACK,
            uEdge: ABE_TOP,
            rc,
            ..Default::default()
        };
        for _ in 0..150 {
            if !GetShellWindow().is_null()
                && !taskbars().is_empty()
                && SHAppBarMessage(ABM_NEW, &mut d) != 0
            {
                return Ok(Self(d));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        anyhow::bail!("Explorer가 응답하지 않습니다")
    }
    pub unsafe fn reserve(&mut self, screen: RECT, height: i32) -> Result<i32> {
        self.0.rc = screen;
        self.0.rc.bottom = screen.top + height;
        ensure!(
            SHAppBarMessage(ABM_QUERYPOS, &mut self.0) != 0,
            "ABM_QUERYPOS"
        );
        self.0.rc.bottom = self.0.rc.top + height;
        ensure!(SHAppBarMessage(ABM_SETPOS, &mut self.0) != 0, "ABM_SETPOS");
        Ok(self.0.rc.top)
    }
}
impl Drop for Appbar {
    fn drop(&mut self) {
        unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut self.0);
        }
    }
}
pub unsafe fn guard(pid: u32) {
    let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
    if !h.is_null() {
        WaitForSingleObject(h, u32::MAX);
        CloseHandle(h);
    }
    if FindWindowW(wide(CLASS).as_ptr(), wide("OrbitBar · 상단바").as_ptr()).is_null() {
        let _ = taskbar(&store::home(), false);
    }
}

#[cfg(test)]
pub(crate) mod glass_tests {
    use super::*;
    fn initialize() {
        static CLASS_REGISTRATION: std::sync::Once = std::sync::Once::new();
        CLASS_REGISTRATION.call_once(|| unsafe { setup().unwrap() });
    }

    // Use only the bounds covered by the opaque, non-activating test pattern.
    pub(crate) unsafe fn capture(x: i32, y: i32, w: i32, h: i32) -> tiny_skia::Pixmap {
        let dc = GetDC(null_mut());
        let mut output = tiny_skia::Pixmap::new(w as u32, h as u32).unwrap();
        let mut bits = null_mut();
        let bmp = dib(w, h, &mut bits);
        let buffer = CreateCompatibleDC(dc);
        let original = SelectObject(buffer, bmp);
        BitBlt(buffer, 0, 0, w, h, dc, x, y, SRCCOPY | CAPTUREBLT);
        GdiFlush();
        for (d, s) in output.data_mut().chunks_exact_mut(4).zip(
            std::slice::from_raw_parts(bits.cast::<u8>(), (w * h * 4) as usize).chunks_exact(4),
        ) {
            d.copy_from_slice(&[s[2], s[1], s[0], 255]);
        }
        SelectObject(buffer, original);
        DeleteDC(buffer);
        DeleteObject(bmp);
        ReleaseDC(null_mut(), dc);
        output
    }

    #[test]
    #[ignore = "Briefly reveals the installed Dock over a test background"]
    fn live_dock() {
        unsafe {
            initialize();
            let dock = FindWindowW(wide(CLASS).as_ptr(), wide("OrbitBar · Dock").as_ptr());
            assert!(!dock.is_null() && !key(VK_LBUTTON) && !key(VK_RBUTTON));
            let fonts = Fonts::new();
            let (screen, _) = monitor();
            let old = cursor();
            let probe = (screen.right / 2, screen.bottom - 8);
            assert_ne!(SetCursorPos(probe.0, probe.1), 0);
            let result = (|| -> Result<_> {
                std::thread::sleep(Duration::from_millis(470));
                let mut bounds = RECT::default();
                ensure!(IsWindowVisible(dock) != 0 && GetWindowRect(dock, &mut bounds) != 0);
                let pad = 12;
                let (x, y) = (bounds.left - pad, bounds.top - pad);
                let (w, h) = (bounds.right - x + pad, bounds.bottom - y + pad);
                ensure!(x >= 0 && y >= 0 && w > 310 && h >= 100 && y + h <= screen.bottom);
                let mut bg = Surface::new("OrbitBar test pattern", Glass::None)?;
                let mut b = Frame::new(&fonts, w, h, 1., (-1, -1));
                b.c.rect(r(0, 0, w, h), 0, 0xff181818);
                b.c.rect(r(w / 2, 0, w - w / 2, h), 0, 0xffeeeeee);
                for (i, tint) in [0xff483569, 0xff995d91, 0xffe88971, 0xffffc580]
                    .into_iter()
                    .enumerate()
                {
                    let mid = w as f32 * (0.32 + i as f32 * 0.12);
                    b.c.line(
                        &[(mid + 85., -80.), (mid - 85., h as f32 + 80.)],
                        w as f32 * 0.112,
                        tint,
                    );
                }
                // Fine stripes stay at the same x coordinates above and under the Dock.
                let start = w * 7 / 8 - 32;
                for i in 0..8 {
                    b.c.rect(r(start + i * 8, 0, 4, h), 0, 0xff383838);
                }
                bg.draw(b, x, y, 255)?;
                ensure!(
                    SetWindowPos(
                        bg.h,
                        dock,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE
                    ) != 0
                );
                for _ in 0..6 {
                    pump(16);
                }
                DwmFlush();
                ensure!(
                    WindowFromPoint(POINT {
                        x: x + w / 2,
                        y: y + pad + 10
                    }) == dock
                );
                ensure!(
                    WindowFromPoint(POINT {
                        x: x + w / 2,
                        y: y + 5
                    }) == bg.h
                );
                Ok((capture(x, y, w, h), start, pad))
            })();
            if cursor() == probe {
                SetCursorPos(old.0, old.1);
            }
            let (output, start, pad) = result.unwrap();
            std::fs::create_dir_all("review").unwrap();
            output.save_png("review/live-glass.png").unwrap();
            let contrast = |y| {
                let sample = |x: i32| output.pixel(x as u32, y).unwrap().red();
                sample(start + 30).abs_diff(sample(start + 26))
            };
            let original = contrast(5);
            let through = contrast((pad + 10) as u32);
            println!("Fine stripe contrast behind Dock {through} / {original}");
            let transparency = dock::Settings::load(&store::home()).transparency;
            let expected = original as i32 * transparency as i32 / 100;
            assert!(original >= 165 && (through as i32 - expected).abs() <= 10);
        }
    }

    #[test]
    #[ignore = "Opens two short-lived test surfaces on the interactive desktop"]
    fn compositor() {
        unsafe {
            initialize();
            let fonts = Fonts::new();
            let (screen, _) = monitor();
            let (w, h) = (584, 168);
            let x = (screen.right - w) / 2;
            let y = screen.bottom - h - 155;
            let mut bg = Surface::new("OrbitBar test pattern", Glass::None).unwrap();
            let mut b = Frame::new(&fonts, w, h, 1., (-1, -1));
            b.c.rect(r(0, 0, w, h), 0, 0xff383838);
            for (i, c) in [0xff080808, 0xffeeeeee, 0xffe4514d, 0xff45a686, 0xff383838]
                .iter()
                .enumerate()
            {
                b.c.rect(r(i as i32 * 112, 0, 112, h), 0, *c);
            }
            for i in 0..16 {
                b.c.rect(r(448 + i * 8, 0, 4, h), 0, 0xffeeeeee);
            }
            bg.draw(b, x, y, 255).unwrap();
            let mut top = Surface::new("OrbitBar Blur", Glass::Blur).unwrap();
            let mut dock = Surface::new("OrbitBar clear Dock", DOCK_GLASS).unwrap();
            for (p, yy, hh) in [(&mut top, 28, TOP_HEIGHT), (&mut dock, 70, 82)] {
                let mut f = Frame::new(&fonts, 560, hh, 1., (-1, -1));
                if hh == TOP_HEIGHT {
                    f.c.rect(r(0, 0, 560, hh), 0, TOP_TINT);
                } else {
                    f.c.dock_glass(dock::DEFAULT_TRANSPARENCY);
                }
                p.draw(f, x + 12, y + yy, 255).unwrap();
            }
            for _ in 0..15 {
                pump(18);
            }
            DwmFlush();
            let output = capture(x, y, w, h);
            top.show(false);
            dock.show(false);
            bg.show(false);
            std::fs::create_dir_all("review").unwrap();
            output.save_png("review/glass.png").unwrap();
            for y in [8, 45, 110] {
                let get = |x: usize| output.data()[(y * w as usize + x) * 4];
                let v: Vec<_> = (494..527).map(get).collect();
                let contrast = v.iter().max().unwrap() - v.iter().min().unwrap();
                let range = get(160).abs_diff(get(58));
                println!(
                    "row={y} range={range} contrast={contrast} black={} white={}",
                    get(58),
                    get(160)
                );
                match y {
                    8 => assert!(contrast > 165 && range > 200),
                    45 => assert!(contrast < 15 && get(160) < 25 && get(58) < 10),
                    _ => assert!((98..=120).contains(&contrast) && (124..=152).contains(&range)),
                }
            }
        }
    }
}
