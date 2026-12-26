use super::model::{bytes, duration, value, Key, Model, Page, PAGES};
use crate::{
    metrics,
    paint::{self, r, Canvas, Fonts, IconImage, MINT, R, RED, SUB, WARN, WHITE},
};
use std::collections::HashMap;
use tiny_skia::Pixmap;

pub const SIDE: i32 = 158;
pub const X: i32 = SIDE + 22;
pub const TOP: i32 = 231;
pub const ROW: i32 = 35;
pub const FOOT: i32 = 36;
pub const EDIT_BG: u32 = 0xff252628;
const BG: u32 = 0xff151517;
const PANEL: u32 = 0xff202123;
const MUTED: u32 = 0xffa5a7ab;
const HAIR: u32 = 0x15ffffff;
const TONES: [u32; 5] = [MINT, 0xffb4c0ff, 0xfff9bb83, 0xff7bd6fa, 0xffd9a9fa];
const NAMES: [&str; 5] = ["CPU", "메모리", "디스크", "네트워크", "GPU"];

#[derive(PartialEq, Debug, Copy, Clone)]
pub enum Action {
    Nav(Page),
    Metric(usize),
    Search,
    Clear,
    Run,
    Execute,
    Browse,
    Pause,
    Options,
    Sort(usize),
    Select(usize),
    Scroll,
    Apps,
    All,
    Switch,
    Location,
    End,
    Service,
    Session,
    Settings,
}
pub type Hits = Vec<(R, Action)>;
pub fn hit(hits: &Hits, at: (i32, i32)) -> Option<Action> {
    hits.iter().rev().find(|(b, _)| b.hit(at)).map(|(_, a)| *a)
}
pub fn input(w: i32) -> R {
    let left = (w - 530).max(X + 142);
    r(left, 17, w - 223 - left, 34)
}
pub fn track(w: i32, h: i32) -> R {
    r(w - 23, TOP, 14, h - TOP - FOOT)
}
pub fn thumb(m: &Model, t: R) -> R {
    let height = (t.h * m.capacity as i32 / m.rows.len().max(1) as i32).clamp(28, t.h.max(28));
    let start =
        m.offset as i32 * (t.h - height) / (m.rows.len().saturating_sub(m.capacity).max(1) as i32);
    r(t.x + 4, t.y + start, 6, height)
}
pub fn capacity(h: i32) -> usize {
    ((h - TOP - FOOT) / ROW).max(1) as usize
}

