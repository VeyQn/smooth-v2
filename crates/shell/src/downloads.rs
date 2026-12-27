//! Downloads is a transient view of the local folder. One scan at a time,
//! only while the panel is open. Closing drops names, paths and search text.
use crate::app::{App, Tick};
use crate::jobs::Msg;
use crate::state::{Field, What};
use crate::views::topic;
use desktop_bar_core::config::Island;
use desktop_bar_platform::{
    downloads::{self, Entry, Listing},
    util,
};

#[derive(Default)]
pub struct Downloads {
    pub listing: Option<Listing>,
    pub failed: bool,
    generation: u64,
    running: Option<u64>,
}

impl Downloads {
    pub fn files(&self) -> &[Entry] {
        self.listing.as_ref().map_or(&[], |list| &list.files)
    }

    pub fn entry(&self, path: &str) -> Option<&Entry> {
        self.files().iter().find(|f| f.path == path)
    }

    pub fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.listing = None;
        self.failed = false;
    }

    fn begin(&mut self) -> Option<u64> {
        if self.running.is_some() {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.running = Some(self.generation);
        self.running
    }

    /// A stale result must never restore a closed panel's contents or select
    /// a match from the previous search when the user presses Enter.
    fn complete(&mut self, id: u64, listing: Option<Listing>) -> bool {
        if self.running != Some(id) {
            return false;
        }
        self.running = None;
        if id != self.generation {
            return false;
        }
        self.failed = listing.is_none();
        self.listing = listing;
        true
    }
}

/// Keep executable files, shortcuts, scripts and unfamiliar types in
/// Explorer. Only open common data files directly on a deliberate click.
pub fn opens_directly(entry: &Entry) -> bool {
    if entry.folder {
        return true;
    }
    let Some((_, ext)) = entry.name.rsplit_once('.') else { return false };
    let types = [
        "pdf", "txt", "md", "csv", "docx", "xlsx", "pptx", "odt", "ods", "rtf", "png", "jpg", "jpeg", "avif", "tiff", "gif", "bmp", "webp", "heic", "wav", "mp3", "ogg", "flac", "m4a", "aac", "mp4",
        "mkv", "mov", "webm", "avi", "zip", "rar", "7z", "tar", "gz",
    ];
    types.iter().any(|suffix| ext.eq_ignore_ascii_case(suffix))
}

impl App {
    pub fn filter_downloads(&mut self) {
        self.st.downloads.clear();
        self.later(Tick::Downloads, 130);
        self.dirty |= topic::VIEW;
    }

    pub fn refresh_downloads(&mut self) {
        if self.panel() != Some(&What::Widget(Island::Downloads)) {
            return;
        }
        self.cancel(Tick::Downloads);
        let Some(id) = self.st.downloads.begin() else {
            self.later(Tick::Downloads, 180);
            return;
        };
        let query = self.st.draft(Field::Downloads).trim().to_string();
        let link = self.link.clone();
        util::thread("downloads", move || link.send(Msg::Downloads(id, downloads::scan(&query))));
    }

    pub fn downloads_ready(&mut self, id: u64, listing: Option<Listing>) {
        if self.st.downloads.complete(id, listing) {
            self.dirty |= topic::VIEW;
            self.later(Tick::Downloads, 4000);
        }
    }

    pub fn open_downloads_folder(&mut self) {
        if let Some(list) = &self.st.downloads.listing {
            self.launch_download(list.dir.clone(), false, true);
        }
    }

    pub fn open_download(&mut self, path: String, reveal: bool) {
        let Some(entry) = self.st.downloads.entry(&path) else { return };
        self.launch_download(path, reveal || !opens_directly(entry), entry.folder);
    }

    fn launch_download(&mut self, path: String, reveal: bool, folder: bool) {
        if self.panel() != Some(&What::Widget(Island::Downloads)) || self.run.hands_off {
            return;
        }
        if !downloads::available(&path) {
            self.refresh_downloads();
            return;
        }
        self.expect();
        self.close(false);
        util::launch_thread(move || {
            // A directory can be replaced by an executable with the same name.
            if downloads::available(&path) && (reveal || folder != std::path::Path::new(&path).is_dir() || !util::open(&path)) {
                util::reveal(&path);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> Entry {
        Entry { path: format!(r"C:\Downloads\{name}"), name: name.into(), folder: false, size: 20, modified: 0 }
    }

    fn sample() -> Option<Listing> {
        Some(Listing { dir: r"C:\Downloads".into(), files: vec![file("report.pdf")], total: 1 })
    }

    #[test]
    fn stale_scans_drop_names_on_search_and_close() {
        let mut d = Downloads::default();
        let old = d.begin().unwrap();
        d.clear();
        assert!(d.begin().is_none());
        assert!(!d.complete(old, sample()));
        assert!(d.listing.is_none());
        let current = d.begin().unwrap();
        assert!(d.complete(current, sample()));
        assert!(d.entry(r"C:\Downloads\report.pdf").is_some());
        assert!(d.entry(r"C:\Other\report.pdf").is_none());
        d.clear();
        assert!(d.files().is_empty());
        assert!(!d.complete(current, sample()));
    }

    #[test]
    fn unavailable_folders_can_recover() {
        let mut d = Downloads::default();
        let id = d.begin().unwrap();
        assert!(d.complete(id, None) && d.failed);
        let id = d.begin().unwrap();
        assert!(d.complete(id, sample()) && !d.failed);
    }

    #[test]
    fn scripts_and_installers_are_only_revealed() {
        for name in ["photo.png.exe", "demo.lnk", "x.cmd", "x.msi", "x.url", "x.ps1", "report.PDF.scr", "file"] {
            assert!(!opens_directly(&file(name)));
        }
        for name in ["a.zip", "photo.JPG", "sheet.xlsx", "paper.pdf"] {
            assert!(opens_directly(&file(name)));
        }
    }
}
