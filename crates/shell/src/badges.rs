//! Counts belong to an app identity, never an icon, screen, or number of shell flashes.
use crate::{state::State, unread};
use desktop_bar_core::{
    dock::Item,
    tasks::{launcher, Task},
};
use desktop_bar_platform::notify::Note;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Badge {
    #[default]
    None,
    Dot,
    Count(u32),
}

impl Badge {
    pub fn combine(self, other: Self) -> Self {
        match (self, other) {
            (Self::Count(a), Self::Count(b)) => Self::Count(a.saturating_add(b)),
            (Self::Count(n), _) | (_, Self::Count(n)) => Self::Count(n),
            (Self::Dot, _) | (_, Self::Dot) => Self::Dot,
            _ => Self::None,
        }
    }
    pub fn label(self, name: &str) -> String {
        use desktop_bar_core::i18n::{plural, tr};
        match self {
            Self::None => name.into(),
            Self::Dot => format!("{name} · {}", tr("Needs attention")),
            Self::Count(n) => format!("{name} · {}", plural(n.into(), "notification", "notifications")),
        }
    }
}

#[derive(Default)]
pub struct Badges {
    // Only new Windows IDs, timestamps and destination IDs. No message content or persistence.
    pending: HashMap<u32, (i64, String)>,
    counts: HashMap<String, u32>,
}

// Match a single app even if it has many windows. An ambiguous host or
// profile must not send its alerts to an unrelated app using the same process.
fn unique<'a>(mut ids: impl Iterator<Item = &'a String>) -> Option<&'a String> {
    let first = ids.next()?;
    ids.all(|id| id == first).then_some(first)
}

impl Badges {
    /// Capture even a brief activation before a batch of shell events finishes.
    pub fn acknowledge(&mut self, app: &str) {
        self.pending.retain(|_, (_, owner)| owner != app);
    }
}

impl State {
    fn badge_owner(&self, note: &Note) -> Option<String> {
        if !note.aumid.is_empty() {
            let mut exact = self.wins.iter().filter(|w| w.aumid.eq_ignore_ascii_case(&note.aumid)).filter_map(|w| self.owner.get(&w.hwnd)).peekable();
            if exact.peek().is_some() {
                return unique(exact).cloned();
            }
        }
        let id = self.sender(note);
        if id.is_empty() {
            return None;
        }
        let mut candidates = self.tasks.iter().filter(|t| launcher(&t.id).eq_ignore_ascii_case(&id)).map(|t| &t.id).peekable();
        if candidates.peek().is_some() {
            return unique(candidates).cloned();
        }
        Some(id)
    }

    fn muted_badge(&self, id: &str) -> bool {
        self.cfg.alerts.muted.iter().any(|m| {
            m.eq_ignore_ascii_case(id) || m.eq_ignore_ascii_case(launcher(id)) || self.wins.iter().any(|w| self.owner.get(&w.hwnd).is_some_and(|o| o == id) && w.aumid.eq_ignore_ascii_case(m))
        })
    }

    fn badge_history(&self) -> bool {
        self.cfg.alerts.badges && (self.cfg.home.notifications || self.cfg.alerts.in_pill)
    }

    /// The listener marks its first snapshot as history. Only later arrivals count.
    pub fn new_badges(&mut self, new: &[u32]) {
        if !self.badge_history() || new.is_empty() {
            return;
        }
        for n in &self.notes {
            if n.id == 0 || !new.contains(&n.id) || self.cfg.alerts.muted.contains(&n.aumid) {
                continue;
            }
            if let Some(id) = self.badge_owner(n) {
                if self.owner.get(&self.active) != Some(&id) && !self.muted_badge(&id) {
                    self.badges.pending.insert(n.id, (n.at, id));
                }
            }
        }
    }

