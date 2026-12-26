use super::collect::{self, Id, Process, Snapshot};
use crate::metrics;
use std::{
    cmp::Ordering,
    collections::{BTreeMap, VecDeque},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Page {
    #[default]
    Processes,
    Performance,
    History,
    Startup,
    Users,
    Details,
    Services,
}
use Page::*;
pub const PAGES: [Page; 7] = [
    Processes,
    Performance,
    History,
    Startup,
    Users,
    Details,
    Services,
];
impl Page {
    pub fn label(self) -> &'static str {
        match self {
            Processes => "프로세스",
            Performance => "성능",
            History => "앱 기록",
            Startup => "시작 앱",
            Users => "사용자",
            Details => "세부 정보",
            Services => "서비스",
        }
    }
    pub fn icon(self) -> u32 {
        match self {
            Processes => 0xe8fd,
            Performance => 0xe9d2,
            History => 0xe81c,
            Startup => 0xe7e8,
            Users => 0xe77b,
            Details => 0xe8bc,
            Services => 0xe713,
        }
    }
    pub fn processes(self) -> bool {
        matches!(self, Processes | Details)
    }
    // The first column absorbs the remaining width. Numeric columns align right.
    pub fn columns(self) -> &'static [(&'static str, i32, bool)] {
        match self {
            Processes => &[
                ("이름", 0, false),
                ("PID", 68, true),
                ("유형", 88, false),
                ("CPU", 77, true),
                ("메모리", 106, true),
                ("I/O", 105, true),
                ("GPU", 74, true),
                ("TCP", 60, true),
            ],
            Details => &[
                ("이름", 0, false),
                ("PID", 72, true),
                ("상위 PID", 85, true),
                ("우선순위", 110, false),
                ("스레드", 70, true),
                ("핸들", 76, true),
                ("CPU 시간", 100, true),
                ("메모리", 108, true),
            ],
            Services => &[
                ("서비스 이름", 0, false),
                ("표시 이름", 315, false),
                ("PID", 90, true),
                ("상태", 125, false),
            ],
            Startup => &[
                ("이름", 0, false),
                ("등록 위치", 190, false),
                ("적용 범위", 142, false),
                ("상태", 120, false),
            ],
            Users => &[
                ("세션", 0, false),
                ("세션 ID", 90, true),
                ("프로세스", 100, true),
                ("CPU", 103, true),
                ("메모리", 126, true),
                ("I/O", 110, true),
            ],
            History => &[
                ("앱 이름", 0, false),
                ("실행 중", 88, true),
                ("CPU 시간", 108, true),
                ("최대 메모리", 125, true),
                ("읽기", 110, true),
                ("쓰기", 110, true),
            ],
            Performance => &[],
        }
    }
    pub fn tip(self) -> &'static str {
        match self {
            Processes => "I/O는 프로세스 읽기·쓰기 합계  ·  TCP는 연결 수  ·  우클릭으로 추가 작업",
            Details => "우클릭으로 우선순위 변경  ·  Delete로 작업 끝내기",
            History => "관리자를 연 뒤부터 앱별로 누적한 값입니다. 창을 닫으면 초기화됩니다.",
            Services => "Windows 권한에 따라 서비스 시작과 중지가 제한될 수 있습니다.",
            Users => "세션을 두 번 클릭하면 해당 세션의 프로세스를 표시합니다.",
            Startup => {
                "실행 키와 시작프로그램 폴더의 항목입니다. 사용 여부는 Windows 설정에서 변경하세요."
            }
            Performance => "측정값을 수집하는 동안 그래프가 채워집니다.",
        }
    }
}