#[derive(Default)]
pub struct View {
    pub hover: Option<Action>,
    pub hits: Hits,
    pub editing: bool,
    icons: HashMap<String, Option<IconImage>>,
}
impl View {
    fn button(
        &mut self,
        c: &mut Canvas,
        b: R,
        action: Action,
        (label, icon): (&str, u32),
        enabled: bool,
        accent: u32,
    ) {
        let hover = self.hover == Some(action) && enabled;
        let fg = if !enabled {
            0xff88898d
        } else if hover {
            WHITE
        } else {
            accent
        };
        let fill = if hover {
            0x23ffffff
        } else if enabled && accent == MINT {
            0x1890e5c5
        } else if enabled && accent == RED {
            0x1aff8582
        } else {
            0x0dffffff
        };
        c.rect(b, 7, fill);
        if label.is_empty() {
            c.icon(b, icon, 15, fg)
        } else if icon == 0 {
            c.center_title(b, label, 13, fg)
        } else {
            c.icon(r(b.x + 8, b.y, 21, b.h), icon, 14, fg);
            c.title(r(b.x + 33, b.y, b.w - 37, b.h), label, 13, fg)
        }
        if enabled {
            self.hits.push((b, action))
        }
    }
    pub fn draw(&mut self, fonts: &Fonts, m: &Model, w: i32, h: i32, scale: f32) -> Pixmap {
        let mut canvas = Canvas::new(fonts, w, h, scale);
        let c = &mut canvas;
        self.hits.clear();
        c.rect(r(0, 0, w, h), 0, BG);
        c.rect(r(0, 0, SIDE, h), 0, 0xff101012);
        c.rect(r(SIDE, 0, 1, h), 0, HAIR);
        c.rect(r(21, 22, 23, 23), 12, MINT);
        c.rect(r(24, 25, 17, 17), 9, 0xff101012);
        c.rect(r(37, 20, 9, 9), 5, 0xff101012);
        c.rect(r(39, 22, 5, 5), 3, MINT);
        c.title(r(54, 14, 100, 39), "OrbitBar", 20, WHITE);
        for (i, &page) in PAGES.iter().enumerate() {
            let b = r(11, 70 + 44 * i as i32, SIDE - 22, 38);
            let fg = if m.page == page {
                c.rect(b, 8, 0x1d90e5c5);
                c.rect(r(b.x, b.y + 10, 3, 18), 2, MINT);
                MINT
            } else {
                if self.hover == Some(Action::Nav(page)) {
                    c.rect(b, 8, HAIR);
                }
                SUB
            };
            c.icon(r(20, b.y, 27, b.h), page.icon(), 16, fg);
            c.title(r(55, b.y, 90, b.h), page.label(), 15, fg);
            self.hits.push((b, Action::Nav(page)))
        }
        let status = if m.paused {
            "일시 정지".into()
        } else if !m.ready {
            "측정 중".into()
        } else {
            format!("{}초마다 갱신", m.interval as f64 / 1000.)
        };
        let status_box = r(12, h - 49, SIDE - 24, 34);
        if self.hover == Some(Action::Options) {
            c.rect(status_box, 7, HAIR)
        }
        c.rect(r(24, h - 35, 7, 7), 4, if m.paused { WARN } else { MINT });
        c.txt(r(40, h - 49, 107, 34), &status, 13, SUB);
        self.hits.push((status_box, Action::Options));

        c.title(r(X, 11, 106, 43), m.page.label(), 24, WHITE);
        if m.page != Page::Performance && m.ready {
            let x = X + if matches!(m.page, Page::Processes | Page::Details) {
                97
            } else {
                81
            };
            c.mid(r(x, 20, 40, 27), &m.rows.len().to_string(), 15, MUTED);
        }
        let input = input(w);
        if m.page != Page::Performance || m.run {
            c.rect(input, 8, EDIT_BG);
            c.icon(
                r(input.x + 4, input.y, 27, input.h),
                if m.run { 0xe756 } else { 0xe721 },
                14,
                if m.run { MINT } else { SUB },
            );
            if !self.editing {
                c.txt(
                    r(input.x + 34, input.y, input.w - 60, input.h),
                    if m.run {
                        "명령 또는 경로 입력"
                    } else {
                        "검색   Ctrl + F"
                    },
                    14,
                    MUTED,
                )
            }
            self.hits.push((input, Action::Search));
            if self.editing {
                c.rect(
                    r(input.x + 6, input.y + 32, input.w - 12, 2),
                    1,
                    if m.run { WARN } else { MINT },
                );
                let close = r(input.x + input.w - 26, input.y, 24, input.h);
                c.icon(close, 0xe711, 11, SUB);
                self.hits.push((close, Action::Clear));
            }
        }
        if m.run {
            self.button(
                c,
                r(w - 211, 17, 79, 34),
                Action::Browse,
                ("찾아보기", 0),
                true,
                SUB,
            );
            self.button(
                c,
                r(w - 126, 17, 49, 34),
                Action::Execute,
                ("실행", 0),
                true,
                MINT,
            );
            self.button(
                c,
                r(w - 71, 17, 49, 34),
                Action::Clear,
                ("취소", 0),
                true,
                SUB,
            );
        } else {
            self.button(
                c,
                r(w - 211, 17, 112, 34),
                Action::Run,
                ("새 작업 실행", 0xe710),
                true,
                MINT,
            );
            self.button(
                c,
                r(w - 94, 17, 34, 34),
                Action::Pause,
                ("", if m.paused { 0xe768 } else { 0xe769 }),
                true,
                if m.paused { WARN } else { SUB },
            );
            self.button(
                c,
                r(w - 56, 17, 34, 34),
                Action::Options,
                ("", 0xe712),
                true,
                SUB,
            );
        }
        for i in 0..5 {
            let dx = |k: usize| X + (w - X - 14) * k as i32 / 5;
            let b = r(dx(i), 69, dx(i + 1) - dx(i) - 8, 82);
            let active = m.page == Page::Performance && m.metric == i;
            let color = TONES[i];
            if active {
                c.rect(b, 10, color)
            }
            c.rect(
                if active { b.inset(1) } else { b },
                10,
                if self.hover == Some(Action::Metric(i)) || active {
                    0xff292b2d
                } else {
                    PANEL
                },
            );
            c.title(r(b.x + 13, b.y + 8, b.w - 24, 21), NAMES[i], 14, SUB);
            let v = value(i, m.snap.stats.values[i]);
            c.title(
                r(b.x + 13, b.y + 29, b.w - 22, 28),
                &v,
                if v.len() > 10 { 18 } else { 21 },
                color,
            );
            graph(c, m, i, r(b.x + 10, b.y + 58, b.w - 20, 17), false);
            self.hits.push((b, Action::Metric(i)));
        }
        if m.page == Page::Performance {
            performance(c, m)
        } else {
            self.table(c, m)
        }
        c.rect(r(SIDE, h - FOOT, w - SIDE, 1), 0, HAIR);
        let info = if !m.message.is_empty() {
            &m.message
        } else if !m.snap.warning.is_empty() {
            &m.snap.warning
        } else {
            m.index()
                .map(|i| &*m.rows[i].info)
                .filter(|s| !s.is_empty())
                .unwrap_or(m.page.tip())
        };
        c.txt(
            r(X, h - FOOT, w - X - 25, FOOT),
            info,
            13,
            if m.message.is_empty() && m.snap.warning.is_empty() {
                MUTED
            } else {
                WARN
            },
        );
        canvas.pix
    }

