//! Decide which display a fullscreen client actually covers. Alt+Tab grouping
//! and the monitor with the largest intersection cannot answer that question.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presentation {
    pub hwnd: isize,
    pub coverage: Coverage,
    /// Signed offset used to identify a shifted client. Zero for normal coverage.
    pub strip: i32,
}

pub(super) fn covers(r: RECT, screen: RECT) -> bool {
    // DPI round trips can lose a physical pixel. Only hiding has tolerance.
    r.left <= screen.left.saturating_add(1) && r.top <= screen.top.saturating_add(1) && r.right >= screen.right.saturating_sub(1) && r.bottom >= screen.bottom.saturating_sub(1)
}

fn bounds(monitor: isize) -> Option<RECT> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(HMONITOR(monitor as _), &mut info).as_bool() }.then_some(info.rcMonitor)
}

struct Frame {
    raw: RECT,
    client: RECT,
    style: WINDOW_STYLE,
    ex: WINDOW_EX_STYLE,
    zoomed: bool,
}

impl Frame {
    fn read(w: HWND, screen: RECT) -> Option<Self> {
        Self::read_if(w, screen, |_| true)
    }

    fn read_if(w: HWND, screen: RECT, accept: impl FnOnce(RECT) -> bool) -> Option<Self> {
        unsafe {
            if w.is_invalid() || !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() || pid(w) == GetCurrentProcessId() {
                return None;
            }
            let mut raw = RECT::default();
            GetWindowRect(w, &mut raw).ok()?;
            if raw.right <= screen.left || raw.bottom <= screen.top || raw.left >= screen.right || raw.top >= screen.bottom || !accept(raw) {
                return None;
            }
            let ex = WINDOW_EX_STYLE(GetWindowLongW(w, GWL_EXSTYLE) as u32);
            if overlay_style(ex) || cloaked(w) || crate::snipping::overlay(id(w)) {
                return None;
            }
            let style = WINDOW_STYLE(GetWindowLongW(w, GWL_STYLE) as u32);
            let mut client = RECT::default();
            GetClientRect(w, &mut client).ok()?;
            if client.right <= 0 || client.bottom <= 0 || style.contains(WS_CHILD) {
                return None;
            }
            let mut origin = POINT::default();
            if !ClientToScreen(w, &mut origin).as_bool() {
                return None;
            }
            client = RECT { left: origin.x, top: origin.y, right: origin.x.checked_add(client.right)?, bottom: origin.y.checked_add(client.bottom)? };
            Some(Self { raw, client, style, ex, zoomed: IsZoomed(w).as_bool() })
        }
    }

    fn coverage(&self, name: &str, screen: RECT, strips: [i32; 2], game: impl FnOnce() -> bool) -> Option<(Coverage, i32)> {
        if excluded_surface(name) {
            return None;
        }
        if is_fullscreen_window(name, self.style, self.zoomed, self.raw, screen) {
            return Some((Coverage::Full, 0));
        }
        let ordinary = (self.ex & (WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_LAYERED)).0 == 0;
        if ordinary && self.client == self.raw {
            let local = RECT { left: 0, top: 0, right: self.raw.right - self.raw.left, bottom: self.raw.bottom - self.raw.top };
            // A popup may retain MAXIMIZE during a mode change. A decorated
            // window or a smaller client must never take this movement path.
            let popup = self.style.contains(WS_POPUP);
            let style = if popup { self.style & !WS_MAXIMIZE } else { self.style };
            for strip in strips {
                if strip_displacement(style, self.zoomed && !popup, self.raw, screen, local, strip) {
                    return Some((Coverage::Displaced, strip));
                }
            }
        }
        // Some games keep window decorations in their style while rendering
        // over the entire client. Others fit the work area they saw at startup.
        // Yield the work area to those games without stretching their window.
        let fits = strips.into_iter().filter(|s| *s != 0).any(|s| {
            let area = RECT { top: screen.top + s.max(0), bottom: screen.bottom + s.min(0), ..screen };
            self.raw == area && self.client == area && !self.style.contains(WS_CAPTION)
        });
        (ordinary && (covers(self.client, screen) || fits) && game()).then_some((Coverage::Full, 0))
    }

    // Reinstating an AppBar moves some borderless games, including ones
    // behind the active window. Ignore ordinary maximized and snapped apps.
    fn background_client(&self, name: &str, screen: RECT, strips: [i32; 2]) -> bool {
        self.raw == self.client
            && (self.style & (WS_CHILD | WS_CAPTION | WS_THICKFRAME | WS_BORDER | WS_DLGFRAME)).0 == 0
            && (self.ex & (WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE)).0 == 0
            && !excluded_surface(name)
            && (self.raw == screen || matches!(self.coverage(name, screen, strips, || false), Some((Coverage::Displaced, _))))
    }

