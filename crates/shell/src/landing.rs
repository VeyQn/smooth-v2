//! One physical drop area for OLE, the input window and the final permission
//! check. Composition runs the motion independently of the OLE drag loop.
use crate::views::bin;
use desktop_bar_compose::{
    glass::{fade, go, scale},
    Gfx, Painter,
};
use desktop_bar_core::{color::Palette, rect, Rect};
use desktop_bar_motion::Motion;
use std::{rc::Rc, time::Duration};
use windows::{core::*, UI::Composition::*};
use windows_numerics::Vector3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zone {
    /// Normal icon plus a narrow channel all the way to the screen edge.
    pub shaft: Rect,
    /// A broad landing area, present only for a drag.
    pub pad: Option<Rect>,
}
impl Zone {
    pub fn contains(self, x: i32, y: i32) -> bool {
        let inside = |r: Rect| r.contains(x as f32, y as f32);
        inside(self.shaft) || self.pad.is_some_and(inside)
    }
    pub fn offset(self, x: f32, y: f32) -> Self {
        Self { shaft: self.shaft.offset(x, y), pad: self.pad.map(|p| p.offset(x, y)) }
    }
}

pub fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/// All inputs and results in monitor-local physical pixels. The pad can
/// extend sideways under other buttons but never over them.
pub fn zone(icon: Rect, screen: (i32, i32), bottom: bool, k: f32, strip_pixels: i32, width: Option<f32>, obstacles: &[Rect]) -> Zone {
    let (w, h) = (screen.0 as f32, screen.1 as f32);
    let mut shaft = if bottom { rect(icon.x, icon.y, icon.w, h - icon.y) } else { rect(icon.x, 0.0, icon.w, icon.bottom()) };
    let Some(width) = width else { return Zone { shaft, pad: None } };
    let margin = (4.0 * k).round();
    let mut left = (icon.x - margin).max(0.0);
    let mut right = (icon.right() + margin).min(w);
    for b in obstacles {
        if b.right() <= icon.x {
            left = left.max(b.right());
        }
        if b.x >= icon.right() {
            right = right.min(b.x);
        }
    }
    let width = (width * k).round().min(w - 2.0 * margin).max(1.0);
    let x = (icon.cx() - width / 2.0).round().clamp(margin, (w - width - margin).max(margin));
    let height = (44.0 * k).round();
    let depth = strip_pixels as f32;
    let y = if bottom { h - depth - height } else { depth };
    let face = rect(x, y, width, height);
    if y < 0.0 || face.bottom() > h || obstacles.iter().any(|&r| overlaps(face, r)) {
        return Zone { shaft, pad: None };
    }
    shaft.x = left;
    shaft.w = right - left;
    if bottom {
        shaft.y = face.bottom();
        shaft.h = h - shaft.y;
    } else {
        shaft.h = face.y;
    }
    Zone { shaft, pad: Some(face) }
}

fn xyz(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    pub icon: Rect,
    pub pad: Option<Rect>,
    pub full: bool,
    pub palette: Palette,
}

pub struct Feedback {
    pub root: ContainerVisual,
    pub look: Look,
    pub hot: bool,
    disc: ContainerVisual,
    lid: SpriteVisual,
    chip: Option<ContainerVisual>,
    bright: Option<SpriteVisual>,
    paper: Option<SpriteVisual>,
    k: f32,
}