    fn table(&mut self, c: &mut Canvas, m: &Model) {
        use Action::*;
        let (w, h) = (c.w, c.h);
        let y = 161;
        if m.page.processes() {
            self.button(
                c,
                r(X, y, 75, 28),
                Apps,
                ("앱만 보기", 0),
                true,
                if m.apps { MINT } else { SUB },
            );
            if let Some(id) = m.session {
                self.button(
                    c,
                    r(X + 82, y, 111, 28),
                    All,
                    (&format!("세션 {id}  ×"), 0),
                    true,
                    MINT,
                )
            }
            let p = m.process();
            self.button(
                c,
                r(w - 344, y, 80, 28),
                Switch,
                ("창 전환", 0),
                p.is_some_and(|p| p.window != 0),
                SUB,
            );
            self.button(
                c,
                r(w - 258, y, 115, 28),
                Location,
                ("파일 위치 열기", 0),
                p.is_some_and(|p| !p.path.is_empty()),
                SUB,
            );
            self.button(
                c,
                r(w - 137, y, 115, 28),
                End,
                ("작업 끝내기", 0xe711),
                p.is_some_and(|p| p.mutable()),
                RED,
            );
        } else if m.page == Page::Services {
            let action = m.service().and_then(|s| s.action());
            c.txt(
                r(X, y, w - X - 202, 28),
                "서비스를 선택해 상태를 관리하세요.",
                14,
                SUB,
            );
            self.button(
                c,
                r(w - 155, y, 133, 28),
                Service,
                (&format!("서비스 {}", action.unwrap_or("관리")), 0),
                action.is_some(),
                if action == Some("중지") { RED } else { MINT },
            );
        } else if m.page == Page::Users {
            self.button(
                c,
                r(w - 162, y, 140, 28),
                Session,
                ("프로세스 보기", 0),
                m.selected.is_some(),
                MINT,
            );
        } else if m.page == Page::Startup {
            self.button(
                c,
                r(w - 162, y, 140, 28),
                Settings,
                ("시작 앱 설정", 0xe713),
                true,
                MINT,
            );
        } else {
            c.txt(
                r(X, y, w - X - 20, 28),
                "이번 실행 중 관측한 리소스 사용량",
                14,
                SUB,
            )
        }
        let cols = m.page.columns();
        let name_width = w - X - 25 - cols.iter().map(|x| x.1).sum::<i32>();
        c.rect(r(X, TOP - 34, w - X - 23, 34), 6, PANEL);
        let mut areas = vec![];
        let mut x = X;
        for (i, &(label, width, right)) in cols.iter().enumerate() {
            let ww = if i == 0 { name_width } else { width };
            let b = r(x, TOP - 34, ww, 34);
            areas.push(b);
            if self.hover == Some(Sort(i)) {
                c.rect(b, 5, HAIR)
            }
            self.hits.push((b, Sort(i)));
            let mut rect = r(x + 10, b.y, ww - 20, 34);
            let mut color = SUB;
            if i == m.sort {
                color = MINT;
                c.icon(
                    r(
                        if right {
                            x + ww - 21
                        } else {
                            x + 8 + label.chars().count() as i32 * 13
                        },
                        b.y,
                        16,
                        34,
                    ),
                    if m.descending { 0xe70d } else { 0xe70e },
                    10,
                    MINT,
                );
                rect.w -= 13;
            }
            if right {
                c.right_title(rect, label, 13, color)
            } else {
                c.title(rect, label, 13, color)
            }
            x += ww;
        }
        if m.rows.is_empty() {
            c.mid(
                r(X, TOP + 40, w - X - 22, 42),
                if !m.ready {
                    "목록을 불러오는 중…"
                } else if !m.query.is_empty() {
                    "검색 결과가 없습니다."
                } else {
                    "표시할 항목이 없습니다."
                },
                16,
                SUB,
            )
        }
        for (k, row) in m.rows.iter().skip(m.offset).take(m.capacity).enumerate() {
            let index = m.offset + k;
            let b = r(X, TOP + k as i32 * ROW, w - X - 25, ROW);
            self.hits.push((b, Select(index)));
            let selected = m.selected.as_ref() == Some(&row.key);
            if selected {
                c.rect(b, 5, 0x2490e5c5);
                c.rect(r(X, b.y + 7, 3, ROW - 14), 2, MINT)
            } else if self.hover == Some(Select(index)) {
                c.rect(b, 5, 0x12ffffff)
            } else {
                c.rect(r(X, b.y + ROW - 1, b.w, 1), 0, 0x0affffff)
            }
            for (j, (s, n)) in row.cells.iter().enumerate() {
                let a = areas[j];
                let mut cell = r(a.x + 10, b.y, a.w - 20, ROW);
                let mut fg = if j == 0 {
                    WHITE
                } else if s == "—" {
                    0xff85868a
                } else {
                    SUB
                };
                if j == 0 {
                    let mut icon = None;
                    if let Key::Process(id) = row.key {
                        if let Some(p) = m.snap.processes.iter().find(|p| p.id == id) {
                            if !p.path.is_empty() && !p.path.starts_with(r"\\") {
                                if self.icons.len() > 128 {
                                    self.icons.clear()
                                }
                                icon = self
                                    .icons
                                    .entry(p.path.clone())
                                    .or_insert_with(|| paint::exe_icon(&p.path).map(Into::into))
                                    .as_ref();
                            }
                        }
                    }
                    let ib = r(cell.x, b.y + 8, 19, 19);
                    if let Some(icon) = icon {
                        c.image(icon, ib)
                    } else {
                        c.rect(ib, 5, 0x16ffffff);
                        c.icon(ib, m.page.icon(), 12, if selected { MINT } else { SUB })
                    }
                    cell.x += 29;
                    cell.w -= 29;
                }
                if m.page == Page::Processes && (3..=6).contains(&j) {
                    let metric = [0, 1, 2, 4][j - 3];
                    let ratio = n.unwrap_or(0.)
                        / match metric {
                            1 => m.snap.stats.physical.max(1) as f64,
                            2 => 10485760.,
                            _ => 100.,
                        };
                    if ratio > 0.0 {
                        let tint = TONES[metric] & 0x00ffffff;
                        let alpha = (7. + ratio.min(1.).sqrt() * 64.) as u32;
                        c.rect(
                            r(a.x + 1, b.y + 1, a.w - 2, ROW - 2),
                            3,
                            (alpha << 24) | tint,
                        );
                        fg = WHITE;
                    }
                }
                if s == "응답 없음" {
                    fg = RED
                } else if s == "실행 중" || s == "사용" {
                    fg = MINT
                }
                if cols[j].2 {
                    c.right(cell, s, 14, fg)
                } else {
                    c.txt(cell, s, 14, fg)
                }
            }
        }
        if m.rows.len() > m.capacity {
            let t = track(w, h);
            c.rect(
                thumb(m, t),
                3,
                if self.hover == Some(Scroll) {
                    SUB
                } else {
                    0x60ffffff
                },
            );
            self.hits.push((t, Scroll))
        }
    }
}

