//! Explicit copy and paste, plus an independent opt-in history listener.
use crate::image::Pixels;
use desktop_bar_core::stash::{is_shot, sensitive_text};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem as fs;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{IO_REPARSE_TAG_CLOUD, IO_REPARSE_TAG_CLOUD_MASK};
use windows::Win32::UI::Shell::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    Text(String),
    Files(Vec<String>),
    Image(Pixels),
    /// A picture as a PNG file has it, with whatever is transparent in it.
    Png(std::sync::Arc<Vec<u8>>),
}

struct Open;
impl Open {
    fn new(owner: isize) -> Option<Open> {
        if owner == 0 {
            return None;
        }
        Self::acquire(owner)
    }
    fn acquire(owner: isize) -> Option<Open> {
        // Another program may be holding it for a moment.
        for _ in 0..8 {
            if unsafe { OpenClipboard(Some(crate::util::hwnd(owner))) }.is_ok() {
                return Some(Open);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        None
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

const TEXT: u32 = CF_UNICODETEXT.0 as u32;
const MAX_UNITS: usize = 200_000;

fn decode(units: &[u16]) -> Option<String> {
    let n = units.iter().position(|u| *u == 0).unwrap_or(units.len());
    (n > 0 && n <= MAX_UNITS).then(|| String::from_utf16_lossy(&units[..n]))
}

/// Called only on Paste in an active text field. Never fetch images, files or the owner's identity.
pub fn read_text(owner: isize) -> Option<String> {
    let _open = Open::new(owner)?;
    unsafe { text_in(HGLOBAL(GetClipboardData(TEXT).ok()?.0)) }
}

pub fn write_text(owner: isize, text: &str) -> bool {
    write_text_with_policy(owner, text, sensitive_text(text))
}

/// Explicitly copied login codes and passwords remain available for Ctrl+V,
/// without requesting that Windows or another clipboard manager retain them.
pub fn write_private_text(owner: isize, text: &str) -> bool {
    write_text_with_policy(owner, text, true)
}

fn write_text_with_policy(owner: isize, text: &str, private: bool) -> bool {
    if text.contains('\0') {
        return false;
    }
    let units: Vec<_> = text.encode_utf16().chain([0]).collect();
    let Some(_open) = Open::new(owner) else { return false };
    unsafe {
        // Allocate first so an allocation failure cannot clear the current clipboard.
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, size_of_val(units.as_slice())) else { return false };
        let ptr = GlobalLock(g).cast::<u16>();
        if !ptr.is_null() {
            std::ptr::copy_nonoverlapping(units.as_ptr(), ptr, units.len());
            let _ = GlobalUnlock(g);
            if prepare(private) && SetClipboardData(TEXT, Some(HANDLE(g.0))).is_ok() {
                // Windows now owns this allocation.
                return true;
            }
        }
        let _ = GlobalFree(Some(g));
        false
    }
}

const CLOUD: PCWSTR = w!("CanUploadToCloudClipboard");
const HISTORY: PCWSTR = w!("CanIncludeInClipboardHistory");
const IGNORE: PCWSTR = w!("Clipboard Viewer Ignore");
const EXCLUDE: PCWSTR = w!("ExcludeClipboardContentFromMonitorProcessing");

/// Windows treats history and cloud sync as independent policies. Publish the
/// policy first, so failure to write a flag cannot expose the payload.
fn mark(private: bool, mut veto: impl FnMut(PCWSTR) -> bool) -> bool {
    veto(CLOUD) && (!private || (veto(EXCLUDE) && veto(HISTORY) && veto(IGNORE)))
}

fn prepare(private: bool) -> bool {
    unsafe {
        EmptyClipboard().is_ok()
            && mark(private, |name| {
                let format = RegisterClipboardFormatW(name);
                format != 0 && put(format, &0u32.to_le_bytes())
            })
    }
}

// The low 32 bits record the sequence at opt-in, so a stale event cannot import an earlier clipboard.
// Zero means disabled. The high bit keeps the two states distinct even when Windows reports sequence 0.
static WATCH: AtomicU64 = AtomicU64::new(0);

pub fn watch(h: isize, enabled: bool) {
    if h == 0 || enabled == watching() {
        return;
    }
    unsafe {
        if !enabled {
            WATCH.store(0, SeqCst);
            let _ = RemoveClipboardFormatListener(crate::util::hwnd(h));
        } else if AddClipboardFormatListener(crate::util::hwnd(h)).is_ok() {
            WATCH.store((1 << 63) | GetClipboardSequenceNumber() as u64, SeqCst);
        }
    }
}
pub fn watching() -> bool {
    WATCH.load(SeqCst) != 0
}

/// The history worker can recognize copies made by this process.
pub fn owner() -> isize {
    if !watching() {
        return 0;
    }
    unsafe { GetClipboardOwner() }.map_or(0, crate::util::id)
}

/// Check only the owning executable's name, under the same lock as the data.
/// Some desktop password managers do not consistently publish a privacy flag.
fn password_manager(path: &str) -> bool {
    let name = path.rsplit(['\\', '/']).next().unwrap_or_default().to_ascii_lowercase();
    matches!(
        name.strip_suffix(".exe").unwrap_or(&name),
        "1password"
            | "1password-helper"
            | "1password.native-messaging-host"
            | "bitwarden"
            | "bitwarden.desktop"
            | "keepass"
            | "keepassxc"
            | "keepassx"
            | "keepassxc-proxy"
            | "dashlane"
            | "dashlaneplugin"
            | "enpass"
            | "proton pass"
            | "protonpass"
            | "keeperpasswordmanager"
            | "keeperdesktop"
            | "pwsafe"
            | "passwordsafe"
            | "nordpass"
            | "lastpass"
            | "lastpassapp"
            | "roboform"
            | "robotaskbaricon"
            | "stickypassword"
    )
}

fn local_syntax(path: &str) -> bool {
    let Some(rest) = path.get(3..) else { return false };
    path.as_bytes()[0].is_ascii_alphabetic()
        && path.as_bytes()[1] == b':'
        && matches!(path.as_bytes()[2], b'\\' | b'/')
        && !rest.contains([':', '\0', '?', '*', '<', '>', '"', '|'])
        && !rest.split(['\\', '/']).any(|part| part.ends_with(['.', ' ']))
}

fn device_mapping(drive: &str) -> Option<String> {
    let mut buffer = [0; 1024];
    let n = unsafe { fs::QueryDosDeviceW(&HSTRING::from(drive), Some(&mut buffer)) };
    // The first string is the current mapping. Others may be obsolete.
    let current = buffer[..n as usize].split(|c| *c == 0).next()?;
    String::from_utf16(current).ok().filter(|s| !s.is_empty())
}

/// Resolve local SUBST aliases without following them into a remote drive.
/// A physical volume maps directly to a single device name, unlike UNC
/// redirectors whose mapping embeds a server path.
fn checked_path(path: &str, mapping: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut path = path.replace('/', "\\");
    for _ in 0..=26 {
        if !local_syntax(&path) {
            return None;
        }
        let device = mapping(&path[..2])?;
        if let Some(target) = device.strip_prefix(r"\??\") {
            if !local_syntax(target) || target.contains('/') {
                return None;
            }
            path = format!("{}{}", target.trim_end_matches('\\'), &path[2..]);
            continue;
        }
        let volume = device.strip_prefix(r"\Device\")?;
        return (!volume.is_empty() && !volume.contains(['\\', '/'])).then_some(path);
    }
    None
}

fn resident(attributes: u32) -> bool {
    attributes & (fs::FILE_ATTRIBUTE_OFFLINE.0 | fs::FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 | fs::FILE_ATTRIBUTE_RECALL_ON_OPEN.0) == 0
}

/// None means Windows specifically reports that the name does not exist.
fn resident_entry(path: &str) -> Option<bool> {
    let name = HSTRING::from(path);
    let attributes = unsafe { fs::GetFileAttributesW(&name) };
    if attributes == fs::INVALID_FILE_ATTRIBUTES {
        return match unsafe { GetLastError() } {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => None,
            _ => Some(false),
        };
    }
    if !resident(attributes) {
        return Some(false);
    }
    if attributes & fs::FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
        return Some(true);
    }
    // Some locally available files in sync folders have a cloud tag. A
    // junction, symbolic link or unknown reparse handler must never be followed.
    unsafe {
        let mut data = fs::WIN32_FIND_DATAW::default();
        let Ok(search) = fs::FindFirstFileW(&name, &mut data) else { return Some(false) };
        let _ = fs::FindClose(search);
        Some(resident(data.dwFileAttributes) && data.dwReserved0 & !IO_REPARSE_TAG_CLOUD_MASK == IO_REPARSE_TAG_CLOUD)
    }
}

fn check_entries(path: &str, destination: bool, mut check: impl FnMut(&str) -> Option<bool>) -> bool {
    // Never query the next child until its parent has been checked.
    let mut entry = path[..2].to_owned();
    for part in path[3..].split('\\').filter(|s| !s.is_empty()) {
        entry.push('\\');
        entry.push_str(part);
        match check(&entry) {
            Some(true) => {}
            Some(false) => return false,
            None => return destination,
        }
    }
    true
}

fn local(path: &str, destination: bool) -> bool {
    let Some(path) = checked_path(path, device_mapping) else { return false };
    let drive = HSTRING::from(&path[..3]);
    let local = unsafe { !PathIsNetworkPathW(&drive).as_bool() && matches!(fs::GetDriveTypeW(&drive), 2 | 3 | 5 | 6) };
    local && check_entries(&path, destination, resident_entry)
}

/// Check before each preview, paste or drag. Paths may have changed since capture.
pub fn local_path(path: &str) -> bool {
    local(path, false)
}

/// A virtual or prospective path. All existing ancestors must still be local.
pub fn local_destination(path: &str) -> bool {
    local(path, true)
}
/// Reject oversized lists instead of silently dropping some of the files.
const MOST_FILES: u32 = 2_000;
/// The name under which programs leave a picture as a PNG file.
const PNG: PCWSTR = w!("PNG");

/// Text in a block of memory that another program filled, with or without a zero at its end.
/// # Safety
/// `g` must be a live handle.
pub unsafe fn text_in(g: HGLOBAL) -> Option<String> {
    unsafe {
        let len = (GlobalSize(g) / size_of::<u16>()).min(MAX_UNITS + 1);
        let ptr = GlobalLock(g).cast::<u16>();
        if ptr.is_null() {
            return None;
        }
        let text = decode(std::slice::from_raw_parts(ptr, len));
        let _ = GlobalUnlock(g);
        text
    }
}
fn bytes(format: u32) -> Option<Vec<u8>> {
    unsafe { copy(HGLOBAL(GetClipboardData(format).ok()?.0)) }
}
unsafe fn copy(g: HGLOBAL) -> Option<Vec<u8>> {
    unsafe {
        let size = GlobalSize(g);
        if size > 128 << 20 {
            return None;
        }
        let p = GlobalLock(g) as *const u8;
        if p.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(p, size).to_vec();
        let _ = GlobalUnlock(g);
        Some(v)
    }
}

fn changed(watch: u64, sequence: u32, last: u32) -> bool {
    watch != 0 && sequence != 0 && sequence != watch as u32 && sequence != last
}
/// Check consent before opening the clipboard, again after waiting for its owner, and before returning.
pub fn read_changed(owner: isize, last: &mut u32) -> Option<Clip> {
    read_changed_with_source(owner, last).map(|(clip, _)| clip)
}

pub fn read_changed_with_source(owner: isize, last: &mut u32) -> Option<(Clip, String)> {
    let watch = WATCH.load(SeqCst);
    if watch == 0 {
        return None;
    }
    let _open = Open::acquire(owner)?;
    if WATCH.load(SeqCst) != watch || !changed(watch, unsafe { GetClipboardSequenceNumber() }, *last) {
        return None;
    }
    let clip = read_open();
    *last = unsafe { GetClipboardSequenceNumber() };
    if WATCH.load(SeqCst) == watch {
        clip
    } else {
        None
    }
}

fn history_allowed(value: &[u8]) -> bool {
    value.get(..4) == Some(&1u32.to_le_bytes())
}

fn private_formats() -> bool {
    unsafe {
        let has = |f: u32| IsClipboardFormatAvailable(f).is_ok();
        for name in [EXCLUDE, IGNORE, w!("application/x-kde-passwordManagerHint"), w!("application/x-qt-windows-mime;value=\"Clipboard Viewer Ignore\"")] {
            let format = RegisterClipboardFormatW(name);
            if format == 0 || has(format) {
                return true;
            }
        }
        let history = RegisterClipboardFormatW(HISTORY);
        if history == 0 {
            return true;
        }
        if !has(history) {
            return false;
        }
        let Ok(raw) = GetClipboardData(history) else { return true };
        let g = HGLOBAL(raw.0);
        if GlobalSize(g) < 4 {
            return true;
        }
        let p = GlobalLock(g).cast::<u8>();
        if p.is_null() {
            return true;
        }
        let private = !history_allowed(std::slice::from_raw_parts(p, 4));
        let _ = GlobalUnlock(g);
        private
    }
}

fn read_open() -> Option<(Clip, String)> {
    if private_formats() {
        return None;
    }
    unsafe {
        let path = GetClipboardOwner().ok().and_then(|h| crate::util::process_path(crate::wins::pid(h))).unwrap_or_default();
        if password_manager(&path) {
            return None;
        }
        let has = |f: u32| IsClipboardFormatAvailable(f).is_ok();
        // A single clipboard item can offer many formats. A secret in its
        // text representation excludes the whole item, including any image.
        let text = if has(TEXT) {
            let t = text_in(HGLOBAL(GetClipboardData(TEXT).ok()?.0))?;
            if sensitive_text(&t) {
                return None;
            }
            Some(t).filter(|t| !t.trim().is_empty())
        } else {
            None
        };
        let from = if crate::keys::snip_tracking() { crate::util::file_stem(&path) } else { String::new() };
        let png = RegisterClipboardFormatW(PNG);
        let screenshot = is_shot(&from, None) && (has(png) || has(CF_DIB.0 as u32));
        if !screenshot && has(CF_HDROP.0 as u32) {
            let d = HDROP(GetClipboardData(CF_HDROP.0 as u32).ok()?.0);
            let paths = dropped(d);
            return (!paths.is_empty() && paths.iter().all(|s| local_path(s))).then_some((Clip::Files(paths), String::new()));
        }
        if !screenshot {
            if let Some(t) = text {
                return Some((Clip::Text(t), String::new()));
            }
        }
        // The usual bitmap knows nothing of transparency.
        if let Some(b) = has(png).then(|| bytes(png)).flatten().filter(|b| b.starts_with(b"\x89PNG\r\n\x1a\n")) {
            return Some((Clip::Png(b.into()), from));
        }
        if has(CF_DIB.0 as u32) {
            return dib(&bytes(CF_DIB.0 as u32)?).map(|p| (Clip::Image(p), from));
        }
        None
    }
}

/// Paths carried by a drag or a file copy; none if there are too many.
pub fn dropped(d: HDROP) -> Vec<String> {
    unsafe {
        let n = DragQueryFileW(d, u32::MAX, None);
        if n > MOST_FILES {
            return vec![];
        }
        (0..n)
            .map(|i| {
                let mut b = vec![0u16; DragQueryFileW(d, i, None) as usize + 1];
                DragQueryFileW(d, i, Some(&mut b));
                crate::util::text(&b)
            })
            .collect()
    }
}

/// A device-independent bitmap. Only pass bounded, uncompressed rows to GDI.
fn dib(b: &[u8]) -> Option<Pixels> {
    unsafe {
        if b.len() < size_of::<BITMAPINFOHEADER>() {
            return None;
        }
        let h = std::ptr::read_unaligned(b.as_ptr() as *const BITMAPINFOHEADER);
        let (w, rows) = (h.biWidth, h.biHeight.unsigned_abs());
        if !matches!(h.biSize, 40 | 108 | 124) || h.biPlanes != 1 || h.biClrUsed > 256 || w <= 0 || rows == 0 || w > 20_000 || rows > 20_000 || !matches!(h.biBitCount, 8 | 16 | 24 | 32) {
            return None;
        }
        if h.biCompression != BI_RGB.0 && !(h.biCompression == BI_BITFIELDS.0 && matches!(h.biBitCount, 16 | 32)) {
            return None;
        }
        let colors = if h.biBitCount <= 8 {
            if h.biClrUsed > 0 {
                h.biClrUsed
            } else {
                1 << h.biBitCount
            }
        } else {
            h.biClrUsed
        };
        let masks = if h.biCompression == BI_BITFIELDS.0 && h.biSize == 40 { 12 } else { 0 };
        let start = h.biSize as usize + masks + colors as usize * 4;
        let stride = (w as usize * h.biBitCount as usize).div_ceil(32) * 4;
        if b.len() < start + stride * rows as usize {
            return None;
        }
        let dc = GetDC(None);
        let bmp = CreateDIBitmap(dc, Some(b.as_ptr().cast()), CBM_INIT as u32, Some(b.as_ptr().add(start) as _), Some(b.as_ptr() as *const BITMAPINFO), DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let pixels = crate::image::from_hbitmap(bmp);
        let _ = DeleteObject(bmp.into());
        let mut p = pixels?;
        p.bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|q| q[3] = 255);
        Some(p)
    }
}

/// The picture on white paper, from the bottom row up.
fn as_dib(p: &Pixels) -> Vec<u8> {
    let h = BITMAPINFOHEADER { biSize: 40, biWidth: p.w as i32, biHeight: p.h as i32, biPlanes: 1, biBitCount: 32, ..Default::default() };
    let mut b = Vec::with_capacity(40 + p.bgra.len());
    b.extend_from_slice(unsafe { std::slice::from_raw_parts(&h as *const _ as *const u8, 40) });
    for row in p.bgra.chunks_exact(p.w as usize * 4).rev() {
        b.extend(row.as_chunks::<4>().0.iter().flat_map(|q| {
            let rest = 255 - q[3];
            [q[0].saturating_add(rest), q[1].saturating_add(rest), q[2].saturating_add(rest), 255]
        }));
    }
    b
}
fn put(format: u32, data: &[u8]) -> bool {
    unsafe {
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, data.len()) else { return false };
        let p = GlobalLock(g) as *mut u8;
        if p.is_null() {
            let _ = GlobalFree(Some(g));
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        let _ = GlobalUnlock(g);
        if SetClipboardData(format, Some(HANDLE(g.0))).is_ok() {
            return true;
        }
        let _ = GlobalFree(Some(g));
        false
    }
}
pub fn write(owner: isize, c: &Clip) -> bool {
    if let Clip::Text(t) = c {
        return write_text(owner, t);
    }
    if matches!(c, Clip::Files(paths) if paths.is_empty() || !paths.iter().all(|s|local_path(s))) {
        return false;
    }
    unsafe {
        let Some(_open) = Open::new(owner) else { return false };
        if !prepare(false) {
            return false;
        }
        match c {
            Clip::Text(_) => unreachable!(),
            Clip::Files(f) => {
                // DROPFILES: offset 20, unicode names, a double zero at the end.
                let mut b = vec![0u8; 20];
                b[0] = 20;
                b[16] = 1;
                b.extend(f.iter().flat_map(|f| f.encode_utf16().chain([0])).chain([0]).flat_map(u16::to_le_bytes));
                put(CF_HDROP.0 as u32, &b)
            }
            Clip::Image(p) => put(CF_DIB.0 as u32, &as_dib(p)),
            // Both, because half of all programs know only one of them.
            Clip::Png(b) => {
                let plain = crate::image::decode(b, 0).is_ok_and(|p| put(CF_DIB.0 as u32, &as_dib(&p)));
                put(RegisterClipboardFormatW(PNG), b) || plain
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_stops_at_the_first_terminator_and_preserves_spaces_and_unicode() {
        let units = " 😀 \0unused".encode_utf16().collect::<Vec<_>>();
        assert_eq!(decode(&units).as_deref(), Some(" 😀 "));
        assert_eq!(decode(&[32, 32]).as_deref(), Some("  "));
        assert_eq!(decode(&[0, 65]), None);
        assert_eq!(decode(&vec![65; MAX_UNITS + 1]), None);
    }

    #[test]
    fn no_background_clipboard_access() {
        assert!(!watching());
        assert_eq!(read_changed(0, &mut 0), None);
        assert_eq!(read_changed_with_source(0, &mut 0), None);
        assert_eq!(read_text(0), None);
        assert!(!write_text(0, "test"));
        assert!(!write_private_text(0, "example"));
    }
    #[test]
    fn writes_opt_out_of_cloud_and_sensitive_writes_veto_history() {
        let names = |private| {
            let mut entries = vec![];
            assert!(mark(private, |name| {
                entries.push(unsafe { name.to_string().unwrap() });
                true
            }));
            entries
        };
        assert_eq!(names(false), ["CanUploadToCloudClipboard"]);
        assert_eq!(names(true), ["CanUploadToCloudClipboard", "ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory", "Clipboard Viewer Ignore"]);
        assert!(!mark(false, |_| false));
        assert!(!mark(true, |name| unsafe { name.to_string().unwrap() } != "CanIncludeInClipboardHistory"));
    }
    #[test]
    fn honor_history_flags_and_password_manager_sources() {
        assert!(history_allowed(&1u32.to_le_bytes()));
        assert!(!history_allowed(&0u32.to_le_bytes()));
        assert!(!history_allowed(&[1]));
        assert!(!history_allowed(&[1, 1, 0, 0]));
        for manager in [r"C:\Apps\KeePassXC.exe", "BITWARDEN.EXE", "1Password", "Proton Pass.exe"] {
            assert!(password_manager(manager));
        }
        for other in ["SnippingTool.exe", "Chrome.exe", r"C:\KeePass\other.exe"] {
            assert!(!password_manager(other));
        }
    }
    #[test]
    fn reject_network_device_and_relative_paths_before_shell_access() {
        for path in [r"\\host\share", r"\\?\C:\data", r"\\.\pipe\name", "//server/dir", "C:partial", "relative", r"Z:\dir\..\file", "c:/file:stream", ""] {
            assert!(!local_syntax(path));
        }
        assert!(local_syntax(r"C:\Photos\image.png"));
        assert!(local_syntax("d:/Trip/photo 1.jpg"));
    }

    #[test]
    fn drive_aliases_must_end_on_a_local_volume() {
        let mapping = |drive: &str| {
            Some(
                match drive {
                    "C:" => r"\Device\HarddiskVolume1",
                    "L:" => r"\??\C:\local",
                    "M:" => r"\Device\LanmanRedirector\;M:12345\host\share",
                    "N:" => r"\Device\Mup\host\share",
                    "O:" => r"\??\UNC\host\share",
                    "P:" => r"\??\M:\nested",
                    "R:" => r"\??\R:\loop",
                    _ => return None,
                }
                .to_owned(),
            )
        };
        assert_eq!(checked_path("L:/sub/test.png", mapping).as_deref(), Some(r"C:\local\sub\test.png"));
        for drive in ["M", "N", "O", "P", "R", "Z"] {
            assert!(checked_path(&format!("{drive}:/test.png"), mapping).is_none());
        }
    }

    #[test]
    fn do_not_probe_beyond_links_or_missing_components() {
        let path = r"C:\users\alias\file";
        for destination in [false, true] {
            for result in [Some(false), None] {
                let mut visited = vec![];
                let allowed = check_entries(path, destination, |entry| {
                    visited.push(entry.to_string());
                    if entry.ends_with("alias") {
                        result
                    } else {
                        Some(true)
                    }
                });
                assert_eq!(visited, [r"C:\users", r"C:\users\alias"]);
                assert_eq!(allowed, destination && result.is_none());
            }
        }
        assert!(check_entries(path, false, |_| Some(true)));
        assert!(!resident(fs::FILE_ATTRIBUTE_OFFLINE.0));
        assert!(!resident(fs::FILE_ATTRIBUTE_RECALL_ON_OPEN.0));
        assert!(!resident(fs::FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0));
        assert!(resident(fs::FILE_ATTRIBUTE_ARCHIVE.0));
    }
    #[test]
    fn ignore_preexisting_clipboard_and_duplicate_changes() {
        let watch = (1 << 63) | 12;
        assert!(!changed(0, 13, 0));
        assert!(!changed(watch, 0, 0));
        assert!(!changed(watch, 12, 0));
        assert!(!changed(watch, 13, 13));
        assert!(changed(watch, 13, 0));
    }
    #[test]
    fn transparent_pictures_lie_on_white() {
        // Clear, half red (premultiplied), solid blue, above a row of black.
        let top = [[0, 0, 0, 0], [0, 0, 128, 128], [255, 0, 0, 255]];
        let p = Pixels { w: 3, h: 2, bgra: top.into_iter().chain([[0, 0, 0, 255]; 3]).flatten().collect() };
        let back = dib(&as_dib(&p)).unwrap();
        let want = [[255, 255, 255, 255], [127, 127, 255, 255], [255, 0, 0, 255]];
        assert_eq!((back.w, back.h), (3, 2));
        assert_eq!(back.bgra, want.into_iter().chain([[0, 0, 0, 255]; 3]).flatten().collect::<Vec<u8>>());
    }
    #[test]
    fn many_files_are_kept_whole_or_not_at_all() {
        let kept = |n: u32| {
            let paths: Vec<String> = (0..n).map(|i| format!(r"C:\Trip\{i}.jpg")).collect();
            // DROPFILES, as in `write`.
            let mut b = vec![0u8; 20];
            b[0] = 20;
            b[16] = 1;
            b.extend(paths.iter().flat_map(|p| p.encode_utf16().chain([0])).chain([0]).flat_map(u16::to_le_bytes));
            unsafe {
                let g = GlobalAlloc(GMEM_FIXED, b.len()).unwrap();
                std::ptr::copy_nonoverlapping(b.as_ptr(), g.0 as *mut u8, b.len());
                let v = dropped(HDROP(g.0));
                let _ = GlobalFree(Some(g));
                (v == paths, v.len())
            }
        };
        assert_eq!(kept(800), (true, 800));
        assert_eq!(kept(MOST_FILES), (true, 2000));
        assert_eq!(kept(MOST_FILES + 1), (false, 0));
    }
}
