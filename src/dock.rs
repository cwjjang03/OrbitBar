use crate::{decode, shell, sys, wide};
use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    os::windows::process::CommandExt,
    path::Path,
    process::Command,
    ptr,
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::Threading::*,
    UI::{
        Controls::Dialogs::*,
        Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
        Shell::*,
        WindowsAndMessaging::*,
    },
};

pub const DEFAULT_TRANSPARENCY: u8 = 60;
pub const MIN_TRANSPARENCY: u8 = 20;
pub const MAX_TRANSPARENCY: u8 = 90;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub hide_taskbar: bool,
    pub transparency: u8,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}
impl Settings {
    pub fn load(dir: &Path) -> Self {
        let mut extra: serde_json::Map<String, serde_json::Value> =
            crate::store::get(dir.join("dock-settings.json")).unwrap_or_default();
        let hide_taskbar = extra
            .remove("hideTaskbar")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let transparency = extra
            .remove("transparency")
            .and_then(|v| v.as_u64())
            .map(|v| v.clamp(MIN_TRANSPARENCY as u64, MAX_TRANSPARENCY as u64) as u8)
            .unwrap_or(DEFAULT_TRANSPARENCY);
        Self {
            hide_taskbar,
            transparency,
            extra,
        }
    }
    pub fn adjust_transparency(&mut self, dir: &Path, step: i8) -> Result<()> {
        let mut next = self.clone();
        next.transparency = next
            .transparency
            .saturating_add_signed(step)
            .clamp(MIN_TRANSPARENCY, MAX_TRANSPARENCY);
        self.commit(dir, next)
    }
    pub fn toggle_taskbar(&mut self, dir: &Path) -> Result<()> {
        let mut next = self.clone();
        next.hide_taskbar = !next.hide_taskbar;
        self.commit(dir, next)
    }
    fn commit(&mut self, dir: &Path, next: Self) -> Result<()> {
        crate::store::save(dir.join("dock-settings.json"), &next)?;
        *self = next;
        Ok(())
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Pin {
    pub key: String,
    pub name: String,
    #[serde(rename = "match")]
    pub process: String,
    pub target: String,
    pub icon: Option<String>,
    pub shortcut: Option<String>,
    pub arguments: Option<String>,
    pub working_directory: Option<String>,
    pub icon_path: Option<String>,
    pub app_id: Option<String>,
}
#[derive(Clone, Default)]
pub struct Group {
    pub pin: Pin,
    pub pinned: bool,
    pub windows: Vec<Window>,
    pub attention: bool,
}
#[derive(Clone, PartialEq, Default)]
pub struct Window {
    pub id: isize,
    pub pid: u32,
    pub path: String,
    pub title: String,
    pub active: bool,
}
fn key(name: &str) -> String {
    format!("{:x}", Sha256::digest(name.to_lowercase().as_bytes()))[..32].to_string()
}
pub fn stem(p: &str) -> String {
    Path::new(p)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
pub fn path(pid: u32) -> String {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return String::new();
        }
        let mut b = [0u16; 2048];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, b.as_mut_ptr(), &mut n);
        CloseHandle(handle);
        if ok != 0 {
            decode(&b[..n as usize])
        } else {
            String::new()
        }
    }
}
pub unsafe fn pid(h: HWND) -> u32 {
    let mut id = 0;
    GetWindowThreadProcessId(h, &mut id);
    id
}
pub unsafe fn class(h: HWND) -> String {
    let mut b = [0u16; 128];
    GetClassNameW(h, b.as_mut_ptr(), 128);
    decode(&b)
}
pub fn windows() -> Vec<HWND> {
    unsafe extern "system" fn visit(h: HWND, l: LPARAM) -> i32 {
        (*(l as *mut Vec<HWND>)).push(h);
        1
    }
    let mut v = vec![];
    unsafe {
        EnumWindows(Some(visit), &mut v as *mut _ as _);
    }
    v
}
pub fn cycle(g: &Group, last: Option<isize>) -> &Window {
    let active = g.windows.iter().find(|w| w.active).map(|w| w.id).or(last);
    let mut ordered: Vec<_> = g.windows.iter().collect();
    ordered.sort_by_key(|w| w.id);
    let next = ordered
        .iter()
        .position(|w| Some(w.id) == active)
        .map_or(0, |i| (i + 1) % ordered.len());
    ordered[next]
}

