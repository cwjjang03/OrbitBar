use super::*;
use crate::native;
use windows_sys::Win32::UI::HiDpi::*;

#[test]
fn selection_timing() {
    use Activation::{DuringAnimation, OnClick};
    let front = 1usize as HWND;
    let previous = 2usize as HWND;
    let timing = |full, start, external| Activation::for_selection(full, start, external, previous);
    assert_eq!(timing(false, false, Some(front)), DuringAnimation);
    assert_eq!(
        timing(true, false, Some(front)),
        OnClick { background: front }
    );
    for full in [true, false] {
        assert_eq!(
            timing(full, false, None),
            OnClick {
                background: previous
            }
        );
        assert_eq!(
            timing(full, true, Some(front)),
            OnClick {
                background: null_mut()
            }
        );
    }
}

#[test]
fn origin_and_aspect_ratio() {
    for icon in [r(673, 1322, 73, 73), r(1880, 1325, 55, 55)] {
        for end in [
            r(32, 55, 1082, 742),
            r(-1500, 125, 586, 860),
            r(0, 1440, 1920, 1080),
        ] {
            let first = frame(icon, end, 0.);
            assert_eq!(first.center(), icon.center());
            assert_eq!(first.y + first.h / 2, icon.y + icon.h / 2);
            assert!(first.w <= icon.w && first.h <= icon.h);
            let mut prev = first;
            for i in 1..=60 {
                let b = frame(icon, end, i as f32 / 60.);
                assert!(b.w >= prev.w && b.h >= prev.h);
                assert!((b.w * end.h - b.h * end.w).abs() <= end.w + end.h);
                prev = b;
            }
            assert_eq!(prev, end);
        }
    }
}

#[test]
fn restore_positions() {
    let m = MONITORINFO {
        rcMonitor: RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        },
        rcWork: RECT {
            left: -1920,
            top: 35,
            right: 0,
            bottom: 1080,
        },
        ..Default::default()
    };
    let mut p = WINDOWPLACEMENT {
        rcNormalPosition: RECT {
            left: -1820,
            top: 100,
            right: -820,
            bottom: 660,
        },
        ..Default::default()
    };
    assert_eq!(
        restore_rect(&p, &m, SIZE::default()),
        r(-1820, 135, 1000, 560)
    );
    p.flags = WPF_RESTORETOMAXIMIZED;
    assert_eq!(
        restore_rect(&p, &m, SIZE { cx: 1936, cy: 1061 }),
        r(-1928, 27, 1936, 1061)
    );
}

fn pump(ms: u64) {
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(ms) {
        unsafe {
            native::pump(3);
        }
    }
}

