//! Windows' local Game Mode catalogue. One snapshot covers every display
//! and both positive and negative results, even while Alt+Tab alternates apps.
use crate::util::{reg_keys, reg_text};
use crate::Post;
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;

struct Index {
    paths: HashSet<String>,
    read_at: Instant,
    refreshing: bool,
}

impl Index {
    fn lookup(&mut self, exe: &str, now: Instant) -> (bool, bool) {
        let found = self.paths.contains(exe);
        // New games can turn up a few seconds after their first launch.
        // Also expire positive results when users reset the Windows list.
        let ttl = Duration::from_secs(if found { 60 } else { 5 });
        let refresh = !self.refreshing && now.saturating_duration_since(self.read_at) >= ttl;
        self.refreshing |= refresh;
        (found, refresh)
    }

    fn replace(&mut self, paths: HashSet<String>, now: Instant) -> bool {
        let changed = self.paths != paths;
        *self = Self { paths, read_at: now, refreshing: false };
        changed
    }
}

fn scan() -> HashSet<String> {
    const LIST: &str = r"System\GameConfigStore\Children";
    reg_keys(HKEY_CURRENT_USER, LIST).iter().filter_map(|k| reg_text(HKEY_CURRENT_USER, &format!("{LIST}\\{k}"), "MatchedExeFullPath")).filter(|p| !p.is_empty()).map(|p| p.to_lowercase()).collect()
}

static INDEX: OnceLock<Mutex<Index>> = OnceLock::new();
static NOTIFY: OnceLock<Post<()>> = OnceLock::new();

fn load() -> &'static Mutex<Index> {
    INDEX.get_or_init(|| Mutex::new(Index { paths: scan(), read_at: Instant::now(), refreshing: false }))
}

/// Begin the initial read alongside graphics startup. The first classification
/// must use a complete snapshot, even on a PC that is already in a game.
pub fn warm_games(post: Post<()>) {
    if std::thread::Builder::new().name("game list".into()).spawn(load).is_ok() {
        let _ = NOTIFY.set(post);
    }
}

/// Accepts a lower-case absolute executable path. Standalone callers that
/// don't run the shell can also use this without a message loop.
pub fn listed_game(exe: &str) -> bool {
    if exe.is_empty() {
        return false;
    }
    // get_or_init joins a warm-up already in progress, and can recover
    // if that worker failed before publishing its result.
    let index = load();
    let (found, refresh) = index.lock().unwrap_or_else(|e| e.into_inner()).lookup(exe, Instant::now());
    if refresh {
        // No registry I/O under the lock. Keep the old answers usable
        // while the next snapshot is built and publish them all at once.
        let launched = std::thread::Builder::new().name("game list".into()).spawn(move || {
            let next = scan();
            let changed = index.lock().unwrap_or_else(|e| e.into_inner()).replace(next, Instant::now());
            if changed {
                if let Some(post) = NOTIFY.get() {
                    post(())
                }
            }
        });
        if launched.is_err() {
            let mut old = index.lock().unwrap_or_else(|e| e.into_inner());
            old.refreshing = false;
            old.read_at = Instant::now();
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_scan_per_expiry_even_when_monitors_alternate() {
        let t = Instant::now();
        let mut index = Index { paths: HashSet::from(["game".into()]), read_at: t, refreshing: false };
        for _ in 0..1000 {
            assert_eq!(index.lookup("first", t), (false, false));
            assert_eq!(index.lookup("second", t), (false, false));
            assert_eq!(index.lookup("game", t), (true, false));
        }
        let later = t + Duration::from_secs(5);
        assert_eq!(index.lookup("game", later), (true, false));
        assert_eq!(index.lookup("first", later), (false, true));
        assert_eq!(index.lookup("second", later), (false, false));
        assert!(index.replace(HashSet::from(["first".into()]), later));
        assert_eq!(index.lookup("first", later), (true, false));
        assert_eq!(index.lookup("game", later), (false, false));
        assert_eq!(index.lookup("first", later + Duration::from_secs(60)), (true, true));
    }
}