pub fn bytes(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.2} GB", n as f64 / 1073741824.)
    } else if n >= 1 << 20 {
        format!("{:.1} MB", n as f64 / 1048576.)
    } else if n >= 1024 {
        format!("{:.0} KB", n as f64 / 1024.)
    } else {
        format!("{n} B")
    }
}
pub fn duration(seconds: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}
pub fn value(i: usize, n: Option<f64>) -> String {
    n.map_or_else(
        || "—".into(),
        |v| {
            if matches!(i, 2 | 3) {
                metrics::rate(v)
            } else {
                format!("{v:.1}%")
            }
        },
    )
}
#[derive(Clone, PartialEq, Debug)]
pub enum Key {
    Process(Id),
    Service(String),
    Session(u32),
    Other(String),
}
pub struct Row {
    pub key: Key,
    pub cells: Vec<(String, Option<f64>)>,
    pub info: String,
}
fn text(t: &str) -> (String, Option<f64>) {
    (t.to_owned(), None)
}
fn num(n: u32) -> (String, Option<f64>) {
    (n.to_string(), Some(n as f64))
}
fn optional(n: Option<u32>) -> (String, Option<f64>) {
    n.map_or_else(|| text("—"), num)
}
fn amount(n: Option<u64>) -> (String, Option<f64>) {
    (n.map_or_else(|| "—".into(), bytes), n.map(|n| n as f64))
}
fn cpu_time(n: u64) -> (String, Option<f64>) {
    (duration(n / 10_000_000), Some(n as f64))
}
fn metric(i: usize, n: Option<f64>) -> (String, Option<f64>) {
    (value(i, n), n)
}

