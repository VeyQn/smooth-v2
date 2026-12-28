//! Custom maximized frames can paint an invisible resize border into the
//! transparent gap. Changing the frame never resizes the app. On exit,
//! return any verified virtual insets to Explorer's actual work area.
use super::*;

const MARKER: PCWSTR = w!("DesktopBar.MicaFrame.v1");
const INACTIVE: PCWSTR = w!("DesktopBar.InactiveFrame.v1");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frame {
    Mica,
    Custom,
}

impl Frame {
    fn marker(self) -> PCWSTR {
        match self {
            Self::Mica => MARKER,
            Self::Custom => INACTIVE,
        }
    }
}

fn number(w: HWND, attr: DWMWINDOWATTRIBUTE) -> Option<i32> {
    let mut n = 0i32;
    unsafe { DwmGetWindowAttribute(w, attr, (&mut n as *mut i32).cast(), size_of::<i32>() as u32).ok()? };
    Some(n)
}

fn set(w: HWND, attr: DWMWINDOWATTRIBUTE, n: i32) -> bool {
    unsafe { DwmSetWindowAttribute(w, attr, (&n as *const i32).cast(), size_of::<i32>() as u32).is_ok() }
}

fn frame(style: WINDOW_STYLE, ex: WINDOW_EX_STYLE, class: &str) -> Option<Frame> {
    if !ex.contains(WS_EX_NOREDIRECTIONBITMAP) || (ex & (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE)).0 != 0 || !style.contains(WS_MINIMIZEBOX) {
        return None;
    }
    if !style.contains(WS_SYSMENU) && class.starts_with("Chrome_WidgetWin_") {
        Some(Frame::Mica)
    } else if class == "Zed::Window" && style.contains(WS_SYSMENU) && ex.contains(WS_EX_APPWINDOW | WS_EX_WINDOWEDGE) {
        // The custom frame also used by Discord has a real system menu
        // and a full-height client. Its inactive border can paint even
        // with a settled Windows AppBar and no fullscreen presentation.
        Some(Frame::Custom)
    } else {
        None
    }
}

fn fits(style: WINDOW_STYLE, raw: RECT, client: RECT, screen: RECT, strip: i32, kind: Frame) -> bool {
    let pad = screen.left.saturating_sub(raw.left);
    if !(1..=48).contains(&pad) {
        return false;
    }
    let bounds = RECT { left: raw.left, top: screen.top.saturating_sub(pad), right: raw.right, bottom: screen.bottom.saturating_add(pad) };
    let area = RECT { top: screen.top.saturating_add(strip.max(0)), bottom: screen.bottom.saturating_add(strip.min(0)), ..screen };
    inset_maximized(style, bounds, screen, strip) == Some(raw)
        && client.left == area.left
        && client.right == area.right
        && client.top == area.top
        && (0..=if kind == Frame::Custom { 0 } else { 2 }).contains(&area.bottom.saturating_sub(client.bottom))
}

// Only padded frames participate in DWM trimming. Steam has no resize
// padding to suppress, but must give back its virtual inset on exit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Padded(Frame),
    Steam,
}

#[derive(Clone, Copy)]
struct Measured {
    owner: u32,
    layout: Layout,
    style: WINDOW_STYLE,
    raw: RECT,
    client: RECT,
    screen: RECT,
    work: RECT,
}

impl Measured {
    fn at_edge(&self, strip: i32) -> bool {
        match self.layout {
            Layout::Padded(kind) => fits(self.style, self.raw, self.client, self.screen, strip, kind),
            Layout::Steam => strip_area(self.screen, strip).and_then(|area| steam::gap(area, self.raw)).is_some(),
        }
    }
}

enum Check {
    Trim(i32),
    Exit,
}