impl Feedback {
    pub fn new(gfx: &Rc<Gfx>, look: Look, k: f32, m: Motion) -> Result<Self> {
        let Look { icon, pad, palette: c, full } = look;
        let make = |w: f32, h: f32, f: &dyn Fn(&Painter)| -> Result<SpriteVisual> {
            let layer = gfx.layer()?;
            layer.paint(w, h, k, |p| f(p))?;
            Ok(layer.visual)
        };
        let root = gfx.compositor.CreateContainerVisual()?;
        let disc = gfx.compositor.CreateContainerVisual()?;
        let half = 20.0 * k;
        let d = icon.w.min(icon.h).min(40.0 * k) / k;
        disc.SetCenterPoint(xyz(half, half))?;
        disc.SetOffset(xyz(icon.cx() - half, icon.cy() - half))?;
        let basket = make(40.0, 40.0, &|p| {
            let a = p.area();
            let halo = a.center(d, d);
            p.fill(halo, d / 2.0, c.solid.alpha(1.0).mix(c.accent, 0.24));
            p.stroke(halo, d / 2.0, 1.8, c.accent);
            bin::basket(p, a, c, full);
        })?;
        let lid = make(40.0, 40.0, &|p| bin::lid(p, p.area(), c, full))?;
        lid.SetCenterPoint(xyz(28.0 * k, 14.0 * k))?;
        disc.Children()?.InsertAtTop(&basket)?;
        disc.Children()?.InsertAtTop(&lid)?;
        disc.SetOpacity(0.0)?;
        root.Children()?.InsertAtTop(&disc)?;
        let (mut chip, mut bright, mut paper) = (None, None, None);
        if let Some(pad) = pad {
            let panel = gfx.compositor.CreateContainerVisual()?;
            let a = make(pad.w / k, pad.h / k, &|p| bin::hint(p, p.area(), c, false))?;
            let b = make(pad.w / k, pad.h / k, &|p| bin::hint(p, p.area(), c, true))?;
            b.SetOpacity(0.0)?;
            let f = make(28.0, 28.0, &|p| bin::paper(p, p.area()))?;
            f.SetOffset(xyz(9.0 * k, pad.h / 2.0 - 14.0 * k))?;
            f.SetCenterPoint(xyz(14.0 * k, 14.0 * k))?;
            panel.Children()?.InsertAtTop(&a)?;
            panel.Children()?.InsertAtTop(&b)?;
            panel.Children()?.InsertAtTop(&f)?;
            panel.SetOffset(xyz(pad.x, pad.y))?;
            panel.SetCenterPoint(xyz(icon.cx() - pad.x, icon.cy() - pad.y))?;
            root.Children()?.InsertAtTop(&panel)?;
            scale(&panel, Some(0.66), 1.0, m.follow(), Duration::ZERO)?;
            fade(&panel, Some(0.0), 1.0, m.content_in(), Duration::ZERO)?;
            chip = Some(panel);
            bright = Some(b);
            paper = Some(f);
        }
        Ok(Self { root, look, hot: false, disc, lid, chip, bright, paper, k })
    }

    pub fn hover(&mut self, hot: bool, m: Motion) -> Result<()> {
        if self.hot == hot {
            return Ok(());
        }
        self.hot = hot;
        let opacity = if hot { 1.0 } else { 0.0 };
        let spring = if hot { m.bounce() } else { m.retreat() };
        fade(&self.disc, None, opacity, m.content_out(), Duration::ZERO)?;
        scale(&self.disc, None, if hot { 1.11 } else { 1.0 }, spring, Duration::ZERO)?;
        go(&self.lid, h!("RotationAngleInDegrees"), None, if hot { 24.0 } else { 0.0 }, spring, Duration::ZERO)?;
        go(&self.lid, h!("Offset.Y"), None, -1.5 * self.k * opacity, spring, Duration::ZERO)?;
        if let Some(b) = &self.bright {
            fade(b, None, opacity, m.content_out(), Duration::ZERO)?;
        }
        if let Some(f) = &self.paper {
            go(f, h!("RotationAngleInDegrees"), None, if hot { -9.0 } else { 0.0 }, spring, Duration::ZERO)?;
            scale(f, if hot { Some(1.65) } else { None }, 1.0, m.follow(), Duration::ZERO)?;
        }
        Ok(())
    }

