//! Keep a count for the button. Read individual names only in the open
//! panel, and let Windows handle every item and confirmation.
use crate::app::{App, Tick};
use crate::jobs::Msg;
use crate::state::What;
use crate::views::topic;
use desktop_bar_core::config::Island;
use desktop_bar_core::i18n::tr;
use desktop_bar_platform::{
    recycle::{self, Entry, Summary},
    util,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    Refresh,
    Restore(u64, usize),
    Empty,
}

#[derive(Default)]
pub struct Bin {
    pub summary: Summary,
    pub items: Option<Vec<Entry>>,
    pub failed: bool,
    pub busy: bool,
    pub generation: u64,
    pending: bool,
    capture: Option<isize>,
    drag: Option<(isize, i32, i32)>,
}

impl Bin {
    pub fn dragging(&self) -> bool {
        self.drag.is_some() || self.capture.is_some()
    }

    pub fn clear(&mut self) {
        self.items = None;
        self.failed = false;
        self.generation = self.generation.wrapping_add(1);
    }

    fn selected(&self, generation: u64, index: usize) -> Option<&Entry> {
        if self.generation != generation || self.busy {
            return None;
        }
        self.items.as_ref()?.get(index)
    }
}

pub struct Reading {
    generation: u64,
    count: Option<Summary>,
    items: Option<Vec<Entry>>,
    listing: bool,
}

impl App {
    pub fn refresh_bin(&mut self) {
        let panel = self.panel() == Some(&What::Widget(Island::Bin));
        self.later(Tick::Bin, if panel { 3500 } else { 15000 });
        if self.run.hands_off || self.st.bin.busy || self.st.bin.pending || (!panel && !self.st.cfg.bar.shows(Island::Bin)) {
            return;
        }
        let generation = self.st.bin.generation;
        let before = self.st.bin.summary;
        let fresh = self.st.bin.items.is_none();
        self.st.bin.pending = true;
        let link = self.link.clone();
        util::launch_thread(move || {
            let count = recycle::summary();
            let listing = panel && (fresh || count != Some(before));
            let items = if listing { recycle::recent() } else { None };
            link.send(Msg::Bin(Reading { generation, count, items, listing }));
        });
    }

    pub fn bin_ready(&mut self, reading: Reading) {
        self.st.bin.pending = false;
        if reading.generation != self.st.bin.generation || self.st.bin.busy {
            self.after(Tick::Bin, 100);
            return;
        }
        if let Some(s) = reading.count {
            if s != self.st.bin.summary {
                self.st.bin.summary = s;
                self.dirty |= topic::BIN;
            }
        }
        if reading.listing && self.panel() == Some(&What::Widget(Island::Bin)) {
            self.st.bin.clear();
            self.st.bin.failed = reading.items.is_none();
            self.st.bin.items = reading.items;
            self.dirty |= topic::BIN;
        }
    }

    pub fn bin_action(&mut self, action: Action) {
        if self.run.hands_off || self.st.bin.busy || self.panel() != Some(&What::Widget(Island::Bin)) {
            return;
        }
        match action {
            Action::Refresh => {
                self.st.bin.clear();
                self.refresh_bin();
                self.dirty |= topic::BIN;
            }
            Action::Open => {
                self.expect();
                self.close(false);
                util::launch_thread(|| {
                    util::open("shell:RecycleBinFolder");
                });
            }
            Action::Restore(id, index) => {
                let Some(item) = self.st.bin.selected(id, index).cloned() else { return };
                self.bin_work(move || recycle::restore(&item));
            }
            Action::Empty if self.st.bin.summary.count > 0 && self.st.bin.items.is_some() => self.bin_work(recycle::empty_with_confirmation),
            Action::Empty => {}
        }
    }

    pub fn bin_capture(&mut self, h: isize, on: bool) {
        if on {
            if self.st.bin.busy || !self.st.cfg.bar.shows(Island::Bin) {
                return;
            }
            self.st.bin.capture = Some(h);
            self.bin_pointer();
        } else if self.st.bin.capture == Some(h) {
            self.st.bin.capture = None;
            // Some OLE sources release capture just before calling Drop.
            // Keep the hit region until that last callback can be delivered.
            self.later(Tick::BinDrag, 110);
        }
    }

