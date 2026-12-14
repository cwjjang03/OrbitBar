use crate::{decode, now, store::*};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs,
    io::Write,
    net::Ipv4Addr,
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::INVALID_HANDLE_VALUE, NetworkManagement::IpHelper::*};

pub const TARGET: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);
const TARGET_ADDR: u32 = u32::from_ne_bytes(TARGET.octets());
const TARGET_ID: &str = "cloudflare";

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Incident {
    pub id: String,
    kind: String,
    target: Option<String>,
    pub label: String,
    pub at: i64,
    last_at: i64,
    pub ended_at: Option<i64>,
    pub duration_ms: Option<i64>,
    pub outcome: String,
    pub failures: u64,
    pub revision: u64,
}
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
pub struct Route {
    pub name: String,
    next_hop: u32,
    pub wifi: bool,
    index: u32,
}
fn route() -> Route {
    unsafe {
        let mut r = MIB_IPFORWARDROW::default();
        if GetBestRoute(TARGET_ADDR, 0, &mut r) != 0 {
            return Route::default();
        }
        let mut iface = MIB_IF_ROW2 {
            InterfaceIndex: r.dwForwardIfIndex,
            ..Default::default()
        };
        GetIfEntry2(&mut iface);
        Route {
            name: decode(&iface.Description),
            wifi: iface.Type == 71,
            next_hop: r.dwForwardNextHop,
            index: r.dwForwardIfIndex,
        }
    }
}
#[derive(Default, Clone, Serialize)]
pub struct Network {
    pub route: Route,
    pub at: i64,
    pub until: i64,
    pub revision: u64,
    pub reply: Option<u32>,
    pub events: Vec<Incident>,