pub fn intersects(a: RECT, b: RECT) -> bool {
    a.right > b.left && a.bottom > b.top && a.left < b.right && a.top < b.bottom
}
pub fn covers(c: RECT, s: RECT, style: u32, o: RECT) -> bool {
    c.left <= s.left
        && c.right >= s.right
        && c.top <= s.top
        && c.bottom >= s.bottom
        && (style & WS_CAPTION == 0
            || (style & WS_POPUP != 0
                && (c.left, c.top, c.right, c.bottom) == (o.left, o.top, o.right, o.bottom)))
}
unsafe fn area(h: HWND, s: RECT) -> Option<bool> {
    if IsIconic(h) != 0 {
        return None;
    }
    let (mut o, mut c, mut origin) = (RECT::default(), RECT::default(), POINT::default());
    if GetWindowRect(h, &mut o) == 0
        || !intersects(o, s)
        || GetClientRect(h, &mut c) == 0
        || ClientToScreen(h, &mut origin) == 0
    {
        return None;
    }
    c.left = origin.x;
    c.top = origin.y;
    c.right += origin.x;
    c.bottom += origin.y;
    intersects(c, s).then(|| covers(c, s, GetWindowLongW(h, GWL_STYLE) as u32, o))
}
unsafe fn monitor_bounds(h: HWND) -> Option<RECT> {
    let mut monitor = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    (GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut monitor) != 0)
        .then_some(monitor.rcMonitor)
}
unsafe fn title(h: HWND) -> Option<String> {
    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    if IsWindowVisible(h) == 0
        || ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0
        || (!GetWindow(h, GW_OWNER).is_null() && ex & WS_EX_APPWINDOW == 0)
    {
        return None;
    }
    let mut cloaked = 0u32;
    DwmGetWindowAttribute(
        h,
        DWMWA_CLOAKED as u32,
        (&mut cloaked as *mut u32).cast(),
        4,
    );
    if cloaked != 0
        || matches!(
            class(h).as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        )
    {
        return None;
    }
    let mut b = [0u16; 768];
    let n = GetWindowTextW(h, b.as_mut_ptr(), 768);
    (n > 0).then(|| decode(&b))
}
pub fn collect(
    pins: &[Pin],
    order: &[String],
    attention: &mut HashSet<isize>,
    screen: RECT,
) -> (Vec<Group>, bool) {
    collect_for_process(pins, order, attention, screen, std::process::id())
}