unsafe fn fixture(title: &str, b: R, white: bool) -> Host {
    let style = if white {
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST
    } else {
        WS_EX_APPWINDOW
    };
    let h = CreateWindowExW(
        style,
        wide("STATIC").as_ptr(),
        wide(title).as_ptr(),
        WS_POPUP | if white { 6 } else { 4 },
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
#[ignore = "Briefly restores a controlled second-process test window"]
fn restore_fixture() {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let title = format!("OrbitBar-Source-{}", std::process::id());
        let area = r(428, 460, 580, 370);
        let target = r(474, 484, 380, 216);
        let icon = r(924, 750, 55, 55);
        if let Ok(label) = std::env::var("ORBIT_TEST_SOURCE") {
            let src = fixture(&label, target, false);
            pump(100);
            ShowWindow(src.0, SW_SHOWMINNOACTIVE);
            let until = Instant::now() + Duration::from_secs(6);
            while Instant::now() < until && IsWindow(src.0) != 0 {
                native::pump(10);
            }
            return;
        }
        let previous = GetForegroundWindow();
        let bg = fixture("OrbitBar background", area, true);
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["restore_fixture", "--ignored"])
            .env("ORBIT_TEST_SOURCE", &title)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        pump(490);
        let h = FindWindowW(null(), wide(&title).as_ptr());
        assert!(!h.is_null() && IsIconic(h) != 0 && dock::pid(h) == child.id());
        let w = dock::Window {
            id: h as isize,
            pid: child.id(),
            path: dock::path(child.id()),
            ..Default::default()
        };
        println!(
            "motion={} dest={:?}",
            enabled(),
            destination(h, SIZE::default())
        );
        let mut animation = Animator::default();
        animation
            .raise(&w, Some(icon), false, false, Activation::DuringAnimation)
            .unwrap();
        assert!(animation.playing());
        let start = Instant::now();
        let mut samples = vec![];
        let mut times = [16, 104, 181, 270, 405].into_iter().peekable();
        while animation.playing() && start.elapsed().as_millis() < 800 {
            animation.tick();
            pump(6);
            if times
                .peek()
                .is_some_and(|&t| start.elapsed().as_millis() >= t)
            {
                DwmFlush();
                let image = native::glass_tests::capture(area.x, area.y, area.w, area.h);
                let mut left = area.w;
                let mut right = 0;
                for (i, p) in image.pixels().iter().enumerate() {
                    let x = i as i32 % area.w;
                    if p.red() < 220 {
                        left = left.min(x);
                        right = right.max(x)
                    }
                }
                println!(
                    "{} ms: left={} width={} minimized={}",
                    start.elapsed().as_millis(),
                    left,
                    right - left + 1,
                    IsIconic(h)
                );
                samples.push((times.next().unwrap(), right - left + 1, image));
            }
        }
        let final_pos = current(h);
        let restored = IsIconic(h) == 0;
        // A foreground launch supplies an already-visible source. Exercise both
        // the group-matching guard and ordering of the two DWM surfaces.
        let mut group = dock::Group::default();
        group.pin.key = "fixture".into();
        animation.expect(&group, Some(icon), bg.0);
        group.windows.push(dock::Window { active: true, ..w });
        group.pin.key = "unrelated".into();
        animation.observe(std::slice::from_ref(&group));
        assert!(!animation.playing() && animation.waiting());
        group.pin.key = "fixture".into();
        animation.observe(&[group]);
        let flight = animation.flight.as_ref().unwrap();
        assert!(flight.render(0.5, 255));
        pump(55);
        DwmFlush();
        let half = frame(icon, target, 0.5);
        let dc = GetDC(null_mut());
        let center = GetPixel(dc, half.center(), half.y + half.h / 2);
        let corner = GetPixel(dc, target.x + 15, target.y + 15);
        ReleaseDC(null_mut(), dc);
        println!("new window {center:X} surrounding={corner:X}");
        animation.cancel();
        drop(bg);
        if GetForegroundWindow() == h {
            SetForegroundWindow(previous);
        }
        PostMessageW(h, WM_CLOSE, 0, 0);
        child.wait().unwrap();
        assert!(restored && !animation.playing());
        assert_ne!(center, corner);
        assert_eq!(final_pos, Some(target));
        std::fs::create_dir_all("review").unwrap();
        for (t, _, image) in &samples {
            image.save_png(format!("review/restore-{t}.png")).unwrap();
        }
        assert!(samples.len() >= 4);
        assert!(samples[0].1 >= 30 && samples[0].1 < samples[1].1 && samples[1].1 < samples[2].1);
        assert!((samples[3].1 - target.w).abs() < 5);
    }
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
            let src = fixture(&label, target, false);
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
            let start = Instant::now();
            let mut visible_at = None;
            let mut restored_at = None;
            let mut area = None;
            let mut focus = false;
            while start.elapsed().as_millis() < 670 {
                let overlay = FindWindowW(wide("OrbitBar.Transition.1").as_ptr(), null());
                if !overlay.is_null()
                    && IsWindowVisible(overlay) != 0
                    && dock::pid(overlay) == dock::pid(bar)
                {
                    visible_at.get_or_insert(start.elapsed());
                    area = current(overlay);
                }
                if IsIconic(h) == 0 {
                    restored_at.get_or_insert(start.elapsed());
                }
                focus |= GetForegroundWindow() == h;
                pump(6);
            }
            println!("overlay={area:?}, first={visible_at:?}, restored={restored_at:?}, focus={focus}, window={:?}",current(h));
            ensure!(
                area.is_some_and(|a| a.hit(pt))
                    && visible_at.is_some()
                    && restored_at > visible_at
                    && current(h) == Some(target)
            );
            ensure!(FindWindowW(wide("OrbitBar.Transition.1").as_ptr(), null()).is_null());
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