    pub fn leave(&mut self, drop: bool, m: Motion) -> Result<Duration> {
        let zero = Duration::ZERO;
        let t = m.popover();
        let delay = if drop { m.content_out() } else { zero };
        if let Some(f) = &self.paper {
            if let Some(p) = self.look.pad.filter(|_| drop) {
                let icon = self.look.icon;
                go(f, h!("Offset.X"), None, icon.cx() - p.x - 14.0 * self.k, m.follow(), zero)?;
                go(f, h!("Offset.Y"), None, icon.cy() - p.y - 14.0 * self.k, m.follow(), zero)?;
                scale(f, None, 0.08, m.retreat(), zero)?;
            }
        }
        if let Some(chip) = &self.chip {
            scale(chip, None, if drop { 0.5 } else { 0.86 }, m.retreat(), zero)?;
        }
        go(&self.lid, h!("RotationAngleInDegrees"), None, 0.0, m.follow(), delay)?;
        go(&self.lid, h!("Offset.Y"), None, 0.0, m.follow(), delay)?;
        scale(&self.disc, None, 1.0, m.bounce(), delay)?;
        fade(&self.root, None, 0.0, t, delay)?;
        Ok(t + delay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expanded_target_is_continuous_at_both_edges_and_on_shifted_monitors() {
        for bottom in [false, true] {
            for k in [1.0f32, 1.25, 1.5, 2.0] {
                let side = 40.0 * k;
                let y = if bottom { 1080.0 - 50.0 * k } else { 10.0 * k };
                for x in [4.0 * k, 920.0, 1920.0 - side - 4.0 * k] {
                    let icon = rect(x, y, side, side);
                    let z = zone(icon, (1920, 1080), bottom, k, (crate::layout::STRIP * k).round() as i32, Some(157.0), &[]);
                    let pad = z.pad.unwrap();
                    assert!(pad.x >= 0.0 && pad.right() <= 1920.0);
                    let on_second = z.offset(-1920.0, -120.0);
                    let cx = icon.cx() as i32 - 1920;
                    for row in 0..pad.h as i32 + z.shaft.h as i32 {
                        assert!(on_second.contains(cx, if bottom { 1079 - row } else { row } - 120));
                    }
                    assert!(on_second.contains(pad.x as i32 - 1919, pad.cy() as i32 - 120));
                    assert!(!on_second.contains(cx, if bottom { pad.y as i32 - 1 } else { pad.bottom() as i32 } - 120));
                }
            }
        }
    }

    #[test]
    fn veyqn_pad_begins_at_the_rounded_work_area_edge() {
        let size = desktop_bar_core::config::Size::Veyqn;
        let row = crate::layout::Band::new(size);
        for bottom in [false, true] {
            let icon = rect(940.0, if bottom { 1052.0 } else { 2.0 }, 26.0, 26.0);
            let k = size.factor();
            let z = zone(icon, (1920, 1080), bottom, k, row.pixels(k), Some(156.0), &[]);
            let pad = z.pad.unwrap();
            assert_eq!(if bottom { 1080.0 - pad.bottom() } else { pad.y }, 30.0);
            for i in 0..64 {
                assert!(z.contains(953, if bottom { 1079 - i } else { i }));
            }
        }
    }

    #[test]
    fn adjacent_buttons_and_panels_keep_their_hit_areas() {
        let icon = rect(180.0, 10.0, 40.0, 40.0);
        let obstacles = [rect(140.0, 10.0, 40.0, 40.0), rect(220.0, 10.0, 40.0, 40.0)];
        let make = |width, others: &[Rect]| zone(icon, (1920, 1080), false, 1.0, 58, width, others);
        let z = make(Some(160.0), &obstacles);
        assert!(z.contains(200, 0));
        assert!(!z.contains(179, 30) && !z.contains(220, 30));
        let normal = make(None, &[]);
        assert!(!normal.contains(200, 78));
        assert_eq!(make(Some(160.0), &[rect(155.0, 61.0, 80.0, 32.0)]), normal);
    }
}