pub fn collect_for_process(
    pins: &[Pin],
    order: &[String],
    attention: &mut HashSet<isize>,
    screen: RECT,
    bar_pid: u32,
) -> (Vec<Group>, bool) {
    unsafe {
        let mut groups: Vec<Group> = pins
            .iter()
            .filter(|p| !p.key.is_empty())
            .map(|pin| Group {
                pin: pin.clone(),
                pinned: true,
                ..Default::default()
            })
            .collect();
        let mut full = None;
        let front = GetForegroundWindow();
        let root = GetAncestor(front, GA_ROOTOWNER);
        let mut paths = HashMap::new();
        let mut live = HashSet::new();
        for h in windows() {
            let Some(title) = title(h) else { continue };
            if full.is_none() {
                full = area(h, screen)
            }
            let pid = pid(h);
            let p = paths.entry(pid).or_insert_with(|| path(pid)).clone();
            if p.is_empty() || pid == bar_pid {
                continue;
            }
            let name = stem(&p);
            let process = name.to_lowercase();
            let manager = process == "orbitbar" && class(h) == crate::manager::CLASS;
            if !manager
                && matches!(
                    process.as_str(),
                    "shellexperiencehost"
                        | "startmenuexperiencehost"
                        | "searchhost"
                        | "textinputhost"
                        | "zebar"
                        | "zebardesktop"
                        | "orbitbar"
                )
            {
                continue;
            }
            let k = if manager {
                key("OrbitBar.TaskManager")
            } else if process == "applicationframehost" {
                key(&format!("{process}:{title}"))
            } else {
                key(&process)
            };
            let index = groups
                .iter()
                .position(|g| g.pin.key == k)
                .unwrap_or_else(|| {
                    let app_id = shell::window_id(h);
                    groups.push(Group {
                        pin: Pin {
                            key: k,
                            name: if manager {
                                "작업 관리자".into()
                            } else {
                                name
                            },
                            arguments: manager.then(|| crate::manager::ARG.into()),
                            process,
                            target: p.clone(),
                            app_id,
                            ..Default::default()
                        },
                        ..Default::default()
                    });
                    groups.len() - 1
                });
            let g = &mut groups[index];
            let active = front == h || root == h;
            if active {
                attention.remove(&(h as isize));
            }
            live.insert(h as isize);
            g.attention |= attention.contains(&(h as isize));
            g.windows.push(Window {
                id: h as isize,
                pid,
                path: p,
                title,
                active,
            });
        }
        attention.retain(|h| live.contains(h));
        for g in &mut groups {
            g.windows.sort_by_key(|w| !w.active)
        }
        groups.sort_by_key(|g| {
            order
                .iter()
                .position(|k| k == &g.pin.key)
                .unwrap_or(usize::MAX)
        });
        (groups, full.unwrap_or(false))
    }
}
pub fn valid(w: &Window) -> bool {
    unsafe {
        let h = w.id as HWND;
        IsWindow(h) != 0 && pid(h) == w.pid && path(w.pid).eq_ignore_ascii_case(&w.path)
    }
}
// Only consider the first application covering the destination monitor. Start
// and the Dock themselves can temporarily sit above a fullscreen application.
pub(crate) unsafe fn covering_window(h: HWND) -> Option<HWND> {
    let screen = monitor_bounds(h)?;
    let root = GetAncestor(h, GA_ROOTOWNER);
    for other in windows() {
        if other == h && IsIconic(h) == 0 {
            break;
        }
        if GetAncestor(other, GA_ROOTOWNER) == root || title(other).is_none() {
            continue;
        }
        let Some(full) = area(other, screen) else {
            continue;
        };
        let p = path(pid(other));
        if matches!(
            stem(&p).to_ascii_lowercase().as_str(),
            "startmenuexperiencehost" | "searchhost" | "shellexperiencehost" | "textinputhost"
        ) {
            continue;
        }
        // Never minimize a normal maximized window or a desktop component.
        return (full && !p.is_empty() && !protected(&p)).then_some(other);
    }
    None
}

unsafe fn last_input() -> Option<u32> {
    let mut input = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    (GetLastInputInfo(&mut input) != 0).then_some(input.dwTime)
}

