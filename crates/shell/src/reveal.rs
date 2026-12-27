//! Intentional, temporary access to a bar on a fullscreen monitor. An idle
//! edge has no HWND hit area. Only the small button can request the row.
use desktop_bar_compose::{glass, Align, Gfx, Layer, Painter, TextStyle};
use desktop_bar_core::{color::Palette, config::Edge, i18n::tr, rect, Rect};
use desktop_bar_motion::Motion;
use desktop_bar_platform::util::Monitor;
use std::{
    rc::Rc,
    time::{Duration, Instant},
};
use windows::core::Result;
use windows_numerics::Vector3;

pub const POLL_MS: u64 = 90;
const DWELL: Duration = Duration::from_millis(260);
const LEAVE: Duration = Duration::from_millis(250);

#[derive(Default)]
pub struct Reveal {
    /// Scoped to a particular fullscreen window, even across an Alt+Tab
    /// directly from one presentation to another on this same monitor.
    source: Option<isize>,
    phase: Phase,
}

#[derive(Default, Clone, Copy)]
enum Phase {
    #[default]
    Idle,
    Waiting {
        x: i32,
        since: Instant,
    },
    Button {
        bounds: Rect,
        pressed: bool,
    },
    Open {
        left: Option<Instant>,
    },
}

impl Reveal {
    pub fn follow(&mut self, window: Option<isize>) {
        if self.source != window {
            self.source = window;
            self.clear();
        }
    }
    pub fn source(&self) -> Option<isize> {
        self.source
    }
    pub fn watching(&self) -> bool {
        self.source.is_some()
    }
    pub fn clear(&mut self) {
        self.phase = Phase::Idle;
    }
    pub fn open(&self) -> bool {
        matches!(self.phase, Phase::Open { .. })
    }
    pub fn button(&self) -> Option<Rect> {
        if let Phase::Button { bounds, .. } = self.phase {
            Some(bounds)
        } else {
            None
        }
    }
    /// Physical monitor-local coordinates. Never arm on a drag, a hidden
    /// game cursor, or a quick sweep along the top of the screen.
    pub fn poll(&mut self, now: Instant, m: &Monitor, edge: Edge, pointer: Option<(i32, i32)>, busy: bool, width: impl FnOnce() -> f32) -> bool {
        if !self.watching() {
            return false;
        }
        let before = (self.open(), self.button());
        let position = pointer.and_then(|(sx, sy)| {
            let x = sx - m.x;
            let y = sy - m.y;
            if !(0..m.w).contains(&x) || !(0..m.h).contains(&y) {
                return None;
            }
            Some((x, y, if edge == Edge::Top { y } else { m.h - 1 - y }))
        });
        self.phase = match self.phase {
            Phase::Open { left } => {
                if busy || position.is_some_and(|(_, _, d)| (d as f32) < 84.0 * m.scale) {
                    Phase::Open { left: None }
                } else if left.is_some_and(|t| now.duration_since(t) >= LEAVE) {
                    Phase::Idle
                } else {
                    Phase::Open { left: Some(left.unwrap_or(now)) }
                }
            }
            _ if busy => Phase::Idle,
            Phase::Button { bounds, pressed } if position.is_some_and(|(x, y, _)| bounds.contains(x as f32, y as f32)) => Phase::Button { bounds, pressed },
            _ => {
                if let Some((x, _, 0)) = position {
                    match self.phase {
                        Phase::Waiting { x: anchor, since } if ((x - anchor).abs() as f32) <= 8.0 * m.scale => {
                            if now.duration_since(since) < DWELL {
                                self.phase
                            } else {
                                let w = (width() * m.scale).ceil().min(m.w as f32);
                                let h = (36.0 * m.scale).ceil().min(m.h as f32);
                                let x = (x as f32 - w * 0.5).round().clamp(0.0, m.w as f32 - w);
                                let y = if edge == Edge::Top { 0.0 } else { m.h as f32 - h };
                                Phase::Button { bounds: rect(x, y, w, h), pressed: false }
                            }
                        }
                        _ => Phase::Waiting { x, since: now },
                    }
                } else {
                    Phase::Idle
                }
            }
        };
        before != (self.open(), self.button())
    }
    /// Only a complete left click inside this same button can reveal the row.
    pub fn click(&mut self, x: i32, y: i32, down: bool) -> bool {
        let Phase::Button { bounds, pressed } = &mut self.phase else { return false };
        let inside = bounds.contains(x as f32, y as f32);
        if down {
            *pressed = inside;
        } else if std::mem::take(pressed) && inside {
            self.phase = Phase::Open { left: None };
            return true;
        }
        false
    }
}

pub fn width(gfx: &Gfx) -> f32 {
    (gfx.shared.measure(tr("Show bar"), 13.0, 600, None).0.ceil() + 51.0).max(108.0)
}

/// Draw in logical units. The small gap between the pill and the edge also
/// accepts the click so a user can stay right against the monitor boundary.
pub fn draw(p: &Painter, c: Palette, edge: Edge) {
    let r = p.area().inset(1.0, 2.0);
    let base = c.solid.alpha(1.0);
    p.fill_gradient(r, r.h / 2.0, &[(0.0, base.mix(c.accent, 0.16)), (1.0, base.mix(c.accent, 0.04))], false);
    p.stroke(r, r.h / 2.0, 1.0, base.mix(c.accent, 0.68));
    let (x, y) = (r.x + 17.0, r.cy());
    p.circle(x, y, 10.0, c.accent);
    let dy = if edge == Edge::Top { 1.0 } else { -1.0 };
    p.polyline(&[(x - 4.0, y - 1.5 * dy), (x, y + 2.0 * dy), (x + 4.0, y - 1.5 * dy)], 1.9, c.on_accent);
    let text = rect(r.x + 33.0, r.y, r.w - 45.0, r.h);
    p.text(tr("Show bar"), text, TextStyle { size: 13.0, weight: 600, align: Align::Left, color: c.text, wrap: false });
}

