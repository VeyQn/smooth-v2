//! What was copied: keeping it, choosing from it, putting it where the user was writing, and offering
//! a screenshot in the pill.
use crate::app::{App, Tick};
use crate::icons::BIG;
use crate::jobs::Copied;
use crate::overlay::Slot;
use crate::private_store;
use crate::state::*;
use crate::surface::Place;
use crate::take::{self, Load};
use crate::ui::Ui;
use crate::views::{clips, topic};
use crate::win;
use desktop_bar_compose::Bitmap;
use desktop_bar_core::config::Island;
use desktop_bar_core::edit::TextBox;
use desktop_bar_core::i18n::tr;
use desktop_bar_core::stash::{is_shot, Picture, Sort, StashItem, StashKind};
use desktop_bar_core::Rect;
use desktop_bar_platform::image::Pixels;
use desktop_bar_platform::{apps, clipboard, keys, util, wins};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// On its way to where the user was writing.
pub struct Pasting {
    what: Option<StashKind>,
    to: isize,
    since: Instant,
    /// Since when that window has the keyboard.
    there: Option<Instant>,
}
/// On the pointer, on its way into another program.
pub struct Taking {
    pub files: bool,
    /// Downloads have no clipboard identity and never affect a pending shot.
    stash_id: Option<u64>,
    /// What hangs on the pointer, and how large.
    look: Rc<Bitmap>,
    pub size: (f32, f32),
    /// The picture itself, if it is one.
    face: Option<Rc<Bitmap>>,
    pub at: (i32, i32),
    when: Instant,
    /// How fast it goes to the right, in pixels a second, and how far it leans for that.
    speed: f32,
    lean: f32,
}
/// A picture that is about to fly into the pill, and from where.
pub struct Flight {
    pub picture: Rc<Bitmap>,
    pub at: (i32, i32),
    pub width: f32,
    /// It has not been seen yet.
    pub fresh: bool,
}
/// How long a screenshot stays after somebody looked at it, and after a drag that came to nothing.
const LINGER: Duration = Duration::from_millis(2500);
const AGAIN: Duration = Duration::from_secs(5);
/// The Snipping Tool tells about its screenshot too.
const SNIPPING: &str = "Microsoft.ScreenSketch_";

/// A verification code belongs to the temporary prompt, including a copy made
/// by another application while the prompt is visible.
fn remember(item: &StashKind, code: Option<&Code>) -> bool {
    if item.sensitive() {
        return false;
    }
    match item {
        StashKind::Code { .. } => false,
        StashKind::Text(t) => code.is_none_or(|c| t.trim() != c.digits),
        StashKind::Files(files) => !files.is_empty() && files.iter().all(|f| clipboard::local_path(f)),
        StashKind::Image(p) => private_store::managed_picture(p),
    }
}

/// A snip can put its first image on the clipboard with the editor already
/// in front. Only further edits in this same session may replace a version.
fn edited_version(last: Option<&StashItem>, sketch: Option<u64>, kind: &StashKind, picture: Option<Picture>, now: i64) -> Option<u64> {
    let last = last.filter(|i| Some(i.id) == sketch && !i.pinned && i.shot() && &i.kind != kind)?;
    let (before, after) = (last.picture?, picture?);
    (after.shot && (before.w, before.h) == (after.w, after.h) && (0..=30).contains(&now.saturating_sub(last.at))).then_some(last.id)
}

impl App {
    /// Release pending actions and cached pictures when the user disables history.
    /// The saved list is managed separately so toggling this setting never deletes it.
    pub fn forget_clips(&mut self) {
        self.st.copy_until = None;
        self.cancel(Tick::Paste);
        self.pasting = None;
        self.sketch = None;
        self.shots = Default::default();
        self.drop_shot();
        self.st.clips.clear();
        self.st.drafts.remove(&Field::Clips);
        let preview = |key: &str| key.starts_with(BIG) || key.starts_with("preview:");
        self.st.icons.borrow_mut().retain(|k, _| !preview(k));
        self.st.wanted.borrow_mut().retain(|k| !preview(k));
    }