fn measure(w: HWND, monitor: isize, check: Check) -> Option<Measured> {
    unsafe {
        if !IsZoomed(w).as_bool() || IsIconic(w).as_bool() || !IsWindowVisible(w).as_bool() {
            return None;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(w, GWL_EXSTYLE) as u32);
        let style = WINDOW_STYLE(GetWindowLongW(w, GWL_STYLE) as u32);
        let layout = if matches!(check, Check::Exit) && steam::style(style) {
            Layout::Steam
        } else {
            if !ex.contains(WS_EX_NOREDIRECTIONBITMAP) {
                return None;
            }
            Layout::Padded(frame(style, ex, &class(w))?)
        };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut raw = RECT::default();
        let m = MonitorFromWindow(w, MONITOR_DEFAULTTONULL);
        if m.0 as isize != monitor || !GetMonitorInfoW(m, &mut info).as_bool() {
            return None;
        }
        // Preserve the cheap foreground rejection on the frequent refresh
        // path. A virtual edge over a game still needs the active Mica fix.
        if matches!(check, Check::Trim(_)) && (layout == Layout::Padded(Frame::Custom) || info.rcWork != info.rcMonitor) && GetForegroundWindow() == w {
            return None;
        }
        GetWindowRect(w, &mut raw).ok()?;
        let client = client_bounds(w)?;
        if layout == Layout::Steam && (raw != client || !steam::desktop_host(w, style, ex, &class(w))) {
            return None;
        }
        let owner = pid(w);
        let measured = Measured { owner, layout, style, raw, client, screen: info.rcMonitor, work: info.rcWork };
        if matches!(check, Check::Trim(strip) if !measured.at_edge(strip)) {
            return None;
        }
        if cloaked(w) || moving_or_sizing(w) || GetWindow(w, GW_OWNER).is_ok_and(|h| !h.is_invalid()) {
            return None;
        }
        (owner != 0 && owner != GetCurrentProcessId()).then_some(measured)
    }
}

/// Explorer knows nothing about the inset used over a background game.
/// It may restore the full height but keep the old vertical offset.
/// Retain the measurement only across the call that gives the taskbar back.
pub struct VirtualFrame {
    h: isize,
    monitor: isize,
    strip: i32,
    before: Measured,
}

fn padded(area: RECT, pad: i32) -> Option<RECT> {
    Some(RECT { left: area.left.checked_sub(pad)?, top: area.top.checked_sub(pad)?, right: area.right.checked_add(pad)?, bottom: area.bottom.checked_add(pad)? })
}

impl VirtualFrame {
    pub fn capture(win: &Win, strip: i32, game_pid: u32, games: &[String]) -> Option<Self> {
        if win.minimized || win.pid == game_pid {
            return None;
        }
        let before = measure(hwnd(win.hwnd), win.monitor, Check::Exit)?;
        // Check DWM while Steam is still on screen. After Explorer shifts
        // it below the monitor DWM can subtract the resize border, so the
        // exact translation check uses the window and client bounds.
        if before.owner != win.pid
            || before.work != before.screen
            || !before.at_edge(strip)
            || (before.layout == Layout::Steam && visible_frame(hwnd(win.hwnd)) != Some(before.raw))
            || known_game(win.hwnd, Some(&win.exe), games)
            || (foreground() == win.hwnd && game_running())
        {
            return None;
        }
        Some(Self { h: win.hwnd, monitor: win.monitor, strip, before })
    }

    fn target(&self, now: &Measured) -> Option<RECT> {
        let old = &self.before;
        let (screen, work) = (now.screen, now.work);
        if now.owner != old.owner
            || now.layout != old.layout
            || now.style != old.style
            || screen != old.screen
            || work.left < screen.left
            || work.right > screen.right
            || work.top < screen.top
            || work.bottom > screen.bottom
            || work.top >= work.bottom
            || work.left >= work.right
        {
            return None;
        }
        let gap = bottom_gap(strip_area(screen, self.strip)?, old.client)?;
        let (target, inside) = match old.layout {
            Layout::Padded(_) => {
                let pad = screen.left.checked_sub(old.raw.left)?;
                (padded(work, pad)?, padded(now.raw, -pad)?)
            }
            Layout::Steam => {
                // The gap is outside the SDL window. Restore the logical
                // edge for the displacement check and preserve the gap.
                (steam::shorten(work, gap)?, RECT { bottom: now.raw.bottom.checked_add(gap)?, ..now.raw })
            }
        };
        if now.raw == target {
            return None;
        }
        // Reject further changes to the client, including entering fullscreen.
        if bottom_gap(inside, now.client)? != gap {
            return None;
        }
        let shifted =
            |area: RECT| area.top.checked_add(self.strip) == Some(inside.top) && area.bottom.checked_add(self.strip) == Some(inside.bottom) && area.left == inside.left && area.right == inside.right;
        (now.raw == old.raw || shifted(screen) || shifted(work)).then_some(target)
    }

    pub fn restore(self) {
        let Some(now) = measure(hwnd(self.h), self.monitor, Check::Exit) else { return };
        let Some(fit) = self.target(&now) else { return };
        // Recheck process, monitor, placement, and drag state before posting.
        // Never bring the window forward or wait for its UI thread.
        DesktopFit {
            h: self.h,
            guard: FitGuard::Foreground,
            monitor: self.monitor,
            strip: self.strip,
            process: now.owner,
            screen: now.screen,
            work: now.work,
            style: now.style,
            flags: SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS | SWP_NOSENDCHANGING,
            raw: now.raw,
            fit,
        }
        .place();
    }
}

