use crate::{
    dock,
    paint::{r, R},
    wide,
};
use std::{
    mem::size_of,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    UI::WindowsAndMessaging::*,
};

struct Host(HWND);
impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
impl Host {
    unsafe fn create(area: R) -> Option<Self> {
        let cls = wide("OrbitBar.Transition.1");
        let instance = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hbrBackground: GetStockObject(BLACK_BRUSH) as HBRUSH,
            hInstance: instance,
            lpszClassName: cls.as_ptr(),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return None;
        }
        let h = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            cls.as_ptr(),
            wide("OrbitBar · 전환").as_ptr(),
            WS_POPUP,
            area.x,
            area.y,
            area.w,
            area.h,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if h.is_null() {
            return None;
        }
        let host = Self(h);
        if SetLayeredWindowAttributes(h, 0, 255, LWA_COLORKEY) == 0 {
            return None;
        }
        Some(host)
    }
}
struct Thumbnail(isize);
impl Drop for Thumbnail {
    fn drop(&mut self) {
        unsafe {
            DwmUnregisterThumbnail(self.0);
        }
    }
}
impl Thumbnail {
    unsafe fn new(host: &Host, h: HWND) -> Option<(Self, SIZE)> {
        let mut id = 0;
        if DwmRegisterThumbnail(host.0, h, &mut id) != 0 {
            return None;
        }
        let thumb = Self(id);
        let mut size = SIZE::default();
        if DwmQueryThumbnailSourceSize(id, &mut size) != 0 || size.cx < 2 || size.cy < 2 {
            return None;
        }
        Some((thumb, size))
    }
    unsafe fn draw(&self, b: R, alpha: u8) -> bool {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: RECT {
                left: b.x,
                top: b.y,
                right: b.x + b.w,
                bottom: b.y + b.h,
            },
            fVisible: 1,
            opacity: alpha,
            ..Default::default()
        };
        DwmUpdateThumbnailProperties(self.0, &props) == 0
    }
}

const DURATION: Duration = Duration::from_millis(255);
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(8);

unsafe fn enabled() -> bool {
    let mut effects = 1i32;
    let mut anim = ANIMATIONINFO {
        cbSize: size_of::<ANIMATIONINFO>() as u32,
        iMinAnimate: 1,
    };
    SystemParametersInfoW(
        SPI_GETCLIENTAREAANIMATION,
        0,
        (&mut effects as *mut i32).cast(),
        0,
    );
    SystemParametersInfoW(
        SPI_GETANIMATION,
        anim.cbSize,
        (&mut anim as *mut ANIMATIONINFO).cast(),
        0,
    );
    effects != 0 && anim.iMinAnimate != 0
}

fn bounds(b: RECT) -> R {
    r(b.left, b.top, b.right - b.left, b.bottom - b.top)
}
unsafe fn current(h: HWND) -> Option<R> {
    let mut b = RECT::default();
    (GetWindowRect(h, &mut b) != 0).then(|| bounds(b))
}

fn restore_rect(place: &WINDOWPLACEMENT, monitor: &MONITORINFO, size: SIZE) -> R {
    let work = bounds(monitor.rcWork);
    if place.flags & WPF_RESTORETOMAXIMIZED != 0 {
        // Maximized windows may have invisible resize borders outside the work area.
        let dx = ((size.cx - work.w) / 2).clamp(0, 32);
        let dy = ((size.cy - work.h) / 2).clamp(0, 32);
        return r(work.x - dx, work.y - dy, work.w + 2 * dx, work.h + 2 * dy);
    }
    let mut b = bounds(place.rcNormalPosition);
    // Normal placement uses workspace coordinates for application windows.
    b.x += work.x - monitor.rcMonitor.left;
    b.y += work.y - monitor.rcMonitor.top;
    b
}
unsafe fn destination(h: HWND, size: SIZE) -> Option<R> {
    if IsIconic(h) == 0 {
        return current(h);
    }
    let mut place = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetWindowPlacement(h, &mut place) == 0
        || GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut monitor) == 0
    {
        return None;
    }
    Some(restore_rect(&place, &monitor, size))
}
fn union(a: R, b: R) -> R {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    r(
        x,
        y,
        (a.x + a.w).max(b.x + b.w) - x,
        (a.y + a.h).max(b.y + b.h) - y,
    )
}
fn local(b: R, host: R) -> R {
    r(b.x - host.x, b.y - host.y, b.w, b.h)
}