unsafe fn focus(h: HWND) {
    let popup = GetLastActivePopup(h);
    let target = if !popup.is_null() && IsWindowVisible(popup) != 0 && IsIconic(popup) == 0 {
        popup
    } else {
        h
    };
    // HWND_TOP keeps the selected app in its existing topmost/non-topmost band.
    if IsIconic(h) == 0 {
        SetWindowPos(
            target,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
    }
    SetForegroundWindow(target);
}

// Restoring a window on another GUI thread is asynchronous. If dismissing
// Start or the Dock hands focus back to the fullscreen app, retry briefly
// from the same UI thread. Never chase a later click or another application.
pub struct Switch {
    h: HWND,
    pid: u32,
    from: HWND,
    cover: Option<HWND>,
    input: u32,
    started: Instant,
    attempts: usize,
}

const RETRIES_MS: [u128; 3] = [35, 120, 300];

#[derive(Debug, PartialEq)]
enum Step {
    Stop,
    Wait,
    Retry,
}

fn switch_step(
    elapsed: u128,
    attempts: usize,
    unchanged: bool,
    selected: bool,
    source: bool,
) -> Step {
    if !unchanged || (!selected && !source) || elapsed > 450 {
        Step::Stop
    } else if !selected
        && RETRIES_MS
            .get(attempts)
            .is_some_and(|&delay| elapsed >= delay)
    {
        Step::Retry
    } else {
        Step::Wait
    }
}

impl Switch {
    pub unsafe fn tick(&mut self) -> bool {
        let h = self.h;
        if pid(h) != self.pid || IsWindowVisible(h) == 0 {
            return false;
        }
        let front = GetForegroundWindow();
        let root = GetAncestor(front, GA_ROOTOWNER);
        let selected = (front == h || root == h) && IsIconic(h) == 0;
        let source = front.is_null()
            || front == self.from
            || self.cover == Some(root)
            || pid(front) == std::process::id()
            || front == h;
        match switch_step(
            self.started.elapsed().as_millis(),
            self.attempts,
            last_input() == Some(self.input),
            selected,
            source,
        ) {
            Step::Stop => return false,
            Step::Wait => (),
            Step::Retry => {
                self.attempts += 1;
                focus(h);
            }
        }
        self.attempts < RETRIES_MS.len()
    }
}

pub fn window(w: &Window, close: bool, toggle: bool) -> Result<Option<Switch>> {
    unsafe {
        ensure!(valid(w), "창이 변경되었습니다");
        let h = w.id as HWND;
        if close {
            PostMessageW(h, WM_CLOSE, 0, 0);
            return Ok(None);
        }
        let from = GetForegroundWindow();
        let input = last_input();
        let cover = covering_window(h);
        if toggle && cover.is_none() && IsIconic(h) == 0 && GetAncestor(from, GA_ROOTOWNER) == h {
            ShowWindowAsync(h, SW_MINIMIZE);
            return Ok(None);
        }
        if let Some(other) = cover {
            // Release the monitor before restoration, even for a non-topmost
            // fullscreen game which can otherwise reclaim the foreground.
            ShowWindowAsync(other, SW_SHOWMINNOACTIVE);
        }
        if IsIconic(h) != 0 {
            ShowWindowAsync(h, SW_RESTORE);
        }
        focus(h);
        Ok(input.map(|input| Switch {
            h,
            pid: w.pid,
            from,
            cover,
            input,
            started: Instant::now(),
            attempts: 0,
        }))
    }
}
pub fn execute(target: &str, args: &str, wd: &str) -> Result<()> {
    unsafe {
        let dir = wide(wd);
        let rc = ShellExecuteW(
            ptr::null_mut(),
            wide("open").as_ptr(),
            wide(target).as_ptr(),
            wide(args).as_ptr(),
            if wd.is_empty() || !Path::new(wd).is_dir() {
                ptr::null()
            } else {
                dir.as_ptr()
            },
            SW_SHOWNORMAL,
        );
        ensure!(rc as isize > 32, "실행할 수 없습니다 ({})", rc as isize);
        Ok(())
    }
}
pub fn launch(pin: &Pin, files: &[String]) -> Result<()> {
    ensure!(
        files.len() <= 32
            && files.iter().all(|p| Path::new(p).is_absolute()
                && Path::new(p).exists()
                && !p.contains(['"', '\n', '\r'])),
        "파일 경로 확인 필요"
    );
    if let Some(id) = pin.app_id.as_ref().filter(|s| s.contains('!')) {
        if files.is_empty() {
            return execute(&format!("shell:AppsFolder\\{id}"), "", "");
        }
        return shell::package_files(id, files);
    }
    let lnk = pin.shortcut.as_deref().filter(|s| Path::new(s).is_file());
    if let Some(p) = lnk {
        if files.is_empty() {
            return execute(p, "", "");
        }
    }
    let fresh = lnk.and_then(|p| shell::shortcut(p).ok());
    let pin = fresh.as_ref().unwrap_or(pin);
    let mut args = pin.arguments.clone().unwrap_or_default();
    if !files.is_empty() {
        ensure!(
            pin.target.to_lowercase().ends_with(".exe")
                && !matches!(
                    stem(&pin.target).to_lowercase().as_str(),
                    "cmd"
                        | "powershell"
                        | "pwsh"
                        | "wscript"
                        | "cscript"
                        | "mshta"
                        | "rundll32"
                        | "regsvr32"
                        | "applicationframehost"
                ),
            "파일 놓기 미지원"
        );
        for f in files {
            args.push_str(&format!(
                " \"{}{}\"",
                f,
                "\\".repeat(f.len() - f.trim_end_matches('\\').len())
            ));
        }
        ensure!(args.encode_utf16().count() < 26000, "파일 개수 초과");
    }
    execute(
        &pin.target,
        &args,
        pin.working_directory.as_deref().unwrap_or(""),
    )
}
pub fn confirm(text: &str) -> bool {
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            wide(text).as_ptr(),
            wide("OrbitBar").as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST,
        ) == IDYES
    }
}
pub(crate) fn protected(p: &str) -> bool {
    matches!(
        stem(p).to_lowercase().as_str(),
        "explorer"
            | "orbitbar"
            | "applicationframehost"
            | "zebar"
            | "zebardesktop"
            | "shellexperiencehost"
            | "startmenuexperiencehost"
            | "searchhost"
            | "textinputhost"
            | "wininit"
            | "winlogon"
            | "csrss"
            | "lsass"
            | "services"
            | "smss"
            | "svchost"
            | "dwm"
            | "sihost"
    )
}
pub fn terminate(g: &Group, restart: bool) -> Result<()> {
    ensure!(
        !protected(&g.pin.target) && !g.windows.iter().any(|w| protected(&w.path)),
        "Windows 구성 요소 보호"
    );
    if !confirm(&format!(
        "{} 앱과 하위 프로세스를 모두 종료{}할까요?\n저장하지 않은 작업은 사라집니다.",
        g.pin.name,
        if restart { "한 뒤 다시 실행" } else { "" }
    )) {
        return Ok(());
    }
    let mut paths: HashSet<String> = g.windows.iter().map(|w| w.path.to_lowercase()).collect();
    if paths.is_empty() && stem(&g.pin.target).to_lowercase() == g.pin.process {
        paths.insert(g.pin.target.to_lowercase());
    }
    for id in shell::session_processes() {
        let p = path(id);
        if id != std::process::id()
            && !p.is_empty()
            && Path::new(&p).is_absolute()
            && paths.contains(&p.to_lowercase())
            && !protected(&p)
            && path(id) == p
        {
            let status = Command::new(sys("taskkill.exe"))
                .args(["/PID", &id.to_string(), "/T", "/F"])
                .creation_flags(0x08000000)
                .status()?;
            if !status.success() && !path(id).is_empty() {
                bail!("앱 종료 실패")
            }
        }
    }
    if restart {
        launch(&g.pin, &[])?
    }
    Ok(())
}
pub fn choose() -> Result<Vec<Pin>> {
    unsafe {
        let filter = wide("앱 또는 바로가기 (*.exe;*.lnk)\0*.exe;*.lnk\0");
        let mut file = vec![0u16; 32768];
        let mut f = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as _,
            lpstrFilter: filter.as_ptr(),
            lpstrFile: file.as_mut_ptr(),
            nMaxFile: file.len() as _,
            Flags: OFN_EXPLORER
                | OFN_ALLOWMULTISELECT
                | OFN_FILEMUSTEXIST
                | OFN_NODEREFERENCELINKS
                | OFN_NOCHANGEDIR,
            ..Default::default()
        };
        if GetOpenFileNameW(&mut f) == 0 {
            return Ok(vec![]);
        }
        let names: Vec<_> = file
            .split(|x| *x == 0)
            .take_while(|s| !s.is_empty())
            .map(decode)
            .collect();
        let mut pins = vec![];
        for p in if names.len() == 1 {
            names
        } else {
            names[1..]
                .iter()
                .map(|v| Path::new(&names[0]).join(v).to_string_lossy().into_owned())
                .collect()
        } {
            let mut pin = if p.to_lowercase().ends_with(".lnk") {
                shell::shortcut(&p)?
            } else {
                Pin {
                    target: p.clone(),
                    ..Default::default()
                }
            };
            pin.name = stem(&p);
            pin.process = stem(&pin.target).to_lowercase();
            pin.key = if pin.process.is_empty() {
                key(&format!("shortcut:{p}"))
            } else {
                key(&pin.process)
            };
            pins.push(pin);
        }
        Ok(pins)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dock_transparency_persists_without_resetting_taskbar() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dock-settings.json");
        crate::store::save(&path, &serde_json::json!({"hideTaskbar":true,"extra":23})).unwrap();
        let mut settings = Settings::load(dir.path());
        assert_eq!(settings.transparency, 60);
        settings.adjust_transparency(dir.path(), -5).unwrap();
        let mut saved = Settings::load(dir.path());
        assert_eq!(saved.transparency, 55);
        assert!(saved.hide_taskbar);
        saved.toggle_taskbar(dir.path()).unwrap();
        assert_eq!(Settings::load(dir.path()).transparency, 55);
        saved.adjust_transparency(dir.path(), 100).unwrap();
        assert_eq!(saved.transparency, MAX_TRANSPARENCY);
        saved.adjust_transparency(dir.path(), -100).unwrap();
        let data: serde_json::Value = crate::store::get(path).unwrap();
        assert_eq!(data["extra"], 23);
        assert_eq!(data["transparency"], MIN_TRANSPARENCY);
        assert_eq!(data["hideTaskbar"], false);
    }
    #[test]
    fn three_windows() {
        let mut g = Group::default();
        for id in [2, 3, 1] {
            g.windows.push(Window {
                id,
                active: id == 2,
                ..Default::default()
            })
        }
        assert_eq!(cycle(&g, None).id, 3);
        g.windows.reverse();
        assert_eq!(cycle(&g, None).id, 3);
        for w in &mut g.windows {
            w.active = false
        }
        assert_eq!(cycle(&g, Some(3)).id, 1);
    }
    #[test]
    fn grouping() {
        assert_eq!(key("SampleApp"), key("sampleapp"));
        assert_ne!(key("SampleApp"), key("OtherApp"));
        assert_eq!(key("SampleApp").len(), 32);
        assert!(protected("C:\\Windows\\explorer.exe"));
    }
    #[test]
    fn retry_only_until_another_selection() {
        use Step::*;
        assert_eq!(switch_step(15, 0, true, false, true), Wait);
        assert_eq!(switch_step(40, 0, true, false, true), Retry);
        assert_eq!(switch_step(60, 1, true, false, true), Wait);
        assert_eq!(switch_step(180, 1, true, true, false), Wait);
        assert_eq!(switch_step(200, 1, true, false, true), Retry);
        assert_eq!(switch_step(210, 1, false, false, true), Stop);
        assert_eq!(switch_step(210, 1, true, false, false), Stop);
        assert_eq!(switch_step(500, 2, true, false, true), Stop);
    }
    #[test]
    fn fullscreen() {
        let s = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        let mut frame = s;
        frame.left -= 8;
        assert!(covers(s, s, WS_CAPTION | WS_POPUP, s));
        assert!(!covers(s, s, WS_CAPTION | WS_POPUP, frame));
        assert!(!covers(s, s, WS_CAPTION, s));
        assert!(!intersects(
            s,
            RECT {
                left: -1920,
                top: 0,
                right: 0,
                bottom: 1080
            }
        ));
    }
}