fn marked(w: HWND, owner: u32, kind: Frame) -> bool {
    owner != 0 && unsafe { GetPropW(w, kind.marker()).0 as usize == owner as usize } && pid(w) == owner
}

fn restore(w: HWND, owner: u32, kind: Frame) {
    if !marked(w, owner, kind) {
        return;
    }
    // Restore only the values still set by us. Windows exposes the enabled
    // state but not the original policy, so return to the window-style default.
    if number(w, DWMWA_NCRENDERING_ENABLED) == Some(0) {
        set(w, DWMWA_NCRENDERING_POLICY, DWMNCRP_USEWINDOWSTYLE.0);
    }
    if kind == Frame::Mica && number(w, DWMWA_SYSTEMBACKDROP_TYPE) == Some(DWMSBT_NONE.0) {
        set(w, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW.0);
    }
    unsafe {
        let _ = RemovePropW(w, kind.marker());
    }
}

fn trim(w: HWND, owner: u32, kind: Frame) -> bool {
    let backdrop = if kind == Frame::Mica { DWMSBT_MAINWINDOW } else { DWMSBT_AUTO };
    if number(w, DWMWA_SYSTEMBACKDROP_TYPE) != Some(backdrop.0) || number(w, DWMWA_NCRENDERING_ENABLED) != Some(1) {
        return false;
    }
    unsafe {
        // Check only on first acquisition. Windows may install its own
        // full rectangle when non-client rendering changes.
        if GetWindowRgnBox(w, &mut RECT::default()) != RGN_ERROR || !GetPropW(w, kind.marker()).is_invalid() || SetPropW(w, kind.marker(), Some(HANDLE(owner as usize as _))).is_err() {
            return false;
        }
    }
    if (kind == Frame::Custom || set(w, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE.0)) && set(w, DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED.0) {
        true
    } else {
        restore(w, owner, kind);
        false
    }
}

#[derive(Default)]
pub struct FrameEdges {
    active: HashMap<isize, (u32, Frame, bool)>,
}

impl FrameEdges {
    /// Targets are task windows, their display and the signed reserved height.
    pub fn refresh(&mut self, targets: impl IntoIterator<Item = (isize, isize, i32)>) {
        for (h, monitor, strip) in targets {
            let w = hwnd(h);
            let Some(Measured { owner, layout: Layout::Padded(kind), .. }) = measure(w, monitor, Check::Trim(strip)) else { continue };
            if let Some((saved, previous, keep)) = self.active.get_mut(&h) {
                if *saved == owner && *previous == kind && marked(w, owner, kind) {
                    if number(w, DWMWA_NCRENDERING_ENABLED) == Some(1) {
                        set(w, DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED.0);
                    }
                    *keep = true;
                    continue;
                }
            }
            if trim(w, owner, kind) {
                self.active.insert(h, (owner, kind, true));
            }
        }
        self.active.retain(|&h, (owner, kind, keep)| {
            if std::mem::take(keep) {
                return true;
            }
            restore(hwnd(h), *owner, *kind);
            false
        });
    }

    /// Window properties survive an unexpected exit but not HWND destruction.
    pub fn recover() {
        unsafe extern "system" fn visit(w: HWND, _: LPARAM) -> BOOL {
            for kind in [Frame::Mica, Frame::Custom] {
                let owner = unsafe { GetPropW(w, kind.marker()) }.0 as usize as u32;
                if owner != 0
                    && match kind {
                        Frame::Mica => class(w).starts_with("Chrome_WidgetWin_"),
                        Frame::Custom => class(w) == "Zed::Window",
                    }
                {
                    restore(w, owner, kind);
                }
            }
            true.into()
        }
        unsafe {
            let _ = EnumWindows(Some(visit), LPARAM(0));
        }
    }
}

