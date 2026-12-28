//! Pointer dismissal is opt-in. Only an actual visit or an explicit click
//! arms it. Keyboard input and unrelated presentations start over unarmed.
use desktop_bar_core::Rect;
use std::time::{Duration, Instant};

const GRACE: Duration = Duration::from_millis(500);
const NEAR_GRACE: Duration = Duration::from_millis(1200);

#[derive(Clone, Copy)]
pub enum Event {
    Pointer(i32, i32),
    WindowExit(isize),
    Deadline,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zone {
    Panel,
    Trigger,
    Near,
    Away,
}

/// Logical coordinates on the panel's own monitor. The small margin also
/// covers the rounded corners and the gap between a button and a popover.
pub fn zone(panel: Rect, radius: f32, trigger: Option<Rect>, x: f32, y: f32) -> Zone {
    let inside = |r: Rect, radius: f32| {
        if !r.contains(x, y) {
            return false;
        }
        let radius = radius.min(r.w.min(r.h) * 0.5);
        let dx = (radius - (x - r.x).min(r.right() - x)).max(0.);
        let dy = (radius - (y - r.y).min(r.bottom() - y)).max(0.);
        dx * dx + dy * dy <= radius * radius
    };
    if inside(panel, radius) {
        return Zone::Panel;
    }
    if trigger.is_some_and(|r| inside(r, r.h / 2.)) {
        return Zone::Trigger;
    }
    if panel.inset(-12., -12.).contains(x, y) || trigger.is_some_and(|r| r.inset(-12., -12.).contains(x, y)) {
        return Zone::Near;
    }
    Zone::Away
}

#[derive(Default, Debug, PartialEq)]
pub enum Guard {
    #[default]
    Unarmed,
    Inside,
    Left(Instant),
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Keep,
    Check(Instant),
    Close,
}

impl Guard {
    /// Recheck at the deadline even outside the input window. Repeated
    /// movements away cannot postpone closing, and a return always cancels.
    pub fn observe(&mut self, now: Instant, zone: Zone, visit: bool) -> Action {
        if *self == Self::Unarmed && !(visit && zone == Zone::Panel) {
            return Action::Keep;
        }
        if matches!(zone, Zone::Panel | Zone::Trigger) {
            *self = Self::Inside;
            return Action::Keep;
        }
        let left = match *self {
            Self::Left(at) => at,
            _ => now,
        };
        *self = Self::Left(left);
        // WM_MOUSELEAVE often arrives at the very first pixel outside
        // the window. Check again at 500 ms before granting extra time.
        let due = if zone == Zone::Near && now >= left + GRACE { left + NEAR_GRACE } else { left + GRACE };
        // Never swap a surface underneath an incoming press or wheel event.
        if !visit && now >= due {
            *self = Self::Unarmed;
            Action::Close
        } else {
            Action::Check(due)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_bar_core::rect;

    #[test]
    fn keyboard_open_or_typing_waits_for_a_real_panel_visit() {
        let mut g = Guard::default();
        let t = Instant::now();
        for (z, visit) in [(Zone::Away, true), (Zone::Near, true), (Zone::Trigger, true), (Zone::Panel, false)] {
            assert_eq!(g.observe(t, z, visit), Action::Keep);
            assert_eq!(g, Guard::Unarmed);
        }
        assert_eq!(g.observe(t, Zone::Panel, true), Action::Keep);
        assert_eq!(g.observe(t, Zone::Away, true), Action::Check(t + GRACE));
        g = Guard::Unarmed;
        assert_eq!(g.observe(t + GRACE, Zone::Away, false), Action::Keep);
    }

    #[test]
    fn returning_to_the_button_or_panel_restarts_the_full_grace_period() {
        for back in [Zone::Panel, Zone::Trigger] {
            let mut g = Guard::Inside;
            let t = Instant::now();
            assert_eq!(g.observe(t, Zone::Away, true), Action::Check(t + GRACE));
            assert_eq!(g.observe(t + GRACE / 2, Zone::Away, true), Action::Check(t + GRACE));
            assert_eq!(g.observe(t + GRACE, back, false), Action::Keep);
            assert_eq!(g.observe(t + GRACE, Zone::Away, true), Action::Check(t + GRACE * 2));
            assert_eq!(g.observe(t + GRACE * 2, Zone::Away, false), Action::Close);
            assert_eq!(g.observe(t + GRACE * 3, Zone::Away, false), Action::Keep);
        }
    }

    #[test]
    fn narrow_misses_and_crossing_the_gap_on_either_edge_get_extra_time() {
        for (y, ty, between) in [(68., 10., 57.), (532., 950., 941.)] {
            let r = rect(100., y, 440., 400.);
            let button = Some(rect(200., ty, 40., 40.));
            let at = |x, y| zone(r, 28., button, x, y);
            assert_eq!(at(220., between), Zone::Near);
            assert_eq!(at(220., ty + 5.), Zone::Trigger);
            assert_eq!(at(220., r.cy()), Zone::Panel);
            assert_eq!(at(90., r.cy()), Zone::Near);
            assert_eq!(at(102., r.y + 2.), Zone::Near);
            assert_eq!(at(r.right() - 1., r.bottom() - 1.), Zone::Near);
            assert_eq!(at(-30., r.cy()), Zone::Away);
        }
        let t = Instant::now();
        let mut g = Guard::Inside;
        assert_eq!(g.observe(t, Zone::Away, true), Action::Check(t + GRACE));
        assert_eq!(g.observe(t + GRACE, Zone::Near, false), Action::Check(t + NEAR_GRACE));
        assert_eq!(g.observe(t + NEAR_GRACE, Zone::Panel, true), Action::Keep);
    }

    #[test]
    fn the_first_pixel_outside_does_not_delay_a_deliberate_exit() {
        let t = Instant::now();
        let mut g = Guard::Inside;
        assert_eq!(g.observe(t, Zone::Near, false), Action::Check(t + GRACE));
        assert_eq!(g.observe(t + GRACE, Zone::Away, true), Action::Check(t + GRACE));
        assert_eq!(g.observe(t + GRACE, Zone::Away, false), Action::Close);
        g = Guard::Inside;
        assert_eq!(g.observe(t, Zone::Near, false), Action::Check(t + GRACE));
        assert_eq!(g.observe(t + GRACE, Zone::Near, false), Action::Check(t + NEAR_GRACE));
        assert_eq!(g.observe(t + NEAR_GRACE, Zone::Near, false), Action::Close);
    }
}
