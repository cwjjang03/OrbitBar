//! Process snapshots are kept in memory only. Never use a PID alone as a stable key.
use super::system;
use crate::{decode, dock, metrics, wide};
use anyhow::{ensure, Context, Result};
use std::{
    collections::HashMap,
    io,
    mem::size_of,
    ptr::{null, null_mut},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    NetworkManagement::IpHelper::*,
    System::{
        Diagnostics::ToolHelp::*, Performance::*, ProcessStatus::*, RemoteDesktop::*, Threading::*,
    },
    UI::WindowsAndMessaging::*,
};

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
pub struct Id {
    pub pid: u32,
    pub birth: u64,
}

#[derive(Default, Clone)]
pub struct Process {
    pub id: Id,
    pub name: String,
    pub path: String,
    pub parent: u32,
    pub session: u32,
    pub threads: u32,
    pub handles: Option<u32>,
    pub priority: u32,
    pub window: isize,
    pub hung: bool,
    pub cpu: Option<f64>,
    pub time: u64,
    pub memory: Option<u64>,
    pub io: Option<f64>,
    pub gpu: Option<f64>,
    pub tcp: Option<u32>,
    pub critical: bool,
}
impl Process {
    pub fn mutable(&self) -> bool {
        self.id.pid > 4
            && self.id.pid != std::process::id()
            && self.id.birth != 0
            && self.session != 0
            && !self.path.is_empty()
            && !self.critical
            && !dock::protected(&self.path)
    }
    pub fn state(&self) -> &'static str {
        if self.hung {
            "응답 없음"
        } else if self.window != 0 {
            "앱"
        } else if self.session == 0 {
            "시스템"
        } else {
            "백그라운드"
        }
    }
}

#[derive(Default, Clone)]
pub struct Record {
    pub key: String,
    pub name: String,
    pub cpu: u64,
    pub read: Option<u64>,
    pub written: Option<u64>,
    pub peak: Option<u64>,
    pub running: usize,
}

#[derive(Default, Clone)]
pub struct Stats {
    // CPU %, physical memory %, physical disk bytes/s, network bytes/s, GPU %.
    pub values: [Option<f64>; 5],
    pub physical: u64,
    pub free: u64,
    pub committed: u64,
    pub commit_limit: u64,
    pub down: f64,
    pub up: f64,
    pub read: Option<f64>,
    pub write: Option<f64>,
    pub threads: u32,
    pub handles: u32,
    pub cores: u32,
    pub uptime: u64,
}

