#![windows_subsystem = "windows"]
mod agenda;
mod app;
mod dock;
mod manager;
mod metrics;
mod native;
mod net;
mod paint;
mod probe;
mod shell;
mod store;
mod tray;
mod ui;
#[cfg(test)]
mod window_checks;
use std::path::PathBuf;
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn time(t: i64) -> String {
    chrono::DateTime::from_timestamp_millis(t)
        .map(|s| {
            s.with_timezone(&chrono::Local)
                .format("%m.%d  %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}
fn decode(data: &[u16]) -> String {
    String::from_utf16_lossy(&data[..data.iter().position(|&x| x == 0).unwrap_or(data.len())])
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn sys(s: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join("System32")
        .join(s)
}

fn run() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if matches!(
        args.get(1).map(String::as_str),
        Some("--probe" | "--guard" | "--render")
    ) && args.len() != 3
    {
        anyhow::bail!("명령 인자 확인 필요")
    }
    match args.get(1).map(String::as_str) {
        Some(cmd @ ("--calendar-connect" | "--calendar-disconnect")) => {
            if let Err(e) = agenda::account(cmd == "--calendar-connect") {
                unsafe {
                    use windows_sys::Win32::UI::WindowsAndMessaging::*;
                    MessageBoxW(
                        std::ptr::null_mut(),
                        wide(&e.to_string()).as_ptr(),
                        wide("OrbitBar · iCloud").as_ptr(),
                        MB_OK | MB_ICONERROR,
                    );
                }
                std::process::exit(1);
            }
        }
        Some(manager::ARG) => manager::run()?,
        Some("--guard") => unsafe { native::guard(args[2].parse()?) },
        Some("--probe") => probe::check(std::path::Path::new(&args[2]))?,
        Some("--render") => {
            shell::init();
            let tmp = tempfile::tempdir()?;
            store::migrate(tmp.path())?;
            probe::renders(tmp.path(), std::path::Path::new(&args[2]))?;
        }
        Some("--quit") => unsafe {
            manager::close();
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            let h = FindWindowW(
                wide(native::CLASS).as_ptr(),
                wide("OrbitBar · 상단바").as_ptr(),
            );
            if !h.is_null() {
                PostMessageW(h, WM_CLOSE, 0, 0);
            }
        },
        Some("--restore") => unsafe { native::taskbar(&store::home(), false)? },
        None => app::start()?,
        _ => anyhow::bail!("지원하지 않는 명령"),
    }
    Ok(())
}
fn main() {
    if let Err(err) = run() {
        let dir = store::home();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("error.log"), format!("{} {err}", now()));
        std::process::exit(1)
    }
}
