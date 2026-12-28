//! Hiding the Windows taskbar, and always being able to bring it back.
//!
//! Before anything is hidden the original state is written to a file. As long as that file
//! exists the taskbar is ours to restore: on exit, by the guard process, or on the next start.
use crate::util::data_dir;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn note() -> PathBuf {
    data_dir().join("taskbar.txt")
}

/// The tray host of this app has the same class name and must not be touched.
fn explorer_windows(class: PCWSTR) -> impl Iterator<Item = (HWND, u32)> {
    let mut after = None;
    std::iter::from_fn(move || unsafe {
        while let Ok(h) = FindWindowExW(None, after, class, None) {
            after = Some(h);
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != GetCurrentProcessId() && crate::util::process_path(pid).is_some_and(|p| p.to_lowercase().ends_with("\\explorer.exe")) {
                return Some((h, pid));
            }
        }
        None
    })
}

pub fn explorer_bars() -> Vec<HWND> {
    [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")].into_iter().flat_map(explorer_windows).map(|(h, _)| h).collect()
}

/// A secondary taskbar can exist before the primary is available at sign-in.
/// Include the owner in case the handle is recycled after a shell restart.
pub type ExplorerId = (isize, u32);
pub fn primary() -> Option<ExplorerId> {
    explorer_windows(w!("Shell_TrayWnd")).next().map(|(h, pid)| (crate::util::id(h), pid))
}

// Commands of Explorer's taskbar. Microsoft does not document the numbers. The official ways look for the first taskbar and may find
// ours, or end in a message that no program can open this.
const RUN: usize = 401;
const SHOW_DESKTOP: usize = 407;

fn command(bar: HWND, id: usize) -> bool {
    unsafe { PostMessageW(Some(bar), WM_COMMAND, WPARAM(id), LPARAM(0)).is_ok() }
}
/// Hide all windows, or bring back those that were hidden. Explorer keeps track of them.
pub fn toggle_desktop(from_fullscreen: bool) -> bool {
    let Some(bar) = explorer_bars().first().copied() else { return false };
    // The button is deliberately non-activating. Pass the click's foreground
    // permission to Explorer itself so it can lift the desktop over the game.
    if from_fullscreen {
        let pid = crate::wins::pid(bar);
        if pid != 0 {
            unsafe {
                let _ = AllowSetForegroundWindow(pid);
            }
        }
    }
    command(bar, SHOW_DESKTOP)
}
/// Open the window that runs a command, and bring it to the front. Waits for it, so not for the interface.
pub fn run_dialog() -> bool {
    let Some(bar) = explorer_bars().first().copied() else { return false };
    let mut explorer = 0;
    unsafe { GetWindowThreadProcessId(bar, Some(&mut explorer)) };
    let dialogs = || {
        let (mut out, mut after) = (vec![], None);
        while let Ok(h) = unsafe { FindWindowExW(None, after, w!("#32770"), None) } {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
            if pid == explorer && unsafe { IsWindowVisible(h) }.as_bool() {
                out.push(h);
            }
            after = Some(h);
        }
        out
    };
    let before = dialogs();
    if !command(bar, RUN) {
        return false;
    }
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(20));
        if let Some(h) = dialogs().into_iter().find(|h| !before.contains(h)) {
            crate::util::foreground(h);
            return true;
        }
    }
    false
}

fn data(h: HWND) -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: h, ..Default::default() }
}
fn set_state(state: u32) {
    if let Some(h) = explorer_bars().first() {
        let mut d = data(*h);
        d.lParam = LPARAM(state as isize);
        unsafe { SHAppBarMessage(ABM_SETSTATE, &mut d) };
    }
}

