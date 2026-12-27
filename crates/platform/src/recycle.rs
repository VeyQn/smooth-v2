//! The Windows Recycle Bin, through the shell's per-user namespace. All
//! operations run in a worker STA. No bin handle or COM pointer escapes.
use crate::{clipboard, util::take};
use desktop_bar_core::i18n::tr;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::os::windows::fs::MetadataExt;
use windows::core::*;
use windows::Win32::Foundation::{E_FAIL, PROPERTYKEY};
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM};
use windows::Win32::System::SystemServices::SFGAO_FOLDER;
use windows::Win32::UI::{Shell::*, WindowsAndMessaging::*};

const DELETED: PROPERTYKEY = PROPERTYKEY { fmtid: FMTID_Displaced, pid: PID_DISPLACED_DATE };
const FROM: PROPERTYKEY = PROPERTYKEY { fmtid: FMTID_Displaced, pid: PID_DISPLACED_FROM };
const LIMIT: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    // Full resolution also distinguishes files deleted within a second.
    pub ticks: u64,
    pub id: String,
    pub name: String,
    pub from: String,
    pub folder: bool,
}

impl Entry {
    pub fn deleted(&self) -> i64 {
        (self.ticks / 10_000_000) as i64 - 11_644_473_600
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub count: usize,
    pub bytes: u64,
}

pub fn summary() -> Option<Summary> {
    let mut b = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut b) }.ok()?;
    Some(Summary { count: b.i64NumItems.try_into().ok()?, bytes: b.i64Size.try_into().ok()? })
}

fn bin() -> Result<IShellItem> {
    unsafe { SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None) }
}

fn item_info(item: &IShellItem) -> Result<Entry> {
    unsafe {
        let info: IShellItem2 = item.cast()?;
        let time = info.GetFileTime(&DELETED)?;
        let ticks = ((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64;
        let id = take(item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?);
        let name = take(item.GetDisplayName(SIGDN_PARENTRELATIVEEDITING).or_else(|_| item.GetDisplayName(SIGDN_NORMALDISPLAY))?);
        let from = take(info.GetString(&FROM)?);
        if id.is_empty() || name.is_empty() || from.is_empty() {
            return Err(E_FAIL.into());
        }
        let folder = item.GetAttributes(SFGAO_FOLDER).is_ok_and(|a| a.contains(SFGAO_FOLDER));
        Ok(Entry { ticks, id, name, from, folder })
    }
}

fn visit(mut f: impl FnMut(&IShellItem, Entry) -> bool) -> Result<()> {
    unsafe {
        let list: IEnumShellItems = bin()?.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut one = [None];
            list.Next(&mut one, None)?;
            let Some(item) = one[0].take() else { break };
            if let Ok(info) = item_info(&item) {
                if !f(&item, info) {
                    break;
                }
            }
        }
    }
    Ok(())
}

fn keep_recent(heap: &mut BinaryHeap<Reverse<Entry>>, item: Entry) {
    heap.push(Reverse(item));
    if heap.len() > LIMIT {
        heap.pop();
    }
}

pub fn recent() -> Option<Vec<Entry>> {
    let mut heap = BinaryHeap::new();
    visit(|_, entry| {
        keep_recent(&mut heap, entry);
        true
    })
    .ok()?;
    Some(heap.into_sorted_vec().into_iter().map(|Reverse(e)| e).collect())
}

/// Multiple versions can share the same name and original parent. Rebind
/// to the matching current shell item and use its canonical Restore verb.
pub fn restore(wanted: &Entry) -> bool {
    if !clipboard::local_destination(&wanted.from) {
        return false;
    }
    let mut restored = false;
    let _ = visit(|item, entry| {
        if entry != *wanted {
            return true;
        }
        restored = invoke_restore(item).is_ok();
        false
    });
    restored
}

fn invoke_restore(item: &IShellItem) -> Result<()> {
    unsafe {
        let context: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject)?;
        let menu = CreatePopupMenu()?;
        let prepared = context.QueryContextMenu(menu, 0, 1, 0x7fff, CMF_NORMAL);
        let result = prepared
            .ok()
            .and_then(|_| context.InvokeCommand(&CMINVOKECOMMANDINFO { cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32, lpVerb: s!("undelete"), nShow: SW_SHOWNORMAL.0, ..Default::default() }));
        let _ = DestroyMenu(menu);
        result
    }
}

