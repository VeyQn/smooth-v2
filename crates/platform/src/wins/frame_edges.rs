//! A maximized Chromium window using Mica can paint its invisible resize
//! border in the floating bar's transparent gap. Keep the app's own client
//! intact. Only change the two DWM appearance settings, never window bounds.
use super::*;

const MARKER: PCWSTR = w!("DesktopBar.MicaFrame.v1");

fn number(w: HWND, attr: DWMWINDOWATTRIBUTE) -> Option<i32> {
    let mut n = 0i32;
    unsafe { DwmGetWindowAttribute(w, attr, (&mut n as *mut i32).cast(), size_of::<i32>() as u32).ok()? };
    Some(n)
}

fn set(w: HWND, attr: DWMWINDOWATTRIBUTE, n: i32) -> bool {
    unsafe { DwmSetWindowAttribute(w, attr, (&n as *const i32).cast(), size_of::<i32>() as u32).is_ok() }
}

fn matches_edge(style: WINDOW_STYLE, ex: WINDOW_EX_STYLE, raw: RECT, client: RECT, screen: RECT, strip: i32) -> bool {
    if !ex.contains(WS_EX_NOREDIRECTIONBITMAP)
        || (ex & (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE)).0 != 0
        || style.contains(WS_SYSMENU)
        || !style.contains(WS_MINIMIZEBOX)
    {
        return false;
    }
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
        && (0..=2).contains(&area.bottom.saturating_sub(client.bottom))
}

fn candidate(w: HWND, monitor: isize, strip: i32) -> Option<u32> {
    unsafe {
        if !IsZoomed(w).as_bool() || IsIconic(w).as_bool() || !IsWindowVisible(w).as_bool() {
            return None;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(w, GWL_EXSTYLE) as u32);
        let style = WINDOW_STYLE(GetWindowLongW(w, GWL_STYLE) as u32);
        if !ex.contains(WS_EX_NOREDIRECTIONBITMAP) || style.contains(WS_SYSMENU) {
            return None;
        }
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut raw = RECT::default();
        let m = MonitorFromWindow(w, MONITOR_DEFAULTTONULL);
        if m.0 as isize != monitor || !GetMonitorInfoW(m, &mut info).as_bool() {
            return None;
        }
        GetWindowRect(w, &mut raw).ok()?;
        if !matches_edge(style, ex, raw, client_bounds(w)?, info.rcMonitor, strip)
            || !class(w).starts_with("Chrome_WidgetWin_")
            || cloaked(w)
            || moving_or_sizing(w)
            || GetWindow(w, GW_OWNER).is_ok_and(|h| !h.is_invalid())
        {
            return None;
        }
        let owner = pid(w);
        (owner != 0 && owner != GetCurrentProcessId()).then_some(owner)
    }
}

fn marked(w: HWND, owner: u32) -> bool {
    owner != 0 && unsafe { GetPropW(w, MARKER).0 as usize == owner as usize } && pid(w) == owner
}

fn restore(w: HWND, owner: u32) {
    if !marked(w, owner) {
        return;
    }
    // Restore only the values still set by us. Windows exposes the enabled
    // state but not the original policy, so return to the window-style default.
    if number(w, DWMWA_NCRENDERING_ENABLED) == Some(0) {
        set(w, DWMWA_NCRENDERING_POLICY, DWMNCRP_USEWINDOWSTYLE.0);
    }
    if number(w, DWMWA_SYSTEMBACKDROP_TYPE) == Some(DWMSBT_NONE.0) {
        set(w, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW.0);
    }
    unsafe {
        let _ = RemovePropW(w, MARKER);
    }
}

fn trim(w: HWND, owner: u32) -> bool {
    if number(w, DWMWA_SYSTEMBACKDROP_TYPE) != Some(DWMSBT_MAINWINDOW.0) || number(w, DWMWA_NCRENDERING_ENABLED) != Some(1) {
        return false;
    }
    unsafe {
        // Check only on first acquisition. Windows may install its own
        // full rectangle when non-client rendering changes.
        if GetWindowRgnBox(w, &mut RECT::default()) != RGN_ERROR || !GetPropW(w, MARKER).is_invalid() || SetPropW(w, MARKER, Some(HANDLE(owner as usize as _))).is_err() {
            return false;
        }
    }
    if set(w, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE.0) && set(w, DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED.0) {
        true
    } else {
        restore(w, owner);
        false
    }
}

#[derive(Default)]
pub struct FrameEdges {
    active: HashMap<isize, (u32, bool)>,
}

impl FrameEdges {
    /// Targets are task windows, their display and the signed reserved height.
    pub fn refresh(&mut self, targets: impl IntoIterator<Item = (isize, isize, i32)>) {
        for (h, monitor, strip) in targets {
            let w = hwnd(h);
            let Some(owner) = candidate(w, monitor, strip) else { continue };
            if let Some((saved, keep)) = self.active.get_mut(&h) {
                if *saved == owner && marked(w, owner) {
                    *keep = true;
                    continue;
                }
            }
            if trim(w, owner) {
                self.active.insert(h, (owner, true));
            }
        }
        self.active.retain(|&h, (owner, keep)| {
            if std::mem::take(keep) {
                return true;
            }
            restore(hwnd(h), *owner);
            false
        });
    }

    /// Window properties survive an unexpected exit but not HWND destruction.
    pub fn recover() {
        unsafe extern "system" fn visit(w: HWND, _: LPARAM) -> BOOL {
            let owner = unsafe { GetPropW(w, MARKER) }.0 as usize as u32;
            if owner != 0 && marked(w, owner) && class(w).starts_with("Chrome_WidgetWin_") {
                restore(w, owner);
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