pub fn make(gfx: &Rc<Gfx>, c: Palette, edge: Edge, r: Rect, k: f32, motion: Motion) -> Result<Layer> {
    let layer = gfx.layer()?;
    layer.paint(r.w / k, r.h / k, k, |p| draw(p, c, edge))?;
    let v = &layer.visual;
    v.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
    v.SetCenterPoint(Vector3 { X: r.w / 2.0, Y: if edge == Edge::Top { 0.0 } else { r.h }, Z: 0.0 })?;
    glass::scale(v, Some(0.90), 1.0, motion.follow(), Duration::ZERO)?;
    glass::fade(v, Some(0.0), 1.0, motion.content_in(), Duration::ZERO)?;
    Ok(layer)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn monitor(scale: f32) -> Monitor {
        Monitor { id: 2, name: "Secondary".into(), x: -1920, y: 120, w: 1920, h: 1080, scale, primary: false }
    }
    fn sample(r: &mut Reveal, m: &Monitor, now: Instant, edge: Edge, x: i32, away: i32, busy: bool) -> bool {
        let y = if edge == Edge::Top { away } else { m.h - 1 - away };
        r.poll(now, m, edge, Some((m.x + x, m.y + y)), busy, || 108.0)
    }

    #[test]
    fn only_a_deliberate_pause_offers_the_button() {
        let m = monitor(1.0);
        let mut r = Reveal::default();
        let t = Instant::now();
        r.follow(Some(42));
        let edge = Edge::Top;
        for (i, (x, y, busy)) in
            [(280, 0, false), (280, 1, false), (280, 0, false), (290, 0, false), (552, 0, false), (552, 0, true), (552, 0, false), (1920, 0, false), (552, 0, false)].into_iter().enumerate()
        {
            assert!(!sample(&mut r, &m, t + DWELL * i as u32, edge, x, y, busy));
            assert!(r.button().is_none());
        }
        // A hidden pointer breaks a pending dwell, even at the last pixel.
        assert!(!r.poll(t + DWELL * 9, &m, edge, None, false, || panic!()));
        assert!(!sample(&mut r, &m, t + DWELL * 10, edge, 552, 0, false));
        assert!(sample(&mut r, &m, t + DWELL * 11, edge, 552, 0, false));
        assert!(!r.open());
        assert!(sample(&mut r, &m, t + DWELL * 12, edge, 800, 120, false));
        assert!(r.button().is_none());
    }

    #[test]
    fn both_edges_accept_only_matched_clicks_and_leave_the_other_monitor_alone() {
        let t = Instant::now();
        for k in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let m = monitor(k);
            for edge in [Edge::Top, Edge::Bottom] {
                for x in [0, 1, 700, 1919] {
                    let mut r = Reveal::default();
                    r.follow(Some(7));
                    assert!(!sample(&mut r, &m, t, edge, x, 0, false));
                    assert!(!sample(&mut r, &m, t + DWELL - Duration::from_millis(1), edge, x, 0, false));
                    assert!(sample(&mut r, &m, t + DWELL, edge, x, 0, false));
                    let b = r.button().unwrap();
                    assert!(b.x >= 0.0 && b.right() <= 1920.0 && b.y >= 0.0 && b.bottom() <= 1080.0);
                    let y = if edge == Edge::Top { 0 } else { 1079 };
                    assert!(!r.click(x, y, false));
                    assert!(!r.click(x, y, true));
                    assert!(!r.click(x, 540, false));
                    assert!(!r.open());
                    assert!(!r.click(x, y, true));
                    assert!(r.click(x, y, false));
                    assert!(r.open() && r.button().is_none());
                    assert!(!sample(&mut r, &m, t + DWELL * 2, edge, 600, 20, false));
                    assert!(!sample(&mut r, &m, t + DWELL * 3, edge, 600, 450, true));
                    assert!(!sample(&mut r, &m, t + DWELL * 4, edge, 1920, 0, false));
                    assert!(sample(&mut r, &m, t + DWELL * 4 + LEAVE, edge, 1920, 0, false));
                    assert!(!r.open());
                }
            }
        }
    }

    #[test]
    fn switching_fullscreen_windows_discards_the_offer_and_open_row() {
        let t = Instant::now();
        let m = monitor(1.0);
        let mut r = Reveal::default();
        for window in [3, 4] {
            r.follow(Some(window));
            assert!(!sample(&mut r, &m, t, Edge::Top, 400, 0, false));
            assert!(sample(&mut r, &m, t + DWELL, Edge::Top, 400, 0, false));
            assert!(!r.click(400, 0, true));
            if window == 3 {
                r.follow(Some(4));
                assert!(!r.click(400, 0, false));
            } else {
                r.follow(Some(window));
                assert!(r.click(400, 0, false));
                r.follow(None);
            }
            assert!(!r.open() && r.button().is_none());
        }
        assert!(!r.watching());
    }
}
