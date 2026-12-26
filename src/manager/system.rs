use crate::{decode, wide};
use anyhow::{ensure, Result};
use std::{
    collections::HashMap,
    io,
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS},
    System::{Com::CoTaskMemFree, Registry::*, RemoteDesktop::*, Services::*},
    UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup, SHGetKnownFolderPath},
};

pub unsafe fn string(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    String::from_utf16_lossy(windows::core::PCWSTR(p).as_wide())
}

pub unsafe fn sessions() -> HashMap<u32, String> {
    let mut result = HashMap::new();
    let mut list = null_mut();
    let mut count = 0;
    if WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut list, &mut count) != 0
        && !list.is_null()
    {
        for s in std::slice::from_raw_parts(list, count as usize) {
            if s.SessionId == 0 {
                continue;
            }
            let mut user = null_mut();
            let mut bytes = 0;
            if WTSQuerySessionInformationW(
                WTS_CURRENT_SERVER_HANDLE,
                s.SessionId,
                WTSUserName,
                &mut user,
                &mut bytes,
            ) != 0
                && !user.is_null()
            {
                let name = string(user);
                WTSFreeMemory(user.cast());
                if !name.is_empty() {
                    let state = if s.State == WTSActive {
                        "활성"
                    } else {
                        "연결 끊김"
                    };
                    result.insert(s.SessionId, format!("{name}  ·  {state}"));
                }
            }
        }
        WTSFreeMemory(list.cast());
    }
    result
}

#[derive(Clone)]
pub struct Service {
    pub name: String,
    pub label: String,
    pub pid: u32,
    pub state: u32,
    pub can_stop: bool,
}
impl Service {
    pub fn status(&self) -> &'static str {
        match self.state {
            SERVICE_RUNNING => "실행 중",
            SERVICE_STOPPED => "중지됨",
            SERVICE_START_PENDING => "시작 중",
            SERVICE_STOP_PENDING => "중지 중",
            SERVICE_PAUSED => "일시 중지",
            _ => "변경 중",
        }
    }
    pub fn action(&self) -> Option<&'static str> {
        match self.state {
            SERVICE_STOPPED => Some("시작"),
            SERVICE_RUNNING if self.can_stop => Some("중지"),
            _ => None,
        }
    }
}
struct Sc(SC_HANDLE);
impl Sc {
    fn new(h: SC_HANDLE) -> Result<Self> {
        if h.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self(h))
    }
}
impl Drop for Sc {
    fn drop(&mut self) {
        unsafe {
            CloseServiceHandle(self.0);
        }
    }
}
fn stoppable(s: &SERVICE_STATUS_PROCESS) -> bool {
    s.dwControlsAccepted & SERVICE_ACCEPT_STOP != 0
        && s.dwServiceFlags & SERVICE_RUNS_IN_SYSTEM_PROCESS == 0
}
pub unsafe fn services() -> Result<Vec<Service>> {
    let scm = Sc::new(OpenSCManagerW(null(), null(), SC_MANAGER_ENUMERATE_SERVICE))?;
    let mut buf = vec![0u64; 32768];
    let mut resume = 0;
    let mut result = vec![];
    loop {
        let (mut needed, mut count) = (0, 0);
        let ok = EnumServicesStatusExW(
            scm.0,
            SC_ENUM_PROCESS_INFO,
            SERVICE_WIN32,
            SERVICE_STATE_ALL,
            buf.as_mut_ptr().cast(),
            (buf.len() * 8) as u32,
            &mut needed,
            &mut count,
            &mut resume,
            null(),
        );
        if ok == 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(ERROR_MORE_DATA as i32) || count == 0 {
                return Err(e.into());
            }
        }
        ensure!(count as usize <= buf.len() * 8 / size_of::<ENUM_SERVICE_STATUS_PROCESSW>());
        for item in std::slice::from_raw_parts(
            buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
            count as usize,
        ) {
            let s = &item.ServiceStatusProcess;
            result.push(Service {
                name: string(item.lpServiceName),
                label: string(item.lpDisplayName),
                pid: s.dwProcessId,
                state: s.dwCurrentState,
                can_stop: stoppable(s),
            });
        }
        if ok != 0 {
            break;
        }
    }
    Ok(result)
}

