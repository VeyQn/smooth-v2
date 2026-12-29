//! Where pictures come from. A key is an app id, a path, or one of these prefixes.
use crate::state::{State, What};
use desktop_bar_compose::Bitmap;
use desktop_bar_core::config::Island;
use desktop_bar_platform::image::Pixels;
use desktop_bar_platform::{apps, image, wins};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use std::time::Instant;

/// Pictures that programs handed over. Nobody could load them again.
pub fn given(key: &str) -> bool {
    key.starts_with("tray:") || key.starts_with("button:")
}
/// The picture of a button under a window's preview; without one, how all of that window begin.
pub fn button(window: isize, id: Option<u32>) -> String {
    format!("button:{window}:{}", id.map_or(String::new(), |i| i.to_string()))
}

/// Pixels of an app icon; depends on how fine the screens are.
pub static SIZE: AtomicI32 = AtomicI32::new(64);

/// Pictures that came with notifications.
pub const FACE: &str = "face:";

/// Pictures to look at closely: only a few of them are kept.
pub const BIG: &str = "big:";

/// Only file search uses these namespaces. The same path may also be a pinned application.
pub fn search_key(key: &str) -> bool {
    key.starts_with("file:") || key.starts_with("preview:")
}

// An icon owned by a visible bar sprite is already needed. These budgets
// cover *additional* decoded app icons for revisiting a panel or scrolling back.
const IDLE_BYTES: usize = 384 * 1024;
const OPEN_BYTES: usize = 1024 * 1024;
type Images = HashMap<String, Option<Rc<Bitmap>>>;

/// Prune at an image request boundary, after the visible strips have just
/// drawn. A cached image may be CPU pixels plus an equal-sized D2D bitmap.
pub fn prune(st: &State, panel: Option<&What>, previous: Option<Instant>) {
    let picture = |id| st.stash.get(id).and_then(|item| item.face());
    let shot = st.shot.and_then(|s| picture(s.id));
    let selected = if panel == Some(&What::Clips) && st.sort != desktop_bar_core::stash::Sort::Pictures { st.clips.get(st.selected).and_then(|&id| picture(id)) } else { None };
    prune_images(&mut st.icons.borrow_mut(), panel, previous, shot, selected);
}

fn prune_images(icons: &mut Images, panel: Option<&What>, previous: Option<Instant>, shot: Option<&str>, selected: Option<&str>) {
    let idle = panel.is_none();
    let too_many = icons.len() > 500;
    let mut cold = Vec::new();
    let mut bytes = 0;
    icons.retain(|k, image| {
        // Tray images are supplied by Windows events, not by the image loader.
        if given(k) {
            return true;
        }
        if let Some(path) = k.strip_prefix(BIG) {
            return shot == Some(path) || selected == Some(path);
        }
        let current = image.as_ref().is_none_or(|b| previous.is_none_or(|at| b.last_drawn() >= at));
        if k.starts_with("wall:") {
            return current && panel == Some(&What::Widget(Island::Wallpaper));
        }
        if k.starts_with("preview:") {
            return current && matches!(panel, Some(What::Home | What::Clips | What::Start));
        }
        if k.starts_with("file:") {
            return current && panel == Some(&What::Start);
        }
        let Some(b) = image else {
            // Pending or missing app icons contain no decoded pixels.
            return !idle || !too_many;
        };
        if Rc::strong_count(b) > 1 || !idle && current {
            return true;
        }
        b.release_upload();
        bytes += b.bgra.capacity();
        cold.push((b.last_drawn(), k.clone()));
        true
    });
    let budget = if idle { IDLE_BYTES } else { OPEN_BYTES };
    if bytes > budget {
        cold.sort_unstable_by_key(|p| p.0);
        for (_, key) in cold {
            if let Some(Some(b)) = icons.remove(&key) {
                bytes -= b.bgra.capacity();
                if bytes <= budget {
                    break;
                }
            }
        }
    }
    if icons.capacity() > 256 && icons.len() < icons.capacity() / 4 {
        icons.shrink_to_fit();
    }
}

/// Shell extensions and WM_GETICON can return an oversized bitmap even
/// when asked for a small one. Preserve a high-resolution master for the
/// magnifier and cap only the excess, without stretching non-square icons.
fn app_pixels(p: Pixels, requested: i32) -> Pixels {
    let max = requested.max(96) as u32;
    let edge = p.w.max(p.h);
    if edge <= max {
        return p;
    }
    let scaled = |n| ((n as u64 * max as u64 + edge as u64 / 2) / edge as u64).max(1) as u32;
    p.shrink(scaled(p.w), scaled(p.h))
}