#[derive(Default)]
pub struct Snapshot {
    pub stats: Stats,
    pub processes: Vec<Process>,
    pub history: Vec<Record>,
    pub sessions: HashMap<u32, String>,
    pub services: Vec<system::Service>,
    pub startup: Vec<system::Startup>,
    pub warning: String,
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn open(pid: u32, rights: u32) -> Result<Handle> {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | rights, 0, pid) };
    if h.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    Ok(Handle(h))
}
fn ticks(v: FILETIME) -> u64 {
    (v.dwHighDateTime as u64) << 32 | v.dwLowDateTime as u64
}
unsafe fn times(h: HANDLE) -> Option<(u64, u64)> {
    let [mut b, mut e, mut k, mut u] = [FILETIME::default(); 4];
    (GetProcessTimes(h, &mut b, &mut e, &mut k, &mut u) != 0)
        .then(|| (ticks(b), ticks(k) + ticks(u)))
}
unsafe fn critical(h: HANDLE) -> bool {
    let mut result = 1;
    IsProcessCritical(h, &mut result) == 0 || result != 0
}
unsafe fn path(h: HANDLE) -> String {
    let mut data = [0u16; 2048];
    let mut len = data.len() as u32;
    if QueryFullProcessImageNameW(h, 0, data.as_mut_ptr(), &mut len) == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&data[..len as usize])
}
pub fn change(p: &Process, priority: Option<u32>) -> Result<()> {
    ensure!(p.mutable(), "보호 중이거나 접근할 수 없는 프로세스입니다.");
    ensure!(
        priority.is_none_or(|v| PRIORITIES.iter().any(|(n, _)| *n == v)),
        "지원하지 않는 우선순위입니다."
    );
    let h = open(
        p.id.pid,
        if priority.is_some() {
            PROCESS_SET_INFORMATION
        } else {
            PROCESS_TERMINATE
        },
    )?;
    unsafe {
        // Keep the validated handle through the operation to prevent PID reuse.
        ensure!(
            times(h.0).map(|v| v.0) == Some(p.id.birth) && path(h.0).eq_ignore_ascii_case(&p.path),
            "선택한 프로세스가 바뀌었습니다. 목록을 새로 고치세요."
        );
        ensure!(
            !critical(h.0),
            "Windows 필수 프로세스는 변경할 수 없습니다."
        );
        let done = if let Some(class) = priority {
            SetPriorityClass(h.0, class)
        } else {
            TerminateProcess(h.0, 1)
        };
        if done == 0 {
            return Err(io::Error::last_os_error().into());
        }
    }
    Ok(())
}
pub const PRIORITIES: [(u32, &str); 5] = [
    (IDLE_PRIORITY_CLASS, "낮음"),
    (BELOW_NORMAL_PRIORITY_CLASS, "낮은 우선순위"),
    (NORMAL_PRIORITY_CLASS, "보통"),
    (ABOVE_NORMAL_PRIORITY_CLASS, "높은 우선순위"),
    (HIGH_PRIORITY_CLASS, "높음"),
];
pub fn priority_label(n: u32) -> &'static str {
    if n == REALTIME_PRIORITY_CLASS {
        return "실시간";
    }
    PRIORITIES.iter().find(|x| x.0 == n).map_or("—", |x| x.1)
}
pub fn bring_forward(p: &Process) -> Result<Option<dock::Switch>> {
    let h = open(p.id.pid, 0)?;
    unsafe {
        ensure!(
            p.window != 0 && times(h.0).map(|t| t.0) == Some(p.id.birth),
            "창이 닫혔습니다."
        );
        dock::window(
            &dock::Window {
                id: p.window,
                pid: p.id.pid,
                path: p.path.clone(),
                ..Default::default()
            },
            false,
            false,
        )
    }
}

