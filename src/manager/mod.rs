//! OrbitBar's task manager runs in its own process. Never replace Windows
//! shortcuts or modify the system's Task Manager configuration.
mod collect;
mod model;
mod system;
#[cfg(test)]
mod tests;
mod view;
mod window;

use crate::{dock, wide};
use anyhow::Result;
use std::{os::windows::process::CommandExt, process::Command, ptr::null};
use windows_sys::Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*};

pub const CLASS: &str = "OrbitBar.TaskManager.1";
pub const ARG: &str = "--task-manager";

fn existing() -> Option<dock::Window> {
    unsafe {
        let h = FindWindowW(wide(CLASS).as_ptr(), null());
        if h.is_null() {
            return None;
        }
        let pid = dock::pid(h);
        let path = dock::path(pid);
        if path.is_empty() || !path.eq_ignore_ascii_case(&dock::path(std::process::id())) {
            return None;
        }
        Some(dock::Window {
            id: h as isize,
            pid,
            path,
            ..Default::default()
        })
    }
}
pub fn launch() -> Result<Option<dock::Switch>> {
    if let Some(w) = existing() {
        return dock::window(&w, false, false);
    }
    Command::new(std::env::current_exe()?)
        .arg(ARG)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    Ok(None)
}
pub unsafe fn close() {
    if let Some(w) = existing() {
        PostMessageW(w.id as HWND, WM_CLOSE, 0, 0);
    }
}
pub fn run() -> Result<()> {
    unsafe {
        let lock = CreateMutexW(null(), 0, wide(r"Local\OrbitBar.TaskManager.1").as_ptr());
        if lock.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let result = if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Some(w) = existing() {
                let _ = dock::window(&w, false, false);
            }
            Ok(())
        } else {
            crate::shell::init();
            window::run()
        };
        CloseHandle(lock);
        result
    }
}