    pub error: bool,
    pub probes: u64,
    pub misses: u64,
    pub skipped: u32,
}
impl Network {
    pub fn status(&self, t: i64) -> (&'static str, u8) {
        if self.at == 0 {
            return ("연결 확인 중", 3);
        }
        if !(-2000..5000).contains(&(t - self.at)) {
            return ("감시 상태 확인 필요", 3);
        }
        if self.route.index == 0 {
            return ("IPv4 경로 없음", 2);
        }
        if self.reply.is_some() {
            ("Cloudflare 응답 정상", 0)
        } else {
            ("Cloudflare 핑 응답 없음", 1)
        }
    }
    pub fn latency(&self, t: i64) -> Option<u32> {
        self.reply.filter(|_| self.status(t).1 == 0)
    }
    pub fn precise(&self, t: i64) -> bool {
        (1..=600000).contains(&(self.until - t))
    }
}
struct Monitor {
    state: Network,
    dir: PathBuf,
    started: Option<Instant>,
    changes: Vec<Incident>,
}
impl Monitor {
    fn new(dir: PathBuf) -> Self {
        let mut events: Vec<Incident> = get(dir.join("network-history.json")).unwrap_or_default();
        for file in ["network-events.previous.jsonl", "network-events.jsonl"] {
            if let Ok(s) = fs::read_to_string(dir.join(file)) {
                for item in s
                    .lines()
                    .rev()
                    .take(800)
                    .filter_map(|line| serde_json::from_str::<Incident>(line).ok())
                {
                    if !events
                        .iter()
                        .any(|old| old.id == item.id && old.revision >= item.revision)
                    {
                        events.retain(|old| old.id != item.id);
                        events.push(item)
                    }
                }
            }
        }
        events.sort_by_key(|e| std::cmp::Reverse((e.outcome == "open", e.revision)));
        events.truncate(200);
        let revision = events.iter().map(|e| e.revision).max().unwrap_or_default();
        let until = get::<serde_json::Value>(dir.join("network-settings.json"))
            .and_then(|v| v["preciseUntil"].as_i64())
            .unwrap_or(0);
        let mut m = Self {
            dir,
            state: Network {
                events,
                revision,
                until,
                ..Default::default()
            },
            started: None,
            changes: vec![],
        };
        m.interrupt(None);
        m
    }
    fn changed(&mut self, i: usize) {
        let s = &mut self.state;
        s.revision += 1;
        s.events[i].revision = s.revision;
        self.changes.push(s.events[i].clone());
        while s.events.len() > 200 {
            if let Some(j) = s.events.iter().rposition(|e| e.outcome != "open") {
                s.events.remove(j);
            } else {
                break;
            }
        }
    }
    fn add(&mut self, mut e: Incident) {
        e.id = format!("{:016x}{:016x}", e.at, self.state.revision + 1);
        e.last_at = e.at;
        self.state.events.insert(0, e);
        self.changed(0);
    }
    fn interrupt(&mut self, reason: Option<&str>) {
        let t = now();
        self.started = None;
        self.state.reply = None;
        for i in 0..self.state.events.len() {
            let e = &mut self.state.events[i];
            if e.outcome == "open" {
                e.outcome = "interrupted".into();
                e.ended_at = Some(t.max(e.at));
                self.changed(i)
            }
        }
        if let Some(label) = reason {
            self.add(Incident {
                label: label.into(),
                kind: "monitor-gap".into(),
                outcome: "info".into(),
                at: t,
                ended_at: Some(t),
                ..Default::default()
            });
        }
    }
    fn sample(&mut self, t: i64, stamp: Instant, reply: Option<u32>) {
        self.state.at = t;
        self.state.reply = reply;
        self.state.probes += 1;
        let idx = self
            .state
            .events
            .iter()
            .position(|e| e.outcome == "open" && e.target.as_deref() == Some(TARGET_ID));
        if reply.is_none() {
            self.state.misses += 1;
        }
        match (idx, reply) {
            (None, None) => {
                self.started = Some(stamp);
                self.add(Incident {
                    label: "Cloudflare 응답 실패".into(),
                    outcome: "open".into(),
                    kind: "probe-loss".into(),
                    target: Some(TARGET_ID.into()),
                    at: t,
                    failures: 1,
                    ..Default::default()
                });
            }
            (Some(j), None) => {
                let e = &mut self.state.events[j];
                e.failures += 1;
                e.last_at = t;
            }
            (Some(j), Some(_)) => {
                let e = &mut self.state.events[j];
                e.outcome = "recovered".into();
                e.ended_at = Some(t);
                e.last_at = t;
                e.duration_ms = self
                    .started
                    .take()
                    .map(|start| stamp.duration_since(start).as_millis() as i64);
                self.changed(j);
            }
            _ => {}
        }
    }
    // Keep imported incidents in the journal, but only publish relevant records.
    fn snapshot(&self) -> Network {
        let mut n = self.state.clone();
        n.events
            .retain(|e| e.target.as_deref() == Some(TARGET_ID) || e.kind == "monitor-gap");
        n
    }
    fn persist(&mut self) -> anyhow::Result<()> {
        let p = self.dir.join("network-events.jsonl");
        for e in &self.changes {
            let line = serde_json::to_string(e)?;
            if p.metadata()
                .is_ok_and(|m| m.len() + line.len() as u64 + 1 > 2621440)
            {
                fs::rename(&p, self.dir.join("network-events.previous.jsonl"))?;
            }
            writeln!(
                fs::OpenOptions::new().create(true).append(true).open(&p)?,
                "{line}"
            )?;
        }
        self.changes.clear();
        save(self.dir.join("network-history.json"), &self.state.events)
    }
}
fn ping() -> Option<u32> {
    unsafe {
        let h = IcmpCreateFile();
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut b = [0u64; 32];
        let request = [0u8; 32];
        let result = IcmpSendEcho(
            h,
            TARGET_ADDR,
            request.as_ptr().cast(),
            32,
            std::ptr::null(),
            b.as_mut_ptr().cast(),
            256,
            400,
        );
        IcmpCloseHandle(h);
        let reply = &*b.as_ptr().cast::<ICMP_ECHO_REPLY>();
        (result > 0 && reply.Status == 0).then_some(reply.RoundTripTime)
    }
}
type Probe = (u64, i64, Instant, Option<u32>);
pub fn start(dir: PathBuf) -> (mpsc::Sender<bool>, mpsc::Receiver<Network>) {
    let (send, rx) = mpsc::channel();
    let (tx, recv) = mpsc::channel();
    thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(6)
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async move {
            let mut m = Monitor::new(dir);
            let mut queue: VecDeque<tokio::task::JoinHandle<Probe>> = VecDeque::new();
            let (mut last, mut route_at, mut next, mut publish) = (now(), 0, 0, 0);
            let mut started = Instant::now();
            let mut generation = 0u64;
            let mut dirty = false;
            loop {
                let t = now();
                let dt = started.elapsed().as_millis() as i64;
                started = Instant::now();
                if dt > 3000 || (t - last - dt).abs() > 2000 {
                    m.interrupt(Some("절전 또는 시간 변경"));
                    generation += 1;
                    next = 0;
                    route_at = 0;
                    publish = 0;
                }
                last = t;
                if let Ok(precise) = rx.try_recv() {
                    m.state.until = if precise { t + 600000 } else { 0 };
                    next = 0;
                    publish = 0;
                    m.state.error = save(
                        m.dir.join("network-settings.json"),
                        &serde_json::json!({"preciseUntil":m.state.until}),
                    )
                    .is_err();
                }
                if t >= route_at {
                    let r = route();
                    if r != m.state.route {
                        if route_at != 0 {
                            m.interrupt(Some("네트워크 경로 변경"))
                        }
                        generation += 1;
                        m.state.route = r;
                        m.state.at = 0;
                    }
                    route_at = t + 1000;
                }
                if t >= next {
                    let step = if m.state.precise(t) { 100 } else { 500 };
                    next = (next + step).max(t + step / 2);
                    if next < t + step / 2 + 1 {
                        next = t + step
                    }
                    if m.state.route.index == 0 {
                        m.state.at = t;
                        m.state.reply = None;
                    } else if queue.len() < 6 {
                        let stamp = Instant::now();
                        queue.push_back(tokio::task::spawn_blocking(move || {
                            (generation, t, stamp, ping())
                        }));
                    } else {
                        m.state.skipped += 1
                    }
                }
                while queue.front().is_some_and(|h| h.is_finished()) {
                    if let Ok((gen, at, stamp, result)) = queue.pop_front().unwrap().await {
                        if gen != generation {
                            continue;
                        }
                        m.sample(at, stamp, result);
                    }
                }
                if !m.changes.is_empty() {
                    dirty = true
                }
                if t >= publish || dirty {
                    if dirty || m.started.is_some() {
                        m.state.error = m.persist().is_err();
                        m.changes.truncate(400);
                        dirty = false;
                    }
                    if tx.send(m.snapshot()).is_err() {
                        break;
                    }
                    publish = t + 1000;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
    });
    (send, recv)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incidents() {
        let d = tempfile::tempdir().unwrap();
        let mut m = Monitor::new(d.path().into());
        m.state.route.index = 1;
        let start = Instant::now();
        for j in 0..2 {
            m.sample(1000 + j * 500, start, None);
        }
        assert_eq!(m.state.status(1500).1, 1);
        assert_eq!(m.state.events.len(), 1);
        assert_eq!(m.state.events[0].failures, 2);
        assert_eq!(m.state.probes, 2);
        assert_eq!(m.state.misses, 2);
        assert_eq!(m.state.events[0].target.as_deref(), Some("cloudflare"));
        m.sample(2000, start + Duration::from_secs(1), Some(3));
        assert_eq!(m.state.latency(2000), Some(3));
        assert_eq!(m.state.events[0].duration_ms, Some(1000));
        assert_eq!(m.state.status(7000).1, 3);
        m.sample(2500, start, None);
        m.persist().unwrap();
        let n = Monitor::new(d.path().into());
        assert!(n.state.revision > m.state.revision);
        assert!(!n.state.events.iter().any(|e| e.outcome == "open"));
    }
    #[test]
    fn single_probe_and_legacy_history() {
        assert_eq!(TARGET_ADDR.to_ne_bytes(), [1, 1, 1, 1]);
        let d = tempfile::tempdir().unwrap();
        let mut m = Monitor::new(d.path().into());
        m.add(Incident {
            target: Some("legacy".into()),
            outcome: "recovered".into(),
            ..Default::default()
        });
        m.state.route.index = 1;
        m.sample(1000, Instant::now(), Some(7));
        assert_eq!(m.state.probes, 1);
        assert_eq!(m.state.status(1000), ("Cloudflare 응답 정상", 0));
        m.sample(1500, Instant::now(), None);
        assert_eq!(m.state.status(1500), ("Cloudflare 핑 응답 없음", 1));
        assert_eq!(m.snapshot().events.len(), 1);
        assert_eq!(m.state.events.len(), 2);
        m.persist().unwrap();
        assert_eq!(Monitor::new(d.path().into()).state.events.len(), 2);
        m.state.route.index = 0;
        assert_eq!(m.state.status(1500), ("IPv4 경로 없음", 2));
    }

    #[test]
    fn precision_limit() {
        let n = Network {
            until: 600000,
            ..Default::default()
        };
        assert!(n.precise(0));
        assert!(!n.precise(-1));
        assert!(!n.precise(600000));
    }
}