    /// Coalesced with the existing app, tray and notification updates. No polling
    /// and no reading notification history on the paint or animation path.
    pub fn refresh_badges(&mut self) -> bool {
        let mut counts = HashMap::<String, u32>::new();
        if self.cfg.alerts.badges {
            let mut reported = |id: &String, n: u32| {
                if !self.muted_badge(id) {
                    counts.entry(id.clone()).and_modify(|v| *v = (*v).max(n)).or_insert(n);
                }
            };
            for w in &self.wins {
                if let (Some(id), Some(n)) = (self.owner.get(&w.hwnd), unread::explicit(&w.exe, &w.title)) {
                    reported(id, n);
                }
            }
            for icon in &self.tray {
                if icon.pid == 0 || icon.hidden || icon.of_windows() || !icon.tip.contains(|c: char| c.is_ascii_digit()) {
                    continue;
                }
                let mut windows = self.wins.iter().filter(|w| w.pid == icon.pid);
                let Some(first) = windows.next() else { continue };
                let Some(n) = unread::explicit(&first.exe, &icon.tip) else { continue };
                if let Some(id) = unique(std::iter::once(first).chain(windows).filter_map(|w| self.owner.get(&w.hwnd))) {
                    reported(id, n);
                }
            }
        }
        if !self.badge_history() || !self.notes_ready {
            self.badges.pending.clear();
        }
        if !self.badges.pending.is_empty() {
            let mut pending = std::mem::take(&mut self.badges.pending);
            // App totals supersede Windows counts. Retire those IDs so they
            // cannot reappear when the app clears its own unread title.
            for n in &self.notes {
                let Some((at, id)) = pending.remove(&n.id) else { continue };
                if n.at == at && !counts.contains_key(&id) && self.owner.get(&self.active) != Some(&id) && !self.muted_badge(&id) && !self.cfg.alerts.muted.contains(&n.aumid) {
                    self.badges.pending.insert(n.id, (at, id));
                }
            }
            for (_, id) in self.badges.pending.values() {
                *counts.entry(id.clone()).or_default() += 1;
            }
        }
        if self.badges.counts == counts {
            return false;
        }
        self.badges.counts = counts;
        true
    }

    fn task_badge(&self, task: &Task) -> Badge {
        if let Some(&count) = self.badges.counts.get(&task.id) {
            Badge::Count(count)
        } else if self.alert(task) && !self.muted_badge(&task.id) {
            Badge::Dot
        } else {
            Badge::None
        }
    }

