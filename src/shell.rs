use crate::{
    decode,
    dock::{self, Group, Pin},
    wide,
};
use anyhow::{ensure, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    ptr,
};
use windows::{
    core::{IUnknown, IUnknown_Vtbl, Interface, GUID, HRESULT, PCWSTR, PWSTR},
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::{BOOL, HWND},
        Media::Audio::{Endpoints::IAudioEndpointVolume, *},
        System::Com::*,
        UI::Shell::{Common::IObjectArray, PropertiesSystem::*, *},
    },
};
use windows_sys::Win32::System::{Diagnostics::ToolHelp::*, RemoteDesktop::ProcessIdToSessionId};

pub fn session_processes() -> Vec<u32> {
    unsafe {
        let mut v = vec![];
        let mut current = 0;
        if ProcessIdToSessionId(std::process::id(), &mut current) == 0 {
            return v;
        }
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return v;
        }
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as _,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snapshot, &mut e);
        while ok != 0 {
            let mut id = 0;
            if ProcessIdToSessionId(e.th32ProcessID, &mut id) != 0 && id == current {
                v.push(e.th32ProcessID)
            }
            ok = Process32NextW(snapshot, &mut e);
        }
        windows_sys::Win32::Foundation::CloseHandle(snapshot);
        v
    }
}
pub fn init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}
pub fn launcher() -> Option<IAppVisibility> {
    unsafe { CoCreateInstance(&AppVisibility, None, CLSCTX_ALL).ok() }
}
#[derive(Clone, Default, PartialEq)]
pub struct Audio {
    pub name: String,
    pub volume: i32,
    pub muted: bool,
}
pub fn audio(set: Option<i32>, toggle: bool) -> Result<Audio> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = e.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
        if let Some(v) = set {
            endpoint.SetMasterVolumeLevelScalar(v.clamp(0, 100) as f32 / 100., ptr::null())?
        }
        if toggle {
            endpoint.SetMute(!endpoint.GetMute()?.as_bool(), ptr::null())?
        }
        let name = device
            .OpenPropertyStore(STGM_READ)
            .and_then(|p| p.GetValue(&PKEY_Device_FriendlyName))
            .map(|v| v.to_string())
            .unwrap_or("기본 출력".into());
        Ok(Audio {
            name,
            volume: (endpoint.GetMasterVolumeLevelScalar()? * 100.).round() as i32,
            muted: endpoint.GetMute()?.as_bool(),
        })
    }
}
pub fn package_files(id: &str, files: &[String]) -> Result<()> {
    unsafe {
        ensure!(id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-!".contains(c)));
        let mut items = vec![];
        let r = (|| -> Result<()> {
            for f in files {
                let mut p = ptr::null_mut();
                SHParseDisplayName(PCWSTR(wide(f).as_ptr()), None, &mut p, 0, None)?;
                items.push(p.cast_const());
            }
            let a = SHCreateShellItemArrayFromIDLists(&items)?;
            let mgr: IApplicationActivationManager =
                CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_ALL)?;
            mgr.ActivateForFile(PCWSTR(wide(id).as_ptr()), &a, windows::core::w!("open"))?;
            Ok(())
        })();
        for p in items {
            CoTaskMemFree(Some(p.cast()))
        }
        r
    }
}
const APP: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};
const TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
    pid: 2,
};
unsafe fn property(
    store: windows::core::Result<IPropertyStore>,
    k: &PROPERTYKEY,
) -> Option<String> {
    store
        .ok()?
        .GetValue(k)
        .ok()
        .map(|s| s.to_string())
        .filter(|x| !x.is_empty())
}
pub fn window_id(h: windows_sys::Win32::Foundation::HWND) -> Option<String> {
    unsafe { property(SHGetPropertyStoreForWindow(HWND(h)), &APP) }
}
unsafe fn string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0.cast()));
    s
}

