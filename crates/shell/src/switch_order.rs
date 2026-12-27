//! Keep the switcher's activation order separate from the desktop's stacking order.
use std::collections::{HashMap, HashSet};

type Window = (isize, u32); // HWND and owning process

#[derive(Default)]
pub struct SwitchOrder {
    // Only live windows, newest first. No titles, timestamps, or on-disk history.
    recent: Vec<Window>,
    // The process associated with each handle when Alt+Tab started.
    session: HashMap<isize, u32>,
    pub back: bool,
}

impl SwitchOrder {
    /// Only actual foreground changes promote a window. Drawing a preview,
    /// appearing above another window, or requesting focus does not count.
    pub fn activated(&mut self, window: Window) {
        // A transient focus change during a chord must not rewrite the next
        // Alt+Tab. The shell ends the chord before activating the chosen app.
        if !self.session.is_empty() {
            return;
        }
        if self.recent.first() != Some(&window) {
            self.recent.retain(|w| w.0 != window.0);
            self.recent.insert(0, window);
        }
    }

    /// Freeze the order for one held chord. Before a window's first activation,
    /// preserve enumeration order within each band, placing topmost windows last.
    pub fn begin(&mut self, windows: impl Iterator<Item = (Window, bool)>, back: bool) -> Vec<isize> {
        self.back = back;
        self.session.clear();
        let positions: HashMap<_, _> = self.recent.iter().copied().enumerate().map(|(i, w)| (w, i)).collect();
        let mut ordered = Vec::new();
        for (window @ (h, pid), topmost) in windows {
            self.session.insert(h, pid);
            ordered.push((h, positions.get(&window).copied().unwrap_or(usize::MAX), topmost));
        }
        ordered.sort_by_key(|&(_, rank, topmost)| (rank, topmost));
        ordered.into_iter().map(|(h, _, _)| h).collect()
    }

    pub fn end(&mut self) {
        self.session.clear();
    }

    /// Do not insert new windows or reorder an open picker. If a window closes,
    /// keep the chosen window or advance in the same direction if it was closed.
    pub fn refresh(&mut self, live: impl Iterator<Item = Window>, all: &mut Vec<isize>, visible: &mut Vec<isize>, selected: &mut usize) -> bool {
        if self.recent.is_empty() && self.session.is_empty() {
            return false;
        }
        let live: HashSet<_> = live.collect();
        self.recent.retain(|w| live.contains(w));
        if self.session.is_empty() {
            return false;
        }
        self.session.retain(|h, pid| live.contains(&(*h, *pid)));
        let old = all.len();
        all.retain(|h| self.session.contains_key(h));
        if old == all.len() {
            return false;
        }
        let chosen = visible.get(*selected).copied();
        let before = visible.iter().take(*selected).filter(|h| self.session.contains_key(h)).count();
        visible.retain(|h| self.session.contains_key(h));
        *selected = if visible.is_empty() {
            0
        } else if chosen.is_some_and(|h| self.session.contains_key(&h)) {
            before
        } else if self.back {
            (before + visible.len() - 1) % visible.len()
        } else {
            before % visible.len()
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A topmost browser window, a regular window of the same process, and another app.
    const FLOATING: Window = (1, 100);
    const BROWSER: Window = (2, 100);
    const APP: Window = (3, 200);
    const STACK: [(Window, bool); 3] = [(FLOATING, true), (APP, false), (BROWSER, false)];

    #[test]
    fn topmost_is_eligible_but_does_not_steal_the_previous_app_slot() {
        let mut order = SwitchOrder::default();
        order.activated(APP);
        assert_eq!(order.begin(STACK.into_iter(), false), [3, 2, 1]);
        order.end();
        order.activated(BROWSER);
        assert_eq!(order.begin(STACK.into_iter(), false), [2, 3, 1]);
        order.end();
        order.activated(FLOATING);
        order.activated(APP);
        assert_eq!(order.begin(STACK.into_iter(), false), [3, 1, 2]);
        order.end();
        order.activated(BROWSER);
        order.activated(APP);
        assert_eq!(order.begin(STACK.into_iter(), false), [3, 2, 1]);
        order.end();
    }

    #[test]
    fn briefly_focusing_a_normal_preview_during_alt_tab_keeps_the_previous_app_second() {
        let mut order = SwitchOrder::default();
        let preview = (4, 300);
        let stack = [(preview, false), (APP, false), (BROWSER, false)];
        order.activated(BROWSER);
        order.activated(APP);
        assert_eq!(order.begin(stack.into_iter(), false), [3, 2, 4]);
        // A third-party window takes focus between Tab down and Alt up.
        order.activated(preview);
        order.end();
        order.activated(BROWSER);
        assert_eq!(order.begin(stack.into_iter(), false), [2, 3, 4]);
        order.end();
        // Using the preview normally should still make it the previous app.
        order.activated(preview);
        order.activated(BROWSER);
        assert_eq!(order.begin(stack.into_iter(), false), [2, 4, 3]);
    }

    #[test]
    fn a_window_that_closes_or_changes_process_cannot_be_selected_by_its_old_handle() {
        let mut order = SwitchOrder::default();
        order.activated(BROWSER);
        order.activated(APP);
        let mut all = order.begin(STACK.into_iter(), false);
        let mut visible = all.clone();
        let mut chosen = 1;
        assert!(order.refresh([APP, (2, 300), FLOATING].into_iter(), &mut all, &mut visible, &mut chosen));
        assert_eq!(all, [3, 1]);
        assert_eq!(visible[chosen], 1);
        assert_eq!(order.recent, [APP]);
        assert!(order.refresh([FLOATING].into_iter(), &mut all, &mut visible, &mut chosen));
        assert_eq!((chosen, visible[chosen]), (0, 1));
    }

    #[test]
    fn filtered_reverse_cycle_stays_frozen_and_skips_closed_windows() {
        let mut order = SwitchOrder::default();
        let mut all = order.begin(STACK.into_iter(), true);
        let mut visible = vec![2, 1];
        let mut chosen = 1;
        order.activated(FLOATING);
        assert!(!order.refresh([FLOATING, BROWSER, APP, (7, 500)].into_iter(), &mut all, &mut visible, &mut chosen));
        assert_eq!(all, [3, 2, 1]);
        assert!(order.refresh([APP, BROWSER].into_iter(), &mut all, &mut visible, &mut chosen));
        assert_eq!((chosen, visible[chosen]), (0, 2));
        order.end();
        chosen = 5;
        assert!(!order.refresh([APP].into_iter(), &mut all, &mut visible, &mut chosen));
        assert_eq!(chosen, 5, "Start and clipboard selections are independent");
    }
}