fn frame(icon: R, end: R, t: f32) -> R {
    let ratio = (icon.w as f32 / end.w as f32).min(icon.h as f32 / end.h as f32);
    let w = (end.w as f32 * ratio).round().max(1.) as i32;
    let h = (end.h as f32 * ratio).round().max(1.) as i32;
    let t = t.clamp(0., 1.);
    let ease = t * t * (3. - 2. * t);
    let lerp = |a: i32, b: i32| a + ((b - a) as f32 * ease).round() as i32;
    r(
        lerp(icon.center() - w / 2, end.x),
        lerp(icon.y + icon.h / 2 - h / 2, end.y),
        lerp(w, end.w),
        lerp(h, end.h),
    )
}

struct Flight {
    window: dock::Window,
    icon: R,
    end: R,
    bounds: R,
    start: Instant,
    previous: HWND,
    phase: Phase,
    // Drop the DWM registrations before the destination HWND.
    thumbnail: Thumbnail,
    _background: Option<Thumbnail>,
    _host: Host,
}

enum Phase {
    Raise,
    Restoring(Instant),
    Visible,
}

impl Flight {
    unsafe fn start(
        window: dock::Window,
        icon: R,
        previous: HWND,
        immediate: bool,
    ) -> Option<Self> {
        let h = window.id as HWND;
        if !enabled() || !dock::valid(&window) || IsWindowVisible(h) == 0 {
            return None;
        }
        let initial = destination(h, SIZE::default())?;
        if initial.w < 60 || initial.h < 40 {
            return None;
        }
        let area = union(icon, initial.inset(-32));
        if area.w > 16384 || area.h > 16384 {
            return None;
        }
        let host = Host::create(area)?;
        // For a launch or immediate switch, composite the previous window
        // behind the growing thumbnail while the real target is in front.
        let background = if immediate
            && previous != h
            && !previous.is_null()
            && IsWindowVisible(previous) != 0
            && IsIconic(previous) == 0
        {
            current(previous).and_then(|b| {
                let (thumb, _) = Thumbnail::new(&host, previous)?;
                thumb.draw(local(b, area), 255).then_some(thumb)
            })
        } else {
            None
        };
        let (thumbnail, size) = Thumbnail::new(&host, h)?;
        let end = destination(h, size)?;
        let f = Self {
            window,
            icon,
            end,
            bounds: area,
            start: Instant::now(),
            previous,
            phase: if immediate {
                Phase::Visible
            } else {
                Phase::Raise
            },
            thumbnail,
            _background: background,
            _host: host,
        };
        if !f.render(0., 180) {
            return None;
        }
        ShowWindow(f._host.0, SW_SHOWNOACTIVATE);
        Some(f)
    }

    unsafe fn render(&self, t: f32, alpha: u8) -> bool {
        self.thumbnail
            .draw(local(frame(self.icon, self.end, t), self.bounds), alpha)
    }

    unsafe fn tick(&mut self) -> bool {
        let h = self.window.id as HWND;
        if dock::pid(h) != self.window.pid || IsWindowVisible(h) == 0 {
            return false;
        }
        let front = GetForegroundWindow();
        let active = GetAncestor(front, GA_ROOTOWNER) == h;
        if !front.is_null()
            && !active
            && front != self.previous
            && dock::pid(front) != std::process::id()
        {
            return false;
        }
        let t = self.start.elapsed().as_secs_f32() / DURATION.as_secs_f32();
        let mut alpha = (180. + t * 400.).min(255.) as u8;
        if matches!(self.phase, Phase::Raise) && t >= 0.83 {
            let iconic = IsIconic(h) != 0;
            if dock::window(&self.window, false, false).is_err() {
                return false;
            }
            // Keep the full-size thumbnail over the native restore transition.
            // No changes to another process's animation settings are needed.
            self.phase = if iconic {
                Phase::Restoring(Instant::now())
            } else {
                Phase::Visible
            };
        }
        if !matches!(self.phase, Phase::Raise) && IsIconic(h) == 0 {
            if let Some(rect) = current(h).filter(|b| b.w > 0 && b.h > 0) {
                self.end = rect
            }
        }
        match self.phase {
            Phase::Restoring(sent) => {
                let dt = sent.elapsed().as_millis();
                if dt >= 235 {
                    return false;
                }
                if dt > 190 {
                    alpha = ((235 - dt) * 255 / 45) as u8
                }
            }
            Phase::Visible if t >= 1. => return false,
            _ => (),
        }
        if self.render(t, alpha) {
            return true;
        }
        if matches!(self.phase, Phase::Raise) {
            let _ = dock::window(&self.window, false, false);
        }
        false
    }
}

