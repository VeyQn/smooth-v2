//! The buttons that programs put under their previews on the taskbar, like the microphone in a call.
//!
//! `ITaskbarList3` sends them to the window that `TaskbandHWND` of the first taskbar names. Ours keeps
//! a copy and passes everything on to Explorer, so they are there too when its taskbar comes back.
use crate::image::{self, Pixels};
use crate::util::{hwnd, text};
use crate::Post;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::sync::Arc;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Button {
    pub id: u32,
    pub tip: String,
    pub image: Option<Arc<Pixels>>,
    pub disabled: bool,
    /// Only shows something.
    pub inert: bool,
    pub hidden: bool,
    /// The preview goes away when it is pressed.
    pub dismiss: bool,
}
/// All buttons of a window, whenever one of them changed.
pub type Changed = (isize, Vec<Button>);

pub(crate) const NAME: PCWSTR = w!("TaskbandHWND");
const ADD: u32 = WM_USER + 76;
const UPDATE: u32 = WM_USER + 77;
const IMAGES: u32 = WM_USER + 78;
const TIP: u32 = WM_USER + 80;
const OVERLAY_TEXT: u32 = WM_USER + 85;
/// As many as Windows allows.
const MOST: usize = 7;
/// One button on its way: mask, id, picture number, icon, tip, flags.
const WIRE: usize = 16 + 260 * 2 + 4;

windows::core::link!("shlwapi.dll" "system" fn SHAllocShared(data: *const c_void, size: u32, pid: u32) -> *mut c_void);
windows::core::link!("shlwapi.dll" "system" fn SHLockShared(h: *mut c_void, pid: u32) -> *mut c_void);
windows::core::link!("shlwapi.dll" "system" fn SHUnlockShared(p: *mut c_void) -> BOOL);
windows::core::link!("shlwapi.dll" "system" fn SHFreeShared(h: *mut c_void, pid: u32) -> BOOL);

#[derive(Default)]
struct Bar {
    images: Vec<Option<Arc<Pixels>>>,
    /// With the number of the picture, if it is one of those above.
    buttons: Vec<(Button, Option<usize>)>,
}
struct Host {
    bars: HashMap<isize, Bar>,
    post: Post<Changed>,
}
thread_local!(static HOST: RefCell<Option<Host>> = const { RefCell::new(None) });
/// Explorer's own list of tasks.
static REAL: AtomicIsize = AtomicIsize::new(0);

struct Change {
    mask: THUMBBUTTONMASK,
    id: u32,
    picture: usize,
    icon: isize,
    tip: String,
    flags: THUMBBUTTONFLAGS,
}

fn parse(b: &[u8]) -> Option<Vec<Change>> {
    let n = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
    let list = b.get(4..4 + n.min(MOST) * WIRE)?;
    let one = |b: &[u8; WIRE]| {
        let at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let tip: Vec<u16> = b[16..WIRE - 4].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        Change { mask: THUMBBUTTONMASK(at(0) as i32), id: at(4), picture: at(8) as usize, icon: at(12) as i32 as isize, tip: text(&tip), flags: THUMBBUTTONFLAGS(at(WIRE - 4) as i32) }
    };
    Some(list.as_chunks::<WIRE>().0.iter().map(one).collect())
}

