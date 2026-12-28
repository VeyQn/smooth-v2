//! Limit asynchronous position corrections while a fullscreen or maximized window settles.
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Alignment {
    target: Option<(isize, isize, i32)>,
    due: Option<Instant>,
    attempts: usize,
    clear_since: Option<Instant>,
}

impl Alignment {
    /// Retain a window's retry budget across short bursts of resize events.
    pub fn keep_after_clear(&mut self, now: Instant) -> bool {
        now.duration_since(*self.clear_since.get_or_insert(now)) < Duration::from_millis(400)
    }

    pub fn is_retry(&self) -> bool {
        self.attempts > 1
    }

    /// Return whether to move now and when to sample the real position again.
    /// A single correct frame can be followed by another work-area update.
    pub fn poll(&mut self, now: Instant, shifted: Option<(isize, isize, i32)>, edge_still_reserved: bool) -> (bool, Option<Instant>) {
        const CHECK_MS: [u64; 3] = [100, 180, 180];
        if shifted.is_none() {
            self.keep_after_clear(now);
            return (false, None);
        }
        let settled = self.clear_since.take().is_some_and(|since| now.duration_since(since) >= Duration::from_millis(400));
        if self.target != shifted || settled {
            self.target = shifted;
            self.attempts = 0;
            self.due = edge_still_reserved.then_some(now + Duration::from_millis(50));
        }
        if (self.attempts > 0 || edge_still_reserved) && self.due.is_some_and(|t| now < t) {
            return (false, self.due);
        }
        let Some(&delay) = CHECK_MS.get(self.attempts) else { return (false, None) };
        self.attempts += 1;
        // Verify even the final asynchronous move. A persistent offset after
        // that gets no further timers or corrections.
        self.due = Some(now + Duration::from_millis(delay));
        (true, self.due)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: Option<(isize, isize, i32)> = Some((7, 1, 58));

    #[test]
    fn release_can_resolve_the_offset_without_a_move() {
        let mut a = Alignment::default();
        let now = Instant::now();
        let (move_now, due) = a.poll(now, GAME, true);
        assert!(!move_now);
        let due = due.unwrap();
        assert_eq!(a.poll(now + Duration::from_millis(10), GAME, true), (false, Some(due)));
        assert_eq!(a.poll(due, None, false), (false, None));
    }

    #[test]
    fn successful_move_stops_on_verification() {
        let mut a = Alignment::default();
        let (move_now, due) = a.poll(Instant::now(), GAME, false);
        assert!(move_now);
        assert_eq!(a.poll(due.unwrap(), None, false), (false, None));
    }

    #[test]
    fn failed_moves_are_bounded_even_if_the_work_area_stays_stale() {
        let mut a = Alignment::default();
        let mut at = a.poll(Instant::now(), GAME, true).1.unwrap();
        for _ in 0..3 {
            let (move_now, due) = a.poll(at, GAME, true);
            assert!(move_now);
            let due = due.unwrap();
            assert!((90..=200).contains(&(due - at).as_millis()));
            assert_eq!(a.poll(due - Duration::from_millis(1), GAME, false), (false, Some(due)));
            at = due;
        }
        assert_eq!(a.poll(at, GAME, false), (false, None));
        assert_eq!(a.poll(at + Duration::from_secs(10), GAME, false), (false, None));
    }

    #[test]
    fn brief_correct_frames_keep_the_budget_but_later_displacements_can_retry() {
        let mut a = Alignment::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for ms in [0, 100, 280] {
            assert!(a.poll(at(ms), GAME, false).0);
            assert_eq!(a.poll(at(ms + 16), None, false), (false, None));
        }
        assert_eq!(a.poll(at(480), GAME, false), (false, None));
        a.poll(at(500), None, false);
        assert!(a.poll(at(1000), GAME, false).0);
    }

    #[test]
    fn a_settled_window_can_drop_its_retry_state() {
        let mut a = Alignment::default();
        let now = Instant::now();
        assert!(a.poll(now, GAME, false).0);
        assert!(!a.is_retry());
        assert!(a.keep_after_clear(now));
        assert!(a.keep_after_clear(now + Duration::from_millis(399)));
        assert!(!a.keep_after_clear(now + Duration::from_millis(400)));
    }

    #[test]
    fn new_window_monitor_or_edge_gets_its_own_attempt() {
        let mut a = Alignment::default();
        let now = Instant::now();
        for target in [GAME, Some((8, 1, 58)), Some((8, 2, 58)), Some((8, 2, -58))] {
            assert!(a.poll(now, target, false).0);
            assert!(!a.poll(now, target, false).0);
        }
    }
}