/// Whoever asks Explorer for something waits for its answer, and on some computers that takes very long. So a thread
/// of its own does the asking, one thing after the other, and the interface never stands still for it.
fn ask(what: impl FnOnce() + Send + 'static) {
    type Job = Box<dyn FnOnce() + Send>;
    static ASKER: OnceLock<Sender<Job>> = OnceLock::new();
    let asker = ASKER.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        crate::util::thread("taskbar", move || rx.into_iter().for_each(|job| job()));
        tx
    });
    let _ = asker.send(Box::new(what));
}
/// Wait until all that was asked so far is done, but not for longer than that.
pub fn finish(time: Duration) -> bool {
    let (tx, rx) = channel();
    ask(move || {
        let _ = tx.send(());
    });
    let since = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(5)) {
            Ok(()) => return true,
            Err(RecvTimeoutError::Timeout) if since.elapsed() < time => unsafe {
                // Explorer may be waiting for one of our windows itself. This lets them answer, and nothing else.
                let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
            },
            Err(_) => return false,
        }
    }
}

/// It is being given back, so nobody may hide it again.
static RETURNED: AtomicBool = AtomicBool::new(false);

pub fn hidden() -> bool {
    note().exists()
}
pub fn hide(expected: ExplorerId) {
    ask(move || {
        // A missing taskbar would make ABM_GETSTATE look like a genuine zero.
        if primary() != Some(expected) {
            return;
        }
        let state = (!hidden()).then(|| unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data(HWND::default())) } as u32);
        if state.is_some_and(|s| desktop_bar_core::store::write_atomic(&note(), s.to_string().as_bytes()).is_err()) {
            return;
        }
        RETURNED.store(false, SeqCst);
        // Out of sight first: that needs no answer.
        cover();
        set_state(ABS_AUTOHIDE);
        cover();
    });
}
/// Hide what Explorer has shown again.
pub fn cover() {
    if RETURNED.load(SeqCst) || !hidden() {
        return;
    }
    for h in explorer_bars() {
        unsafe {
            if IsWindowVisible(h).as_bool() {
                // Not waiting: if Explorer hangs, the bar must not hang with it.
                let _ = ShowWindowAsync(h, SW_HIDE);
            }
        }
    }
}
/// After Explorer restarted: its new taskbar knows nothing of the old one.
pub fn cover_again() {
    cover();
    ask(|| {
        if !RETURNED.load(SeqCst) && hidden() {
            set_state(ABS_AUTOHIDE);
            cover();
        }
    });
}
/// Put everything back, without waiting for Explorer longer than that. The guard does what is not done by then.
pub fn give_back(time: Duration) {
    ask(restore);
    if !time.is_zero() {
        finish(time);
    }
}
/// Put everything back. Safe to call at any time, from any process, but it waits for Explorer.
pub fn restore() {
    let Ok(t) = std::fs::read_to_string(note()) else { return };
    let bars = explorer_bars();
    if bars.is_empty() {
        // Explorer is not running; it will start with a visible taskbar and the note stays for later.
        return;
    }
    RETURNED.store(true, SeqCst);
    let show = || {
        for h in &bars {
            unsafe {
                let _ = ShowWindowAsync(*h, SW_SHOWNA);
            }
        }
    };
    show();
    set_state(t.trim().parse().unwrap_or(ABS_ALWAYSONTOP));
    // Not before Explorer has answered. If it never does, there still is something for the guard to go by.
    let _ = std::fs::remove_file(note());
    // Another copy that is still running may have hidden it in the meantime.
    show();
}

/// A taskbar that hides itself can come back stuck in view, until the pointer passes over it.
/// Called once things have calmed down after `restore`.
pub fn settle() {
    let stuck = || unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        explorer_bars().into_iter().any(|h| {
            let mut r = RECT::default();
            let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let ok = IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut r).is_ok() && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool();
            let s = m.rcMonitor;
            let inside = (r.right.min(s.right) - r.left.max(s.left)).max(0) * (r.bottom.min(s.bottom) - r.top.max(s.top)).max(0);
            // In use, or meant to be there: not stuck.
            ok && inside * 2 > (r.right - r.left) * (r.bottom - r.top) && !PtInRect(&r, p).as_bool()
        })
    };
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data(HWND::default())) } as u32;
    if state & ABS_AUTOHIDE != 0 && !hidden() && stuck() {
        set_state(ABS_ALWAYSONTOP);
        set_state(state);
    }
}

