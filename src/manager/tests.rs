use super::{
    collect::{Id, Process, Snapshot},
    model::{Model, Page, PAGES},
    view::{self, Action, View},
    window::split_command,
};
use crate::paint::Fonts;

fn snapshot() -> Snapshot {
    let mut s = Snapshot::default();
    for (i, name) in [
        "Studio.exe",
        "Browser.exe",
        "편집기.exe",
        "Renderer.exe",
        "Explorer.exe",
        "Terminal.exe",
        "Library.exe",
        "Search.exe",
        "Gallery.exe",
        "Audio.exe",
        "OrbitBar.exe",
        "Notes.exe",
        "Demo.exe",
        "Transfer.exe",
        "Core.exe",
        "Helper.exe",
        "Service.exe",
        "Monitor.exe",
        "Viewer.exe",
        "Clock.exe",
        "Widgets.exe",
        "Update.exe",
        "Print.exe",
        "Agent.exe",
    ]
    .iter()
    .enumerate()
    {
        s.processes.push(Process {
            id: Id {
                pid: 2400 + 32 * i as u32,
                birth: 1,
            },
            name: name.to_string(),
            session: if i == 16 { 0 } else { 1 },
            window: if matches!(i, 0 | 1 | 2 | 4 | 5 | 8 | 11) {
                1
            } else {
                0
            },
            cpu: Some(15.2 / (i as f64 + 1.).powf(1.6)),
            memory: Some((3 << 30) / (i + 1) as u64),
            io: Some(8143500. / (i as f64 + 1.).powi(4)),
            gpu: if i % 3 == 0 {
                Some(12.7 / (i + 1) as f64)
            } else {
                None
            },
            tcp: Some(if i == 1 { 8 } else { 0 }),
            ..Default::default()
        });
    }
    s.stats.cores = 16;
    s.stats.physical = 32 << 30;
    s.stats.threads = 2760;
    s.stats.handles = 78401;
    s.stats.uptime = 8520;
    s
}