    fn available_pill(&self) -> bool {
        self.screens.iter().any(|s| !self.covered.contains(&s.m.id) && self.st.order_on(s.m.id).contains(&Island::Pill))
    }

    // Reuse the existing, filtered notification. Never create a Windows
    // notification, store the text again or take focus to acknowledge a copy.
    fn confirm_text(&mut self) {
        if !self.available_pill() || self.quiet() || !self.st.cfg.alerts.copy_feedback {
            return;
        }
        self.st.copy_until = Some(Instant::now() + Duration::from_millis(1400));
        if self.st.copy_feedback() {
            crate::uia::announce(self, tr("Text copied"));
            self.dirty |= topic::PILL;
        } else {
            self.st.copy_until = None;
        }
    }

    /// Something was copied somewhere.
    pub fn copied(&mut self, c: Copied) {
        if !self.st.cfg.feeds.clipboard || !remember(&c.kind, self.st.code.as_ref()) {
            return;
        }
        if matches!(c.kind, StashKind::Text(_)) {
            self.confirm_text();
        }
        if let (StashKind::Image(path), Some(bytes)) = (&c.kind, c.png) {
            private_store::remember(path, bytes);
            self.later(Tick::Trim, 8000);
        }
        let shot = c.picture.is_some_and(|p| p.shot);
        // Its editor copies after every stroke. Only the last version is worth keeping.
        let editing = shot && {
            let front = wins::foreground();
            self.st.wins.iter().any(|w| w.hwnd == front && is_shot(&w.exe, None))
        };
        let old = edited_version(self.st.stash.items.first(), self.sketch.take().filter(|_| editing), &c.kind, c.picture, util::now());
        if let Some(old) = old {
            let gone = self.st.stash.remove(old);
            self.forget_pictures(gone);
        }
        self.keep_as(c.kind, c.picture);
        let Some(id) = self.st.stash.items.first().map(|i| i.id) else { return };
        if editing {
            self.sketch = Some(id);
        }
        if let Some(p) = c.small.filter(|_| shot) {
            self.offer(id, p, old.is_none());
        }
    }
    pub fn keep(&mut self, k: StashKind) {
        // Clipboard history is opt-in, even for the colour picker and manual drops.
        // One-time notification codes belong only to the temporary prompt.
        if self.st.cfg.feeds.clipboard && remember(&k, self.st.code.as_ref()) {
            self.keep_as(k, None);
        }
    }
    fn keep_as(&mut self, k: StashKind, p: Option<Picture>) {
        let gone = self.st.stash.push(k, util::now(), p);
        self.forget_pictures(gone);
        if self.st.stash.items.first().is_some_and(|item| item.pinned) {
            self.unsaved.stash = true;
            self.after(Tick::Save, 500);
        }
    }
    /// The list has changed, and these pictures are no longer in it.
    pub fn forget_pictures(&mut self, gone: Vec<String>) {
        for p in gone {
            if self.st.stash.items.iter().any(|i| matches!(&i.kind, StashKind::Image(f) if f == &p)) {
                continue;
            }
            for key in [format!("preview:{p}"), format!("{BIG}{p}")] {
                self.st.icons.borrow_mut().remove(&key);
                self.st.wanted.borrow_mut().remove(&key);
            }
            private_store::forget(&p);
        }
        if self.st.shot.is_some_and(|s| self.st.stash.get(s.id).is_none()) {
            self.drop_shot();
        }
        if self.sketch.is_some_and(|id| self.st.stash.get(id).is_none()) {
            self.sketch = None;
        }
        if self.panel() == Some(&What::Clips) {
            self.list_clips();
        }
        self.dirty |= topic::LISTS;
    }
    /// Large pictures come in one by one while somebody goes through the list.
    pub fn thin_out(&mut self) {
        let previous = self.st.icon_sweep.replace(Instant::now());
        crate::icons::prune(&self.st, self.panel(), previous);
    }