#[derive(Default)]
struct DiskGpu {
    query: PDH_HQUERY,
    read: PDH_HCOUNTER,
    write: PDH_HCOUNTER,
    gpu: PDH_HCOUNTER,
}
impl Drop for DiskGpu {
    fn drop(&mut self) {
        if !self.query.is_null() {
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}
impl DiskGpu {
    unsafe fn new() -> Self {
        let mut s = Self::default();
        if PdhOpenQueryW(null(), 0, &mut s.query) == 0 {
            for (path, h) in [
                (r"\PhysicalDisk(_Total)\Disk Read Bytes/sec", &mut s.read),
                (r"\PhysicalDisk(_Total)\Disk Write Bytes/sec", &mut s.write),
                (r"\GPU Engine(*)\Utilization Percentage", &mut s.gpu),
            ] {
                if PdhAddEnglishCounterW(s.query, wide(path).as_ptr(), 0, h) != 0 {
                    *h = null_mut()
                }
            }
            PdhCollectQueryData(s.query);
        }
        s
    }
    unsafe fn scalar(h: PDH_HCOUNTER) -> Option<f64> {
        let mut v = PDH_FMT_COUNTERVALUE::default();
        if h.is_null()
            || PdhGetFormattedCounterValue(h, PDH_FMT_DOUBLE, null_mut(), &mut v) != 0
            || v.CStatus > 1
        {
            return None;
        }
        Some(v.Anonymous.doubleValue.max(0.))
    }
    unsafe fn read(&self, stats: &mut Stats) -> HashMap<u32, f64> {
        let mut usage = HashMap::<u32, f64>::new();
        if self.query.is_null() || PdhCollectQueryData(self.query) != 0 {
            return usage;
        }
        stats.read = Self::scalar(self.read);
        stats.write = Self::scalar(self.write);
        stats.values[2] = stats.read.zip(stats.write).map(|(r, w)| r + w);
        if self.gpu.is_null() {
            return usage;
        }
        let (mut bytes, mut count) = (0, 0);
        if PdhGetFormattedCounterArrayW(
            self.gpu,
            PDH_FMT_DOUBLE,
            &mut bytes,
            &mut count,
            null_mut(),
        ) != PDH_MORE_DATA
            || bytes > 32_000_000
        {
            return usage;
        }
        let mut buf = vec![0u64; (bytes as usize).div_ceil(8)];
        let ptr = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        if PdhGetFormattedCounterArrayW(self.gpu, PDH_FMT_DOUBLE, &mut bytes, &mut count, ptr) != 0
            || count as usize > buf.len() * 8 / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()
        {
            return usage;
        }
        let mut engines = HashMap::<String, f64>::new();
        for item in std::slice::from_raw_parts(ptr, count as usize) {
            if item.FmtValue.CStatus > 1 || item.szName.is_null() {
                continue;
            }
            let name = system::string(item.szName);
            let Some((pid, engine)) = name.strip_prefix("pid_").and_then(|n| n.split_once('_'))
            else {
                continue;
            };
            let Ok(pid) = pid.parse() else { continue };
            let val = item.FmtValue.Anonymous.doubleValue.clamp(0., 100.);
            *engines.entry(engine.to_owned()).or_default() += val;
            let peak = usage.entry(pid).or_default();
            *peak = peak.max(val);
        }
        stats.values[4] = engines.into_values().reduce(f64::max).map(|v| v.min(100.));
        usage
    }
}

// Count established sockets only. No addresses, command lines or credentials
// are copied to the model or logged.
unsafe fn connections() -> Option<HashMap<u32, u32>> {
    let mut counts = HashMap::new();
    for family in [2, 23] {
        let mut bytes = 0;
        if GetExtendedTcpTable(
            null_mut(),
            &mut bytes,
            0,
            family,
            TCP_TABLE_OWNER_PID_ALL,
            0,
        ) != ERROR_INSUFFICIENT_BUFFER
            || bytes > 32_000_000
        {
            return None;
        }
        let mut buf = vec![0u32; (bytes as usize).div_ceil(4) + 1024];
        bytes = (buf.len() * 4) as u32;
        if GetExtendedTcpTable(
            buf.as_mut_ptr().cast(),
            &mut bytes,
            0,
            family,
            TCP_TABLE_OWNER_PID_ALL,
            0,
        ) != 0
        {
            return None;
        }
        let size = (if family == 2 {
            size_of::<MIB_TCPROW_OWNER_PID>()
        } else {
            size_of::<MIB_TCP6ROW_OWNER_PID>()
        }) / 4;
        for row in buf[1..].chunks_exact(size).take(buf[0] as usize) {
            let state = if family == 2 { row[0] } else { row[size - 2] };
            if state == MIB_TCP_STATE_ESTAB as u32 {
                *counts.entry(row[size - 1]).or_default() += 1
            }
        }
    }
    Some(counts)
}

#[derive(Clone, Copy, Default)]
struct Reading {
    cpu: u64,
    io: Option<(u64, u64)>,
}
fn delta(prev: Reading, next: Reading, elapsed: f64, cores: u32) -> (f64, Option<(u64, u64)>) {
    let pct = next.cpu.saturating_sub(prev.cpu) as f64
        / (elapsed.max(0.001) * 100_000. * cores.max(1) as f64);
    let io = next
        .io
        .zip(prev.io)
        .map(|((r, w), (r0, w0))| (r.saturating_sub(r0), w.saturating_sub(w0)));
    (pct.min(100.), io)
}

pub struct Sampler {
    last: Instant,
    base: [u64; 4],
    counters: DiskGpu,
    prev: HashMap<Id, Reading>,
    history: HashMap<String, Record>,
}
impl Sampler {
    pub fn new() -> Self {
        let counters = unsafe { DiskGpu::new() };
        Self {
            counters,
            base: metrics::raw(),
            last: Instant::now(),
            prev: HashMap::new(),
            history: HashMap::new(),
        }
    }
    pub fn sample(&mut self, services: bool, startup: bool) -> Result<Snapshot> {
        let mut snap = Snapshot::default();
        let stats = &mut snap.stats;
        let a = metrics::raw();
        let elapsed = self.last.elapsed().as_secs_f64().max(0.001);
        self.last = Instant::now();
        let diff = |i: usize| a[i].saturating_sub(self.base[i]) as f64;
        if diff(1) > 0. {
            stats.values[0] = Some((100. * (1. - diff(0) / diff(1))).clamp(0., 100.))
        }
        stats.down = diff(2) / elapsed;
        stats.up = diff(3) / elapsed;
        stats.values[3] = Some(stats.down + stats.up);
        self.base = a;
        let mut current = HashMap::new();
        for entry in self.history.values_mut() {
            entry.running = 0
        }
        unsafe {
            stats.cores = GetActiveProcessorCount(ALL_PROCESSOR_GROUPS).max(1);
            stats.uptime = windows_sys::Win32::System::SystemInformation::GetTickCount64() / 1000;
            let mut perf = PERFORMANCE_INFORMATION::default();
            if K32GetPerformanceInfo(&mut perf, size_of::<PERFORMANCE_INFORMATION>() as u32) != 0 {
                stats.physical = (perf.PhysicalTotal * perf.PageSize) as u64;
                stats.free = (perf.PhysicalAvailable * perf.PageSize) as u64;
                stats.committed = (perf.CommitTotal * perf.PageSize) as u64;
                stats.commit_limit = (perf.CommitLimit * perf.PageSize) as u64;
                stats.threads = perf.ThreadCount;
                stats.handles = perf.HandleCount;
                if stats.physical > 0 {
                    stats.values[1] = Some(100. * (1. - stats.free as f64 / stats.physical as f64))
                }
            }
            let gpu = self.counters.read(stats);
            if stats.values[4].is_none() {
                stats.values[4] = crate::store::get::<metrics::Metrics>(
                    crate::store::home().join("metrics.json"),
                )
                .and_then(|m| m.samples.last()?.val(2))
                .map(f64::from);
            }
            let tcp = connections();
            let mut windows = HashMap::new();
            for h in dock::windows() {
                if IsWindowVisible(h) != 0
                    && GetWindow(h, GW_OWNER).is_null()
                    && GetWindowLongW(h, GWL_EXSTYLE) as u32 & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)
                        == 0
                    && GetWindowTextLengthW(h) > 0
                {
                    windows.entry(dock::pid(h)).or_insert(h as isize);
                }
            }
            let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            ensure!(
                raw != INVALID_HANDLE_VALUE,
                "프로세스 목록을 읽지 못했습니다."
            );
            let list = Handle(raw);
            let mut item = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut ok = Process32FirstW(list.0, &mut item);
            while ok != 0 {
                let pid = item.th32ProcessID;
                let window = windows.get(&pid).copied().unwrap_or(0);
                let mut p = Process {
                    id: Id { pid, birth: 0 },
                    name: decode(&item.szExeFile),
                    parent: item.th32ParentProcessID,
                    threads: item.cntThreads,
                    window,
                    hung: window != 0 && IsHungAppWindow(window as HWND) != 0,
                    gpu: gpu.get(&pid).copied(),
                    tcp: tcp.as_ref().map(|m| m.get(&pid).copied().unwrap_or(0)),
                    ..Default::default()
                };
                ProcessIdToSessionId(pid, &mut p.session);
                if let Ok(h) = open(pid, 0) {
                    p.path = path(h.0);
                    p.critical = critical(h.0);
                    p.priority = GetPriorityClass(h.0);
                    let mut count = 0;
                    if GetProcessHandleCount(h.0, &mut count) != 0 {
                        p.handles = Some(count)
                    }
                    let mut mem = PROCESS_MEMORY_COUNTERS::default();
                    if K32GetProcessMemoryInfo(
                        h.0,
                        &mut mem,
                        size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                    ) != 0
                    {
                        p.memory = Some(mem.WorkingSetSize as u64)
                    }
                    if let Some((birth, cpu)) = times(h.0) {
                        p.id.birth = birth;
                        p.time = cpu;
                        let mut io = IO_COUNTERS::default();
                        let reading = Reading {
                            cpu,
                            io: (GetProcessIoCounters(h.0, &mut io) != 0)
                                .then_some((io.ReadTransferCount, io.WriteTransferCount)),
                        };
                        let key = if p.path.is_empty() { &p.name } else { &p.path };
                        let record =
                            self.history
                                .entry(key.to_lowercase())
                                .or_insert_with(|| Record {
                                    key: key.to_lowercase(),
                                    name: p.name.clone(),
                                    ..Default::default()
                                });
                        record.running += 1;
                        record.peak = record.peak.max(p.memory);
                        if let Some(&old) = self.prev.get(&p.id) {
                            let (pct, io) = delta(old, reading, elapsed, stats.cores);
                            p.cpu = Some(pct);
                            record.cpu += cpu.saturating_sub(old.cpu);
                            if let Some((r, w)) = io {
                                p.io = Some((r + w) as f64 / elapsed);
                                *record.read.get_or_insert(0) += r;
                                *record.written.get_or_insert(0) += w;
                            }
                        }
                        current.insert(p.id, reading);
                    }
                }
                if pid != 0 {
                    snap.processes.push(p)
                }
                ok = Process32NextW(list.0, &mut item);
            }
            snap.sessions = system::sessions();
            if services {
                match system::services() {
                    Ok(list) => snap.services = list,
                    Err(e) => snap.warning = e.to_string(),
                }
            }
            if startup {
                snap.startup = system::startup();
            }
        }
        self.prev = current;
        snap.history = self.history.values().cloned().collect();
        snap.processes
            .first()
            .context("프로세스 목록이 비어 있습니다.")?;
        Ok(snap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counters_are_normalized() {
        let a = Reading {
            cpu: 500,
            io: Some((9, 8)),
        };
        let b = Reading {
            cpu: 10_000_500,
            io: Some((10, 4)),
        };
        assert_eq!(delta(a, b, 1., 4), (25., Some((1, 0))));
        assert_eq!(delta(b, a, 1., 4).0, 0.);
    }
}

#[cfg(test)]
mod live {
    use super::*;
    // Only touch a child created by this test. Never log any process names or
    // application paths from the local desktop.
    #[test]
    #[ignore = "Native performance counters and a temporary child process"]
    fn task_manager_probe() {
        if std::env::var_os("ORBIT_MANAGER_TEST_CHILD").is_some() {
            std::thread::sleep(std::time::Duration::from_secs(15));
            return;
        }
        use std::{
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        let mut sampler = Sampler::new();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["task_manager_probe", "--ignored"])
            .env("ORBIT_MANAGER_TEST_CHILD", "1")
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let result = (|| -> Result<()> {
            sampler.sample(false, false)?;
            std::thread::sleep(std::time::Duration::from_millis(1100));
            let start = Instant::now();
            let s = sampler.sample(true, true)?;
            println!("collection {:?}, processes={}, readable={}, RAM={}, sessions={}, services={}, startup={}, counters={:?}",
                start.elapsed(),s.processes.len(),s.processes.iter().filter(|p|p.cpu.is_some()).count(),
                s.processes.iter().filter(|p|p.memory.is_some()).count(),s.sessions.len(),s.services.len(),s.startup.len(),s.stats.values);
            ensure!(!s.services.is_empty() && s.stats.values[0].is_some() && s.stats.physical > 0);
            let target = s
                .processes
                .iter()
                .find(|p| p.id.pid == child.id())
                .context("test child missing")?;
            ensure!(target.mutable() && target.memory.is_some() && target.cpu.is_some());
            let mut stale = target.clone();
            stale.id.birth += 1;
            ensure!(change(&stale, None).is_err() && child.try_wait()?.is_none());
            change(target, Some(BELOW_NORMAL_PRIORITY_CLASS))?;
            ensure!(
                unsafe { GetPriorityClass(open(child.id(), 0)?.0) } == BELOW_NORMAL_PRIORITY_CLASS
            );
            change(target, None)?;
            child.wait()?;
            ensure!(change(target, None).is_err());
            Ok(())
        })();
        let _ = child.kill();
        let _ = child.wait();
        result.unwrap();
    }
}
