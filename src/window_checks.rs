use crate::{
    dock, native,
    paint::{r, R},
    wide,
};
use std::{
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{HiDpi::*, Input::KeyboardAndMouse::GetActiveWindow, WindowsAndMessaging::*},
};

struct Host(HWND);
impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

unsafe fn current(h: HWND) -> Option<R> {
    let mut b = RECT::default();
    (GetWindowRect(h, &mut b) != 0).then(|| r(b.left, b.top, b.right - b.left, b.bottom - b.top))
}

fn pump(ms: u64) {
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(ms) {
        unsafe {
            native::pump(3);
        }
    }
}

unsafe fn fixture(title: &str, b: R) -> Host {
    let h = CreateWindowExW(
        WS_EX_APPWINDOW,
        wide("STATIC").as_ptr(),
        wide(title).as_ptr(),
        WS_POPUP | 4,
        b.x,
        b.y,
        b.w,
        b.h,
        null_mut(),
        null_mut(),
        null_mut(),
        null(),
    );
    assert!(!h.is_null());
    ShowWindow(h, SW_SHOWNOACTIVATE);
    UpdateWindow(h);
    Host(h)
}

#[test]
#[ignore = "Reveals the installed Dock and selects the temporary test window"]
fn installed_restore() {
    unsafe {
        use crate::{store, ui::Model};
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let (screen, scale) = native::monitor();
        let target = r(screen.right / 2 - 145, screen.bottom - 396, 372, 206);
        let name = format!("OrbitBar test {}", std::process::id());
        if let Ok(label) = std::env::var("ORBIT_DOCK_SOURCE") {
            let src = fixture(&label, target);
            pump(90);
            ShowWindow(src.0, SW_SHOWMINNOACTIVE);
            let until = Instant::now() + Duration::from_secs(5);
            while Instant::now() < until && IsWindow(src.0) != 0 {
                native::pump(10);
            }
            return;
        }
        let handle = |name: &str| FindWindowW(wide(native::CLASS).as_ptr(), wide(name).as_ptr());
        let bar = handle("OrbitBar · Dock");
        let panel = handle("OrbitBar · 패널");
        let front = GetForegroundWindow();
        assert!(!bar.is_null() && !panel.is_null() && IsWindowVisible(panel) == 0);
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["installed_restore", "--ignored"])
            .env("ORBIT_DOCK_SOURCE", &name)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        pump(650);
        let h = FindWindowW(null(), wide(&name).as_ptr());
        assert!(!h.is_null() && dock::pid(h) == child.id() && IsIconic(h) != 0);
        let dir = store::home();
        let m = Model::load(&dir);
        let (groups, full) = dock::collect(&m.pins, &m.order, &mut Default::default(), screen);
        let idx = groups
            .iter()
            .position(|g| g.windows.len() == 1 && g.windows[0].id == h as isize)
            .unwrap();
        let px = |n: i32| (n as f32 * scale).round() as i32;
        let untouched = || {
            ![VK_LBUTTON, VK_RBUTTON, VK_SHIFT, VK_CONTROL, VK_MENU]
                .into_iter()
                .any(native::key)
        };
        assert!(untouched() && !full && GetForegroundWindow() == front);
        let old = native::cursor();
        let probe = (screen.right / 2, screen.bottom - 8);
        let mut expected = probe;
        let result = (|| -> anyhow::Result<_> {
            use anyhow::ensure;
            SetCursorPos(probe.0, probe.1);
            pump(415);
            let b = current(bar).unwrap();
            ensure!(
                IsWindowVisible(bar) != 0
                    && b.w == px(groups.len() as i32 * 58 + 42)
                    && native::cursor() == probe
            );
            let pt = (b.x + px(50 + idx as i32 * 58), b.y + px(34));
            SetCursorPos(pt.0, pt.1);
            expected = pt;
            pump(560);
            let p = current(panel).unwrap();
            ensure!(
                IsWindowVisible(panel) != 0
                    && p.w == px(250)
                    && p.h == px(218)
                    && (p.center() - pt.0).abs() <= 2
            );
            // Verify our fixture's solid dark-gray thumbnail before targeting the button.
            let dc = GetDC(null_mut());
            let colors = [(-64, -25), (0, 0), (71, 29)]
                .map(|(x, y)| GetPixel(dc, p.center() + px(x), p.y + px(106 + y)));
            ReleaseDC(null_mut(), dc);
            println!("fixture preview={colors:x?}, index={idx} center={pt:?}");
            ensure!(colors
                .iter()
                .all(|c| *c == GetSysColor(COLOR_3DDKSHADOW) || *c == 0x696969));
            ensure!(
                untouched()
                    && native::cursor() == pt
                    && current(bar) == Some(b)
                    && WindowFromPoint(POINT { x: pt.0, y: pt.1 }) == bar
                    && IsIconic(h) != 0
            );
            let coords = (((pt.1 - b.y) as isize) << 16) | (pt.0 - b.x) as isize;
            PostMessageW(bar, WM_LBUTTONDOWN, 1, coords);
            PostMessageW(bar, WM_LBUTTONUP, 0, coords);
            pump(600);
            ensure!(IsIconic(h) == 0 && current(h) == Some(target));
            ensure!(GetForegroundWindow() == h);
            Ok(())
        })();
        if native::cursor() == expected {
            SetCursorPos(old.0, old.1);
        }
        if GetForegroundWindow() == h {
            SetForegroundWindow(front);
        }
        if dock::pid(h) == child.id() {
            PostMessageW(h, WM_CLOSE, 0, 0);
        }
        child.wait().unwrap();
        result.unwrap();
    }
}

