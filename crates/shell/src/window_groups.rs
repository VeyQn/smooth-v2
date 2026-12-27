//! The Windows launcher, a running task and its individual windows need not
//! have the same identity. Only user-chosen pins outlive the session.
use crate::jobs::{Link, Msg};
use desktop_bar_compose::Bitmap;
use desktop_bar_core::tasks::{self, group_id, group_parts, Shortcut};
use desktop_bar_platform::{
    image::Pixels,
    util,
    wins::{self, Win},
};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub struct Request {
    window: isize,
    serial: u64,
    previous: Option<u64>,
}
pub struct Answer(Request, Option<(u64, Pixels)>);

// Preserve the original artwork's identity even when a small profile badge
// disappears in the bar-sized copy. Only changed pixels cross the thread boundary.
fn prepare_icon(p: Pixels, previous: Option<u64>) -> Option<(u64, Pixels)> {
    const MAX_SIDE: u32 = 96;
    let key = wins::icon_key(&p);
    if previous == Some(key) {
        return None;
    }
    let side = p.w.max(p.h);
    if side <= MAX_SIDE {
        return Some((key, p));
    }
    let scale = |n| (n * MAX_SIDE + side / 2) / side;
    Some((key, p.shrink(scale(p.w), scale(p.h))))
}

/// A slow or unresponsive application must never stall keyboard handling.
/// Return each batch together, so siblings are compared at the same time.
pub fn reader(link: &Link) -> Sender<Vec<Request>> {
    let (tx, rx) = channel::<Vec<Request>>();
    let link = link.clone();
    util::thread("window-icons", move || {
        while let Ok(batch) = rx.recv() {
            let results = batch
                .into_iter()
                .map(|req| {
                    let pixels = wins::icon(req.window).and_then(|p| prepare_icon(p, req.previous));
                    Answer(req, pixels)
                })
                .collect();
            link.send(Msg::WindowIcons(results));
        }
    });
    tx
}

struct Entry {
    pid: u32,
    app: String,
    serial: u64,
    pending: bool,
    check: Instant,
    key: Option<u64>,
    icon: Option<Rc<Bitmap>>,
}

#[derive(Default)]
pub struct WindowGroups {
    serial: u64,
    entries: HashMap<isize, Entry>,
    // Share CPU pixels and GPU uploads without keeping closed windows' art alive.
    artwork: HashMap<u64, Weak<Bitmap>>,
    // Keep the original launcher attached to the same icon when focus moves.
    primary: HashMap<String, u64>,
    main_id: HashMap<String, String>,
    representatives: HashMap<String, isize>,
}

