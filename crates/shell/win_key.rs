//! Optional, separately approved Windows-key handler. The only request it
//! can send the bar is "Start". It cannot launch apps or accept commands.
//! Built by build.rs with just std and Windows system libraries.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod win_events;
mod win_tap;
use std::cell::Cell;
use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use win_events::{event_name, valid_id};
use win_tap::{Press, LEFT, RIGHT, TAG};

const SYNCHRONIZE: u32 = 0x100000;
const EVENT_MODIFY_STATE: u32 = 2;
const QUERY: u32 = 0x1000; // PROCESS_QUERY_LIMITED_INFORMATION
const TOKEN_QUERY: u32 = 8;
const ELEVATION_TYPE: u32 = 18;
const FULL: u32 = 2; // TokenElevationTypeFull, not system processes or an unknown token
const WH_KEYBOARD_LL: i32 = 13;
const INJECTED: u32 = 0x10;
const WAIT_TIMEOUT: u32 = 258;

#[repr(C)]
struct Key {
    vk: u32,
    scan: u32,
    flags: u32,
    time: u32,
    extra: usize,
}

#[repr(C)]
struct Input {
    kind: u32,
    key: Keyboard,
    // INPUT's largest union member is MOUSEINPUT.
    pad: [u32; 2],
}

#[repr(C)]
struct Keyboard {
    vk: u16,
    scan: u16,
    flags: u32,
    time: u32,
    extra: usize,
}

#[repr(C)]
#[derive(Default)]
struct Message {
    hwnd: usize,
    code: u32,
    w: usize,
    l: isize,
    time: u32,
    point: [i32; 2],
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> RawHandle;
    fn OpenProcess(access: u32, inherit: i32, id: u32) -> RawHandle;
    fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> RawHandle;
    fn OpenMutexW(access: u32, inherit: i32, name: *const u16) -> RawHandle;
    fn ReleaseMutex(mutex: RawHandle) -> i32;
    fn SetEvent(handle: RawHandle) -> i32;
    fn ResetEvent(handle: RawHandle) -> i32;
    fn WaitForSingleObject(handle: RawHandle, ms: u32) -> u32;
    fn GetModuleHandleW(name: *const u16) -> usize;
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process: RawHandle, access: u32, token: *mut RawHandle) -> i32;
    fn GetTokenInformation(token: RawHandle, kind: u32, data: *mut c_void, size: u32, length: *mut u32) -> i32;
    fn EqualSid(first: *const c_void, second: *const c_void) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn GetClassNameW(window: usize, class: *mut u16, length: i32) -> i32;
    fn GetWindowThreadProcessId(window: usize, id: *mut u32) -> u32;
    fn GetForegroundWindow() -> usize;
    fn GetAsyncKeyState(key: i32) -> i16;
    fn SetWindowsHookExW(kind: i32, callback: unsafe extern "system" fn(i32, usize, isize) -> isize, module: usize, thread: u32) -> usize;
    fn UnhookWindowsHookEx(hook: usize) -> i32;
    fn CallNextHookEx(hook: usize, code: i32, w: usize, l: isize) -> isize;
    fn PeekMessageW(msg: *mut Message, window: usize, min: u32, max: u32, remove: u32) -> i32;
    fn MsgWaitForMultipleObjectsEx(count: u32, handles: *const RawHandle, ms: u32, mask: u32, flags: u32) -> u32;
    fn SendInput(n: u32, batch: *const Input, size: i32) -> u32;
    fn AllowSetForegroundWindow(id: u32) -> i32;
    fn FindWindowExW(parent: usize, after: usize, class: *const u16, title: *const u16) -> usize;
    fn GetPropW(window: usize, key: *const u16) -> usize;
}

fn handle(h: RawHandle) -> Option<OwnedHandle> {
    (!h.is_null() && h as isize != -1).then(|| unsafe { OwnedHandle::from_raw_handle(h) })
}

fn token(process: RawHandle) -> Option<OwnedHandle> {
    let mut h = std::ptr::null_mut();
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut h) };
    handle(h)
}

fn full(t: &OwnedHandle) -> bool {
    let mut kind = 0u32;
    let ok = unsafe { GetTokenInformation(t.as_raw_handle(), ELEVATION_TYPE, (&raw mut kind).cast(), 4, &mut 0) };
    ok != 0 && kind == FULL
}