/// The screen-edge rectangle a strip reserves on `m`.
pub fn strip_rect(m: &crate::util::Monitor, top: bool, height: i32) -> RECT {
    let h = height.max(0);
    let (from, to) = if top { (m.y, m.y + h) } else { (m.y + m.h - h, m.y + m.h) };
    RECT { left: m.x, top: from, right: m.x + m.w, bottom: to }
}

/// Whether `work` (`left, top, right, bottom`) still overlaps the reserved edge strip.
pub fn strip_uncovered(work: (i32, i32, i32, i32), m: &crate::util::Monitor, top: bool, height: i32) -> bool {
    if height <= 0 {
        return false;
    }
    if top {
        work.1 < m.y + height
    } else {
        work.3 > m.y + m.h - height
    }
}

/// Current work area of `monitor` as `(left, top, right, bottom)`.
pub fn work_area(monitor: isize) -> Option<(i32, i32, i32, i32)> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(HMONITOR(monitor as _), &mut info).as_bool() }.then(|| {
        let r = info.rcWork;
        (r.left, r.top, r.right, r.bottom)
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    monitor: isize,
    screen: RECT,
    dpi: u32,
    top: bool,
    rc: RECT,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StripAction {
    Register,
    Move,
    Pending,
    Ready,
}

fn own_window(h: HWND) -> bool {
    let mut owner = 0;
    unsafe { IsWindow(Some(h)).as_bool() && GetWindowThreadProcessId(h, Some(&mut owner)) != 0 && owner == GetCurrentProcessId() }
}

impl Placement {
    fn new(m: &crate::util::Monitor, top: bool, height: i32) -> Self {
        let screen = RECT { left: m.x, top: m.y, right: m.x + m.w, bottom: m.y + m.h };
        Self { monitor: m.id, screen, dpi: (m.scale * 96.0).round() as u32, top, rc: strip_rect(m, top, height) }
    }

    fn matches(self, id: isize, screen: RECT, dpi: u32) -> bool {
        self.monitor == id && self.screen == screen && self.dpi == dpi
    }

    /// A display transition can move the window or reuse the same monitor
    /// handle with different bounds before the shell thread gets to this job.
    fn current(self, h: HWND) -> bool {
        if !own_window(h) {
            return false;
        }
        unsafe {
            let m = MonitorFromWindow(h, MONITOR_DEFAULTTONULL);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(m, &mut info).as_bool() {
                return false;
            }
            let (mut dx, mut dy) = (96, 96);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            self.matches(m.0 as isize, info.rcMonitor, dx)
        }
    }

    fn action(self, previous: Option<Self>, applied: Option<bool>, uncovered: impl FnOnce() -> bool) -> StripAction {
        match previous {
            None => StripAction::Register,
            Some(old) if old == self && applied.is_none() => StripAction::Pending,
            // A skipped or superseded job may never have sent ABM_NEW.
            Some(_) if applied != Some(true) => StripAction::Register,
            Some(old) if old != self => StripAction::Move,
            Some(_) if uncovered() => StripAction::Register,
            Some(_) => StripAction::Ready,
        }
    }
}

/// Reserves a strip along the screen edge, so maximised windows do not go under the bar.
pub struct Strip {
    hwnd: isize,
    message: u32,
    placement: Option<Placement>,
    /// Unset while queued. A skipped job must be retried even if a different
    /// appbar currently covers this edge of the work area.
    applied: Arc<OnceLock<bool>>,
}
impl Strip {
    pub fn new(hwnd: isize, message: u32) -> Strip {
        Strip { hwnd, message, placement: None, applied: Arc::default() }
    }
    /// Only an acknowledged, still intact edge can safely remain registered
    /// when a fullscreen window appears. Do not queue a new request here.
    pub fn settled(&self) -> bool {
        self.applied.get() == Some(&true) && self.placement.is_some_and(|p| work_area(p.monitor).is_some_and(|w| if p.top { w.1 == p.rc.bottom } else { w.3 == p.rc.top }))
    }

    /// Re-announcing the same position makes Explorer lay out other apps again.
    /// Only do that if a work-area check explicitly requests a repair.
    pub fn set(&mut self, m: &crate::util::Monitor, top: bool, height: i32) -> bool {
        matches!(self.request(Placement::new(m, top, height), || false), StripAction::Register | StripAction::Move)
    }

    /// True if a launch should wait briefly for Explorer. An existing request
    /// can still be running when a position-change notification arrives.
    pub fn ensure(&mut self, m: &crate::util::Monitor, top: bool, height: i32) -> bool {
        let uncovered = || work_area(m.id).is_some_and(|work| strip_uncovered(work, m, top, height));
        self.request(Placement::new(m, top, height), uncovered) != StripAction::Ready
    }

    fn request(&mut self, next: Placement, uncovered: impl FnOnce() -> bool) -> StripAction {
        let action = next.action(self.placement, self.applied.get().copied(), uncovered);
        if matches!(action, StripAction::Pending | StripAction::Ready) {
            return action;
        }
        let (hwnd, message) = (self.hwnd, self.message);
        self.placement = Some(next);
        // Dropping the strip for fullscreen or replacing this request cancels
        // any position change still waiting behind Explorer.
        self.applied = Arc::default();
        let job = Arc::downgrade(&self.applied);
        ask(move || {
            let h = crate::util::hwnd(hwnd);
            let current = || job.strong_count() != 0 && next.current(h);
            let mut valid = current();
            if valid && action == StripAction::Register {
                let mut registration = data(h);
                registration.uCallbackMessage = message;
                // ABM_NEW preserves an existing registration and can itself block.
                unsafe { SHAppBarMessage(ABM_NEW, &mut registration) };
                valid = current();
            }
            let mut d = data(h);
            d.uEdge = if next.top { ABE_TOP } else { ABE_BOTTOM };
            d.rc = next.rc;
            let sent = valid && unsafe { SHAppBarMessage(ABM_SETPOS, &mut d) != 0 };
            if let Some(done) = job.upgrade() {
                let _ = done.set(sent);
            }
        });
        action
    }
}
impl Drop for Strip {
    fn drop(&mut self) {
        let h = self.hwnd;
        ask(move || {
            let h = crate::util::hwnd(h);
            // Removal must still work if the display has already gone away.
            if own_window(h) {
                unsafe { SHAppBarMessage(ABM_REMOVE, &mut data(h)) };
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "shows the real desktop twice, run with Desktop Bar replacing the taskbar"]
    fn show_desktop_minimizes_and_restores_a_window() {
        unsafe {
            let h = CreateWindowExW(WS_EX_APPWINDOW, w!("STATIC"), w!("Desktop Bar test"), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 80, 80, 240, 100, None, None, None, None).unwrap();
            let settle = || {
                let until = Instant::now() + Duration::from_millis(800);
                while Instant::now() < until {
                    let mut msg = MSG::default();
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            };
            settle();
            for minimized in [true, false] {
                assert!(toggle_desktop(false));
                settle();
                assert_eq!(IsIconic(h).as_bool(), minimized);
            }
            DestroyWindow(h).unwrap();
        }
    }

    #[test]
    fn repeated_reservations_wait_for_a_pending_request_and_repair_a_lost_strip_once() {
        let m = crate::util::Monitor { id: 7, name: String::new(), x: -1920, y: 200, w: 1920, h: 1080, scale: 1.25, primary: false };
        let top = Placement::new(&m, true, 73);
        let ready = || strip_uncovered((-1920, 273, 0, 1280), &m, true, 73);
        let lost = || strip_uncovered((-1920, 200, 0, 1280), &m, true, 73);
        assert_eq!(top.action(None, None, ready), StripAction::Register);
        // An in-flight request needs a wait, never a duplicate or a premature work-area query.
        assert_eq!(top.action(Some(top), None, || panic!("still queued")), StripAction::Pending);
        assert_eq!(top.action(Some(top), Some(true), ready), StripAction::Ready);
        assert_eq!(top.action(Some(top), Some(true), lost), StripAction::Register);
        assert_eq!(top.action(Some(top), None, lost), StripAction::Pending);
        assert_eq!(top.action(Some(top), Some(true), ready), StripAction::Ready);
        // A change in display, edge or height must still take effect.
        for next in [Placement::new(&m, false, 73), Placement::new(&m, true, 87), Placement { monitor: 8, ..top }] {
            assert_eq!(next.action(Some(top), Some(true), lost), StripAction::Move);
            assert_eq!(next.action(Some(top), None, lost), StripAction::Register);
        }
    }

    #[test]
    fn stale_display_jobs_retry_after_a_mode_switch_even_if_the_strip_rectangle_is_unchanged() {
        let left = crate::util::Monitor { id: 2, name: String::new(), x: -1920, y: -120, w: 1920, h: 1080, scale: 1.25, primary: false };
        let primary = RECT { left: 0, top: 0, right: 2560, bottom: 1440 };
        let screen = RECT { left: -1920, top: -120, right: 0, bottom: 960 };
        let top = Placement::new(&left, true, 73);
        assert!(top.matches(2, screen, 120));
        assert!(!top.matches(1, primary, 96));
        assert!(!top.matches(1, screen, 120));
        assert!(!top.matches(2, screen, 96));
        // A game changed the height, leaving the top strip itself unchanged.
        let resized = Placement::new(&crate::util::Monitor { h: 1200, ..left }, true, 73);
        assert_eq!(top.rc, resized.rc);
        assert!(!top.matches(2, resized.screen, 120));
        assert_eq!(top.action(Some(top), Some(false), || false), StripAction::Register);
        assert_eq!(resized.action(Some(top), Some(false), || false), StripAction::Register);
        assert_eq!(resized.action(Some(resized), Some(true), || false), StripAction::Ready);
    }

    #[test]
    fn strip_rect_and_work_area_check_top_and_bottom() {
        let m = crate::util::Monitor { id: 1, name: String::new(), x: -1920, y: 120, w: 1920, h: 1200, scale: 1.0, primary: false };
        let bottom = strip_rect(&m, false, 60);
        assert_eq!((bottom.left, bottom.top, bottom.right, bottom.bottom), (-1920, 1260, 0, 1320));
        let top = strip_rect(&m, true, 60);
        assert_eq!((top.left, top.top, top.right, top.bottom), (-1920, 120, 0, 180));

        // Full monitor work area leaves the strip uncovered.
        assert!(strip_uncovered((-1920, 120, 0, 1320), &m, false, 60));
        assert!(strip_uncovered((-1920, 120, 0, 1320), &m, true, 60));
        // Exact reservation or extra space reserved by another bar is covered.
        assert!(!strip_uncovered((-1920, 120, 0, 1260), &m, false, 60));
        assert!(!strip_uncovered((-1920, 120, 0, 1200), &m, false, 60));
        assert!(!strip_uncovered((-1920, 180, 0, 1320), &m, true, 60));
        assert!(!strip_uncovered((-1920, 220, 0, 1320), &m, true, 60));
        assert!(!strip_uncovered((-1920, 120, 0, 1320), &m, false, 0));
    }
    #[test]
    #[ignore = "opens a window of Windows for a moment"]
    fn the_run_window_comes_to_the_front() {
        assert!(run_dialog());
        std::thread::sleep(Duration::from_millis(200));
        unsafe {
            let h = GetForegroundWindow();
            let mut name = [0; 20];
            let n = GetClassNameW(h, &mut name) as usize;
            assert_eq!(String::from_utf16_lossy(&name[..n]), "#32770");
            PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
        }
    }
    #[test]
    fn nobody_waits_for_an_explorer_that_does_not_answer() {
        let (tx, rx) = channel::<()>();
        let (done, order) = channel();
        let first = done.clone();
        ask(move || {
            let _ = rx.recv();
            let _ = first.send(1);
        });
        ask(move || {
            let _ = done.send(2);
        });
        assert!(!finish(Duration::from_millis(30)), "it is still busy, and we go on");
        drop(tx);
        assert!(finish(Duration::from_secs(5)));
        assert_eq!(order.iter().collect::<Vec<_>>(), [1, 2]);
    }
}
