//! Where pictures come from. A key is an app id, a path, or one of these prefixes.
use desktop_bar_platform::image::Pixels;
use desktop_bar_platform::{apps, image, wins};
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};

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
    if key.starts_with("tray:") || key.is_empty() {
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
    own.or_else(|| apps::icon(key, SIZE.load(Relaxed))).or_else(|| apps::sender_icon(key))
}