impl Drop for FrameEdges {
    fn drop(&mut self) {
        self.refresh([]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches_edge(style: WINDOW_STYLE, ex: WINDOW_EX_STYLE, raw: RECT, client: RECT, screen: RECT, strip: i32) -> bool {
        frame(style, ex, "Chrome_WidgetWin_1").is_some_and(|kind| fits(style, raw, client, screen, strip, kind))
    }

    fn custom_at(screen: RECT, strip: i32, pad: i32, gap: i32) -> VirtualFrame {
        let area = strip_area(screen, strip).unwrap();
        let before = Measured {
            owner: 7,
            layout: Layout::Padded(if gap == 0 { Frame::Custom } else { Frame::Mica }),
            style: WINDOW_STYLE(if gap == 0 { 0x15cf0000 } else { 0x15c70000 }),
            raw: padded(area, pad).unwrap(),
            client: RECT { bottom: area.bottom - gap, ..area },
            screen,
            work: screen,
        };
        assert!(before.at_edge(strip));
        VirtualFrame { h: 10, monitor: 1, strip, before }
    }

    #[test]
    fn exiting_with_a_background_game_removes_only_the_virtual_offset() {
        for (x, y, pad) in [(0, 0, 8), (-1920, 0, 10), (0, -1080, 12), (2560, 345, 16)] {
            let screen = RECT { left: x, top: y, right: x + 1920, bottom: y + 1080 };
            for strip in [30, 58, 87, 116, -30, -58, -87, -116] {
                for gap in [0, 1, 2] {
                    let frame = custom_at(screen, strip, pad, gap);
                    for work in [screen, RECT { bottom: screen.bottom - 48, ..screen }, RECT { top: y + 72, ..screen }, RECT { left: x + 60, ..screen }] {
                        let expected = padded(work, pad).unwrap();
                        let now = Measured { work, ..frame.before };
                        assert_eq!(frame.target(&now), Some(expected));
                        for base in [screen, work] {
                            let shifted = RECT { top: base.top + strip, bottom: base.bottom + strip, ..base };
                            let moved = Measured { raw: padded(shifted, pad).unwrap(), client: RECT { bottom: shifted.bottom - gap, ..shifted }, ..now };
                            assert_eq!(frame.target(&moved), Some(expected));
                        }
                        let done = Measured { raw: expected, client: RECT { bottom: work.bottom - gap, ..work }, ..now };
                        assert_eq!(frame.target(&done), None);
                    }
                }
            }
        }
    }

    #[test]
    fn exiting_with_steam_preserves_its_gap_and_ignores_mode_changes() {
        for screen in [RECT { left: 0, top: 0, right: 1920, bottom: 1080 }, RECT { left: -2560, top: -90, right: 0, bottom: 1350 }] {
            for strip in [30, -30, 58, -58, 87, -87, 116, -116] {
                for gap in 1..=4 {
                    let raw = steam::shorten(strip_area(screen, strip).unwrap(), gap).unwrap();
                    let before = Measured { owner: 7, layout: Layout::Steam, style: WINDOW_STYLE(0x95cf0000), raw, client: raw, screen, work: screen };
                    assert!(before.at_edge(strip));
                    assert!(!before.at_edge(-strip));
                    let frame = VirtualFrame { h: 10, monitor: 1, strip, before };
                    for work in [screen, RECT { bottom: screen.bottom - 48, ..screen }, RECT { left: screen.left + 60, ..screen }] {
                        let expected = steam::shorten(work, gap).unwrap();
                        let now = Measured { work, ..before };
                        assert_eq!(frame.target(&now), Some(expected));
                        for base in [screen, work] {
                            let shifted = RECT { top: base.top + strip, bottom: base.bottom + strip - gap, ..base };
                            assert_eq!(frame.target(&Measured { raw: shifted, client: shifted, ..now }), Some(expected));
                        }
                        for other in [expected, screen, RECT { top: raw.top + 1, ..raw }, RECT { bottom: raw.bottom + 1, ..raw }] {
                            assert_eq!(frame.target(&Measured { raw: other, client: other, ..now }), None);
                        }
                        assert!(frame.target(&Measured { owner: 8, ..now }).is_none());
                        assert!(frame.target(&Measured { style: WS_POPUP, ..now }).is_none());
                        assert!(frame.target(&Measured { client: screen, ..now }).is_none());
                    }
                }
            }
        }
    }

    #[test]
    fn quitting_with_discord_shifted_by_58_pixels_respects_the_native_taskbar() {
        let screen = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let frame = custom_at(screen, 58, 8, 0);
        let restored = Measured { work: RECT { bottom: 1032, ..screen }, raw: RECT { left: -8, top: 50, right: 1928, bottom: 1146 }, client: RECT { top: 58, bottom: 1138, ..screen }, ..frame.before };
        assert_eq!(frame.target(&restored), Some(RECT { left: -8, top: -8, right: 1928, bottom: 1040 }));
    }

    #[test]
    fn exit_leaves_replaced_moved_and_fullscreen_windows_alone() {
        let screen = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let frame = custom_at(screen, 58, 8, 0);
        let now = Measured { work: RECT { bottom: 1032, ..screen }, ..frame.before };
        for other in [
            Measured { owner: 12, ..now },
            Measured { layout: Layout::Padded(Frame::Mica), ..now },
            Measured { style: now.style & !WS_MAXIMIZE, ..now },
            Measured { screen: RECT { bottom: 1200, ..screen }, ..now },
            Measured { work: RECT { top: -1, ..screen }, ..now },
            Measured { work: RECT { bottom: 0, ..screen }, ..now },
            Measured { raw: screen, client: screen, ..now },
            Measured { raw: padded(screen, 8).unwrap(), client: screen, ..now },
            Measured { client: RECT { bottom: 1078, ..now.client }, ..now },
            Measured { raw: RECT { top: 51, ..now.raw }, client: RECT { top: 59, ..now.client }, ..now },
            Measured { raw: RECT { bottom: 1146, ..now.raw }, client: RECT { bottom: 1135, ..now.client }, ..now },
        ] {
            assert_eq!(frame.target(&other), None);
        }
    }

    #[test]
    fn custom_inactive_border_requires_a_full_client_at_the_precise_bar_edge() {
        let style = WINDOW_STYLE(0x15cf0000);
        let ex = WINDOW_EX_STYLE(0x00240100);
        let kind = frame(style, ex, "Zed::Window").unwrap();
        assert_eq!(kind, Frame::Custom);
        assert_eq!(frame(style, ex, "Other"), None);
        assert_eq!(frame(style, ex, "Chrome_WidgetWin_1"), None);
        for changed in [ex | WS_EX_TRANSPARENT, ex | WS_EX_LAYERED, ex & !WS_EX_APPWINDOW, ex & !WS_EX_WINDOWEDGE] {
            assert_eq!(frame(style, changed, "Zed::Window"), None);
        }
        for (x, y, pad) in [(0, 0, 8), (-1920, 0, 12), (1920, -1080, 16)] {
            let screen = RECT { left: x, top: y, right: x + 1920, bottom: y + 1080 };
            for strip in [58i32, 30, -58, -30] {
                let client = RECT { top: y + strip.max(0), bottom: screen.bottom + strip.min(0), ..screen };
                let raw = RECT { left: x - pad, top: client.top - pad, right: client.right + pad, bottom: client.bottom + pad };
                assert!(fits(style, raw, client, screen, strip, kind));
                assert!(!fits(style, raw, client, screen, -strip, kind));
                assert!(!fits(style, raw, screen, screen, strip, kind));
                assert!(!fits(style, raw, RECT { bottom: client.bottom - 1, ..client }, screen, strip, kind));
                assert!(!fits(style & !WS_MAXIMIZE, raw, client, screen, strip, kind));
                assert!(!fits(style | WS_POPUP, raw, client, screen, strip, kind));
            }
        }
    }

    #[test]
    fn only_the_padded_custom_frame_at_the_reserved_edge_qualifies() {
        let style = WINDOW_STYLE(0x15c70000);
        let ex = WINDOW_EX_STYLE(0x00200100);
        let screen = RECT { left: -1920, top: 0, right: 0, bottom: 1080 };
        for strip in [58i32, 30, -58, -30] {
            let top = strip.max(0);
            let bottom = screen.bottom + strip.min(0);
            let raw = RECT { left: -1928, top: top - 8, right: 8, bottom: bottom + 8 };
            let client = RECT { top, bottom: bottom - 2, ..screen };
            assert!(matches_edge(style, ex, raw, client, screen, strip));
            assert!(matches_edge(style, ex, raw, RECT { bottom, ..client }, screen, strip));
            assert!(!matches_edge(style, ex, raw, client, screen, -strip));
            assert!(!matches_edge(style, ex, raw, screen, screen, strip));
            assert!(!matches_edge(style, ex, raw, RECT { top: top + 30, ..client }, screen, strip));
            assert!(!matches_edge(style | WS_SYSMENU, ex, raw, client, screen, strip));
            assert!(!matches_edge(style | WS_POPUP, ex, raw, client, screen, strip));
            assert!(!matches_edge(style, ex | WS_EX_LAYERED, raw, client, screen, strip));
            assert!(!matches_edge(style, ex & !WS_EX_NOREDIRECTIONBITMAP, raw, client, screen, strip));
            assert!(!matches_edge(style & !WS_MAXIMIZE, ex, raw, client, screen, strip));
        }
    }
}