// The fullscreen window and the target need different executable names so that
// clicking the Dock icon selects the target instead of toggling the cover.
#[test]
#[ignore = "Exercises the installed Dock using a transparent fullscreen window"]
fn installed_fullscreen_switch() {
    unsafe {
        use crate::{store, ui::Model};
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let (screen, scale) = native::monitor();
        let before = GetForegroundWindow();
        let find = |name: &str| FindWindowW(wide(native::CLASS).as_ptr(), wide(name).as_ptr());
        let bar = find("OrbitBar · Dock");
        let top = find("OrbitBar · 상단바");
        let panel = find("OrbitBar · 패널");
        assert!(!bar.is_null() && !top.is_null() && !panel.is_null());
        assert!(IsWindowVisible(panel) == 0 && IsWindowVisible(bar) == 0);
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp
            .path()
            .join(format!("OrbitTarget-{}.exe", std::process::id()));
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let name = format!("OrbitBar switch test {}", std::process::id());
        let mut child = std::process::Command::new(&exe)
            .args(["installed_restore", "--ignored"])
            .env("ORBIT_DOCK_SOURCE", &name)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let cover = Host(CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_APPWINDOW | WS_EX_TOPMOST,
            wide("STATIC").as_ptr(),
            wide("OrbitBar fullscreen test").as_ptr(),
            WS_POPUP,
            screen.left,
            screen.top,
            screen.right - screen.left,
            screen.bottom - screen.top,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        ));
        assert!(SetLayeredWindowAttributes(cover.0, 0, 1, LWA_ALPHA) != 0);
        ShowWindow(cover.0, SW_SHOWNOACTIVATE);
        pump(750);
        let h = FindWindowW(null(), wide(&name).as_ptr());
        let result = (|| -> anyhow::Result<()> {
            use anyhow::ensure;
            ensure!(!h.is_null() && dock::pid(h) == child.id() && IsIconic(h) != 0);
            ensure!(GetForegroundWindow() == before && IsWindowVisible(top) == 0);
            let m = Model::load(&store::home());
            let group_index = || {
                // Count the test process's fullscreen window exactly as the
                // running Dock does, excluding only OrbitBar itself.
                let (groups, full) = dock::collect_for_process(
                    &m.pins,
                    &m.order,
                    &mut Default::default(),
                    screen,
                    dock::pid(bar),
                );
                let i = groups
                    .iter()
                    .position(|g| g.windows.len() == 1 && g.windows[0].id == h as isize)?;
                full.then_some((i, groups.len()))
            };
            let (idx, count) = group_index().unwrap();
            let px = |v: i32| (v as f32 * scale).round() as i32;
            // A posted WM_HOTKEY does not grant the foreground rights that a
            // registered keyboard shortcut gives to the receiving process.
            let state: serde_json::Value = store::get(store::home().join("status.json")).unwrap();
            ensure!(state["pid"] == dock::pid(bar) && state["hotkey"] == true);
            ensure!(![
                VK_LBUTTON, VK_RBUTTON, VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, 0x44
            ]
            .into_iter()
            .any(native::key));
            native::keys(&[VK_CONTROL, VK_MENU, 0x44])?;
            let sent = Instant::now();
            while sent.elapsed() < Duration::from_secs(1)
                && (IsWindowVisible(bar) == 0 || GetForegroundWindow() != bar)
            {
                pump(8);
            }
            let b = current(bar).unwrap();
            ensure!(IsWindowVisible(bar) != 0, "Dock did not appear");
            ensure!(GetForegroundWindow() == bar, "Dock did not gain focus");
            let expected_width = px(count as i32 * 58 + 42);
            ensure!(
                b.w == expected_width,
                "Dock width {} (expected {expected_width})",
                b.w
            );
            ensure!(
                group_index() == Some((idx, count)),
                "Dock group order changed"
            );
            ensure!(![VK_LBUTTON, VK_RBUTTON, VK_SHIFT, VK_CONTROL, VK_MENU]
                .into_iter()
                .any(native::key));
            let xy = ((px(34) as isize) << 16) | px(50 + idx as i32 * 58) as isize;
            PostMessageW(bar, WM_LBUTTONDOWN, 1, xy);
            PostMessageW(bar, WM_LBUTTONUP, 0, xy);
            let start = Instant::now();
            let mut first_focus = None;
            while start.elapsed() < Duration::from_millis(650) {
                if GetForegroundWindow() == h {
                    first_focus.get_or_insert(start.elapsed());
                }
                pump(4);
            }
            println!("first target focus: {first_focus:?}");
            let focused = GetForegroundWindow() == h;
            let restored = IsIconic(h) == 0;
            let uncovered = IsIconic(cover.0) != 0;
            println!(
                "fullscreen Dock: focused={focused}, restored={restored}, uncovered={uncovered}"
            );
            ensure!(focused && restored && uncovered);
            Ok(())
        })();
        if GetForegroundWindow() == bar {
            PostMessageW(bar, WM_KEYDOWN, VK_ESCAPE as usize, 1);
            pump(50);
        }
        if [h, cover.0].contains(&GetForegroundWindow()) && IsWindow(before) != 0 {
            SetForegroundWindow(before);
        }
        drop(cover);
        if !h.is_null() && dock::pid(h) == child.id() {
            PostMessageW(h, WM_CLOSE, 0, 0);
        }
        child.wait().unwrap();
        result.unwrap();
    }
}