    pub fn bin_pointer(&mut self) {
        if self.st.bin.capture.is_some_and(|h| !desktop_bar_platform::wins::exists(h)) {
            self.st.bin.capture = None;
            self.later(Tick::BinDrag, 110);
            return;
        }
        let internal = self.taking.as_ref().is_some_and(|t| t.files);
        if self.st.bin.capture.is_none() && !internal {
            self.finish_drag(None);
            return;
        }
        let p = self.pointer();
        self.offer_bin(Some(p));
        // Only OLE captures need polling. Our own previews already tell us
        // about motion on the compositor's clock.
        if self.st.bin.capture.is_some() {
            self.after(Tick::BinDrag, 35);
        }
    }

    fn offer_bin(&mut self, pointer: Option<(i32, i32)>) {
        let file = self.st.bin.drag;
        let armed = file.is_some() || self.st.bin.capture.is_some() || self.taking.as_ref().is_some_and(|t| t.files);
        for s in &mut self.screens {
            let active = file.filter(|v| v.0 == s.input).map(|(_, x, y)| (x, y));
            let allowed = armed && !self.covered.contains(&s.m.id) && !self.st.bin.busy;
            s.bin_feedback(&self.st, self.motion, allowed, active.or(pointer), active.is_some(), false);
        }
    }

    pub fn drag_bin(&mut self, h: isize, at: Option<(i32, i32, bool)>) {
        match at {
            Some((x, y, true)) => {
                self.st.bin.drag = Some((h, x, y));
                self.offer_bin(Some((x, y)));
            }
            Some((_, _, false)) => {
                // A text-only or protected object does not get a file target.
                self.finish_drag(None);
            }
            None if self.st.bin.drag.is_some_and(|v| v.0 == h) => {
                self.st.bin.drag = None;
                self.offer_bin(None);
            }
            None => {}
        }
    }

    pub fn finish_drag(&mut self, landed: Option<isize>) {
        if self.st.bin.drag.is_some() || landed.is_some() {
            self.later(Tick::Trim, 5000);
        }
        self.st.bin.drag = None;
        self.st.bin.capture = None;
        self.cancel(Tick::BinDrag);
        for s in &mut self.screens {
            s.bin_feedback(&self.st, self.motion, false, None, false, landed == Some(s.input));
        }
    }

    pub fn bin_drop(&mut self, h: isize, x: i32, y: i32, files: Vec<String>) {
        // Recheck the same geometry OLE advertised before removing the
        // temporary region. A game, panel or monitor change can invalidate it.
        let accept = !self.st.bin.busy && !files.is_empty() && self.screens.iter().any(|s| s.input == h && !self.covered.contains(&s.m.id) && s.accepts_bin(&self.st, x, y));
        self.finish_drag(accept.then_some(h));
        if accept && !self.run.hands_off {
            self.close(false);
            self.bin_work(move || recycle::recycle_with_confirmation(&files));
        }
    }

    fn bin_work(&mut self, f: impl FnOnce() -> bool + Send + 'static) {
        self.st.bin.busy = true;
        self.st.bin.clear();
        self.dirty |= topic::BIN;
        let link = self.link.clone();
        util::launch_thread(move || link.send(Msg::BinChanged(f())));
    }

    pub fn bin_changed(&mut self, success: bool) {
        self.st.bin.busy = false;
        self.dirty |= topic::BIN;
        if !success {
            self.say(tr("Recycle Bin"), tr("That did not work"));
        }
        self.after(Tick::Bin, 250);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_rows_cannot_restore_a_new_item_in_the_same_position() {
        let mut bin = Bin::default();
        let original = bin.generation;
        bin.clear();
        bin.items = Some(vec![Entry { name: "Sample".into(), id: "new".into(), ticks: 0, folder: false, from: String::new() }]);
        assert!(bin.selected(original, 0).is_none());
        assert!(bin.selected(bin.generation, 0).is_some());
        assert!(bin.selected(bin.generation, 1).is_none());
        bin.clear();
        assert!(bin.items.is_none());
    }
}