    fn transient(&self, owned: bool) -> bool {
        owned || self.ex.contains(WS_EX_TOOLWINDOW) || self.ex.contains(WS_EX_TOPMOST) && !self.style.contains(WS_CAPTION) && !self.zoomed
    }
}

pub(super) fn classify(h: isize, monitor: isize, strip: i32) -> Option<Coverage> {
    let screen = bounds(monitor)?;
    let w = hwnd(h);
    Frame::read(w, screen)?.coverage(&class(w), screen, [strip, 0], || false).map(|p| p.0)
}

impl Lister {
    /// Check the last presentation first: a switch can arrive before the
    /// next z-order snapshot. Revalidate the live window even on a cache hit.
    /// This controls only the work area, never visibility, focus or movement.
    pub fn background_fullscreen(&self, front: isize, m: &crate::util::Monitor, previous: Option<isize>, strips: [i32; 2]) -> Option<isize> {
        let screen = bounds(m.id)?;
        let stack = self.stack.borrow();
        let mut candidates = previous.into_iter().chain(stack.iter().map(|&(h, _)| h).filter(|&h| Some(h) != previous));
        candidates.find(|&h| {
            if h == 0 || h == front || self.behind_desktop(h, m) {
                return false;
            }
            let w = hwnd(h);
            // Avoid DWM and client-area queries for unrelated windows.
            let same_size = |r: RECT| r.left == screen.left && r.right == screen.right && r.bottom - r.top == screen.bottom - screen.top;
            let Some(frame) = Frame::read_if(w, screen, same_size) else { return false };
            root_owner(h) == h && taskbar_class(w).is_some_and(|name| frame.background_client(&name, screen, strips))
        })
    }