impl Bar {
    fn change(&mut self, all: Vec<Change>, add: bool, icon: impl Fn(isize) -> Option<Pixels>) {
        // Told again after a restart, or changed before we were there to see them added.
        let add = add || self.buttons.is_empty();
        if add {
            self.buttons.clear();
        }
        for c in all {
            let at = match self.buttons.iter().position(|b| b.0.id == c.id) {
                Some(at) => at,
                None if add => {
                    self.buttons.push((Button { id: c.id, ..Default::default() }, None));
                    self.buttons.len() - 1
                }
                None => continue,
            };
            let (b, picture) = &mut self.buttons[at];
            if c.mask.contains(THB_BITMAP) {
                *picture = Some(c.picture);
            }
            if c.mask.contains(THB_ICON) {
                (b.image, *picture) = (icon(c.icon).map(Arc::new), None);
            }
            if c.mask.contains(THB_TOOLTIP) {
                b.tip = c.tip;
            }
            if c.mask.contains(THB_FLAGS) {
                b.disabled = c.flags.contains(THBF_DISABLED);
                b.inert = c.flags.contains(THBF_NONINTERACTIVE);
                b.hidden = c.flags.contains(THBF_HIDDEN);
                b.dismiss = c.flags.contains(THBF_DISMISSONCLICK);
            }
        }
        self.pictures();
    }
    fn pictures(&mut self) {
        for (b, picture) in &mut self.buttons {
            if let Some(n) = picture {
                b.image = self.images.get(*n).cloned().flatten();
            }
        }
    }
    fn all(&self) -> Vec<Button> {
        self.buttons.iter().map(|b| b.0.clone()).collect()
    }
}

/// The pictures of an image list, as `ImageList_Write` puts them down.
fn pictures(b: &[u8]) -> Vec<Option<Arc<Pixels>>> {
    unsafe {
        let Some(list) = SHCreateMemStream(Some(b)).map(|s| ImageList_Read(&s)).filter(|l| !l.is_invalid()) else { return vec![] };
        let one = |i| {
            let icon = ImageList_GetIcon(list, i, ILD_NORMAL);
            let p = image::from_hicon(icon);
            let _ = DestroyIcon(icon);
            p.map(Arc::new)
        };
        let out = (0..ImageList_GetImageCount(list).min(64)).map(one).collect();
        let _ = ImageList_Destroy(Some(list));
        out
    }
}

/// What a program shared with us. It frees that itself once it has its answer.
fn shared(h: isize) -> Option<Vec<u8>> {
    const HEAD: usize = 16;
    const MARK: u32 = 0xBAFF_1AFF;
    unsafe {
        let pid = GetCurrentProcessId();
        let p = SHLockShared(h as _, pid) as *const u8;
        if p.is_null() {
            return None;
        }
        let mut m = MEMORY_BASIC_INFORMATION::default();
        let known = VirtualQuery(Some(p as _), &mut m, size_of::<MEMORY_BASIC_INFORMATION>()) != 0 && m.State == MEM_COMMIT;
        let offset = p as usize - m.BaseAddress as usize;
        let out = (known && offset >= HEAD).then(|| std::ptr::read_unaligned(p.sub(HEAD) as *const [u32; 3])).and_then(|[size, mark, _sender]| {
            let fits = size as usize <= m.RegionSize - offset;
            (mark == MARK && fits).then(|| std::slice::from_raw_parts(p, size as usize).to_vec())
        });
        let _ = SHUnlockShared(p as _);
        out
    }
}

fn forward(m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let real = REAL.load(Relaxed);
    let mut out = 0usize;
    if real != 0 {
        unsafe { SendMessageTimeoutW(hwnd(real), m, w, l, SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG, 1500, Some(&mut out)) };
    }
    LRESULT(out as isize)
}
/// Explorer can only read what is shared with Explorer.
fn forward_shared(m: u32, w: WPARAM, b: &[u8]) -> LRESULT {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd(REAL.load(Relaxed)), Some(&mut pid));
        if pid == 0 {
            return LRESULT(0);
        }
        let h = SHAllocShared(b.as_ptr() as _, b.len() as u32, pid);
        if h.is_null() {
            return LRESULT(0);
        }
        let out = forward(m, w, LPARAM(h as isize));
        let _ = SHFreeShared(h, pid);
        out
    }
}