// TOKEN_USER starts with a SID pointer into its own buffer. Keep the
// aligned buffers in place until EqualSid has finished.
fn same_user(a: &OwnedHandle, b: &OwnedHandle) -> bool {
    let mut one = [0usize; 32];
    let mut two = [0usize; 32];
    let read = |t: &OwnedHandle, buf: &mut [usize; 32]| unsafe { GetTokenInformation(t.as_raw_handle(), 1, buf.as_mut_ptr().cast(), size_of_val(buf) as u32, &mut 0) != 0 };
    read(a, &mut one) && read(b, &mut two) && unsafe { EqualSid(one[0] as _, two[0] as _) != 0 }
}

fn pid(window: usize) -> u32 {
    let mut id = 0;
    unsafe { GetWindowThreadProcessId(window, &mut id) };
    id
}

fn eligible() -> Option<usize> {
    let window = unsafe { GetForegroundWindow() };
    let id = pid(window);
    if window == 0 || id == 0 {
        return None;
    }
    let process = handle(unsafe { OpenProcess(QUERY, 0, id) })?;
    let t = token(process.as_raw_handle())?;
    (full(&t) && same_user(&t, &token(unsafe { GetCurrentProcess() })?)).then_some(window)
}

fn event(id: &str, index: usize, access: u32) -> Option<OwnedHandle> {
    let name: Vec<_> = event_name(id, index).encode_utf16().chain([0]).collect();
    handle(unsafe { OpenEventW(access, 0, name.as_ptr()) })
}

fn held(vk: u32) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

fn modifiers() -> bool {
    [0x10, 0x11, 0x12].into_iter().any(held) // Shift, Ctrl, Alt
}

// Exactly the same three-event mask as the normal shortcut handler. Only
// physical taps of either Windows key can reach here. A partial batch must
// leave the real release alone, even if Windows accepted the mask.
fn mask(win: u32, mut send: impl FnMut(&[Input]) -> u32) -> (bool, bool) {
    if !matches!(win, LEFT | RIGHT) {
        return (false, false);
    }
    let input = |vk, flags| Input { kind: 1, key: Keyboard { vk, scan: 0, flags, time: 0, extra: TAG }, pad: [0; 2] };
    let batch = [input(0xe8, 0), input(0xe8, 2), input(win as u16, 3)];
    let sent = send(&batch);
    if sent == 1 {
        send(&batch[1..2]);
    }
    (sent >= 2, sent == 3)
}

struct Session {
    host: u32,
    parent: OwnedHandle,
    stop: OwnedHandle,
    tap: OwnedHandle,
    claim: OwnedHandle,
    press: Press,
}

