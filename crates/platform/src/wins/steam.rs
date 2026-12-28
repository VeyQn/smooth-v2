//! Steam's maximized desktop client uses an SDL popup with all the
//! normal window controls. SDL is also used by games. Require both the
//! desktop host and a measurable bottom gap before fitting this popup.
use super::*;

pub(super) fn host(path: &str) -> bool {
    std::path::Path::new(path).file_name().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("steamwebhelper.exe"))
}

pub(super) fn style(s: WINDOW_STYLE) -> bool {
    s.contains(WS_POPUP | WS_OVERLAPPEDWINDOW | WS_MAXIMIZE) && !s.contains(WS_CHILD)
}

fn desktop(s: WINDOW_STYLE, ex: WINDOW_EX_STYLE, class: &str) -> bool {
    style(s) && ex.contains(WS_EX_APPWINDOW | WS_EX_WINDOWEDGE) && (ex & (WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT)).0 == 0 && class == "SDL_app"
}

pub(super) fn desktop_host(w: HWND, s: WINDOW_STYLE, ex: WINDOW_EX_STYLE, class: &str) -> bool {
    desktop(s, ex, class) && process_path(pid(w)).is_some_and(|path| host(&path))
}

pub(super) fn gap(area: RECT, raw: RECT) -> Option<i32> {
    bottom_gap(area, raw).filter(|&gap| gap > 0)
}

pub(super) fn shorten(area: RECT, gap: i32) -> Option<RECT> {
    let bottom = area.bottom.checked_sub(gap)?;
    (area.top < bottom).then_some(RECT { bottom, ..area })
}

// Accept an exact full-width desktop window or the exact placement
// recorded for this HWND before a bar size/edge change. Never accumulate
// offsets or expand a fullscreen client into the desktop path.
pub(super) fn target(screen: RECT, raw: RECT, strip: i32, previous: Option<i32>) -> Option<RECT> {
    let gap = gap(screen, raw).or_else(|| gap(strip_area(screen, previous?)?, raw))?;
    let fit = shorten(strip_area(screen, strip)?, gap)?;
    (raw != fit).then_some(fit)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
    const STEAM: WINDOW_STYLE = WINDOW_STYLE(0x95cf0000);
    const EX: WINDOW_EX_STYLE = WINDOW_EX_STYLE(0x02040100);

    #[test]
    fn library_is_a_maximized_desktop_popup_with_a_one_pixel_gap() {
        let raw = RECT { bottom: 1079, ..SCREEN };
        assert!(host(r"C:\Program Files (x86)\Steam\bin\cef\cef.win64\steamwebhelper.exe"));
        assert!(host(r"D:\Steam\bin\cef\STEAMWEBHELPER.EXE"));
        assert!(desktop(STEAM, EX, "SDL_app"));
        assert!(!is_fullscreen_window("SDL_app", STEAM, true, raw, SCREEN));
        assert!(desktop_placement(STEAM, raw, SCREEN, raw, "SDL_app").is_some());
        assert_eq!(target(SCREEN, raw, 58, None), Some(RECT { top: 58, ..raw }));
        assert_eq!(target(SCREEN, raw, -58, None), Some(RECT { bottom: 1021, ..raw }));
        assert!(target(SCREEN, SCREEN, 58, None).is_none());
    }

    #[test]
    fn no_generic_sdl_popup_or_overlay_exception() {
        for exe in ["", "steam.exe", "GameOverlayUI.exe", "othersteamwebhelper.exe", "steamwebhelper.exe.bak", r"C:\Steam\steamapps\common\Game\game.exe"] {
            assert!(!host(exe));
        }
        for flag in [WS_CAPTION, WS_THICKFRAME, WS_SYSMENU, WS_MINIMIZEBOX, WS_MAXIMIZEBOX, WS_MAXIMIZE, WS_POPUP] {
            assert!(!desktop(STEAM & !flag, EX, "SDL_app"));
        }
        assert!(!desktop(STEAM | WS_CHILD, EX, "SDL_app"));
        assert!(!desktop(STEAM, EX, "Chrome_WidgetWin_1"));
        assert!(!desktop(STEAM, EX & !WS_EX_APPWINDOW, "SDL_app"));
        for flag in [WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_NOACTIVATE, WS_EX_LAYERED, WS_EX_TRANSPARENT] {
            assert!(!desktop(STEAM, EX | flag, "SDL_app"));
        }
        let raw = RECT { bottom: 1079, ..SCREEN };
        for other in [RECT { left: 1, ..raw }, RECT { right: 1919, ..raw }, RECT { top: 1, ..raw }, RECT { bottom: 1075, ..raw }, RECT { bottom: 1081, ..raw }] {
            assert!(target(SCREEN, other, 58, None).is_none());
        }
        for strip in [0, 1080, -1080, 1079, -1079] {
            assert!(target(SCREEN, raw, strip, None).is_none());
        }
    }

    #[test]
    fn preserves_the_opposite_edge_and_only_refits_a_remembered_layout() {
        for screen in [SCREEN, RECT { left: -2560, top: -240, right: 0, bottom: 1200 }, RECT { left: 1920, top: 90, right: 5760, bottom: 2250 }] {
            for strip in [30, -30, 58, -58, 73, -73, 87, -87, 116, -116] {
                for gap in 1..=4 {
                    let raw = shorten(screen, gap).unwrap();
                    let fitted = target(screen, raw, strip, None).unwrap();
                    assert_eq!(fitted.top, screen.top + strip.max(0));
                    assert_eq!(fitted.bottom, screen.bottom + strip.min(0) - gap);
                    assert_eq!(edge_decision(screen, strip, fitted, true), Some(true));
                    assert!(target(screen, fitted, strip, None).is_none());
                    assert!(target(screen, fitted, strip, Some(strip)).is_none());
                    assert!(target(screen, fitted, -strip, None).is_none());
                    assert_eq!(target(screen, fitted, -strip, Some(strip)), target(screen, raw, -strip, None));
                    assert_eq!(target(screen, fitted, strip + 5, Some(strip)), target(screen, raw, strip + 5, None));
                }
            }
        }
    }
}
