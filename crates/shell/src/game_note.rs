//! A temporary, non-interactive notification on the game's own monitor.
use crate::{
    state::State,
    ui::{Ctx, Ui},
};
use desktop_bar_compose::{glass, Gfx, Layer, Painter};
use desktop_bar_core::{rect, Rect};
use desktop_bar_motion::Motion;
use desktop_bar_platform::notify::Note;
use std::{
    rc::Rc,
    time::{Duration, Instant},
};
use windows::core::{h, Result};
use windows_numerics::Vector3;

/// The user's code-extraction setting must not determine whether a
/// verification code can appear over a game.
pub fn safe_preview(text: &str) -> bool {
    desktop_bar_core::codes::find(text).is_none()
}

pub struct Bubble {
    pub layer: Layer,
    pub until: Instant,
    pub window: isize,
    id: u32,
    sender: String,
}

pub fn bounds(gfx: &Gfx, n: &Note, width: i32, k: f32) -> Rect {
    let (title, body) = lines(n);
    let text = gfx.shared.measure(title, 13.5, 600, None).0.max(gfx.shared.measure(&body, 12.5, 400, None).0);
    placement(width, k, text)
}

fn placement(width: i32, k: f32, text: f32) -> Rect {
    let w = ((text.ceil() + 84.0).clamp(240.0, 416.0) * k).ceil().min((width as f32 - 24.0 * k).max(1.0));
    rect(((width as f32 - w) * 0.5).round(), (12.0 * k).round(), w, (62.0 * k).ceil())
}

fn lines(n: &Note) -> (&str, String) {
    let title = if n.title.trim().is_empty() { &n.app } else { &n.title };
    let body = if n.body.trim().is_empty() { n.app.clone() } else { n.body.replace(['\r', '\n'], " ") };
    (title, body)
}

pub fn draw(p: &mut Painter, st: &State, ctx: Ctx, n: &Note) {
    let r = p.area();
    let c = st.pal;
    let bg = c.solid.alpha(1.0);
    p.fill_gradient(r, 26.0, &[(0.0, bg.mix(c.accent, 0.09)), (1.0, bg.mix(c.accent, 0.025))], false);
    p.stroke(r, 26.0, 1.0, bg.mix(c.text, 0.22));
    let avatar = rect(13.0, r.cy() - 17.0, 34.0, 34.0);
    if n.aumid.is_empty() && n.face.is_none() {
        p.circle(avatar.cx(), avatar.cy(), 18.0, bg.mix(c.accent, 0.21));
    }
    let ui = Ui::new(p, st, ctx);
    ui.sender(n, avatar);
    let (title, body) = lines(n);
    let w = (r.w - 80.0).max(1.0);
    ui.text(title, rect(59.0, 11.0, w, 20.0), 13.5, 600, c.text);
    ui.text(&body, rect(59.0, 31.0, w, 19.0), 12.5, 400, c.dim);
}

impl Bubble {
    pub fn new(gfx: &Rc<Gfx>, st: &State, ctx: Ctx, k: f32, window: isize, n: &Note, motion: Motion) -> Result<Self> {
        let r = bounds(gfx, n, (ctx.w * k).round() as i32, k);
        let layer = gfx.layer()?;
        layer.paint(r.w / k, r.h / k, k, |p| draw(p, st, ctx, n))?;
        let visual = &layer.visual;
        visual.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
        let time = Duration::from_secs(st.cfg.alerts.seconds.max(1) as u64);
        // One compositor animation. No per-frame work for the game or the bar.
        if !motion.reduced {
            let fade = gfx.compositor.CreateScalarKeyFrameAnimation()?;
            let ease = glass::ease(&gfx.compositor)?;
            let fraction = (motion.content_in().as_secs_f32() / time.as_secs_f32()).min(0.22);
            if fraction > 0.0 {
                fade.InsertKeyFrame(0.0, 0.0)?;
                fade.InsertKeyFrameWithEasingFunction(fraction, 1.0, &ease)?;
                fade.InsertKeyFrame(1.0 - fraction * 1.5, 1.0)?;
                fade.InsertKeyFrame(1.0, 0.0)?;
                fade.SetDuration(glass::span(time))?;
                visual.StartAnimation(h!("Opacity"), &fade)?;
            }
        }
        Ok(Self { layer, window, until: Instant::now() + time, id: n.id, sender: n.aumid.clone() })
    }
    pub fn allowed(&self, st: &State, source: Option<isize>) -> bool {
        source == Some(self.window) && st.cfg.alerts.in_pill && !st.cfg.alerts.muted.contains(&self.sender) && (self.id == 0 || st.notes_ready && st.notes.iter().any(|n| n.id == self.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn game_banners_keep_recognized_login_codes_off_the_screen() {
        assert!(!safe_preview("Sign in\nYour login code is 482913"));
        assert!(safe_preview("Messages\nReady to play?"));
    }
    #[test]
    fn game_banners_stay_at_top_center_of_each_output() {
        for width in [320, 1280, 1920, 2560, 3440] {
            for k in [0.8, 1.0, 1.25, 1.5, 2.0] {
                for text in [10.0, 270.0, 4000.0] {
                    let r = placement(width, k, text);
                    assert!((r.cx() - width as f32 * 0.5).abs() <= 0.5);
                    assert!(r.x >= 0.0 && r.right() <= width as f32);
                    assert_eq!(r.y, (12.0 * k).round());
                }
            }
        }
    }
}