/// Slow; runs on a worker thread. `window` is one of the app's, if it has any.
pub fn load(key: &str, window: Option<isize>) -> Option<Pixels> {
    if let Some(p) = key.strip_prefix("preview:") {
        if crate::private_store::managed_picture(p) {
            return image::decode(&crate::private_store::picture(p)?, 256).ok();
        }
        if !desktop_bar_platform::clipboard::local_path(p) {
            return None;
        }
        return apps::preview(p, 256);
    }
    if let Some(p) = key.strip_prefix(BIG) {
        if crate::private_store::managed_picture(p) {
            return image::decode(&crate::private_store::picture(p)?, crate::jobs::BIG).ok();
        }
        if !desktop_bar_platform::clipboard::local_path(p) {
            return None;
        }
        return image::load(p, crate::jobs::BIG).ok().or_else(|| apps::preview(p, 256));
    }
    if let Some(p) = key.strip_prefix(FACE) {
        return image::load(p, 128).ok();
    }
    let key = key.strip_prefix("file:").unwrap_or(key);
    if let Some(p) = key.strip_prefix("wall:") {
        return image::load(p, 280).ok();
    }
    if given(key) || key.is_empty() {
        return None;
    }
    let ext = std::path::Path::new(key).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if key.contains(":\\") && matches!(ext.as_str(), "exe" | "ico") && !desktop_bar_platform::clipboard::local_path(key) {
        return None;
    }
    // An icon chosen by the user.
    if key.contains(":\\") && ["png", "jpg", "jpeg", "ico", "webp", "bmp"].contains(&ext.as_str()) {
        return image::load(key, 96).ok();
    }
    // Without an icon in the program Windows would only give a blank one.
    let own = window.filter(|_| ext == "exe" && !apps::has_icon(key)).and_then(wins::icon);
    let requested = SIZE.load(Relaxed);
    own.or_else(|| apps::icon(key, requested)).or_else(|| apps::sender_icon(key)).map(|p| app_pixels(p, requested))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bitmap(side: u32) -> Option<Rc<Bitmap>> {
        Some(Bitmap::new(side, side, vec![255; (4 * side * side) as usize]))
    }

    #[test]
    fn history_retains_only_the_selection_and_the_active_shot_in_full_size() {
        let mut icons: Images = (0..12).map(|n| (format!("big:{n}"), bitmap(8))).collect();
        icons.insert("preview:tile".into(), bitmap(8));
        icons.insert("preview:loading".into(), None);
        prune_images(&mut icons, Some(&What::Clips), None, Some("1"), Some("9"));
        assert_eq!(icons.len(), 4);
        assert!(icons.contains_key("big:1") && icons.contains_key("big:9"));
        prune_images(&mut icons, None, None, Some("1"), None);
        assert_eq!(icons.len(), 1);
        assert!(icons.contains_key("big:1"));
        prune_images(&mut icons, None, None, None, None);
        assert!(icons.is_empty());
    }

    #[test]
    fn search_and_wallpaper_release_offscreen_and_late_thumbnails() {
        for (key, view) in [("wall:test", What::Widget(Island::Wallpaper)), ("file:test", What::Start), ("preview:test", What::Start)] {
            let mut icons = Images::from([(key.into(), bitmap(8))]);
            prune_images(&mut icons, Some(&view), None, None, None);
            assert!(icons.contains_key(key));
            let later = Instant::now() + std::time::Duration::from_secs(1);
            prune_images(&mut icons, Some(&view), Some(later), None, None);
            assert!(icons.is_empty());
            icons.insert(key.into(), None);
            prune_images(&mut icons, None, None, None, None);
            assert!(icons.is_empty());
        }
    }

    #[test]
    fn byte_budget_protects_live_dock_and_tray_even_after_a_long_scroll() {
        let mut icons: Images = (0..90).map(|n| (format!("app-{n}"), bitmap(64))).collect();
        let sprite = icons["app-0"].clone().unwrap();
        icons.insert("tray:1".into(), bitmap(32));
        let cold = Some(Instant::now() + std::time::Duration::from_secs(1));
        for (view, budget) in [(Some(What::Start), OPEN_BYTES), (None, IDLE_BYTES)] {
            prune_images(&mut icons, view.as_ref(), cold, None, None);
            assert!(Rc::ptr_eq(&sprite, icons["app-0"].as_ref().unwrap()));
            assert!(icons.contains_key("tray:1"));
            assert_eq!(icons.len() - 2, budget / (4 * 64 * 64));
        }
    }

    #[test]
    fn oversized_shell_icons_keep_their_aspect_and_render_fixtures_keep_full_resolution() {
        let wide = Pixels { w: 256, h: 128, bgra: vec![255; 4 * 256 * 128] };
        assert_eq!(app_pixels(wide.clone(), 256), wide);
        let small = app_pixels(wide, 64);
        assert_eq!((small.w, small.h, small.bgra.len()), (96, 48, 4 * 96 * 48));
        assert_eq!(app_pixels(small.clone(), 96), small);
    }
}