/// Leave the native Windows confirmation, sound and progress UI enabled.
pub fn empty_with_confirmation() -> bool {
    unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), 0).is_ok() }
}

fn eligible(path: &str) -> bool {
    let Some(rest) = path.get(3..) else { return false };
    let mut parts = rest.split(['\\', '/']);
    !path.contains(['\u{fffd}', '\r', '\n', '\u{202e}'])
        && path.as_bytes()[0].is_ascii_alphabetic()
        && path.as_bytes()[1..3] == *b":\\"
        && !parts.any(|s| s.is_empty() || s == "." || s == ".." || s.eq_ignore_ascii_case("$Recycle.Bin") || s.eq_ignore_ascii_case("RECYCLER"))
}

// Check the same file still exists after the confirmation. Ignore
// unsupported drives, Cloud Files, reparse points and system entries.
fn stamp(path: &str) -> Option<(u64, u64, u64)> {
    if !eligible(path) || !clipboard::local_path(path) || unsafe { GetDriveTypeW(&HSTRING::from(&path[..3])) } != 3 {
        return None;
    }
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0 {
        return None;
    }
    Some((meta.creation_time(), meta.last_write_time(), meta.len()))
}

pub fn recycle_with_confirmation(files: &[String]) -> bool {
    if files.is_empty() || files.iter().map(|path| path.len()).sum::<usize>() > 4096 {
        return false;
    }
    let Some(ids) = files.iter().map(|f| stamp(f)).collect::<Option<Vec<_>>>() else { return false };
    let message = format!("{}\n\n{}", tr("Move to the Recycle Bin?"), files.join("\n"));
    let accepted = unsafe { MessageBoxW(None, &HSTRING::from(message), &HSTRING::from(tr("Recycle Bin")), MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION) == IDYES };
    if !accepted {
        return true;
    }
    let Ok(destination) = bin() else { return false };
    files.iter().zip(ids).all(|(file, id)| stamp(file) == Some(id) && recycle(file, &destination).is_ok())
}

fn recycle(path: &str, destination: &IShellItem) -> Result<()> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        if take(item.GetDisplayName(SIGDN_FILESYSPATH)?) != path {
            return Err(E_FAIL.into());
        }
        let source: ITransferSource = item.GetParent()?.BindToHandler(None, &BHID_Transfer)?;
        // RecycleItem is a recycle-only operation. Never fall back to
        // DeleteItem, a filesystem delete, or a cut/move from the source.
        source.RecycleItem(&item, destination, TSF_NORMAL.0 as u32)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(ticks: u64) -> Entry {
        Entry { ticks, id: format!("unique-{ticks}"), name: "same.txt".into(), from: r"C:\demo".into(), folder: false }
    }

    #[test]
    fn bounded_newest_first_even_when_names_are_identical() {
        let mut heap = BinaryHeap::new();
        for t in (0..=LIMIT as u64).rev() {
            keep_recent(&mut heap, item(t));
        }
        let recent = heap.into_sorted_vec();
        assert_eq!(recent.len(), LIMIT);
        assert_eq!(recent.first().unwrap().0, item(LIMIT as u64));
        assert_eq!(recent.last().unwrap().0, item(1));
        assert_ne!(recent[0].0, recent[1].0);
    }

    #[test]
    fn reject_roots_devices_remote_and_bin_paths_before_any_io() {
        for path in [r"C:\", r"C:\..\Windows", r"C:\$RECYCLE.BIN\x", r"C:\RECYCLER\a", r"\\server\share\a", r"\\?\C:\a", r"relative", "", "C:\\bad\npath"] {
            assert!(!eligible(path), "{path}");
        }
        assert!(eligible(r"C:\Users\sample\demo.txt"));
    }
}