struct Launch {
    key: String,
    icon: R,
    previous: HWND,
    existing: Vec<isize>,
    started: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Activation {
    DuringAnimation,
    OnClick { background: HWND },
}

impl Activation {
    pub fn for_selection(full: bool, start: bool, external: Option<HWND>, previous: HWND) -> Self {
        // A launcher can close and a focused Dock can hide as soon as the
        // click is handled. Neither may cancel a pending window activation.
        if start {
            Self::OnClick {
                background: null_mut(),
            }
        } else if let Some(front) = external {
            if !full {
                return Self::DuringAnimation;
            }
            Self::OnClick { background: front }
        } else {
            Self::OnClick {
                background: previous,
            }
        }
    }
}

#[derive(Default)]
pub struct Animator {
    launch: Option<Launch>,
    flight: Option<Flight>,
}

impl Animator {
    pub fn cancel(&mut self) {
        *self = Self::default();
    }
    pub fn waiting(&self) -> bool {
        self.launch.is_some()
    }
    pub fn playing(&self) -> bool {
        self.flight.is_some()
    }
    pub unsafe fn raise(
        &mut self,
        w: &dock::Window,
        icon: Option<R>,
        close: bool,
        toggle: bool,
        activation: Activation,
    ) -> anyhow::Result<()> {
        self.cancel();
        let front = GetForegroundWindow();
        let h = w.id as HWND;
        if !close && (IsIconic(h) != 0 || GetAncestor(front, GA_ROOTOWNER) != h) {
            if let Some(origin) = icon {
                match activation {
                    Activation::DuringAnimation => {
                        self.flight = Flight::start(w.clone(), origin, front, false);
                        if self.playing() {
                            return Ok(());
                        }
                    }
                    Activation::OnClick { background } => {
                        self.flight = Flight::start(w.clone(), origin, background, true);
                    }
                }
            }
        }
        let result = dock::window(w, close, toggle);
        if result.is_err() {
            self.cancel();
        }
        result
    }

    pub unsafe fn expect(&mut self, g: &dock::Group, icon: Option<R>, previous: HWND) {
        self.cancel();
        if let Some(icon) = icon.filter(|_| enabled()) {
            self.launch = Some(Launch {
                key: g.pin.key.clone(),
                icon,
                previous,
                existing: g
                    .windows
                    .iter()
                    .filter(|w| IsIconic(w.id as HWND) == 0)
                    .map(|w| w.id)
                    .collect(),
                started: Instant::now(),
            });
        }
    }

    pub unsafe fn observe(&mut self, groups: &[dock::Group]) {
        let Some(request) = self.launch.as_ref() else {
            return;
        };
        if request.started.elapsed() > LAUNCH_TIMEOUT {
            self.launch = None;
            return;
        }
        let Some(w) = groups
            .iter()
            .find(|g| g.pin.key == request.key)
            .and_then(|g| {
                g.windows.iter().find(|w| {
                    w.active && !request.existing.contains(&w.id) && IsIconic(w.id as HWND) == 0
                })
            })
        else {
            return;
        };
        self.flight = Flight::start(w.clone(), request.icon, request.previous, true);
        self.launch = None;
    }
    pub unsafe fn tick(&mut self) {
        if self.flight.as_mut().is_some_and(|f| !f.tick()) {
            self.flight = None
        }
    }
}

#[cfg(test)]
#[path = "transition_checks.rs"]
mod tests;
