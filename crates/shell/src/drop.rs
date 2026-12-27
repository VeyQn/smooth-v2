//! Files and text dragged onto the bar from other programs.
use crate::win::{push, Ev};
use desktop_bar_platform::clipboard;
use desktop_bar_platform::util::hwnd;
use std::cell::Cell;
use std::sync::atomic::Ordering::Relaxed;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::*;

#[implement(IDropTarget)]
struct Target {
    win: isize,
    /// Whether there is anything we can keep in what is being dragged.
    good: Cell<bool>,
    /// Draws the dragged picture under the pointer, as Explorer does.
    helper: Option<IDropTargetHelper>,
}

fn format(cf: CLIPBOARD_FORMAT) -> FORMATETC {
    FORMATETC { cfFormat: cf.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }
}
// A password manager may use the same data object for Copy and Drag.
// Check its history policy before asking it for any text or file paths.
fn allows_history(d: &IDataObject) -> bool {
    unsafe {
        let advertises = |cf| d.QueryGetData(&format(cf)) == S_OK;
        for name in [
            w!("ExcludeClipboardContentFromMonitorProcessing"),
            w!("Clipboard Viewer Ignore"),
            w!("application/x-qt-windows-mime;value=\"Clipboard Viewer Ignore\""),
            w!("application/x-kde-passwordManagerHint"),
        ] {
            let id = RegisterClipboardFormatW(name);
            if id == 0 || advertises(CLIPBOARD_FORMAT(id as u16)) {
                return false;
            }
        }
        let id = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if id == 0 {
            return false;
        }
        let cf = CLIPBOARD_FORMAT(id as u16);
        if !advertises(cf) {
            return true;
        }
        let Ok(mut m) = d.GetData(&format(cf)) else { return false };
        let mut allow = false;
        if m.tymed == TYMED_HGLOBAL.0 as u32 && GlobalSize(m.u.hGlobal) >= size_of::<u32>() {
            let p = GlobalLock(m.u.hGlobal);
            if !p.is_null() {
                allow = p.cast::<u32>().read_unaligned() == 1;
                let _ = GlobalUnlock(m.u.hGlobal);
            }
        }
        ReleaseStgMedium(&mut m);
        allow
    }
}

fn permitted(files: Vec<String>, text: Option<String>) -> Option<(Vec<String>, Option<String>)> {
    // The sender can expose a secret as several formats in a single operation.
    if text.as_deref().is_some_and(desktop_bar_core::stash::sensitive_text) {
        return None;
    }
    if files.is_empty() {
        let s = text.filter(|s| !s.trim().is_empty())?;
        Some((files, Some(s)))
    } else if files.iter().all(|f| clipboard::local_path(f)) {
        Some((files, None))
    } else {
        None
    }
}
fn files(d: &IDataObject) -> Vec<String> {
    unsafe {
        let Ok(mut m) = d.GetData(&format(CF_HDROP)) else { return vec![] };
        let v = if m.tymed == TYMED_HGLOBAL.0 as u32 { clipboard::dropped(HDROP(m.u.hGlobal.0)) } else { vec![] };
        ReleaseStgMedium(&mut m);
        v
    }
}
fn text(d: &IDataObject) -> Option<String> {
    unsafe {
        let mut m = d.GetData(&format(CF_UNICODETEXT)).ok()?;
        let s = if m.tymed == TYMED_HGLOBAL.0 as u32 { clipboard::text_in(m.u.hGlobal) } else { None };
        ReleaseStgMedium(&mut m);
        s
    }
}

fn incoming(d: &IDataObject) -> Option<(Vec<String>, Option<String>)> {
    if !clipboard::watching() || !allows_history(d) {
        return None;
    }
    let t = if unsafe { d.QueryGetData(&format(CF_UNICODETEXT)) == S_OK } { Some(text(d)?) } else { None };
    let f = if unsafe { d.QueryGetData(&format(CF_HDROP)) == S_OK } {
        // A refused file list must not reappear as its text representation.
        let f = files(d);
        if f.is_empty() {
            return None;
        }
        f
    } else {
        Vec::new()
    };
    permitted(f, t)
}