pub struct Model {
    pub snap: Snapshot,
    pub graphs: VecDeque<[Option<f64>; 5]>,
    pub page: Page,
    pub rows: Vec<Row>,
    pub sort: usize,
    pub descending: bool,
    pub selected: Option<Key>,
    pub query: String,
    pub offset: usize,
    pub capacity: usize,
    pub session: Option<u32>,
    pub apps: bool,
    pub metric: usize,
    pub paused: bool,
    pub run: bool,
    pub interval: u64,
    pub message: String,
    pub ready: bool,
    pub topmost: bool,
}
impl Default for Model {
    fn default() -> Self {
        Self {
            snap: Snapshot::default(),
            graphs: VecDeque::new(),
            page: Processes,
            rows: vec![],
            sort: 4,
            descending: true,
            selected: None,
            query: String::new(),
            offset: 0,
            capacity: 12,
            session: None,
            apps: false,
            metric: 0,
            paused: false,
            run: false,
            interval: 1000,
            message: String::new(),
            ready: false,
            topmost: false,
        }
    }
}
impl Model {
    pub fn update(&mut self, s: Snapshot) {
        if self.graphs.len() == 60 {
            self.graphs.pop_front();
        }
        self.graphs.push_back(s.stats.values);
        self.snap = s;
        self.ready = true;
        self.rebuild()
    }
    pub fn navigate(&mut self, page: Page) {
        self.page = page;
        self.query.clear();
        self.selected = None;
        self.session = None;
        self.offset = 0;
        self.apps = false;
        self.run = false;
        self.message.clear();
        self.sort = match page {
            Processes => 4,
            History => 2,
            Details => 1,
            _ => 0,
        };
        self.descending = matches!(page, Processes | History);
        self.rebuild()
    }
    pub fn sort_by(&mut self, col: usize) {
        if col >= self.page.columns().len() {
            return;
        }
        if self.sort == col {
            self.descending = !self.descending
        } else {
            self.sort = col;
            self.descending =
                self.page.columns()[col].2 && !self.page.columns()[col].0.contains("PID");
        }
        self.offset = 0;
        self.rebuild()
    }
    pub fn select(&mut self, index: usize) {
        self.selected = self.rows.get(index).map(|r| r.key.clone());
        self.message.clear();
        if index < self.offset {
            self.offset = index
        } else if index >= self.offset + self.capacity {
            self.offset = (index + 1).saturating_sub(self.capacity)
        }
    }
    pub fn index(&self) -> Option<usize> {
        self.selected
            .as_ref()
            .and_then(|key| self.rows.iter().position(|r| r.key == *key))
    }
    pub fn process(&self) -> Option<&Process> {
        let Key::Process(id) = self.selected.as_ref()? else {
            return None;
        };
        self.snap.processes.iter().find(|p| p.id == *id)
    }
    pub fn service(&self) -> Option<&super::system::Service> {
        let Key::Service(name) = self.selected.as_ref()? else {
            return None;
        };
        self.snap.services.iter().find(|s| s.name == *name)
    }
    pub fn rebuild(&mut self) {
        let mut rows = vec![];
        match self.page {
            Processes | Details => {
                for p in &self.snap.processes {
                    if (self.apps && p.window == 0) || self.session.is_some_and(|s| s != p.session)
                    {
                        continue;
                    }
                    let mut cells = vec![text(&p.name), num(p.id.pid)];
                    if self.page == Processes {
                        cells.extend([
                            text(p.state()),
                            metric(0, p.cpu),
                            amount(p.memory),
                            metric(2, p.io),
                            metric(4, p.gpu),
                            optional(p.tcp),
                        ]);
                    } else {
                        cells.extend([
                            num(p.parent),
                            text(collect::priority_label(p.priority)),
                            num(p.threads),
                            optional(p.handles),
                            if p.id.birth == 0 {
                                text("—")
                            } else {
                                cpu_time(p.time)
                            },
                            amount(p.memory),
                        ]);
                    }
                    let info = if p.path.is_empty() {
                        "실행 파일 경로에 접근할 수 없습니다.".into()
                    } else {
                        p.path.clone()
                    };
                    rows.push(Row {
                        key: Key::Process(p.id),
                        cells,
                        info,
                    });
                }
            }
            Services => {
                for s in &self.snap.services {
                    rows.push(Row {
                        key: Key::Service(s.name.clone()),
                        cells: vec![
                            text(&s.name),
                            text(&s.label),
                            optional((s.pid != 0).then_some(s.pid)),
                            text(s.status()),
                        ],
                        info: s.label.clone(),
                    })
                }
            }
            Startup => {
                for s in &self.snap.startup {
                    let state = match s.enabled {
                        Some(true) => "사용",
                        Some(false) => "사용 안 함",
                        None => "미확인",
                    };
                    rows.push(Row {
                        key: Key::Other(format!("{}|{}|{}", s.name, s.scope, s.source)),
                        cells: vec![text(&s.name), text(s.source), text(s.scope), text(state)],
                        info: String::new(),
                    })
                }
            }
            History => {
                for h in &self.snap.history {
                    rows.push(Row {
                        key: Key::Other(h.key.clone()),
                        cells: vec![
                            text(&h.name),
                            num(h.running as u32),
                            cpu_time(h.cpu),
                            amount(h.peak),
                            amount(h.read),
                            amount(h.written),
                        ],
                        info: String::new(),
                    })
                }
            }
            Users => {
                let mut map = BTreeMap::<u32, Vec<&Process>>::new();
                for p in &self.snap.processes {
                    map.entry(p.session).or_default().push(p)
                }
                for (id, ps) in map {
                    let name = self.snap.sessions.get(&id).cloned().unwrap_or_else(|| {
                        if id == 0 {
                            "시스템 서비스".into()
                        } else {
                            format!("세션 {id}")
                        }
                    });
                    let total = |selector: fn(&Process) -> Option<f64>| {
                        ps.iter().filter_map(|p| selector(p)).reduce(|a, b| a + b)
                    };
                    rows.push(Row {
                        key: Key::Session(id),
                        cells: vec![
                            text(&name),
                            num(id),
                            num(ps.len() as u32),
                            metric(0, total(|p| p.cpu)),
                            amount(total(|p| p.memory.map(|v| v as f64)).map(|n| n as u64)),
                            metric(2, total(|p| p.io)),
                        ],
                        info: String::new(),
                    })
                }
            }
            Performance => {}
        }
        let q = self.query.trim().to_lowercase();
        if !q.is_empty() {
            rows.retain(|r| {
                r.cells.iter().any(|(c, _)| c.to_lowercase().contains(&q))
                    || r.info.to_lowercase().contains(&q)
            })
        }
        rows.sort_by(|a, b| {
            let ca = &a.cells[self.sort];
            let cb = &b.cells[self.sort];
            let order = match (ca.1, cb.1) {
                (Some(x), Some(y)) => x.total_cmp(&y),
                (Some(_), None) => return Ordering::Less,
                (None, Some(_)) => return Ordering::Greater,
                _ => ca.0.cmp(&cb.0),
            };
            (if self.descending {
                order.reverse()
            } else {
                order
            })
            .then_with(|| a.cells[0].0.cmp(&b.cells[0].0))
        });
        self.rows = rows;
        if self.index().is_none() {
            self.selected = None
        }
        self.offset = self
            .offset
            .min(self.rows.len().saturating_sub(self.capacity));
    }
}
