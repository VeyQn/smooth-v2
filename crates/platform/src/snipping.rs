//! Cooperate with Windows' native screen clipping surface. Never move a capture
//! window, intercept its keys, read screen pixels, or synthesize a replacement.
use crate::util::{self, file_stem, hwnd, process_path, Monitor};
use crate::wins::{class, cloaked, pid};
use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn capture_window(name: &str, tool: bool, exe: &str) -> bool {
    if name != "SnipOverlayRootWindow" && !(name == "XamlWindow" && tool) {
        return false;
    }
    let app = file_stem(exe);
    ["SnippingTool", "ScreenClippingHost", "ScreenSketch"].iter().any(|n| app.eq_ignore_ascii_case(n))
}

pub fn overlay(h: isize) -> bool {
    if h == 0 {
        return false;
    }
    let w = hwnd(h);
    let name = class(w);
    if !matches!(name.as_str(), "SnipOverlayRootWindow" | "XamlWindow") {
        return false;
    }
    let tool = unsafe { WINDOW_EX_STYLE(GetWindowLongW(w, GWL_EXSTYLE) as u32).contains(WS_EX_TOOLWINDOW) };
    process_path(pid(w)).is_some_and(|path| capture_window(&name, tool, &path))
}

pub fn visible(h: isize) -> bool {
    unsafe { IsWindowVisible(hwnd(h)).as_bool() && !cloaked(hwnd(h)) && overlay(h) }
}

// UI Automation uses physical screen coordinates. Accept only a compact toolbar
// centered near this monitor's top edge. Keep its margin, including on monitors
// with a negative origin, and never move a full-size XAML image or selection.
fn destination(r: RECT, screen: RECT) -> Option<(i32, i32)> {
    let width = r.right.checked_sub(r.left)?;
    let height = r.bottom.checked_sub(r.top)?;
    let margin = r.top.checked_sub(screen.top)?;
    let w = screen.right - screen.left;
    let h = screen.bottom - screen.top;
    if height <= 0 || height > h / 5 || width <= height || width >= w || !(0..=h / 6).contains(&margin) {
        return None;
    }
    let left = screen.left + (w - width) / 2;
    if r.left.abs_diff(left) > (w / 8) as u32 {
        return None;
    }
    Some((left, screen.bottom - height - margin))
}

/// Only request a move if Windows exposes the toolbar itself as movable.
/// On builds where it is baked into a full-screen surface this is a no-op.
pub fn lower_toolbar(h: isize, screens: Vec<Monitor>) {
    util::thread("snip-toolbar", move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        if visible(h) {
            let _ = move_toolbar(h, &screens);
        }
    });
}

fn move_toolbar(h: isize, screens: &[Monitor]) -> windows::core::Result<()> {
    unsafe {
        let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let root = automation.ElementFromHandle(hwnd(h))?;
        let condition = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_ToolBarControlTypeId.0))?;
        let toolbar = root.FindFirst(TreeScope_Descendants, &condition)?;
        if toolbar.CurrentProcessId()? as u32 != pid(hwnd(h)) || toolbar.CurrentIsOffscreen()?.as_bool() {
            return Ok(());
        }
        let pattern: IUIAutomationTransformPattern = toolbar.GetCurrentPatternAs(UIA_TransformPatternId)?;
        if !pattern.CurrentCanMove()?.as_bool() {
            return Ok(());
        }
        let r = toolbar.CurrentBoundingRectangle()?;
        for m in screens {
            let screen = RECT { left: m.x, top: m.y, right: m.x + m.w, bottom: m.y + m.h };
            if let Some((x, y)) = destination(r, screen) {
                if visible(h) {
                    pattern.Move(x as f64, y as f64)?;
                }
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_capture_windows_of_snipping_apps() {
        assert!(capture_window("SnipOverlayRootWindow", true, "SnippingTool.exe"));
        assert!(capture_window("XamlWindow", true, "ScreenClippingHost.exe"));
        assert!(!capture_window("XamlWindow", false, "SnippingTool.exe"));
        assert!(!capture_window("XamlWindow", true, "OtherApp.exe"));
        assert!(!capture_window("Editor", true, "SnippingTool.exe"));
    }

    #[test]
    fn only_move_a_compact_top_toolbar_on_its_own_screen() {
        let screen = RECT { left: -1920, top: -100, right: 0, bottom: 980 };
        let top = RECT { left: -1120, top: -84, right: -800, bottom: -44 };
        assert_eq!(destination(top, screen), Some((-1120, 924)));
        assert_eq!(destination(screen, screen), None);
        assert_eq!(destination(RECT { top: 924, bottom: 964, ..top }, screen), None);
        assert_eq!(destination(RECT { left: 800, right: 1120, ..top }, screen), None);
    }
}