    pub fn badge(&self, item: &Item<'_>) -> Badge {
        if !self.cfg.alerts.badges {
            return Badge::None;
        }
        match item {
            Item::App(t) => self.task_badge(t),
            Item::Group(_, tasks) => tasks.iter().fold(Badge::None, |b, t| b.combine(self.task_badge(t))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_bar_core::{config::Config, tasks::group_id};
    use desktop_bar_platform::{tray::Icon, util::SystemLook, wins::Win};

    fn fixture() -> State {
        let mut st = State::new(Config::default(), SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        st.cfg.home.notifications = true;
        st.notes_ready = true;
        for (h, app) in [(1, "Chat"), (2, "Chat"), (3, "Mail")] {
            st.wins.push(Win { hwnd: h, title: String::new(), aumid: app.into(), exe: "Discord.exe".into(), pid: if h == 3 { 404 } else { 42 }, minimized: false, monitor: h });
            st.owner.insert(h, app.into());
        }
        st.tasks = vec![Task { id: "Chat".into(), windows: vec![1, 2], pinned: false }, Task { id: "Mail".into(), windows: vec![3], pinned: true }];
        st.notes = vec![note(1, "Chat"), note(2, "Chat"), note(3, "Mail")];
        st
    }
    fn note(id: u32, sender: &str) -> Note {
        Note { id, app: sender.into(), aumid: sender.into(), title: String::new(), body: String::new(), at: id as i64, face: None, link: None }
    }
    fn badge(st: &State, i: usize) -> Badge {
        st.badge(&Item::App(&st.tasks[i]))
    }

    #[test]
    fn each_arrival_counts_once_and_focus_never_deletes_history() {
        let mut st = fixture();
        st.new_badges(&[]);
        assert!(!st.refresh_badges());
        assert_eq!(badge(&st, 0), Badge::None);
        st.new_badges(&[1, 2, 3, 3]);
        assert!(st.refresh_badges());
        assert!(!st.refresh_badges());
        assert_eq!(badge(&st, 0), Badge::Count(2));
        assert_eq!(badge(&st, 1), Badge::Count(1));
        assert_eq!(st.badge(&Item::Group("Work", st.tasks.iter().collect())), Badge::Count(3));
        st.active = 2;
        assert!(st.refresh_badges());
        st.active = 0;
        assert!(!st.refresh_badges());
        assert_eq!(badge(&st, 0), Badge::None);
        assert_eq!(badge(&st, 1), Badge::Count(1));
        assert_eq!(st.notes.len(), 3);
    }

    #[test]
    fn quick_switch_away_clears_only_the_visited_app() {
        let mut st = fixture();
        st.new_badges(&[1, 2, 3]);
        st.badges.acknowledge("Mail");
        st.refresh_badges();
        assert_eq!(badge(&st, 0), Badge::Count(2));
        assert_eq!(badge(&st, 1), Badge::None);
    }

    #[test]
    fn dismissals_id_reuse_and_disabled_access_drop_stale_counts() {
        let mut st = fixture();
        st.new_badges(&[1, 2, 3]);
        st.refresh_badges();
        st.notes.remove(0);
        st.refresh_badges();
        assert_eq!(badge(&st, 0), Badge::Count(1));
        st.notes[0].at += 60;
        st.refresh_badges();
        assert_eq!(badge(&st, 0), Badge::None);
        st.notes_ready = false;
        assert!(st.refresh_badges());
        st.notes_ready = true;
        st.refresh_badges();
        assert_eq!(badge(&st, 1), Badge::None);
        st.new_badges(&[1, 2, 3]);
        st.notes.clear();
        st.refresh_badges();
        assert!(st.badges.pending.is_empty());
    }

    #[test]
    fn active_app_muted_and_codes_only_never_collect_pending_counts() {
        let mut st = fixture();
        st.active = 1;
        st.cfg.alerts.muted.push("Mail".into());
        st.new_badges(&[1, 2, 3]);
        assert!(st.badges.pending.is_empty());
        st.active = 0;
        st.cfg.alerts.muted.clear();
        st.cfg.home.notifications = false;
        st.cfg.alerts.codes = true;
        assert!(st.cfg.reads_notifications());
        st.new_badges(&[1, 2, 3]);
        assert!(st.badges.pending.is_empty());
        st.cfg.alerts.in_pill = true;
        st.new_badges(&[1, 2, 3]);
        assert!(st.refresh_badges());
        st.cfg.alerts.muted.push("Chat".into());
        st.refresh_badges();
        assert_eq!(badge(&st, 0), Badge::None);
        st.cfg.alerts.badges = false;
        st.refresh_badges();
        assert_eq!(badge(&st, 1), Badge::None);
        assert!(st.badges.pending.is_empty());
    }

    #[test]
    fn flashing_is_a_dot_not_the_number_of_flashes_or_windows() {
        let mut st = fixture();
        for h in [1, 1, 2, 1] {
            st.attention.insert(h);
        }
        assert_eq!(badge(&st, 0), Badge::Dot);
        st.new_badges(&[1]);
        st.refresh_badges();
        assert_eq!(badge(&st, 0), Badge::Count(1));
        st.cfg.alerts.badges = false;
        assert_eq!(badge(&st, 0), Badge::None);
        st.cfg.alerts.badges = true;
        st.attention.clear();
        st.active = 2;
        st.refresh_badges();
        assert_eq!(badge(&st, 0), Badge::None);
    }

    #[test]
    fn explicit_totals_supersede_duplicates_and_retire_windows_ids() {
        let mut st = fixture();
        st.new_badges(&[1, 2]);
        for w in &mut st.wins[..2] {
            w.title = "(108) Discord".into();
        }
        let mut icon = Icon::default();
        icon.pid = 42;
        icon.tip = "108 unread messages".into();
        st.tray.push(icon);
        st.refresh_badges();
        assert_eq!(badge(&st, 0), Badge::Count(108));
        assert!(badge(&st, 0).label("Chat").contains("108"));
        st.active = 1;
        for w in &mut st.wins[..2] {
            w.title.clear();
        }
        st.tray[0].tip = "1 unread message".into();
        st.refresh_badges();
        assert_eq!(badge(&st, 0), Badge::Count(1));
        st.active = 0;
        st.tray.clear();
        st.refresh_badges();
        assert_eq!(badge(&st, 0), Badge::None);
    }

    #[test]
    fn exact_profile_or_no_guess_for_shared_ids_and_processes() {
        let mut st = fixture();
        let profile = group_id("Chat", "profile", 2);
        st.tasks[0].windows.pop();
        st.tasks.push(Task { id: profile.clone(), windows: vec![2], pinned: false });
        st.owner.insert(2, profile);
        let mut icon = Icon::default();
        icon.pid = 42;
        icon.tip = "42 unread messages".into();
        st.tray.push(icon);
        st.new_badges(&[1, 2]);
        st.refresh_badges();
        assert_eq!(badge(&st, 0), Badge::None);
        assert_eq!(badge(&st, 2), Badge::None);
        st.wins[1].aumid = "Chat.Profile2".into();
        st.notes.push(note(4, "Chat.Profile2"));
        st.new_badges(&[4]);
        st.refresh_badges();
        assert_eq!(badge(&st, 0), Badge::None);
        assert_eq!(badge(&st, 2), Badge::Count(1));
    }
}