    /// Check the live foreground first, then walk this display in z-order.
    /// A dialog over the game, a floating utility or an unrelated window on
    /// the other screen must not return the game's edge to the taskbar.
    pub fn presentation(&self, front: isize, m: &crate::util::Monitor, strips: [i32; 2], game: impl Fn(isize) -> bool) -> Option<Presentation> {
        let screen = bounds(m.id)?;
        let stack = self.stack.borrow();
        let owner = if front != 0 { root_owner(front) } else { 0 };
        let first = [(front, true), (if owner != front { owner } else { 0 }, false)];
        for (h, titled) in first.into_iter().chain(stack.iter().copied().filter(|(h, _)| *h != front && *h != owner)) {
            if h == 0 || self.behind_desktop(h, m) {
                continue;
            }
            let w = hwnd(h);
            let Some(frame) = Frame::read(w, screen) else { continue };
            let name = class(w);
            if excluded_surface(&name) {
                continue;
            }
            if let Some((coverage, strip)) = frame.coverage(&name, screen, strips, || game(h)) {
                return Some(Presentation { hwnd: h, coverage, strip });
            }
            if !titled || frame.transient(root_owner(h) != h) || unsafe { MonitorFromWindow(w, MONITOR_DEFAULTTONULL) }.0 as isize != m.id {
                continue;
            }
            // The actual foreground can replace a stale fullscreen entry
            // before Windows publishes the next window list.
            if h == front && (taskbar_class(w).is_none() || shell_overlay(h)) {
                continue;
            }
            return None;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
    const LEFT: RECT = RECT { left: -1920, top: 0, right: 0, bottom: 1080 };
    const BOTH: RECT = RECT { left: -1920, top: 0, right: 1920, bottom: 1080 };

    fn popup(raw: RECT) -> Frame {
        Frame { raw, client: raw, style: WS_POPUP | WS_VISIBLE, ex: WS_EX_APPWINDOW, zoomed: false }
    }

    fn shifted(screen: RECT, by: i32) -> RECT {
        RECT { top: screen.top + by, bottom: screen.bottom + by, ..screen }
    }

    #[test]
    fn background_rocket_league_keeps_its_display_without_covering_the_other() {
        let class = "LaunchUnrealUWindowsClient";
        let screen = PRIMARY;
        let frame = Frame { style: WINDOW_STYLE(0x94000000), ..popup(screen) };
        assert!(frame.background_client(class, screen, [58, 0]));
        assert!(!frame.background_client(class, LEFT, [58, 0]));
        assert!(popup(shifted(screen, 58)).background_client(class, screen, [58, 0]));
        assert!(popup(shifted(screen, -87)).background_client(class, screen, [58, -87]));
        assert!(!popup(shifted(screen, 26)).background_client(class, screen, [58, 0]));
    }

    #[test]
    fn desktop_windows_and_floating_layers_do_not_hold_the_work_area() {
        let protects = |f: Frame| f.background_client("Window", PRIMARY, [58, 0]);
        for ex in [WS_EX_TOOLWINDOW, WS_EX_NOACTIVATE, WS_EX_LAYERED, WS_EX_TRANSPARENT] {
            assert!(!protects(Frame { ex, ..popup(PRIMARY) }));
        }
        assert!(!protects(Frame { style: WS_CAPTION | WS_MAXIMIZE | WS_THICKFRAME, zoomed: true, ..popup(PRIMARY) }));
        assert!(!protects(Frame { client: RECT { top: 30, ..PRIMARY }, ..popup(PRIMARY) }));
        assert!(!protects(popup(RECT { top: 58, ..PRIMARY })));
        assert!(!protects(popup(BOTH)));
        assert!(!popup(PRIMARY).background_client("Progman", PRIMARY, [58, 0]));
    }

    #[test]
    fn dual_1080p_at_100_percent_yields_only_covered_outputs() {
        for (rect, expected) in [(LEFT, [true, false]), (PRIMARY, [false, true]), (BOTH, [true, true])] {
            let frame = popup(rect);
            let covered = [LEFT, PRIMARY].map(|screen| frame.coverage("GLFW30", screen, [58, 0], || false) == Some((Coverage::Full, 0)));
            assert_eq!(covered, expected);
        }
        let half = popup(RECT { left: -960, right: 960, ..PRIMARY });
        for screen in [PRIMARY, LEFT] {
            assert_eq!(half.coverage("Game", screen, [58, 0], || true), None);
        }
    }

    #[test]
    fn exact_shift_survives_settings_changes_and_handles_frameless_engines() {
        for screen in [LEFT, PRIMARY, RECT { left: 1920, top: -320, right: 3840, bottom: 760 }] {
            for style in [WS_POPUP, WS_POPUP | WS_MAXIMIZE, WINDOW_STYLE(0)] {
                for dy in [58, 116] {
                    let mut frame = popup(shifted(screen, dy));
                    frame.style = style;
                    frame.zoomed = style.contains(WS_MAXIMIZE);
                    for strips in [[58, 0], [73, 58], [-58, 58], [0, 58]] {
                        assert_eq!(frame.coverage("Game", screen, strips, || false), Some((Coverage::Displaced, 58)));
                    }
                }
            }
            let switched = popup(shifted(screen, -87));
            assert_eq!(switched.coverage("Game", screen, [-87, 0], || false), Some((Coverage::Displaced, -87)));
        }
    }

    #[test]
    fn only_hide_for_a_rounding_error_and_never_move_a_partial_or_framed_window() {
        let one = popup(shifted(PRIMARY, 1));
        assert_eq!(one.coverage("video", PRIMARY, [58, 0], || false), Some((Coverage::Full, 0)));
        for dy in [57, 59, 117, 174] {
            assert_eq!(popup(shifted(PRIMARY, dy)).coverage("App", PRIMARY, [58, 0], || false), None);
        }
        let mut frame = popup(shifted(PRIMARY, 58));
        frame.client.top += 30;
        assert_eq!(frame.coverage("App", PRIMARY, [58, 0], || true), None);
        frame.client = frame.raw;
        for style in [WS_OVERLAPPEDWINDOW, WS_POPUP | WS_BORDER, WS_POPUP | WS_THICKFRAME] {
            frame.style = style;
            assert_eq!(frame.coverage("App", PRIMARY, [58, 0], || true), None);
        }
        frame.style = WS_POPUP;
        for ex in [WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT] {
            frame.ex = ex;
            assert_eq!(frame.coverage("App", PRIMARY, [58, 0], || true), None);
        }
    }

    #[test]
    fn an_ordinary_app_fitting_the_work_area_does_not_displace_the_bar() {
        let frame = popup(RECT { top: 58, ..LEFT });
        assert_eq!(frame.coverage("App", LEFT, [58, 0], || false), None);
        assert_eq!(frame.coverage("Game", LEFT, [58, 0], || true), Some((Coverage::Full, 0)));
        let mut maximized = popup(LEFT);
        maximized.style = WS_OVERLAPPEDWINDOW | WS_MAXIMIZE;
        maximized.zoomed = true;
        maximized.client.top += 30;
        assert_eq!(maximized.coverage("App", LEFT, [58, 0], || true), None);
        maximized.client = LEFT;
        assert_eq!(maximized.coverage("Game", LEFT, [58, 0], || true), Some((Coverage::Full, 0)));
        assert_eq!(maximized.coverage("WorkerW", LEFT, [58, 0], || true), None);
    }

    #[test]
    fn owned_dialog_and_topmost_widget_do_not_block_the_game_beneath() {
        let mut f = popup(RECT { left: 100, top: 150, right: 500, bottom: 600 });
        assert!(f.transient(true));
        assert!(!f.transient(false));
        f.ex |= WS_EX_TOPMOST;
        assert!(f.transient(false));
        f.style = WS_OVERLAPPEDWINDOW;
        assert!(!f.transient(false));
    }
}