fn ceiling(m: &Model, i: usize) -> f64 {
    if matches!(i, 2 | 3) {
        m.graphs.iter().filter_map(|s| s[i]).fold(1024., f64::max) * 1.1
    } else {
        100.
    }
}
fn graph(c: &mut Canvas, m: &Model, i: usize, b: R, large: bool) {
    let max = ceiling(m, i);
    let mut points = Vec::with_capacity(60);
    let draw = |c: &mut Canvas, pts: &[(f32, f32)]| {
        if let Some(&(x, y)) = pts.last() {
            if large {
                for p in pts.windows(2) {
                    let ((x1, y1), (x2, y2)) = (p[0], p[1]);
                    for at in (x1 as i32)..(x2 as i32) {
                        let top =
                            (y1 + (y2 - y1) * ((at as f32 - x1) / (x2 - x1)).clamp(0., 1.)) as i32;
                        c.rect(
                            r(at, top, 1, b.y + b.h - top),
                            0,
                            0x14000000 | (TONES[i] & 0xffffff),
                        )
                    }
                }
            }
            c.line(pts, if large { 2.2 } else { 1.5 }, TONES[i]);
            let d = if large { 3 } else { 2 };
            c.rect(r(x as i32 - d, y as i32 - d, d * 2, d * 2), d, TONES[i]);
        }
    };
    for (k, s) in m.graphs.iter().enumerate() {
        if let Some(v) = s[i] {
            let x = b.x as f32 + b.w as f32 * (60 - m.graphs.len() + k) as f32 / 59.;
            let y = b.y as f32 + b.h as f32 * (1. - (v / max).clamp(0., 1.) as f32);
            points.push((x, y))
        } else {
            draw(c, &points);
            points.clear()
        }
    }
    draw(c, &points);
}
fn performance(c: &mut Canvas, m: &Model) {
    let (w, h) = (c.w, c.h);
    let i = m.metric;
    let s = &m.snap.stats;
    c.title(r(X, 162, 140, 39), NAMES[i], 21, WHITE);
    c.right_title(
        r(w - 230, 162, 208, 39),
        &value(i, s.values[i]),
        20,
        TONES[i],
    );
    let b = r(X + 1, 214, w - X - 26, h - 214 - 189);
    for k in 0..=4 {
        c.rect(r(b.x, b.y + b.h * k / 4, b.w, 1), 0, HAIR)
    }
    for k in 0..=12 {
        c.rect(r(b.x + b.w * k / 12, b.y, 1, b.h), 0, HAIR)
    }
    c.txt(
        r(X, 193, 180, 20),
        &value(i, Some(ceiling(m, i))),
        12,
        MUTED,
    );
    graph(c, m, i, b, true);
    c.txt(r(X, b.y + b.h + 4, 270, 24), "최근 60회 측정", 13, MUTED);
    c.right(
        r(w - 202, b.y + b.h + 4, 180, 24),
        if m.paused { "일시 정지" } else { "현재" },
        13,
        MUTED,
    );
    let pairs = match i {
        0 => vec![
            ("논리 프로세서", s.cores.to_string()),
            ("프로세스", m.snap.processes.len().to_string()),
            ("스레드", s.threads.to_string()),
            ("핸들", s.handles.to_string()),
            ("작동 시간", duration(s.uptime)),
        ],
        1 => vec![
            ("사용 중", bytes(s.physical.saturating_sub(s.free))),
            ("사용 가능", bytes(s.free)),
            ("전체 메모리", bytes(s.physical)),
            ("커밋됨", bytes(s.committed)),
            ("커밋 한도", bytes(s.commit_limit)),
        ],
        2 => vec![
            ("읽기", value(2, s.read)),
            ("쓰기", value(2, s.write)),
            ("디스크 합계", value(2, s.values[2])),
        ],
        3 => vec![
            ("받기", metrics::rate(s.down)),
            ("보내기", metrics::rate(s.up)),
            ("네트워크 합계", value(3, s.values[3])),
        ],
        _ => {
            let top = m
                .snap
                .processes
                .iter()
                .filter_map(|p| p.gpu.filter(|v| *v > 0.).map(|v| (p, v)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            vec![
                ("GPU 사용률", value(4, s.values[4])),
                (
                    "가장 많이 사용하는 프로세스",
                    top.map_or("—", |x| x.0.name.as_str()).into(),
                ),
                ("해당 프로세스 사용률", value(4, top.map(|x| x.1))),
            ]
        }
    };
    let y = h - 137;
    c.rect(r(X, y, w - X - 22, 80), 9, PANEL);
    let dx = (w - X - 22) / pairs.len() as i32;
    for (j, (k, v)) in pairs.iter().enumerate() {
        let x = X + dx * j as i32;
        if j != 0 {
            c.rect(r(x, y + 14, 1, 52), 0, HAIR)
        }
        c.txt(r(x + 15, y + 12, dx - 23, 22), k, 14, SUB);
        c.title(r(x + 15, y + 35, dx - 23, 29), v, 20, WHITE);
    }
}