    // The list.

    /// Look up what the list shows, and stay with what was selected.
    pub fn list_clips(&mut self) {
        let st = &mut self.st;
        let on = st.clips.get(st.selected).copied();
        st.clips = st.stash.find(st.draft(Field::Clips), st.sort);
        let at = on.and_then(|o| st.clips.iter().position(|c| *c == o));
        st.selected = at.unwrap_or(st.selected.min(st.clips.len().saturating_sub(1)));
        self.dirty |= topic::LISTS;
    }
    pub fn open_clips(&mut self) {
        self.st.drafts.insert(Field::Clips, TextBox::default());
        self.st.now = util::local_now();
        self.sort_clips(Sort::All);
        self.set_field(Some(Field::Clips));
    }
    pub fn sort_clips(&mut self, s: Sort) {
        self.st.sort = s;
        self.first_clip();
    }
    /// Another list: begin at its top.
    pub fn first_clip(&mut self) {
        self.st.clips.clear();
        self.list_clips();
        self.st.selected = self.st.newest();
        self.reveal = true;
        self.dirty |= topic::VIEW;
    }
    /// The pointer has moved: what it is on is selected.
    pub fn point_clip(&mut self) {
        if self.panel() != Some(&What::Clips) || self.shown.menu.is_some() {
            return;
        }
        let Some((h, slot, Some(place @ Place::Body(_)))) = self.hover else { return };
        let Some(Act::Paste(id)) = self.screens.iter().find(|s| s.input == h).and_then(|s| s.spot(slot, place)).map(|(s, _)| s.act.clone()) else { return };
        if let Some(i) = self.st.clips.iter().position(|c| *c == id).filter(|i| *i != self.st.selected) {
            self.st.selected = i;
            self.dirty |= topic::VIEW;
        }
    }
    /// The keyboard in the list; `false` when the key means nothing there.
    pub fn clips_key(&mut self, k: VIRTUAL_KEY, ctrl: bool) -> bool {
        if self.panel() != Some(&What::Clips) || self.focus.is_some() || self.shown.menu.is_some() {
            return false;
        }
        let (n, at) = (self.st.clips.len(), self.st.selected);
        let grid = self.st.sort == Sort::Pictures;
        let row = if grid { clips::COLS } else { 1 };
        let last = n.saturating_sub(1);
        let on = self.st.clips.get(at).copied();
        let to = match k {
            VK_UP if at >= row => at - row,
            // The last row may be a short one.
            VK_DOWN if at / row < last / row => (at + row).min(last),
            VK_UP | VK_DOWN => at,
            VK_LEFT if grid => at.saturating_sub(1),
            VK_RIGHT if grid => (at + 1).min(last),
            VK_PRIOR => at.saturating_sub(row * clips::PAGE),
            VK_NEXT => (at + row * clips::PAGE).min(last),
            VK_HOME if ctrl => 0,
            VK_END if ctrl => last,
            VK_TAB if ctrl => {
                let i = Sort::ALL.iter().position(|s| *s == self.st.sort).unwrap_or(0);
                self.sort_clips(Sort::ALL[(i + 1) % Sort::ALL.len()]);
                return true;
            }
            _ => {
                let Some(id) = on else { return false };
                let text = self.st.drafts.get(&Field::Clips);
                let act = match k {
                    VK_RETURN if ctrl => Act::StashCopy(id),
                    VK_RETURN => Act::Paste(id),
                    VK_P if ctrl => Act::StashPin(id),
                    // These belong to the text of the search as long as they can do something there.
                    VK_C if ctrl && text.is_none_or(|t| t.selected().is_empty()) => Act::StashCopy(id),
                    VK_DELETE if text.is_none_or(|t| t.selected().is_empty() && t.caret == t.len()) => Act::StashDelete(id),
                    _ => return false,
                };
                self.act(act, self.keyboard());
                return true;
            }
        };
        self.st.selected = to;
        self.reveal = true;
        self.dirty |= topic::VIEW;
        true
    }