impl Target {
    fn effect(&self) -> DROPEFFECT {
        if self.good.get() {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        }
    }
}
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, out: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            let ok = !crate::take::OURS.load(Relaxed)
                && clipboard::watching()
                && d.as_ref().is_some_and(|d| [CF_HDROP, CF_UNICODETEXT].iter().any(|f| d.QueryGetData(&format(*f)) == S_OK) && allows_history(d));
            self.good.set(ok);
            *out = self.effect();
            if let (Some(h), Some(d)) = (&self.helper, d.as_ref()) {
                let _ = h.DragEnter(hwnd(self.win), d, &POINT { x: pt.x, y: pt.y }, self.effect());
            }
        }
        if self.good.get() {
            push(Ev::Drag(self.win, Some((pt.x, pt.y))));
        }
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, pt: &POINTL, out: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            *out = self.effect();
            if let Some(h) = &self.helper {
                let _ = h.DragOver(&POINT { x: pt.x, y: pt.y }, self.effect());
            }
        }
        if self.good.get() {
            push(Ev::Drag(self.win, Some((pt.x, pt.y))));
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        if let Some(h) = &self.helper {
            unsafe {
                let _ = h.DragLeave();
            }
        }
        if self.good.replace(false) {
            push(Ev::Drag(self.win, None));
        }
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, out: *mut DROPEFFECT) -> Result<()> {
        let hovering = self.good.replace(false);
        unsafe { *out = DROPEFFECT_NONE };
        if let Some(d) = d.as_ref() {
            let data = if hovering { incoming(d) } else { None };
            if data.is_some() {
                unsafe { *out = DROPEFFECT_COPY };
            }
            if let Some(h) = &self.helper {
                unsafe {
                    let _ = h.Drop(d, &POINT { x: pt.x, y: pt.y }, *out);
                }
            }
            if let Some((f, t)) = data {
                push(Ev::Drop(self.win, f, t));
                return Ok(());
            }
        }
        if hovering {
            push(Ev::Drag(self.win, None));
        }
        Ok(())
    }
}

/// Let things be dropped on a window.
pub fn accept(win: isize) {
    unsafe {
        let helper = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok();
        let t: IDropTarget = Target { win, good: Cell::new(false), helper }.into();
        let _ = RegisterDragDrop(hwnd(win), &t);
    }
}
pub fn refuse(win: isize) {
    unsafe {
        let _ = RevokeDragDrop(hwnd(win));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalUnlock, GMEM_MOVEABLE};

    #[test]
    fn history_flags_are_checked_on_the_drag_object_itself() {
        // A synthetic data object is sufficient. Never open the user's clipboard.
        unsafe fn flag(data: &IDataObject, name: PCWSTR, value: u32) {
            unsafe {
                let id = RegisterClipboardFormatW(name);
                assert_ne!(id, 0);
                let mem = GlobalAlloc(GMEM_MOVEABLE, size_of::<u32>()).unwrap();
                let p = GlobalLock(mem).cast::<u32>();
                assert!(!p.is_null());
                p.write_unaligned(value);
                let _ = GlobalUnlock(mem);
                let medium = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: mem }, ..Default::default() };
                data.SetData(&format(CLIPBOARD_FORMAT(id as u16)), &medium, true).unwrap();
            }
        }
        unsafe {
            OleInitialize(None).unwrap();
            let empty = SHCreateDataObject(None, None, None).unwrap();
            assert!(allows_history(&empty));
            drop(empty);
            for (name, value, expected) in [
                (w!("CanIncludeInClipboardHistory"), 0, false),
                (w!("CanIncludeInClipboardHistory"), 1, true),
                (w!("CanIncludeInClipboardHistory"), 257, false),
                (w!("ExcludeClipboardContentFromMonitorProcessing"), 0, false),
                (w!("Clipboard Viewer Ignore"), 1, false),
            ] {
                let data = SHCreateDataObject(None, None, None).unwrap();
                flag(&data, name, value);
                assert_eq!(allows_history(&data), expected);
            }
            OleUninitialize();
        }
    }

    #[test]
    fn refused_drops_never_become_clipboard_entries() {
        assert!(permitted(vec![], None).is_none());
        assert!(permitted(vec![], Some("   ".into())).is_none());
        assert!(permitted(vec![], Some("password=ExampleForTestsOnly!41".into())).is_none());
        let path = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        assert!(permitted(vec![path], Some("password=ExampleForTestsOnly!41".into())).is_none());
        assert!(permitted(vec![r"\\example.invalid\share\photo.png".into()], None).is_none());
        assert_eq!(permitted(vec![], Some("coffee shopping".into())), Some((vec![], Some("coffee shopping".into()))));
    }
}
