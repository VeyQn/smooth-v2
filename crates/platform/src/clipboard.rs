//! Text copy and paste for explicit editor and button actions.
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::CF_UNICODETEXT;

struct Open;
impl Open {
    fn new(owner: isize) -> Option<Open> {
        if owner == 0 {
            return None;
        }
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
    unsafe {
        let g = HGLOBAL(GetClipboardData(TEXT).ok()?.0);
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
        assert_eq!(read_text(0), None);
        assert!(!write_text(0, "test"));
    }
}