    // Using it.

    /// Put it on the clipboard, if it is still there.
    fn put(&mut self, k: &StashKind) -> bool {
        if !self.st.cfg.feeds.clipboard || !remember(k, self.st.code.as_ref()) {
            return false;
        }
        // Automatic checks leave the user's clipboard alone.
        if self.run.hands_off {
            return true;
        }
        let clip = match k {
            StashKind::Code { .. } => return false,
            StashKind::Text(t) => Some(clipboard::Clip::Text(t.clone())),
            StashKind::Files(f) => Some(f.iter().filter(|f| std::path::Path::new(f).exists()).cloned().collect::<Vec<_>>()).filter(|f| !f.is_empty()).map(clipboard::Clip::Files),
            StashKind::Image(p) => private_store::picture(p).map(clipboard::Clip::Png),
        };
        match clip {
            Some(c) => clipboard::write(self.link_host(), &c),
            None => {
                self.say(tr("It is no longer there"), tr("The file was moved or deleted"));
                false
            }
        }
    }
    pub fn copy_item(&mut self, id: u64) {
        let Some(k) = self.st.stash.get(id).map(|i| i.kind.clone()) else { return };
        if self.put(&k) {
            let text = matches!(k, StashKind::Text(_));
            self.keep(k);
            self.close(true);
            if text {
                self.confirm_text();
            } else {
                self.say(tr("Copied"), "");
            }
        }
    }
    /// Copy it, go back to the window the user was in, and press Ctrl+V there.
    pub fn paste(&mut self, id: u64) {
        self.cancel_launch_focus();
        let Some(k) = self.st.stash.get(id).map(|i| i.kind.clone()) else { return };
        let to = self.before();
        // Windows does not pass keys on to a program that may do more than we may.
        let blocked = to == 0 || !wins::exists(to) || wins::is_shell(wins::pid(util::hwnd(to))) || wins::elevated(wins::pid(util::hwnd(to))) && !wins::elevated(std::process::id());
        if blocked || self.run.hands_off {
            return self.copy_item(id);
        }
        // Moving up is for when nobody is looking any more.
        self.close(false);
        self.keep(k.clone());
        self.pasting = Some(Pasting { what: Some(k), to, since: Instant::now(), there: None });
        self.later(Tick::Paste, 0);
    }
    /// The next step on the way. It waits for the keys that chose it to be released: an Enter that is
    /// still down would repeat in the other window, and in a chat that sends the message.
    pub fn go_on_pasting(&mut self) {
        let Some(mut p) = self.pasting.take() else { return };
        if let Some(k) = p.what.take() {
            if !self.put(&k) {
                return;
            }
            wins::activate(p.to);
        }
        if p.since.elapsed() > Duration::from_secs(3) || !wins::exists(p.to) {
            return self.say(tr("Copied"), tr("Ctrl+V puts it where you want it"));
        }
        if wins::foreground() != p.to {
            p.there = None;
        } else if !keys::busy() {
            // The window needs a moment to give the keyboard to the field that had it.
            if p.there.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(30) {
                return keys::paste();
            }
        }
        self.pasting = Some(p);
        self.after(Tick::Paste, 12);
    }

    // A screenshot on offer.

