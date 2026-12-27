//! A non-recursive, in-memory view of the Windows Downloads known folder.
//! Read directory metadata only. Opening a file is a separate user action.
use crate::{clipboard, util};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, KF_FLAG_DONT_VERIFY};

const LIMIT: usize = 100;
const NON_LOCAL: u32 = FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_OPEN.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
const SKIP: u32 = NON_LOCAL | FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0 | FILE_ATTRIBUTE_TEMPORARY.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub size: u64,
    /// Latest creation or modification time in UTC Unix seconds.
    pub modified: i64,
    pub folder: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Listing {
    pub dir: String,
    pub files: Vec<Entry>,
    /// Matching, visible items before applying the menu limit.
    pub total: usize,
}

fn directory() -> Option<PathBuf> {
    // Resolve a relocated Downloads folder without asking the shell to
    // verify it first. Reject network paths before touching the filesystem.
    let path = util::take(unsafe { SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DONT_VERIFY, None) }.ok()?);
    if !clipboard::local_path(&path) {
        return None;
    }
    let dir = PathBuf::from(path);
    for ancestor in dir.ancestors() {
        let info = fs::symlink_metadata(ancestor).ok()?;
        if !info.is_dir() || info.file_attributes() & NON_LOCAL != 0 {
            return None;
        }
    }
    Some(dir)
}

fn visible(name: &str, attributes: u32) -> bool {
    if attributes & SKIP != 0 || name.starts_with("~$") || name.ends_with(['.', ' ']) || name.eq_ignore_ascii_case("desktop.ini") || name.eq_ignore_ascii_case("thumbs.db") {
        return false;
    }
    let Some((_, ext)) = name.rsplit_once('.') else { return true };
    !["crdownload", "part", "partial", "filepart", "opdownload", "download", "tmp", "temp", "aria2"].iter().any(|suffix| ext.eq_ignore_ascii_case(suffix))
}

/// A refresh can race with a click or drag. Check membership, residency and
/// attributes again immediately before handing a path to another program.
pub fn available(path: &str) -> bool {
    directory().is_some_and(|dir| available_in(&dir, Path::new(path)))
}

fn available_in(dir: &Path, path: &Path) -> bool {
    if path == dir {
        return true;
    }
    if path.parent() != Some(dir) || !path.to_str().is_some_and(clipboard::local_path) {
        return false;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return false };
    fs::symlink_metadata(path).is_ok_and(|info| visible(name, info.file_attributes()))
}

pub fn scan(query: &str) -> Option<Listing> {
    list(&directory()?, query)
}

fn list(dir: &Path, query: &str) -> Option<Listing> {
    // Keep the oldest at the heap root. The cost of an unusually large
    // folder is a single pass, with at most LIMIT names retained.
    let mut recent = BinaryHeap::with_capacity(LIMIT + 1);
    let mut total = 0;
    let needle = query.trim().to_lowercase();
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
            continue;
        }
        let Ok(info) = entry.metadata() else { continue };
        if !visible(&name, info.file_attributes()) {
            continue;
        }
        total += 1;
        // Some downloads preserve the server's much older modification date.
        let time = info.last_write_time().max(info.creation_time());
        recent.push((Reverse(time), name, info.len(), info.is_dir()));
        if recent.len() > LIMIT {
            recent.pop();
        }
    }
    let files = recent
        .into_sorted_vec()
        .into_iter()
        .map(|(Reverse(ticks), name, size, folder)| {
            // Sort by full FILETIME precision before converting to seconds.
            let modified = (ticks.min(i64::MAX as u64) / 10_000_000) as i64 - 11_644_473_600;
            Entry { path: dir.join(&name).to_string_lossy().into_owned(), name, size, modified, folder }
        })
        .collect();
    Some(Listing { dir: dir.to_str()?.to_owned(), files, total })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::FileTimesExt;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[test]
    fn incomplete_hidden_and_cloud_items_are_absent() {
        for name in ["Unconfirmed 741.crdownload", "video.PART", "sound.opdownload", "page.download", "file.partial", "download.tmp", "file.filepart", "desktop.ini", "Thumbs.db", "~$notes.xlsx"] {
            assert!(!visible(name, 0), "{name}");
        }
        for attribute in [
            FILE_ATTRIBUTE_HIDDEN,
            FILE_ATTRIBUTE_SYSTEM,
            FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_ATTRIBUTE_TEMPORARY,
            FILE_ATTRIBUTE_OFFLINE,
            FILE_ATTRIBUTE_RECALL_ON_OPEN,
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        ] {
            assert!(!visible("photo.jpg", attribute.0));
        }
        assert!(visible("notes.part.pdf", FILE_ATTRIBUTE_ARCHIVE.0));
        assert!(visible("Folder", FILE_ATTRIBUTE_DIRECTORY.0));
    }

    #[test]
    fn bounded_newest_first_and_revalidated_only_in_the_same_folder() -> std::io::Result<()> {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("desktop-bar-downloads-{}-{nonce}", std::process::id()));
        fs::create_dir(&root)?;
        assert!(list(&root, "").unwrap().files.is_empty());
        let folder = root.join("Designs");
        fs::create_dir(&folder)?;
        let child = folder.join("inside.txt");
        fs::write(&child, b"inside")?;
        let partial = root.join("pending.crdownload");
        fs::write(&partial, b"partial")?;
        let file = root.join("complete.txt");
        fs::write(&file, b"ready")?;
        let initial = list(&root, "").unwrap();
        assert_eq!(initial.total, 2);
        assert!(initial.files.iter().any(|item| item.folder && item.name == "Designs"));
        assert!(initial.files.iter().any(|item| !item.folder && item.size == 5 && item.name == "complete.txt"));
        assert!(available_in(&root, &file));
        assert!(available_in(&root, &folder));
        assert!(!available_in(&root, &partial));
        assert!(!available_in(&root, &child));
        fs::remove_file(&file)?;
        assert!(!available_in(&root, &file));
        fs::remove_file(&child)?;
        fs::remove_dir(&folder)?;
        let base = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for n in 0..=LIMIT {
            let time = base + Duration::from_millis(n as u64);
            let times = fs::FileTimes::new().set_created(time).set_modified(if n == LIMIT { base } else { time });
            fs::File::create(root.join(format!("{n}.txt")))?.set_times(times)?;
        }
        let many = list(&root, "  ").unwrap();
        assert_eq!(many.total, LIMIT + 1);
        assert_eq!(many.files.len(), LIMIT);
        assert_eq!(many.files[0].name, format!("{LIMIT}.txt"));
        assert_eq!(many.files[0].modified, 1_700_000_000);
        assert_eq!(many.files.last().unwrap().name, "1.txt");
        // The oldest entry is outside the first page, but is still searchable.
        let found = list(&root, " 0.TXT ").unwrap();
        assert_eq!(found.total, LIMIT / 10 + 1);
        assert_eq!(found.files.last().unwrap().name, "0.txt");
        assert_eq!(list(&root, "pending").unwrap().total, 0);
        fs::remove_dir_all(&root)
    }
}