fn fingerprint(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

fn is_browser(path: &str) -> bool {
    matches!(path.rsplit('\\').next().unwrap_or_default().to_ascii_lowercase().as_str(), "chrome.exe" | "msedge.exe" | "brave.exe" | "vivaldi.exe")
}

fn profile_number(w: &Win) -> Option<u32> {
    if !is_browser(&w.exe) {
        return None;
    }
    let app = w.aumid.to_ascii_lowercase();
    let (prefix, n) = app.rsplit_once(".userdata.profile")?;
    let n = n.trim_start();
    if prefix.contains("_crx_") || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse::<u32>().ok()
}

// Shell shortcuts with explicit identities already know how to reopen their
// profiles. An unpinned profile must not be folded into the installed browser.
fn identity(w: &Win, apps: &[(&str, &str)], shortcuts: &[Shortcut], floating: bool) -> String {
    let installed = tasks::own_shortcut(&w.aumid, shortcuts, apps).or_else(|| tasks::match_app(&w.aumid, &w.exe, apps).map(|i| apps[i].0));
    let base = installed.unwrap_or(if w.exe.is_empty() { &w.aumid } else { &w.exe });
    if floating && is_browser(&w.exe) {
        return group_id(base, "floating", fingerprint(&w.aumid.to_lowercase()));
    }
    if (base.eq_ignore_ascii_case(&w.aumid) && !base.is_empty()) || base.to_ascii_lowercase().ends_with(".lnk") {
        return base.to_owned();
    }
    if let Some(n) = profile_number(w) {
        return group_id(base, "profile", u64::from(n));
    }
    let id = w.aumid.to_lowercase();
    let browser = is_browser(&w.exe);
    if !id.is_empty() && (id.contains("_crx_") || browser && !matches!(id.as_str(), "chrome" | "msedge" | "brave" | "vivaldi") && !id.ends_with(".userdata.default")) {
        return group_id(base, "app", fingerprint(&id));
    }
    if base.is_empty() {
        return group_id("", "window", w.hwnd as u64);
    }
    base.to_owned()
}

impl WindowGroups {
    /// A handle can be recycled and a new window can publish its app ID or
    /// its icon just after creation. Never accept a result from an old owner.
    pub fn request(&mut self, windows: &[Win], now: Instant) -> (Vec<Request>, bool) {
        let live: HashSet<_> = windows.iter().map(|w| w.hwnd).collect();
        self.entries.retain(|h, _| live.contains(h));
        self.artwork.retain(|_, image| image.strong_count() != 0);
        let mut new = false;
        let mut requests = vec![];
        for w in windows {
            let fresh = self.entries.get(&w.hwnd).is_none_or(|e| e.pid != w.pid || e.app != w.aumid);
            if fresh {
                self.entries.insert(w.hwnd, Entry { pid: w.pid, app: w.aumid.clone(), serial: 0, pending: false, check: now, key: None, icon: None });
                new = true;
            }
            let e = self.entries.get_mut(&w.hwnd).unwrap();
            if !e.pending && e.check <= now {
                self.serial = self.serial.wrapping_add(1);
                e.serial = self.serial;
                e.pending = true;
                e.check = now + if fresh { Duration::from_millis(1100) } else { Duration::from_secs(12) };
                requests.push(Request { window: w.hwnd, serial: e.serial, previous: e.key });
            }
        }
        (requests, new)
    }

    pub fn accept(&mut self, results: Vec<Answer>) -> bool {
        let mut changed = false;
        for Answer(req, result) in results {
            let Some(e) = self.entries.get_mut(&req.window).filter(|e| e.serial == req.serial) else { continue };
            e.pending = false;
            // Keep the previous icon across a temporary timeout.
            if let Some((key, p)) = result {
                if e.key != Some(key) {
                    e.key = Some(key);
                    let icon = self.artwork.entry(key).or_default();
                    e.icon = Some(icon.upgrade().filter(|b| b.w == p.w && b.h == p.h && b.bgra == p.bgra).unwrap_or_else(|| {
                        let bitmap = Bitmap::new(p.w, p.h, p.bgra);
                        *icon = Rc::downgrade(&bitmap);
                        bitmap
                    }));
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn icon_for(&self, h: isize) -> Option<String> {
        self.entries.get(&h)?.icon.as_ref().map(|_| format!("desktop-bar:window:{h}"))
    }

    pub fn picture(&self, id: &str) -> Option<Rc<Bitmap>> {
        let h = if let Some(n) = id.strip_prefix("desktop-bar:window:") { n.parse().ok()? } else { *self.representatives.get(id)? };
        self.entries.get(&h)?.icon.clone()
    }

    pub fn assign(&mut self, windows: &[Win], apps: &[(&str, &str)], shortcuts: &[Shortcut], pins: &[String]) -> HashMap<isize, String> {
        let mut members: HashMap<String, Vec<_>> = HashMap::new();
        for w in windows.iter().rev() {
            let id = identity(w, apps, shortcuts, is_browser(&w.exe) && wins::floating(w.hwnd));
            let key = self.entries.get(&w.hwnd).and_then(|e| e.key);
            members.entry(id).or_default().push((w, key));
        }
        // Some multi-app hosts expose separate Windows IDs even when all
        // their windows have a common executable and identical pixels.
        self.main_id.retain(|id, _| members.contains_key(id));
        let mut by_app: HashMap<String, Vec<_>> = HashMap::new();
        for (base, group) in members {
            let exact = group.iter().find(|(w, _)| w.aumid.eq_ignore_ascii_case(&base));
            let anchor = self.main_id.entry(base.clone()).or_insert_with(|| group[0].0.aumid.to_lowercase());
            if let Some((w, _)) = exact {
                *anchor = w.aumid.to_lowercase();
            }
            for (w, key) in group {
                let aumid = w.aumid.to_lowercase();
                let id = if aumid.is_empty() || *anchor == aumid || group_parts(&base).is_some() { base.clone() } else { group_id(&base, "app", fingerprint(&aumid)) };
                by_app.entry(id).or_default().push((w, key));
            }
        }
        self.primary.retain(|id, _| by_app.contains_key(id));
        self.representatives.clear();
        let mut owners = HashMap::new();
        for (base, group) in by_app {
            let previous = self.primary.get(&base).copied();
            let primary = previous.filter(|k| group.iter().any(|(_, v)| v == &Some(*k))).or_else(|| {
                group.iter().find_map(|(_, k)| {
                    let key = (*k)?;
                    let id = group_id(tasks::launcher(&base), "icon", fingerprint(&base) ^ key);
                    (!pins.contains(&id)).then_some(key)
                })
            });
            if let Some(k) = primary {
                self.primary.insert(base.clone(), k);
            }
            for (w, key) in group {
                let mut id = base.clone();
                if let Some(k) = key {
                    let variant = group_id(tasks::launcher(&base), "icon", fingerprint(&base) ^ k);
                    if Some(k) != primary || pins.contains(&variant) {
                        id = variant;
                    }
                    self.representatives.entry(id.clone()).or_insert(w.hwnd);
                }
                owners.insert(w.hwnd, id);
            }
        }
        owners
    }
}

/// Reopen a numbered Chromium profile without inspecting browsing data or
/// running command strings supplied by windows. All arguments have fixed
/// syntax and the profile number must be an integer.
pub fn profile_command(id: &str, target: &str) -> Option<String> {
    let (tag, _) = group_parts(id)?;
    let n = tag.strip_prefix("profile")?.parse::<u32>().ok()?;
    if !is_browser(target) {
        return None;
    }
    Some(format!("--profile-directory=\"Profile {n}\" --new-window"))
}

#[cfg(test)]
mod tests {
    use super::*;
    const EXE: &str = r"C:\Test\chrome.exe";
    const APPS: &[(&str, &str)] = &[("Chrome", EXE)];

    fn win(h: isize, app: &str) -> Win {
        Win { hwnd: h, pid: 99, title: format!("Test {h}"), exe: EXE.into(), aumid: app.into(), minimized: false, monitor: 1 }
    }
    fn answer(r: Request, key: u64) -> Answer {
        Answer(r, Some((key, Pixels { w: 1, h: 1, bgra: vec![0, 0, key as u8, 255] })))
    }

    #[test]
    fn downsizing_does_not_merge_distinct_icons() {
        let mut original = Pixels { w: 192, h: 96, bgra: vec![255; 192 * 96 * 4] };
        original.bgra[0] = 0;
        let key = wins::icon_key(&original);
        assert!(prepare_icon(original.clone(), Some(key)).is_none());
        let (first, small) = prepare_icon(original.clone(), None).unwrap();
        assert_eq!(key, first);
        assert_eq!((small.w, small.h), (96, 48));
        original.bgra.swap(0, 4);
        let (second, similar) = prepare_icon(original, Some(first)).unwrap();
        assert_eq!(small, similar);
        assert_ne!(first, second);
    }

    #[test]
    fn profiles_share_artwork_until_the_last_window_closes() {
        let mut groups = WindowGroups::default();
        let list = [win(1, "Chrome"), win(2, "Chrome.UserData.Profile3")];
        let now = Instant::now();
        let (requests, _) = groups.request(&list, now);
        assert!(groups.accept(vec![answer(requests[0], 7), answer(requests[1], 7)]));
        let owners = groups.assign(&list, APPS, &[], &[]);
        assert_ne!(owners[&1], owners[&2]);
        let first = groups.entries[&1].icon.as_ref().unwrap();
        assert!(Rc::ptr_eq(first, groups.entries[&2].icon.as_ref().unwrap()));
        let image = Rc::downgrade(first);
        let (refresh, _) = groups.request(&list[1..], now + Duration::from_secs(2));
        assert_eq!(refresh[0].previous, Some(7));
        assert!(!groups.accept(vec![Answer(refresh[0], None)]));
        assert!(image.upgrade().is_some());
        groups.request(&[], now + Duration::from_secs(3));
        assert!(image.upgrade().is_none());
        assert!(groups.artwork.is_empty());
    }

    #[test]
    fn profiles_and_installed_apps_stay_distinct_even_before_icons_arrive() {
        let mut groups = WindowGroups::default();
        let list = vec![win(1, "Chrome"), win(2, "Chrome.UserData.Profile3"), win(3, "chrome.userdata.profile3"), win(4, "Chrome.UserData.Profile4"), win(5, "Chrome._crx_hosted.UserData.Profile3")];
        let owner = groups.assign(&list, APPS, &[], &[]);
        assert_eq!(owner[&1], "Chrome");
        assert_eq!(owner[&2], owner[&3]);
        assert_eq!(owner.values().collect::<HashSet<_>>().len(), 4);
        assert_eq!(profile_command(&owner[&2], EXE).unwrap(), r#"--profile-directory="Profile 3" --new-window"#);
        assert!(profile_command(&owner[&5], EXE).is_none());
        assert!(profile_command(&owner[&2], "not-a-browser.exe").is_none());
        assert_ne!(identity(&list[0], APPS, &[], true), owner[&1]);
        assert!(profile_number(&win(12, "Chrome.UserData.Profile1 --more")).is_none());
    }

    #[test]
    fn explicit_shell_shortcut_beats_inferred_launcher() {
        let w = win(1, "Chrome.UserData.Profile3");
        let s = Shortcut { id: w.aumid.clone(), file: r"C:\Pins\Work.lnk".into(), program: String::new() };
        assert_eq!(identity(&w, APPS, std::slice::from_ref(&s), false), s.file);
        assert_eq!(identity(&w, &[("Chrome", EXE), (&w.aumid, EXE)], &[s], false), w.aumid);
    }

    #[test]
    fn shared_host_and_different_ids_even_with_same_artwork() {
        let mut list = [win(1, "Shared.Editor"), win(2, "Shared.Console")];
        for w in &mut list {
            w.exe = r"C:\Host.exe".into();
        }
        let mut groups = WindowGroups::default();
        let apps = [("Shared", r"C:\Host.exe")];
        let first = groups.assign(&list, &apps, &[], &[]);
        assert_ne!(first[&1], first[&2]);
        list.reverse();
        assert_eq!(first, groups.assign(&list, &apps, &[], &[]));
    }

    #[test]
    fn icon_variants_stay_stable_when_focus_or_tab_title_changes() {
        let mut groups = WindowGroups::default();
        let mut list = [win(1, "Host"), win(2, "Host"), win(3, "Host")];
        for w in &mut list {
            w.exe = r"C:\Host.exe".into();
        }
        let apps = [("Host", r"C:\Host.exe")];
        let (requests, _) = groups.request(&list, Instant::now());
        assert!(groups.accept(requests.into_iter().map(|r| answer(r, if r.window == 2 { 2 } else { 1 })).collect()));
        let first = groups.assign(&list, &apps, &[], &[]);
        assert_eq!(first[&1], first[&3]);
        assert_ne!(first[&1], first[&2]);
        assert_eq!(groups.picture(&first[&2]).unwrap().bgra[2], 2);
        list[0].title = "different".into();
        list.swap(1, 2);
        assert_eq!(groups.assign(&list, &apps, &[], &[]), first);
        let pinned = vec![first[&2].clone()];
        assert_eq!(groups.assign(&list[2..], &apps, &[], &pinned)[&2], first[&2]);
        assert_eq!(groups.assign(&list, &apps, &[], &pinned), first);
    }

    #[test]
    fn no_late_icon_leaks_across_profile_changes_or_handle_reuse() {
        let mut groups = WindowGroups::default();
        let now = Instant::now();
        let req = groups.request(&[win(1, "Chrome")], now).0[0];
        let mut replacement = win(1, "Chrome.UserData.Profile3");
        let next = groups.request(std::slice::from_ref(&replacement), now).0[0];
        assert!(!groups.accept(vec![answer(req, 1)]));
        assert!(groups.accept(vec![answer(next, 2)]));
        assert!(groups.icon_for(1).is_some());
        replacement.pid += 1;
        groups.request(&[replacement], now);
        assert!(groups.icon_for(1).is_none());
        groups.request(&[], now);
        assert!(groups.entries.is_empty());
    }
}