/// Keep a copy. `false` when it is nothing we could read.
fn keep(m: u32, window: isize, b: &[u8]) -> bool {
    let news = HOST.with_borrow_mut(|host| {
        let host = host.as_mut()?;
        let list = if m == IMAGES { None } else { Some(parse(b)?) };
        let bar = host.bars.entry(window).or_default();
        let was = bar.all();
        match list {
            Some(list) => bar.change(list, m == ADD, |i| image::from_hicon(HICON(i as _))),
            None => {
                bar.images = pictures(b.get(4..)?);
                bar.pictures();
            }
        }
        let now = bar.all();
        Some((now != was).then(|| (host.post.clone(), now)))
    });
    // Outside the borrow: whoever is told may do anything.
    match news {
        Some(Some((post, now))) => {
            post((window, now));
            true
        }
        Some(None) => true,
        None => false,
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        ADD | UPDATE | IMAGES | TIP | OVERLAY_TEXT => {
            let Some(b) = shared(l.0) else { return forward(m, w, l) };
            let kept = matches!(m, ADD | UPDATE | IMAGES) && keep(m, w.0 as isize, &b);
            let out = forward_shared(m, w, &b);
            // Explorer refuses buttons it already has, but here they are.
            if kept {
                LRESULT(0)
            } else {
                out
            }
        }
        _ if m >= WM_USER || m == WM_COPYDATA => forward(m, w, l),
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

/// The window for `TaskbandHWND`, on the thread and inside the window of our own taskbar.
pub(crate) unsafe fn window(parent: HWND, post: Post<Changed>) -> Option<HWND> {
    unsafe {
        let hi = GetModuleHandleW(None).ok()?;
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: w!("MSTaskSwWClass"), ..Default::default() };
        RegisterClassW(&wc);
        let h = CreateWindowExW(Default::default(), w!("MSTaskSwWClass"), None, WS_CHILD, 0, 0, 0, 0, Some(parent), None, Some(hi.into()), None).ok()?;
        HOST.set(Some(Host { bars: HashMap::new(), post }));
        SetPropW(parent, NAME, Some(HANDLE(h.0))).ok()?;
        Some(h)
    }
}
/// Where everything goes on to: Explorer's list of tasks, a new one after each start of Explorer.
pub(crate) fn lead(real: isize) {
    REAL.store(real, Relaxed);
}
/// Forget windows that are gone.
pub(crate) fn tidy() {
    HOST.with_borrow_mut(|host| {
        if let Some(host) = host {
            host.bars.retain(|h, _| unsafe { IsWindow(Some(hwnd(*h))).as_bool() });
        }
    });
}
pub(crate) fn finish() {
    HOST.set(None);
    REAL.store(0, Relaxed);
}

/// Programs add their buttons when told that the taskbar has one for their window.
pub(crate) fn ask() {
    unsafe extern "system" fn each(h: HWND, m: LPARAM) -> BOOL {
        unsafe {
            let tool = GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if IsWindowVisible(h).as_bool() && !tool && GetWindow(h, GW_OWNER).is_err() && pid != GetCurrentProcessId() {
                let _ = PostMessageW(Some(h), m.0 as u32, WPARAM(0), LPARAM(0));
            }
            true.into()
        }
    }
    unsafe {
        let m = RegisterWindowMessageW(w!("TaskbarButtonCreated"));
        let _ = EnumWindows(Some(each), LPARAM(m as isize));
    }
}

/// Press a button, the way the taskbar does.
pub fn click(window: isize, button: u32) {
    let w = (THBN_CLICKED as usize) << 16 | (button & 0xffff) as usize;
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd(window), Some(&mut pid));
        // It may want to come to the front for it.
        let _ = AllowSetForegroundWindow(pid);
        let _ = PostMessageW(Some(hwnd(window)), WM_COMMAND, WPARAM(w), LPARAM(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::id;
    use std::process::Command;
    use std::sync::mpsc::{channel, Sender};
    use std::time::Duration;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::StationsAndDesktops::*;

    fn change(id: u32, tip: &str, picture: usize, mask: THUMBBUTTONMASK, flags: THUMBBUTTONFLAGS) -> Change {
        Change { mask, id, picture, icon: 0, tip: tip.into(), flags }
    }
    fn dot(v: u8) -> Option<Arc<Pixels>> {
        Some(Arc::new(Pixels { w: 1, h: 1, bgra: vec![v; 4] }))
    }

    #[test]
    fn updates_change_only_what_they_name() {
        let mut b = Bar { images: vec![dot(1), dot(2)], ..Default::default() };
        let all = THB_BITMAP | THB_TOOLTIP | THB_FLAGS;
        b.change(vec![change(5, "Mute", 0, all, THBF_ENABLED), change(6, "Leave", 1, all, THBF_DISABLED)], true, |_| None);
        assert_eq!(b.all()[0], Button { id: 5, tip: "Mute".into(), image: dot(1), ..Default::default() });
        assert!(b.all()[1].disabled);
        b.change(vec![change(5, "", 1, THB_BITMAP, THBF_HIDDEN), change(9, "New", 0, all, THBF_ENABLED)], false, |_| None);
        assert_eq!(b.all().len(), 2, "only adding adds");
        assert_eq!(b.all()[0], Button { id: 5, tip: "Mute".into(), image: dot(2), ..Default::default() });
        // New pictures for the same buttons.
        b.images = vec![dot(3), dot(4)];
        b.pictures();
        assert_eq!(b.all()[0].image, dot(4));
        // Added again after a restart: not twice.
        b.change(vec![change(5, "Mute", 7, all, THBF_NONINTERACTIVE)], true, |_| None);
        assert_eq!(b.all(), [Button { id: 5, tip: "Mute".into(), inert: true, ..Default::default() }]);
    }

    #[test]
    fn broken_messages_are_refused() {
        assert!(parse(&[1, 0, 0]).is_none());
        assert!(parse(&[2, 0, 0, 0, 1, 2, 3]).is_none());
        assert!(parse(&[0; 4]).unwrap().is_empty());
        let mut b = vec![0xffu8; 4 + MOST * WIRE];
        assert_eq!(parse(&b).unwrap().len(), MOST);
        b.pop();
        assert!(parse(&b).is_none());
        assert!(pictures(&[1, 2, 3]).is_empty());
    }

    thread_local!(static SEEN: RefCell<Option<Sender<(u32, usize)>>> = const { RefCell::new(None) });
    unsafe extern "system" fn explorer(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if m > WM_USER {
            let n = shared(l.0).map_or(0, |b| b.len());
            SEEN.with_borrow(|s| s.as_ref().map(|s| s.send((m, n))));
            return LRESULT(E_FAIL.0 as isize);
        }
        unsafe { DefWindowProcW(h, m, w, l) }
    }

    /// Names the desktop for the process that plays the program with the buttons.
    const DESK: &str = "DESKTOP_BAR_TEST_THUMB_DESK";
    const WINDOW: &str = "window=";

    /// The other half of the test below, in a process of its own. Alone it does nothing.
    #[test]
    fn a_program_sends_its_buttons() {
        let Ok(name) = std::env::var(DESK) else { return };
        let app = std::thread::spawn(move || unsafe {
            SetThreadDesktop(OpenDesktopW(&HSTRING::from(name), Default::default(), false, GENERIC_ALL.0).unwrap()).unwrap();
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
            let w = CreateWindowExW(Default::default(), w!("Static"), None, WS_OVERLAPPEDWINDOW, 0, 0, 9, 9, None, None, None, None).unwrap();
            let t: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).unwrap();
            t.HrInit().unwrap();
            let list = ImageList_Create(16, 16, ILC_COLOR32, 1, 1);
            ImageList_ReplaceIcon(list, -1, LoadIconW(None, IDI_WARNING).unwrap());
            t.ThumbBarSetImageList(w, list).unwrap();
            let tip = |s: &str| {
                let mut b = [0u16; 260];
                s.encode_utf16().enumerate().for_each(|(i, c)| b[i] = c);
                b
            };
            let mut mute = THUMBBUTTON { dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS, iId: 40, hIcon: LoadIconW(None, IDI_ERROR).unwrap(), szTip: tip("Mute"), ..Default::default() };
            let leave = THUMBBUTTON { dwMask: THB_BITMAP | THB_TOOLTIP | THB_FLAGS, iId: 41, szTip: tip("Leave"), dwFlags: THBF_DISABLED, ..Default::default() };
            t.ThumbBarAddButtons(w, &[mute, leave]).unwrap();
            (mute.dwMask, mute.dwFlags) = (THB_FLAGS, THBF_HIDDEN);
            t.ThumbBarUpdateButtons(w, &[mute]).unwrap();
            println!("\n{WINDOW}{}", id(w));
        });
        app.join().unwrap();
    }

    /// The real `ITaskbarList3` of this Windows, on a desktop of its own so that nothing else is touched.
    /// The buttons come from another process, as they always do outside of tests.
    #[test]
    fn buttons_arrive_from_windows_itself_and_go_on() {
        unsafe {
            let name = format!("desktop-bar-test-{}", GetCurrentProcessId());
            let Ok(desk) = CreateDesktopW(&HSTRING::from(&name), None, None, Default::default(), GENERIC_ALL.0, None) else { return };
            let d = desk.0 as usize;
            let (ready, wait) = channel();
            let (post, news) = channel::<Changed>();
            let (seen, passed) = channel();
            std::thread::spawn(move || {
                SetThreadDesktop(HDESK(d as _)).unwrap();
                let hi = GetModuleHandleW(None).unwrap();
                RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(DefWindowProcW_), hInstance: hi.into(), lpszClassName: w!("Shell_TrayWnd"), ..Default::default() });
                RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(explorer), hInstance: hi.into(), lpszClassName: w!("TestTasks"), ..Default::default() });
                let new = |class| CreateWindowExW(Default::default(), class, None, WS_POPUP, 0, 0, 0, 0, None, None, Some(hi.into()), None).unwrap();
                let bar = new(w!("Shell_TrayWnd"));
                SEEN.set(Some(seen));
                window(bar, Arc::new(move |c| drop(post.send(c)))).unwrap();
                lead(id(new(w!("TestTasks"))));
                ready.send(()).unwrap();
                let mut m = MSG::default();
                while GetMessageW(&mut m, None, 0, 0).as_bool() {
                    DispatchMessageW(&m);
                }
            });
            wait.recv().unwrap();
            let out =
                Command::new(std::env::current_exe().unwrap()).args(["--exact", "thumbbar::tests::a_program_sends_its_buttons", "--nocapture", "--test-threads=1"]).env(DESK, &name).output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{said}\n{}", String::from_utf8_lossy(&out.stderr));
            let w: isize = said.lines().find_map(|l| l.strip_prefix(WINDOW)).expect("the window of the program").trim().parse().unwrap();
            let next = || news.recv_timeout(Duration::from_secs(5)).expect("buttons from another process");
            let (from, first) = next();
            assert_eq!(from, w);
            assert_eq!(first.iter().map(|b| (b.id, b.tip.as_str(), b.disabled, b.hidden)).collect::<Vec<_>>(), [(40, "Mute", false, false), (41, "Leave", true, false)]);
            for b in &first {
                let p = b.image.as_ref().expect("a picture");
                assert!(p.w >= 16 && p.bgra.iter().any(|v| *v != 0));
            }
            let (_, then) = next();
            assert!(then[0].hidden && then[0].tip == "Mute" && then[0].image == first[0].image);
            // Explorer got all of it, shared with Explorer.
            let on: Vec<_> = passed.try_iter().collect();
            assert_eq!(on.iter().map(|m| m.0).collect::<Vec<_>>(), [IMAGES, ADD, UPDATE]);
            assert_eq!((on[1].1, on[2].1), (4 + 2 * WIRE, 4 + WIRE));
        }
    }
    #[allow(non_snake_case)]
    unsafe extern "system" fn DefWindowProcW_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(h, m, w, l) }
    }
}