impl Session {
    fn live(&self) -> bool {
        unsafe { WaitForSingleObject(self.parent.as_raw_handle(), 0) == WAIT_TIMEOUT && WaitForSingleObject(self.stop.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }

    fn process(&mut self, k: &Key, down: bool) -> bool {
        let win = matches!(k.vk, LEFT | RIGHT);
        if !win || k.flags & INJECTED != 0 {
            if down && self.press.claimed() {
                self.press.cancel();
            }
            return false;
        }
        if down {
            // The normal hook may also see a physical press during an
            // elevation transition. Mark ownership before forwarding it.
            let already = held(LEFT) || held(RIGHT);
            if self.press.begin(k.vk, already, modifiers(), eligible) && self.live() {
                if unsafe { SetEvent(self.claim.as_raw_handle()) } == 0 {
                    self.press = Press::default();
                }
            } else {
                unsafe { ResetEvent(self.claim.as_raw_handle()) };
            }
            return false;
        }
        let window = unsafe { GetForegroundWindow() };
        if !self.press.finish(k.vk, window, modifiers()) || !self.live() || eligible() != Some(window) {
            return false;
        }
        let (handled, replaced) = mask(k.vk, |batch| unsafe { SendInput(batch.len() as u32, batch.as_ptr(), size_of::<Input>() as i32) });
        if handled {
            unsafe {
                AllowSetForegroundWindow(self.host);
                SetEvent(self.tap.as_raw_handle());
            }
        }
        replaced
    }
}

thread_local! {
    static SESSION: Cell<Option<Session>> = const { Cell::new(None) };
}

// The hook runs only on this process's message thread. Do not retain a
// reference to the event or borrow the session across a reentrant call.
unsafe extern "system" fn hook(code: i32, w: usize, l: isize) -> isize {
    if code != 0 {
        return CallNextHookEx(0, code, w, l);
    }
    let k = &*(l as *const Key);
    if k.extra == TAG && k.flags & INJECTED != 0 {
        return CallNextHookEx(0, code, w, l);
    }
    let Some(mut session) = SESSION.take() else { return CallNextHookEx(0, code, w, l) };
    let down = matches!(w, 0x100 | 0x104);
    let swallow = session.process(k, down);
    let clear = !down && matches!(k.vk, LEFT | RIGHT) && k.flags & INJECTED == 0;
    let claim = session.claim.as_raw_handle();
    SESSION.set(Some(session));
    let answer = if swallow { 1 } else { CallNextHookEx(0, code, w, l) };
    if clear {
        ResetEvent(claim);
    }
    answer
}

// Task Scheduler runs only the fixed protected image. A manual Run in
// Task Scheduler without a requesting bar returns before installing a hook.
fn requesting_bar() -> Option<(usize, String)> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let class = wide("DesktopBarShellHost");
    let names = win_events::NONCE.map(wide);
    let mut window = 0;
    for _ in 0..32 {
        window = unsafe { FindWindowExW(0, window, class.as_ptr(), std::ptr::null()) };
        if window == 0 {
            break;
        }
        let [a, b] = names.each_ref().map(|n| unsafe { GetPropW(window, n.as_ptr()) });
        if a != 0 && b != 0 {
            return Some((window, format!("{a:016x}{b:016x}")));
        }
    }
    None
}

fn request(args: &[String], find: impl FnOnce() -> Option<(usize, String)>) -> Option<(usize, String)> {
    let (window, id) = match args {
        [flag] if flag == win_events::WITH_BAR => find()?,
        [host, nonce] => (host.parse().ok()?, nonce.clone()),
        _ => return None,
    };
    (window != 0 && valid_id(&id)).then_some((window, id))
}

// The normal app cannot reliably open an elevated process by PID. Ownership
// of this mutex lets the app detect even an unexpected helper exit.
struct Lifetime(OwnedHandle);
impl Lifetime {
    fn claim(id: &str) -> Option<Self> {
        let name: Vec<_> = win_events::lifetime(id).encode_utf16().chain([0]).collect();
        let handle = handle(unsafe { OpenMutexW(SYNCHRONIZE | 1, 0, name.as_ptr()) })?;
        (unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } == 0).then(|| Self(handle))
    }
}
impl Drop for Lifetime {
    fn drop(&mut self) {
        unsafe { ReleaseMutex(self.0.as_raw_handle()) };
    }
}

fn run() -> Option<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let this = token(unsafe { GetCurrentProcess() })?;
    if !full(&this) {
        return None;
    }
    let (window, id) = request(&args, requesting_bar)?;
    let mut class = [0u16; 64];
    let n = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
    if n <= 0 || !class[..n as usize].iter().copied().eq("DesktopBarShellHost".encode_utf16()) {
        return None;
    }
    let host = pid(window);
    let parent = handle(unsafe { OpenProcess(SYNCHRONIZE | QUERY, 0, host) })?;
    let target = token(parent.as_raw_handle())?;
    if host == 0 || host == std::process::id() || full(&target) || !same_user(&this, &target) || pid(window) != host {
        return None;
    }
    let ready = event(&id, 1, EVENT_MODIFY_STATE)?;
    let _lifetime = Lifetime::claim(&id)?;
    let session = Session { host, parent, stop: event(&id, 0, SYNCHRONIZE)?, tap: event(&id, 2, EVENT_MODIFY_STATE)?, claim: event(&id, 3, EVENT_MODIFY_STATE)?, press: Press::default() };
    if !session.live() {
        return None;
    }
    let waits = [session.parent.as_raw_handle(), session.stop.as_raw_handle()];
    SESSION.set(Some(session));
    unsafe {
        let installed = SetWindowsHookExW(WH_KEYBOARD_LL, hook, GetModuleHandleW(std::ptr::null()), 0);
        if installed == 0 {
            return None;
        }
        if SetEvent(ready.as_raw_handle()) != 0 {
            // Wait for parent exit or Stop. Only sent messages and shutdown
            // are relevant here. No polling or hooks in another process.
            let mut msg = Message::default();
            'run: while MsgWaitForMultipleObjectsEx(2, waits.as_ptr(), u32::MAX, 0x04ff, 4) == 2 {
                while PeekMessageW(&mut msg, 0, 0, 0, 1) != 0 {
                    if msg.code == 0x12 {
                        break 'run;
                    }
                }
            }
        }
        UnhookWindowsHookEx(installed);
    }
    SESSION.take();
    Some(())
}