    fn offer(&mut self, id: u64, p: Pixels, fresh: bool) {
        if !self.st.cfg.feeds.clipboard || !self.st.cfg.alerts.shots || !self.available_pill() {
            return;
        }
        let Some(path) = self.st.stash.get(id).and_then(|i| i.face()).map(str::to_string) else { return };
        let now = Instant::now();
        if !self.shots.accept(id, now) {
            return;
        }
        self.stop_flight();
        let b = Bitmap::new(p.w, p.h, p.bgra);
        self.st.icons.borrow_mut().insert(format!("{BIG}{path}"), Some(b.clone()));
        if self.st.toast.as_ref().is_some_and(|t| t.note.aumid.starts_with(SNIPPING)) {
            self.st.toast = None;
        }
        // The old one makes room.
        if self.panel() == Some(&What::Shot) {
            self.close(false);
        }
        let away = fresh && !self.motion.flight().is_zero();
        let until = now + Duration::from_secs(self.st.cfg.alerts.seconds as u64) + if away { self.motion.flight() } else { Duration::ZERO };
        self.st.shot = Some(Shot { id, until, away });
        self.flight = away.then(|| Flight { picture: b, at: self.pointer(), width: 230.0, fresh: true });
        self.dirty |= topic::PILL | topic::NOTES;
    }
    /// The pill knows where the picture goes, so off it flies.
    pub fn take_off(&mut self) {
        let Some(f) = self.flight.take() else { return };
        let m = util::monitor_at(f.at.0, f.at.1);
        let (st, motion) = (&self.st, self.motion);
        let time = self.screens.iter_mut().find(|s| s.m.id == m && !self.covered.contains(&m)).and_then(|s| s.fly(st, motion, &f));
        // Switch from the moving picture to the thumbnail in the same compositor update.
        self.at(Tick::Land, Instant::now() + time.unwrap_or_default());
    }
    pub fn land(&mut self) {
        let Some(s) = self.st.shot.as_mut().filter(|s| s.away) else { return };
        s.away = false;
        self.dirty |= topic::PILL;
        for screen in &mut self.screens {
            if screen.end_flight() {
                screen.land(Island::Pill, self.motion);
            }
        }
    }

    fn stop_flight(&mut self) {
        self.cancel(Tick::Land);
        self.flight = None;
        for screen in &mut self.screens {
            screen.end_flight();
        }
    }

    /// Its time is up, unless somebody is busy with it.
    pub fn shot_expires(&mut self) {
        let now = Instant::now();
        let Some(s) = self.st.shot.filter(|s| s.until <= now) else { return };
        let looking = self.panel() == Some(&What::Shot) || self.taking.as_ref().is_some_and(|t| t.stash_id.is_some()) || matches!(self.hover, Some((_, Slot::Bar(Island::Pill), _)));
        if looking {
            self.st.shot = Some(Shot { until: now + LINGER, ..s });
        } else {
            self.drop_shot();
        }
    }
    pub fn drop_shot(&mut self) {
        if self.st.shot.take().is_some() {
            self.stop_flight();
            if self.panel() == Some(&What::Shot) {
                self.close(false);
            }
            self.dirty |= topic::PILL | topic::NOTES;
            self.thin_out();
            self.later(Tick::Trim, 5000);
        }
    }
    /// Is this the Snipping Tool telling what the pill already shows?
    pub fn told_by_shot(&self, aumid: &str) -> bool {
        aumid.starts_with(SNIPPING) && self.shots.recent(Instant::now())
    }
    pub fn draw_on(&mut self, path: String) {
        if !self.st.cfg.feeds.clipboard || !private_store::managed_picture(&path) {
            return;
        }
        self.expect();
        self.close(false);
        self.drop_shot();
        util::thread("edit", move || {
            if let Some(plain) = private_store::export(&path) {
                apps::draw_on(&plain);
            }
        });
    }

    // Dragging it into another program.

    /// Offer the original file or folder to Windows without copying it to Stash.
    pub fn take_download(&mut self, path: String, scale: f32) {
        if self.taking.is_some() {
            return;
        }
        let Some(entry) = self.st.downloads.entry(&path).filter(|_| desktop_bar_platform::downloads::available(&path)).cloned() else {
            self.refresh_downloads();
            return;
        };
        self.begin_drag(None, Load::Files(vec![path]), None, scale, &entry.name, |ui, r| crate::views::downloads::tile(ui, &entry, r));
    }