#[test]
fn selection_follows_creation_time_and_not_pid_or_sort_order() {
    let mut m = Model::default();
    m.update(snapshot());
    m.select(1);
    let id = m.process().unwrap().id;
    m.sort_by(0);
    assert_eq!(m.process().unwrap().id, id);
    m.query = "browser".into();
    m.rebuild();
    assert_eq!(m.rows.len(), 1);
    let mut s = snapshot();
    s.processes[1].id.birth += 1;
    m.update(s);
    assert!(m.selected.is_none());
    m.navigate(Page::Details);
    assert!(m.query.is_empty());
    m.apps = true;
    m.rebuild();
    assert_eq!(m.rows.len(), 7);
    m.session = Some(0);
    m.rebuild();
    assert!(m.rows.is_empty());
}
#[test]
fn unknown_values_sort_last_and_graphs_are_bounded() {
    let mut m = Model::default();
    for _ in 0..67 {
        m.update(snapshot());
    }
    assert_eq!(m.graphs.len(), 60);
    for _ in 0..2 {
        m.sort_by(6);
        assert!(m.rows.first().unwrap().cells[6].1.is_some());
        assert!(m.rows.last().unwrap().cells[6].1.is_none());
    }
    m.navigate(Page::Users);
    assert_eq!(m.rows.len(), 2);
    for p in PAGES {
        m.navigate(p);
        for i in 0..p.columns().len() {
            m.sort_by(i)
        }
    }
}
#[test]
fn run_preserves_quoted_arguments() {
    assert_eq!(
        split_command(r#""C:\Test App\Tool.exe"   "file name""#).unwrap(),
        (r"C:\Test App\Tool.exe", r#""file name""#)
    );
    assert_eq!(split_command("notepad.exe").unwrap(), ("notepad.exe", ""));
    assert!(split_command("\"missing").is_err());
    assert!(split_command("  ").is_err());
}
#[test]
fn process_guards() {
    let mut p = Process {
        id: Id {
            pid: 999999,
            birth: 42,
        },
        path: "OrbitBar.exe".into(),
        session: 1,
        ..Default::default()
    };
    assert!(!p.mutable());
    p.path = "helper.exe".into();
    assert!(p.mutable());
    p.critical = true;
    assert!(!p.mutable());
    p.critical = false;
    p.session = 0;
    assert!(!p.mutable());
}

// No local process names, user names or CPU trace in the visual fixture.
#[test]
#[ignore = "Renders synthetic previews"]
fn manager_preview() {
    let mut m = Model::default();
    let mut view = View::default();
    let fonts = Fonts::new();
    for i in 0..60 {
        let mut s = snapshot();
        let v = |k: usize| {
            (((i + 4) * (k + 2)) as f64 * 0.19).sin() * 5. + ((i * 1831 + 134) % 19) as f64
        };
        s.stats.values = [
            Some(21. + v(1)),
            Some(51. + v(0) * 0.08),
            Some((7. + v(3)) * 840000.),
            Some((8. + v(6)) * 63047.),
            Some(9. + v(5)),
        ];
        for (i, p) in s.processes.iter_mut().enumerate() {
            p.path = crate::sys(
                [
                    "mspaint.exe",
                    "charmap.exe",
                    "notepad.exe",
                    "dxdiag.exe",
                    "shell32.dll",
                    "cmd.exe",
                    "mmc.exe",
                    "magnify.exe",
                    "imageres.dll",
                    "sndvol.exe",
                    "taskschd.dll",
                    "write.exe",
                    "calc.exe",
                    "mstsc.exe",
                ][i % 14],
            )
            .to_string_lossy()
            .into_owned();
        }
        m.update(s);
    }
    std::fs::create_dir_all("review").unwrap();
    m.capacity = view::capacity(734);
    m.select(1);
    view.draw(&fonts, &m, 1120, 734, 1.)
        .save_png("review/manager-processes.png")
        .unwrap();
    assert_eq!(
        view::hit(&view.hits, (50, 120)),
        Some(Action::Nav(Page::Performance))
    );
    assert_eq!(view::hit(&view.hits, (370, 274)), Some(Action::Select(1)));
    assert_eq!(view::hit(&view.hits, (1050, 177)), Some(Action::End));
    m.navigate(Page::Performance);
    view.draw(&fonts, &m, 1120, 734, 1.)
        .save_png("review/manager-performance.png")
        .unwrap();
    for page in PAGES {
        m.navigate(page);
        m.capacity = view::capacity(501);
        view.draw(&fonts, &m, 990, 501, 1.5);
    }
}

// Exercise the actual GUI binary on an isolated desktop. Never switch the
// input desktop, send global keys, or interact with unrelated windows.
#[test]
#[ignore = "Run after building the Windows binary"]
fn manager_isolated_window() {
    use crate::{dock, wide};
    use std::{
        mem::size_of,
        ptr::{null, null_mut},
        thread::sleep,
        time::Duration,
    };
    use windows_sys::Win32::{
        Foundation::*,
        System::{StationsAndDesktops::*, Threading::*},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    };
    fn wait(check: impl Fn() -> bool) {
        for _ in 0..100 {
            if check() {
                return;
            }
            sleep(Duration::from_millis(40));
        }
        panic!("isolated manager did not reach the expected state");
    }
    unsafe {
        let old = GetThreadDesktop(GetCurrentThreadId());
        let mut name = wide(&format!("OrbitManagerTest-{}", std::process::id()));
        let desktop = CreateDesktopW(
            name.as_ptr(),
            null(),
            null(),
            0,
            DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS | DESKTOP_ENUMERATE,
            null(),
        );
        assert!(!desktop.is_null());
        assert_ne!(SetThreadDesktop(desktop), 0);
        assert_eq!(GetThreadDesktop(GetCurrentThreadId()), desktop);
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let exe = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("orbitbar.exe");
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: name.as_mut_ptr(),
            ..Default::default()
        };
        let mut process = PROCESS_INFORMATION::default();
        let mut args = wide(&format!("\"{}\" {}", exe.display(), super::ARG));
        assert_ne!(
            CreateProcessW(
                wide(&exe.to_string_lossy()).as_ptr(),
                args.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_NO_WINDOW,
                null(),
                null(),
                &startup,
                &mut process
            ),
            0
        );
        let result = std::panic::catch_unwind(|| {
            let find = || FindWindowW(wide(super::CLASS).as_ptr(), null());
            wait(|| !find().is_null() && IsWindowVisible(find()) != 0);
            let h = find();
            assert_eq!(dock::pid(h), process.dwProcessId);
            let edit = FindWindowExW(h, null_mut(), wide("EDIT").as_ptr(), null());
            assert!(!edit.is_null());
            let (groups, _) = dock::collect(
                &[],
                &[],
                &mut Default::default(),
                crate::native::monitor().0,
            );
            let pin = &groups
                .iter()
                .find(|g| g.windows.iter().any(|w| w.pid == process.dwProcessId))
                .expect("manager in Dock")
                .pin;
            assert_eq!(pin.arguments.as_deref(), Some(super::ARG));
            let s = GetDpiForWindow(h) as f32 / 96.;
            let mut b = RECT::default();
            GetClientRect(h, &mut b);
            let s = s
                .min(b.right as f32 / 990.)
                .min(b.bottom as f32 / 500.)
                .max(0.5);
            let width = (b.right as f32 / s).ceil() as i32;
            let click = |x: i32, y: i32| {
                let l = ((x as f32 * s) as isize) | (((y as f32 * s) as isize) << 16);
                assert_ne!(PostMessageW(h, WM_LBUTTONDOWN, 1, l), 0);
                PostMessageW(h, WM_LBUTTONUP, 0, l);
                sleep(Duration::from_millis(100));
            };
            click(view::input(width).center(), 31);
            wait(|| IsWindowVisible(edit) != 0);
            let mut rc = 0;
            assert_ne!(
                SendMessageTimeoutW(
                    edit,
                    WM_SETTEXT,
                    0,
                    wide("orbitbar").as_ptr() as isize,
                    SMTO_ABORTIFHUNG,
                    1000,
                    &mut rc
                ),
                0
            );
            assert_ne!(rc, 0);
            click(55, 134);
            wait(|| IsWindowVisible(edit) == 0);
            click(width - 157, 30);
            wait(|| IsWindowVisible(edit) != 0);
            click(width - 44, 31);
            wait(|| IsWindowVisible(edit) == 0);
            for i in 2..7 {
                click(56, 89 + i * 44)
            }
            click(56, 88);
            click(width - 78, 31);
            click(width - 78, 31);
            click(305, 214);
            click(290, 246);
            assert_eq!(WaitForSingleObject(process.hProcess, 0), WAIT_TIMEOUT);
            PostMessageW(h, WM_CLOSE, 0, 0);
            assert_eq!(WaitForSingleObject(process.hProcess, 5000), WAIT_OBJECT_0);
            let mut code = 1;
            GetExitCodeProcess(process.hProcess, &mut code);
            assert_eq!(code, 0);
        });
        if WaitForSingleObject(process.hProcess, 0) == WAIT_TIMEOUT {
            TerminateProcess(process.hProcess, 1);
            WaitForSingleObject(process.hProcess, 3000);
        }
        CloseHandle(process.hProcess);
        CloseHandle(process.hThread);
        assert_ne!(SetThreadDesktop(old), 0);
        CloseDesktop(desktop);
        if let Err(e) = result {
            std::panic::resume_unwind(e)
        }
    }
}