#[windows_core::interface("de25675a-72de-44b4-9373-05170450c140")]
unsafe trait Resolver: IUnknown {
    unsafe fn get_app_id_for_shortcut(
        &self,
        item: *mut std::ffi::c_void,
        out: *mut PWSTR,
    ) -> HRESULT;
}
#[windows_core::interface("e9c5ef8d-fd41-4f72-ba87-eb03bad5817c")]
unsafe trait Automatic: IUnknown {
    unsafe fn initialize(&self, app: PCWSTR, process: PCWSTR, file: PCWSTR) -> HRESULT;
    unsafe fn has_list(&self, exists: *mut BOOL) -> HRESULT;
    unsafe fn get_list(
        &self,
        kind: i32,
        count: u32,
        flags: i32,
        iid: *const GUID,
        out: *mut *mut std::ffi::c_void,
    ) -> HRESULT;
}
unsafe fn appid(g: &Group) -> Option<String> {
    if let Some(id) = &g.pin.app_id {
        return Some(id.clone());
    }
    for w in &g.windows {
        if let Some(s) = window_id(w.id as _) {
            return Some(s);
        }
    }
    for p in g.pin.shortcut.iter().chain([&g.pin.target]) {
        let s = wide(p);
        let name = PCWSTR(s.as_ptr());
        if let Some(id) = property(
            SHGetPropertyStoreFromParsingName(name, None, GPS_DEFAULT),
            &APP,
        ) {
            return Some(id);
        }
        if p.to_lowercase().ends_with(".lnk") {
            let r: windows::core::Result<Resolver> = CoCreateInstance(
                &GUID::from_u128(0x660b90c8_73a9_4b58_8cae_355b7f55341b),
                None,
                CLSCTX_ALL,
            );
            let item: windows::core::Result<IShellItem> = SHCreateItemFromParsingName(name, None);
            if let (Ok(r), Ok(item)) = (r, item) {
                let mut v = PWSTR::null();
                if r.get_app_id_for_shortcut(item.as_raw(), &mut v).is_ok() {
                    let s = string(v);
                    if !s.is_empty() {
                        return Some(s);
                    }
                }
            }
        }
    }
    Some(if g.pin.process == "explorer" {
        "Microsoft.Windows.Explorer".into()
    } else {
        g.pin.target.clone()
    })
}
#[derive(Clone, Default)]
pub struct Jump {
    pub label: String,
    pub category: String,
    path: String,
    args: String,
    dir: String,
}
impl Jump {
    pub fn open(&self) -> Result<()> {
        dock::execute(&self.path, &self.args, &self.dir)
    }
}
unsafe fn link_details(link: &IShellLinkW) -> Jump {
    let mut b = vec![0u16; 32768];
    let mut item = Jump::default();
    if link.GetPath(&mut b, ptr::null_mut(), 4).is_ok() {
        item.path = decode(&b)
    }
    if item.path.is_empty() {
        if let Ok(p) = SHGetIDListFromObject(link) {
            if let Ok(v) = SHGetNameFromIDList(p, SIGDN_DESKTOPABSOLUTEPARSING) {
                item.path = string(v)
            }
            CoTaskMemFree(Some(p.cast()));
        }
    }
    b.fill(0);
    if link.GetArguments(&mut b).is_ok() {
        item.args = decode(&b)
    }
    b.fill(0);
    if link.GetWorkingDirectory(&mut b).is_ok() {
        item.dir = decode(&b)
    }
    b.fill(0);
    item.label = property(link.cast(), &TITLE).unwrap_or_else(|| {
        let _ = link.GetDescription(&mut b);
        decode(&b)
    });
    if item.label.starts_with('@') {
        b.fill(0);
        if SHLoadIndirectString(PCWSTR(wide(&item.label).as_ptr()), &mut b, None).is_ok() {
            item.label = decode(&b)
        }
    }
    item
}
pub fn shortcut(p: &str) -> Result<Pin> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?
            .Load(PCWSTR(wide(p).as_ptr()), STGM_READ)?;
        let info = link_details(&link);
        let app_id = property(link.cast(), &APP);
        Ok(Pin {
            shortcut: Some(p.into()),
            target: info.path,
            working_directory: Some(info.dir),
            arguments: Some(info.args),
            app_id,
            ..Default::default()
        })
    }
}
unsafe fn push(list: &mut Vec<Jump>, o: IUnknown, category: &str) {
    let mut item = if let Ok(link) = o.cast::<IShellLinkW>() {
        link_details(&link)
    } else if let Ok(item) = o.cast::<IShellItem>() {
        Jump {
            path: item
                .GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)
                .map(|v| string(v))
                .unwrap_or_default(),
            label: item
                .GetDisplayName(SIGDN_NORMALDISPLAY)
                .map(|v| string(v))
                .unwrap_or_default(),
            ..Default::default()
        }
    } else {
        return;
    };
    if item.path.is_empty()
        || list.len() >= 64
        || list
            .iter()
            .any(|v| v.path == item.path && v.args == item.args)
    {
        return;
    }
    item.category = category.into();
    if item.label.is_empty() {
        item.label = Path::new(&item.path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
    list.push(item)
}
unsafe fn array(list: &mut Vec<Jump>, a: IObjectArray, category: &str) {
    for i in 0..a.GetCount().unwrap_or(0).min(16) {
        if let Ok(o) = a.GetAt(i) {
            push(list, o, category)
        }
    }
}
// AppSwitcherBar custom destination layout. See assets/JumpList-LICENSE.txt.
fn hash(id: &str) -> String {
    let mut crc = u64::MAX;
    for b in id.to_uppercase().encode_utf16().flat_map(u16::to_le_bytes) {
        crc ^= b as u64;
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 != 0 { 0x92C64265D32139A4 } else { 0 }
        }
    }
    format!("{crc:x}")
}
unsafe fn custom(data: &[u8]) -> Result<Vec<Jump>> {
    let s = SHCreateMemStream(Some(data)).ok_or_else(|| anyhow::anyhow!("stream"))?;
    let read = |b: &mut [u8]| -> Result<()> {
        let mut n = 0;
        s.Read(b.as_mut_ptr().cast(), b.len() as _, Some(&mut n))
            .ok()?;
        ensure!(n as usize == b.len());
        Ok(())
    };
    let next = || -> Result<u32> {
        let mut b = [0; 4];
        read(&mut b)?;
        Ok(u32::from_le_bytes(b))
    };
    ensure!(next()? == 2);
    let count = next()?;
    next()?;
    ensure!(count <= 16);
    let mut out = vec![];
    let mut total = 0;
    for _ in 0..count {
        let name = match next()? {
            0 => {
                let mut len = [0; 2];
                read(&mut len)?;
                let n = u16::from_le_bytes(len) as usize;
                ensure!(n <= 256);
                let mut b = vec![0; 2 * n];
                read(&mut b)?;
                decode(
                    &b.chunks_exact(2)
                        .map(|x| u16::from_le_bytes([x[0], x[1]]))
                        .collect::<Vec<_>>(),
                )
            }
            1 => {
                next()?;
                ensure!(next()? == 0xbabffbab);
                continue;
            }
            2 => "앱 작업".into(),
            _ => anyhow::bail!("category"),
        };
        let n = next()?;
        ensure!(n <= 128);
        total += n;
        ensure!(total <= 128);
        for i in 0..n {
            let mut guid = [0; 16];
            read(&mut guid)?;
            ensure!(guid == [1, 20, 2, 0, 0, 0, 0, 0, 192, 0, 0, 0, 0, 0, 0, 70]);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.cast::<IPersistStream>()?.Load(&s)?;
            if i < 16 {
                push(&mut out, link.cast()?, &name);
            }
        }
        ensure!(next()? == 0xbabffbab);
    }
    Ok(out)
}
pub fn jumps(g: &Group) -> Vec<Jump> {
    unsafe {
        init();
        let mut v = vec![];
        let Some(id) = appid(g) else { return v };
        let b = wide(&id);
        let app = PCWSTR(b.as_ptr());
        let a: windows::core::Result<Automatic> = CoCreateInstance(
            &GUID::from_u128(0xf0ae1542_f497_484b_a175_a20db09144ba),
            None,
            CLSCTX_ALL,
        );
        if let Ok(a) = a {
            let mut has = BOOL(0);
            let mut p = ptr::null_mut();
            if a.initialize(app, PCWSTR::null(), PCWSTR::null()).is_ok()
                && a.has_list(&mut has).is_ok()
                && has.as_bool()
                && a.get_list(0, 16, 0, &IObjectArray::IID, &mut p).is_ok()
                && !p.is_null()
            {
                array(&mut v, IObjectArray::from_raw(p), "고정된 항목");
            }
        }
        let docs: windows::core::Result<IApplicationDocumentLists> =
            CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_ALL);
        if let Ok(d) = docs {
            if d.SetAppID(app).is_ok() {
                for (ty, name) in [
                    (ADLT_RECENT, "최근 항목"),
                    (ADLT_FREQUENT, "자주 사용하는 항목"),
                ] {
                    if let Ok(a) = d.GetList(ty, 16) {
                        array(&mut v, a, name)
                    }
                }
            }
        }
        let p = PathBuf::from(std::env::var_os("APPDATA").unwrap())
            .join("Microsoft/Windows/Recent/CustomDestinations")
            .join(format!("{}.customDestinations-ms", hash(&id)));
        if p.metadata()
            .is_ok_and(|m| (12..=2097152).contains(&m.len()))
        {
            if let Ok(data) = fs::read(p) {
                if let Ok(items) = custom(&data) {
                    for j in items {
                        if v.len() < 64 && !v.iter().any(|i| i.path == j.path && i.args == j.args) {
                            v.push(j)
                        }
                    }
                }
            }
        }
        v
    }
}

pub fn announce(h: windows_sys::Win32::Foundation::HWND, text: &str) {
    use windows::{core::BSTR, Win32::UI::Accessibility::*};
    unsafe {
        if UiaClientsAreListening().as_bool() {
            if let Ok(p) = UiaHostProviderFromHwnd(HWND(h)) {
                let _ = UiaRaiseNotificationEvent(
                    &p,
                    NotificationKind_Other,
                    NotificationProcessing_ImportantMostRecent,
                    &BSTR::from(text),
                    &BSTR::from("OrbitBar.metrics"),
                );
            }
        }
    }
}