// Test on a private desktop with no switch-desktop permission. The user's
// foreground app, keyboard, mouse and Explorer taskbar are not test fixtures.
#[test]
#[ignore = "Requires a Windows session with permission to create a test desktop"]
fn private_desktop() {
    use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};
    unsafe fn run() {
        let old = GetThreadDesktop(GetCurrentThreadId());
        let desktop = CreateDesktopW(
            wide(&format!("OrbitBarTest-{}", std::process::id())).as_ptr(),
            null(),
            null(),
            0,
            DESKTOP_CREATEWINDOW
                | DESKTOP_READOBJECTS
                | DESKTOP_WRITEOBJECTS
                | DESKTOP_ENUMERATE
                | DESKTOP_HOOKCONTROL,
            null(),
        );
        assert!(
            !desktop.is_null(),
            "CreateDesktopW error {}",
            GetLastError()
        );
        assert_ne!(SetThreadDesktop(desktop), 0);
        assert_eq!(GetThreadDesktop(GetCurrentThreadId()), desktop);
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        {
            let (s, _) = native::monitor();
            let bounds = r(s.left, s.top, s.right - s.left, s.bottom - s.top);
            let target = fixture("Test target", r(80, 90, 480, 280));
            let w = dock::Window {
                id: target.0 as isize,
                pid: std::process::id(),
                path: dock::path(std::process::id()),
                ..Default::default()
            };
            for (topmost, minimized) in [(false, true), (true, true), (false, false), (true, false)]
            {
                ShowWindow(
                    target.0,
                    if minimized {
                        SW_SHOWMINNOACTIVE
                    } else {
                        SW_SHOWNOACTIVATE
                    },
                );
                let cover = fixture("Test fullscreen", bounds);
                SetWindowPos(
                    cover.0,
                    if topmost { HWND_TOPMOST } else { HWND_TOP },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE,
                );
                pump(60);
                assert_eq!(IsIconic(target.0) != 0, minimized);
                assert_eq!(dock::covering_window(target.0), Some(cover.0));
                let mut switching = dock::window(&w, false, false).unwrap();
                for _ in 0..55 {
                    pump(10);
                    if switching.as_mut().is_some_and(|s| !s.tick()) {
                        switching = None;
                    }
                }
                let active = GetActiveWindow() == target.0;
                println!("topmost={topmost}, initially minimized={minimized}, active={active}");
                assert_eq!(IsIconic(target.0), 0);
                assert_ne!(IsIconic(cover.0), 0);
                assert!(active);
            }
            let normal = fixture("Test normal", r(10, 50, 720, 540));
            assert!(dock::covering_window(target.0).is_none());
            dock::window(&w, false, false).unwrap();
            pump(80);
            assert_eq!(IsIconic(normal.0), 0);

            let mut watcher = native::TaskbarWatch::default();
            watcher.listen(std::process::id());
            assert!(watcher.watching());
            for class in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
                let class = wide(class);
                let instance = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null());
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(DefWindowProcW),
                    hInstance: instance,
                    lpszClassName: class.as_ptr(),
                    ..Default::default()
                };
                assert_ne!(RegisterClassW(&wc), 0);
                let bar = Host(CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    class.as_ptr(),
                    null(),
                    WS_POPUP,
                    0,
                    0,
                    640,
                    48,
                    null_mut(),
                    null_mut(),
                    instance,
                    null(),
                ));
                assert!(!bar.0.is_null());
                for _ in 0..3 {
                    ShowWindow(bar.0, SW_SHOWNOACTIVATE);
                    pump(80);
                    assert_eq!(IsWindowVisible(bar.0), 0);
                    assert_ne!(IsWindowVisible(normal.0), 0);
                }
                watcher.stop();
                ShowWindow(bar.0, SW_SHOWNOACTIVATE);
                pump(80);
                assert_ne!(IsWindowVisible(bar.0), 0);
                drop(bar);
                UnregisterClassW(class.as_ptr(), instance);
                watcher.listen(std::process::id());
            }
            watcher.stop();
        }
        assert_ne!(SetThreadDesktop(old), 0);
        assert_ne!(CloseDesktop(desktop), 0);
    }
    std::thread::spawn(|| unsafe { run() }).join().unwrap();
}