pub fn change_service(s: &Service) -> Result<()> {
    ensure!(s.action().is_some(), "현재 상태에서 변경할 수 없습니다.");
    unsafe {
        let scm = Sc::new(OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT))?;
        let start = s.state == SERVICE_STOPPED;
        let handle = Sc::new(OpenServiceW(
            scm.0,
            wide(&s.name).as_ptr(),
            SERVICE_QUERY_STATUS | if start { SERVICE_START } else { SERVICE_STOP },
        ))?;
        let mut current = SERVICE_STATUS_PROCESS::default();
        let mut n = 0;
        if QueryServiceStatusEx(
            handle.0,
            SC_STATUS_PROCESS_INFO,
            (&mut current as *mut SERVICE_STATUS_PROCESS).cast(),
            size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut n,
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        ensure!(
            current.dwCurrentState == s.state
                && current.dwProcessId == s.pid
                && (start || stoppable(&current)),
            "서비스 상태가 변경되었습니다. 새로 고치세요."
        );
        let ok = if start {
            StartServiceW(handle.0, 0, null())
        } else {
            ControlService(
                handle.0,
                SERVICE_CONTROL_STOP,
                &mut SERVICE_STATUS::default(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }
}

pub struct Startup {
    pub name: String,
    pub scope: &'static str,
    pub source: &'static str,
    pub enabled: Option<bool>,
}
// Explorer owns these settings. Only read approval status and entry names.
// Editing is delegated to Windows Settings. Never read the command values.
unsafe fn approval(root: HKEY, group: &str, name: &str) -> Option<bool> {
    let sub = wide(&format!(
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{group}"
    ));
    let mut data = [0u8; 64];
    let mut n = data.len() as u32;
    let code = RegGetValueW(
        root,
        sub.as_ptr(),
        wide(name).as_ptr(),
        RRF_RT_REG_BINARY,
        null_mut(),
        data.as_mut_ptr().cast(),
        &mut n,
    );
    if code != 0 || n < 4 {
        return None;
    }
    match data[0] {
        2 | 6 => Some(true),
        3 | 7 => Some(false),
        _ => None,
    }
}
pub unsafe fn startup() -> Vec<Startup> {
    let mut result = vec![];
    for (root, scope, folder) in [
        (HKEY_CURRENT_USER, "현재 사용자", FOLDERID_Startup),
        (HKEY_LOCAL_MACHINE, "모든 사용자", FOLDERID_CommonStartup),
    ] {
        for (view, group, source) in [
            (KEY_WOW64_64KEY, "Run", "레지스트리"),
            (KEY_WOW64_32KEY, "Run32", "레지스트리 (32비트)"),
        ] {
            if root == HKEY_CURRENT_USER && view == KEY_WOW64_32KEY {
                continue;
            }
            let mut k = null_mut();
            if RegOpenKeyExW(
                root,
                wide(r"Software\Microsoft\Windows\CurrentVersion\Run").as_ptr(),
                0,
                KEY_QUERY_VALUE | view,
                &mut k,
            ) != 0
            {
                continue;
            }
            let mut buf = vec![0u16; 16384];
            for i in 0..4096 {
                let mut len = buf.len() as u32;
                let code = RegEnumValueW(
                    k,
                    i,
                    buf.as_mut_ptr(),
                    &mut len,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                );
                if code == ERROR_NO_MORE_ITEMS {
                    break;
                }
                if code == 0 && len > 0 {
                    let name = decode(&buf[..len as usize]);
                    result.push(Startup {
                        enabled: approval(root, group, &name),
                        name,
                        scope,
                        source,
                    });
                }
            }
            RegCloseKey(k);
        }
        let mut path = null_mut();
        if SHGetKnownFolderPath(&folder, 0, null_mut(), &mut path) >= 0 && !path.is_null() {
            let dir = string(path);
            CoTaskMemFree(path.cast());
            if let Ok(files) = std::fs::read_dir(dir) {
                for file in files
                    .flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                {
                    let name = file.file_name().to_string_lossy().into_owned();
                    if name.eq_ignore_ascii_case("desktop.ini") {
                        continue;
                    }
                    result.push(Startup {
                        enabled: approval(root, "StartupFolder", &name),
                        name,
                        scope,
                        source: "시작프로그램 폴더",
                    });
                }
            }
        }
    }
    result
}
