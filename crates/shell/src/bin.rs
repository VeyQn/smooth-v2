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
}

impl Bin {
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

    pub fn bin_drop(&mut self, h: isize, x: i32, y: i32, files: Vec<String>) {
        // A drop callback is queued. Recheck the actual topmost button in
        // case a panel or a game appeared before the app read the event.
        if self.run.hands_off || self.st.bin.busy || files.is_empty() {
            return;
        }
        let Some(s) = self.screens.iter().find(|s| s.input == h) else { return };
        if self.covered.contains(&s.m.id) {
            return;
        }
        let (px, py) = s.desktop_point(x, y);
        let Some((slot, Some(place))) = s.hit(&self.st, px, py) else { return };
        let Some((button, area)) = s.spot(slot, place) else { return };
        if area.contains(px, py) && matches!(button.act, crate::state::Act::Toggle(What::Widget(Island::Bin))) {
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