    pub fn take_out(&mut self, id: u64, scale: f32) {
        if !self.st.cfg.feeds.clipboard || self.taking.is_some() {
            return;
        }
        let Some(item) = self.st.stash.get(id).cloned() else { return };
        if !remember(&item.kind, self.st.code.as_ref()) {
            return;
        }
        let load = match &item.kind {
            StashKind::Code { .. } => return,
            StashKind::Text(t) => Load::Text(t.clone()),
            StashKind::Files(f) => Load::Files(f.clone()),
            StashKind::Image(p) => Load::Picture(p.clone()),
        };
        let face = item.face().and_then(|p| [BIG, "preview:"].iter().find_map(|k| self.st.icons.borrow().get(&format!("{k}{p}")).cloned().flatten()));
        self.begin_drag(Some(id), load, face, scale, &clips::title(&item), |ui, r| clips::tile(ui, &item, r, 9.0));
    }

    /// What hangs on the pointer: the picture, or a scrap with the text or the name on it.
    fn begin_drag(&mut self, stash_id: Option<u64>, load: Load, face: Option<Rc<Bitmap>>, scale: f32, title: &str, tile: impl FnOnce(&Ui, Rect)) {
        let (w, h) = match &face {
            Some(b) => {
                let k = (200.0 / b.w as f32).min(150.0 / b.h as f32).min(1.0);
                ((b.w as f32 * k).max(24.0), (b.h as f32 * k).max(24.0))
            }
            None => ((self.gfx.shared.measure(title, 13.0, 400, None).0 + 62.0).clamp(90.0, 280.0), 44.0),
        };
        let (pw, ph) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
        let (st, monitor) = (&self.st, self.st.monitor);
        let drawn = self.gfx.offscreen(pw, ph, scale, |p| {
            let a = p.area();
            match &face {
                Some(b) => {
                    p.image(b, a, 12.0, 1.0);
                    p.stroke(a, 12.0, 1.0, st.pal.line);
                }
                None => {
                    let mut ui = Ui::new(p, st, crate::ui::Ctx { apps: 0, monitor, w, h });
                    let c = ui.c;
                    ui.p.fill(a, 13.0, if c.dark { desktop_bar_core::color::rgb(0x26262b) } else { desktop_bar_core::color::rgb(0xf6f6f8) });
                    let mut r = a.inset(7.0, 7.0);
                    tile(&ui, r.cut_left(30.0));
                    r.cut_left(9.0);
                    ui.text(title, r, 13.0, 400, c.text);
                    ui.out = Default::default();
                }
            }
        });
        let Ok(bgra) = drawn else { return };
        win::capture(None);
        // Back to the program the user came from, which is often where it goes.
        self.close(true);
        // It is on the pointer now, and no longer in the pill.
        if let Some(s) = self.st.shot.as_mut().filter(|s| Some(s.id) == stash_id) {
            s.away = true;
            self.stop_flight();
            self.dirty |= topic::PILL;
        }
        self.taking =
            Some(Taking { files: matches!(load, Load::Files(_)), stash_id, look: Bitmap::new(pw, ph, bgra), size: (w, h), face, at: self.pointer(), when: Instant::now(), speed: 0.0, lean: 0.0 });
        self.aside();
        self.hang();
        if self.run.hands_off || !take::start(&self.link, load) {
            self.taken(false);
        } else if self.taking.as_ref().is_some_and(|t| t.files) {
            self.bin_pointer();
        }
    }
    /// The pointer goes somewhere with it.
    pub fn drag_on(&mut self) {
        let (at, calm) = (self.pointer(), self.motion.flight().is_zero());
        let Some(t) = self.taking.as_mut().filter(|t| t.at != at) else { return };
        let secs = t.when.elapsed().as_secs_f32().max(0.001);
        // Smoothed over some 50 ms, because single steps of a mouse say little.
        t.speed += ((at.0 - t.at.0) as f32 / secs - t.speed) * (secs / 0.05).min(1.0);
        let lean = if calm { 0.0 } else { (t.speed * -0.006).clamp(-10.0, 10.0) };
        // Small differences are not worth a new start of the spring.
        if (lean - t.lean).abs() > 1.0 {
            t.lean = lean;
        }
        let other = util::monitor_at(at.0, at.1) != util::monitor_at(t.at.0, t.at.1);
        (t.at, t.when) = (at, Instant::now());
        self.later(Tick::Level, 70);
        if other {
            self.aside();
        }
        self.hang();
        if self.taking.as_ref().is_some_and(|t| t.files) {
            self.bin_pointer();
        }
    }
    /// The pointer has stopped.
    pub fn level(&mut self) {
        if let Some(t) = &mut self.taking {
            (t.speed, t.lean) = (0.0, 0.0);
            self.hang();
        }
    }
    fn hang(&mut self) {
        let Some(t) = &self.taking else { return };
        for s in &mut self.screens {
            let _ = s.hold(self.motion, &t.look, t.size, t.at, t.lean);
        }
    }
    /// It was let go of, over a program that took it or not.
    pub fn taken(&mut self, yes: bool) {
        let Some(t) = self.taking.take() else { return };
        self.cancel(Tick::Level);
        self.finish_drag(None);
        let shot = self.st.shot.filter(|s| Some(s.id) == t.stash_id);
        // A screenshot nobody wanted returns to the pill.
        let back = t.face.filter(|_| shot.is_some() && !yes && !self.motion.flight().is_zero());
        for s in &mut self.screens {
            s.let_go(self.motion, back.is_none());
        }
        if let Some(s) = shot {
            if yes {
                self.drop_shot();
            } else {
                self.st.shot = Some(Shot { until: Instant::now() + AGAIN, away: back.is_some(), ..s });
                self.flight = back.map(|picture| Flight { picture, at: self.pointer(), width: t.size.0, fresh: false });
                self.dirty |= topic::PILL | topic::NOTES;
            }
        }
        self.aside();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_copies_of_active_codes_stay_out_of_history() {
        let code = Code { digits: "123456".into(), from: String::new(), copied: false, until: Instant::now() + Duration::from_secs(30) };
        assert!(!remember(&StashKind::Code { code: code.digits.clone(), from: String::new() }, None));
        assert!(!remember(&StashKind::Text(" 123456 ".into()), Some(&code)));
        assert!(!remember(&StashKind::Text("password: ExampleForTestsOnly!41".into()), None));
        assert!(remember(&StashKind::Text("A different note".into()), Some(&code)));
    }

    #[test]
    fn only_recent_same_size_edits_replace_an_unpinned_capture() {
        let shape = Picture { w: 1920, h: 1080, shot: true, ..Default::default() };
        let mut last = StashItem { id: 4, at: 100, pinned: false, kind: StashKind::Image("old".into()), picture: Some(shape) };
        let image = StashKind::Image("new".into());
        assert_eq!(edited_version(Some(&last), None, &image, Some(shape), 101), None, "new capture with the editor active");
        assert_eq!(edited_version(Some(&last), Some(4), &image, Some(shape), 101), Some(4));
        assert_eq!(edited_version(Some(&last), Some(4), &last.kind, Some(shape), 102), None);
        assert_eq!(edited_version(Some(&last), Some(4), &image, Some(Picture { w: 500, ..shape }), 102), None);
        assert_eq!(edited_version(Some(&last), Some(4), &image, Some(shape), 145), None);
        last.pinned = true;
        assert_eq!(edited_version(Some(&last), Some(4), &image, Some(shape), 102), None);
    }
}
