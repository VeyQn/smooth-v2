//! Explicit copy and paste, plus an independent opt-in history listener.
use crate::image::Pixels;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::UI::Shell::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    Text(String),
    Files(Vec<String>),
    Image(Pixels),
    /// A picture as a PNG file has it, with whatever is transparent in it.
    Png(Vec<u8>),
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
            if EmptyClipboard().is_ok() && SetClipboardData(TEXT, Some(HANDLE(g.0))).is_ok() {
                // Windows now owns this allocation.
                return true;
            }
        }
        let _ = GlobalFree(Some(g));
        false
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
/// Used only by opt-in screenshot detection.
pub fn owner_program() -> Option<String> {
    let watch = WATCH.load(SeqCst);
    if watch == 0 || !crate::keys::snip_tracking() || !changed(watch, unsafe { GetClipboardSequenceNumber() }, 0) {
        return None;
    }
    // An owner's executable is relevant only for copied images, never for text or file lists.
    let has = |f| unsafe { IsClipboardFormatAvailable(f).is_ok() };
    if has(TEXT) || has(CF_HDROP.0 as u32) || !(has(CF_DIB.0 as u32) || has(unsafe { RegisterClipboardFormatW(PNG) })) {
        return None;
    }
    let h = unsafe { GetClipboardOwner() }.ok()?;
    crate::util::process_path(crate::wins::pid(h))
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
    let watch = WATCH.load(SeqCst);
    if watch == 0 {
        return None;
    }
    let _open = Open::acquire(owner)?;
    if WATCH.load(SeqCst) != watch || !changed(watch, unsafe { GetClipboardSequenceNumber() }, *last) {
        return None;
    }
    let clip = read_open()?;
    *last = unsafe { GetClipboardSequenceNumber() };
    (WATCH.load(SeqCst) == watch).then_some(clip)
}
fn read_open() -> Option<Clip> {
    unsafe {
        let has = |f: u32| IsClipboardFormatAvailable(f).is_ok();
        for name in [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("Clipboard Viewer Ignore")] {
            if has(RegisterClipboardFormatW(name)) {
                return None;
            }
        }
        let history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if has(history) && bytes(history).is_none_or(|b| b.first() != Some(&1)) {
            return None;
        }
        if has(CF_HDROP.0 as u32) {
            let d = HDROP(GetClipboardData(CF_HDROP.0 as u32).ok()?.0);
            let paths = dropped(d);
            return (!paths.is_empty()).then_some(Clip::Files(paths));
        }
        if has(CF_UNICODETEXT.0 as u32) {
            return text_in(HGLOBAL(GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?.0)).filter(|s| !s.trim().is_empty()).map(Clip::Text);
        }
        // The usual bitmap knows nothing of transparency.
        let png = RegisterClipboardFormatW(PNG);
        if let Some(b) = has(png).then(|| bytes(png)).flatten().filter(|b| b.starts_with(b"\x89PNG\r\n\x1a\n")) {
            return Some(Clip::Png(b));
        }
        if has(CF_DIB.0 as u32) {
            return dib(&bytes(CF_DIB.0 as u32)?).map(Clip::Image);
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
    unsafe {
        let Some(_open) = Open::new(owner) else { return false };
        if EmptyClipboard().is_err() {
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
        assert_eq!(read_text(0), None);
        assert!(!write_text(0, "test"));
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