fn main() {
    if run().is_none() {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of};
    use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, KEYBDINPUT};
    use windows::Win32::UI::WindowsAndMessaging::{KBDLLHOOKSTRUCT, MSG};

    #[test]
    fn on_demand_requires_a_live_host_and_no_extra_arguments() {
        let nonce = "0123456789abcdef9876543210abcdef".to_owned();
        let task = win_events::WITH_BAR.to_owned();
        let host = || Some((15, nonce.clone()));
        assert_eq!(request(std::slice::from_ref(&task), host), host());
        assert_eq!(request(std::slice::from_ref(&task), || None), None);
        assert_eq!(request(&["15".into(), nonce.clone()], || panic!()), host());
        for args in [vec![], vec![task.clone(), nonce.clone()], vec!["0".into(), nonce.clone()], vec!["15".into(), "other".into()], vec![task, "15".into(), nonce.clone()]] {
            assert_eq!(request(&args, || panic!()), None);
        }
    }

    #[test]
    fn standalone_layouts_match_windows() {
        assert_eq!(size_of::<Input>(), size_of::<INPUT>());
        assert_eq!(align_of::<Input>(), align_of::<INPUT>());
        assert_eq!(offset_of!(Input, key), offset_of!(INPUT, Anonymous));
        assert_eq!(size_of::<Keyboard>(), size_of::<KEYBDINPUT>());
        assert_eq!(offset_of!(Keyboard, extra), offset_of!(KEYBDINPUT, dwExtraInfo));
        assert_eq!(size_of::<Key>(), size_of::<KBDLLHOOKSTRUCT>());
        assert_eq!(offset_of!(Key, flags), offset_of!(KBDLLHOOKSTRUCT, flags));
        assert_eq!(offset_of!(Key, extra), offset_of!(KBDLLHOOKSTRUCT, dwExtraInfo));
        assert_eq!(size_of::<Message>(), size_of::<MSG>());
        assert_eq!(offset_of!(Message, code), offset_of!(MSG, message));
    }

    #[test]
    fn a_partial_mask_never_swallows_a_real_release() {
        for key in [LEFT, RIGHT] {
            for accepted in 0..=3 {
                let mut calls = 0;
                let result = mask(key, |batch| {
                    calls += 1;
                    let keys: Vec<_> = batch
                        .iter()
                        .map(|i| {
                            assert_eq!((i.kind, i.key.scan, i.key.extra), (1, 0, TAG));
                            (i.key.vk, i.key.flags)
                        })
                        .collect();
                    if calls == 1 {
                        assert_eq!(keys, [(0xe8, 0), (0xe8, 2), (key as u16, 3)]);
                        accepted
                    } else {
                        assert_eq!(keys, [(0xe8, 2)]);
                        1
                    }
                });
                assert_eq!(calls, if accepted == 1 { 2 } else { 1 });
                assert_eq!(result, (accepted >= 2, accepted == 3));
            }
        }
        for vk in (0..=255).filter(|&vk| !matches!(vk, LEFT | RIGHT)) {
            assert_eq!(mask(vk, |_| panic!("unexpected key")), (false, false));
        }
    }

    #[test]
    fn account_check_accepts_the_same_user_opened_two_ways() {
        let current = token(unsafe { GetCurrentProcess() }).unwrap();
        let proc = handle(unsafe { OpenProcess(QUERY, 0, std::process::id()) }).unwrap();
        let other = token(proc.as_raw_handle()).unwrap();
        assert!(same_user(&current, &other));
        assert_eq!(full(&current), full(&other));
    }

    #[test]
    fn parent_exit_and_stop_each_end_the_session() {
        use windows::Win32::System::Threading::CreateEventW;
        let new_event = || handle(unsafe { CreateEventW(None, true, false, None).unwrap().0 }).unwrap();
        for parent in [true, false] {
            let mut session = Session { host: 0, parent: new_event(), stop: new_event(), tap: new_event(), claim: new_event(), press: Press::default() };
            assert!(session.live());
            let done = if parent { &session.parent } else { &session.stop };
            assert_ne!(unsafe { SetEvent(done.as_raw_handle()) }, 0);
            assert!(!session.live());
            // Any ordinary key or synthetic press cancels a pending gesture.
            for vk in 0..=255 {
                assert!(session.press.begin(LEFT, false, false, || Some(7)));
                let flags = if matches!(vk, LEFT | RIGHT) { INJECTED } else { 0 };
                assert!(!session.process(&Key { vk, scan: 0, flags, time: 0, extra: 0 }, true));
                assert!(!session.press.finish(LEFT, 7, false));
            }
            assert_eq!(unsafe { WaitForSingleObject(session.tap.as_raw_handle(), 0) }, WAIT_TIMEOUT);
        }
    }
}
