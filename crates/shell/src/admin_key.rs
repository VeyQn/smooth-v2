//! Non-elevated side of the optional Windows key helper. Only a direct
//! Shortcuts action can request UAC. Nothing here is saved to preferences.
use crate::app::App;
use crate::jobs::{Link, Msg};
use crate::key_task::{self, Setup};
use crate::views::topic;
use crate::win_events::{event_name, lifetime, valid_id, NONCE};
use desktop_bar_platform::keys;
use std::os::windows::{
    fs::OpenOptionsExt,
    io::{AsRawHandle, FromRawHandle, OwnedHandle},
};
use std::path::Path;
use std::time::{Duration, Instant};
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{GetPropW, RemovePropW, SetPropW};

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    #[default]
    Off,
    Waiting,
    Active,
    Failed,
}

#[derive(Clone, Copy, Debug)]
pub enum Notice {
    Ready,
    Tap(Instant),
    Cancelled,
    Failed,
}

struct Events {
    stop: OwnedHandle,
    ready: OwnedHandle,
    tap: OwnedHandle,
    claim: OwnedHandle,
    alive: OwnedHandle,
}

fn raw(h: &OwnedHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}

fn new_event(id: &str, index: usize, manual: bool) -> Result<OwnedHandle> {
    unsafe {
        let event = CreateEventW(None, manual, false, &HSTRING::from(event_name(id, index)))?;
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        let event = OwnedHandle::from_raw_handle(event.0);
        if exists {
            return Err(E_ACCESSDENIED.into());
        }
        Ok(event)
    }
}

impl Events {
    fn new(id: &str) -> Result<Self> {
        if !valid_id(id) {
            return Err(E_INVALIDARG.into());
        }
        let alive = unsafe {
            let mutex = CreateMutexW(None, false, &HSTRING::from(lifetime(id)))?;
            let exists = GetLastError() == ERROR_ALREADY_EXISTS;
            let handle = OwnedHandle::from_raw_handle(mutex.0);
            if exists {
                return Err(E_ACCESSDENIED.into());
            }
            handle
        };
        Ok(Self { stop: new_event(id, 0, true)?, ready: new_event(id, 1, true)?, tap: new_event(id, 2, false)?, claim: new_event(id, 3, true)?, alive })
    }

    fn stopped(&self) -> bool {
        unsafe { WaitForSingleObject(raw(&self.stop), 0) != WAIT_TIMEOUT }
    }
}

fn approve(host: usize, path: &Path, params: &str) -> Result<OwnedHandle> {
    let file = HSTRING::from(path.as_os_str());
    let args = HSTRING::from(params);
    // A portable bar can start from a writable or network folder. Never
    // forward that working directory to the approved process.
    let mut system = [0u16; 512];
    let n = unsafe { GetSystemDirectoryW(Some(&mut system)) } as usize;
    if n == 0 || n >= system.len() {
        return Err(E_FAIL.into());
    }
    let mut exe = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        hwnd: HWND(host as _),
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        lpDirectory: PCWSTR(system.as_ptr()),
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut exe)?;
        if exe.hProcess.is_invalid() {
            return Err(E_FAIL.into());
        }
        Ok(OwnedHandle::from_raw_handle(exe.hProcess.0))
    }
}

// Only two nonzero halves of a fresh GUID are ever published. The task
// has a constant command line. Remove our own properties on every return.
struct Request(usize, [usize; 2]);
impl Request {
    fn publish(host: usize, id: &str) -> Result<Self> {
        if !valid_id(id) || host == 0 {
            return Err(E_INVALIDARG.into());
        }
        let value = u128::from_str_radix(id, 16).map_err(|_| E_INVALIDARG)?;
        let parts = [(value >> 64) as usize, value as usize];
        if parts.contains(&0) {
            return Err(E_INVALIDARG.into());
        }
        let request = Self(host, parts);
        for (key, val) in NONCE.into_iter().zip(parts) {
            unsafe {
                SetPropW(HWND(host as _), &HSTRING::from(key), Some(HANDLE(val as _)))?;
            }
        }
        Ok(request)
    }
}
impl Drop for Request {
    fn drop(&mut self) {
        let window = HWND(self.0 as _);
        for (key, val) in NONCE.into_iter().zip(self.1) {
            let key = HSTRING::from(key);
            unsafe {
                if GetPropW(window, &key).0 as usize == val {
                    let _ = RemovePropW(window, &key);
                }
            }
        }
    }
}

fn in_com<T>(operation: impl FnOnce() -> Result<T>) -> Result<T> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
    }
    let result = operation();
    unsafe {
        CoUninitialize();
    }
    result
}

fn launch(host: usize, id: &str, events: &Events, automatic: bool) -> Result<()> {
    if events.stopped() {
        return Err(ERROR_CANCELLED.to_hresult().into());
    }
    let mut waits = vec![raw(&events.stop), raw(&events.ready)];
    let (_request, _lock, _child) = if automatic {
        let request = Request::publish(host, id)?;
        let file = key_task::request()?;
        (Some(request), file, None)
    } else {
        let (path, lock) = crate::guard::windows_key()?;
        if events.stopped() {
            return Err(ERROR_CANCELLED.to_hresult().into());
        }
        let process = approve(host, &path, &format!("{host} {id}"))?;
        waits.push(raw(&process));
        (None, lock, Some(process))
    };
    let wait = unsafe { WaitForMultipleObjects(&waits, false, 10000) };
    if wait.0 != WAIT_OBJECT_0.0 + 1 {
        return Err(E_FAIL.into());
    }
    Ok(())
}

fn monitor(events: Events, host: usize, id: String, generation: u64, link: Link, automatic: bool) {
    let post = |notice| link.send(Msg::AdminKey(generation, notice));
    if let Err(e) = in_com(|| launch(host, &id, &events, automatic)) {
        let _ = unsafe { SetEvent(raw(&events.stop)) };
        post(if e.code() == ERROR_CANCELLED.to_hresult() { Notice::Cancelled } else { Notice::Failed });
        return;
    }
    post(Notice::Ready);
    let waits = [raw(&events.stop), raw(&events.alive), raw(&events.tap)];
    loop {
        let result = unsafe { WaitForMultipleObjects(&waits, false, INFINITE) };
        if result == WAIT_OBJECT_0 {
            break;
        }
        if result.0 != WAIT_OBJECT_0.0 + 2 {
            let _ = unsafe { SetEvent(raw(&events.stop)) };
            post(Notice::Failed);
            break;
        }
        post(Notice::Tap(Instant::now()));
    }
}

#[derive(Default)]
pub struct Control {
    generation: u64,
    stop: Option<OwnedHandle>,
    enabled: bool,
}

impl Control {
    fn start(&mut self, host: isize, link: Link, automatic: bool) -> Result<()> {
        let id = format!("{:032x}", unsafe { CoCreateGuid()? }.to_u128());
        let events = Events::new(&id)?;
        let stop = events.stop.try_clone()?;
        let claim = events.claim.try_clone()?;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        std::thread::Builder::new().name("windows-key".into()).stack_size(512 * 1024).spawn(move || monitor(events, host as usize, id, generation, link, automatic))?;
        keys::set_win_claim(Some(claim));
        self.stop = Some(stop);
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = unsafe { SetEvent(raw(&stop)) };
            keys::set_win_claim(None);
        }
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.stop();
    }
}

fn allowed(win_key: bool, trial: bool, hands_off: bool, displays: usize) -> bool {
    win_key && !trial && !hands_off && displays != 0
}

fn manage(host: usize, install: bool) -> Result<()> {
    let exe = crate::install::installed_exe().ok_or(E_FAIL)?;
    if !crate::install::same_path(&std::env::current_exe()?, &exe) || !exe.to_str().is_some_and(desktop_bar_platform::clipboard::local_path) {
        return Err(E_ACCESSDENIED.into());
    }
    let _lock = std::fs::File::options().read(true).share_mode(1).open(&exe)?;
    let sid = crate::signin::current_user()?;
    let cmd = if install { "install" } else { "remove" };
    let process = approve(host, &exe, &format!("{} {cmd} {sid}", key_task::ARG))?;
    unsafe {
        let mut code = 1;
        if WaitForSingleObject(raw(&process), 30000) != WAIT_OBJECT_0 {
            return Err(E_FAIL.into());
        }
        GetExitCodeProcess(raw(&process), &mut code)?;
        if code != 0 {
            return Err(E_FAIL.into());
        }
    }
    Ok(())
}

/// Removing Desktop Bar also offers to withdraw any persistent approval.
/// Leave the installation intact if the user cancels the Windows prompt.
pub fn uninstall() -> Result<()> {
    if key_task::elevated() {
        return key_task::manage(&["remove".into(), crate::signin::current_user()?]);
    }
    manage(0, false)
}

fn outcome(old: Setup, action: Option<bool>, result: Result<Setup>) -> (Setup, bool) {
    match result {
        Ok(now) => (now, now == Setup::Installed && action != Some(false)),
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => (old, old.automatic() && action == Some(false)),
        Err(_) if action == Some(false) && old.automatic() => (Setup::RemovalFailed, true),
        Err(_) if action.is_none() => (Setup::Off, false),
        Err(_) => (Setup::Failed, false),
    }
}

fn transition(status: Status, notice: Notice, current: bool, now: Instant) -> (Status, bool) {
    if !current {
        return (status, false);
    }
    match notice {
        Notice::Ready if status == Status::Waiting => (Status::Active, false),
        Notice::Tap(at) if status == Status::Active && now.saturating_duration_since(at) < Duration::from_millis(500) => (status, true),
        Notice::Cancelled => (Status::Off, false),
        Notice::Failed => (Status::Failed, false),
        _ => (status, false),
    }
}

impl App {
    pub fn sync_admin_key(&mut self) {
        let on = allowed(self.st.cfg.general.win_key, self.run.trial, self.run.hands_off, self.screens.len());
        let enabled = std::mem::replace(&mut self.admin_key.enabled, on);
        if !on {
            self.set_admin_key(false);
        } else if !enabled && self.st.key_setup.automatic() {
            self.set_admin_key(true);
        }
    }

    // None is a read-only probe. It can never trigger a Windows prompt.
    pub fn change_key_setup(&mut self, action: Option<bool>) {
        let old = self.st.key_setup;
        if old.busy() || self.run.trial || self.run.hands_off || (action == Some(true) && !self.st.cfg.general.win_key) || (action.is_some() && matches!(old, Setup::Elevated | Setup::Portable)) {
            return;
        }
        if action == Some(false) {
            self.set_admin_key(false);
        }
        let host = self.link_host() as usize;
        let link = self.link.clone();
        self.st.key_setup = if action.is_none() { Setup::Checking } else { Setup::Changing };
        if std::thread::Builder::new()
            .name("windows-key-setup".into())
            .spawn(move || {
                let result = in_com(|| {
                    if let Some(on) = action {
                        manage(host, on)?;
                    }
                    Ok(key_task::probe())
                });
                let (setup, start) = outcome(old, action, result);
                link.send(Msg::AdminSetup(setup, start));
            })
            .is_err()
        {
            self.st.key_setup = old;
        }
        self.dirty |= topic::VIEW;
    }

    pub fn key_setup_done(&mut self, setup: Setup, start: bool) {
        if !self.st.key_setup.busy() {
            return;
        }
        self.st.key_setup = setup;
        if start && setup.automatic() && self.admin_key.stop.is_none() {
            self.set_admin_key(true);
        }
        self.dirty |= topic::VIEW;
    }

    pub fn set_admin_key(&mut self, on: bool) {
        if on {
            if !allowed(self.st.cfg.general.win_key, self.run.trial, self.run.hands_off, self.screens.len()) || self.admin_key.stop.is_some() {
                return;
            }
            if self.st.key_setup.busy() || self.st.key_setup == Setup::Elevated {
                return;
            }
            self.st.admin_key = if self.admin_key.start(self.link_host(), self.link.clone(), self.st.key_setup.automatic()).is_ok() { Status::Waiting } else { Status::Failed };
        } else {
            if self.st.admin_key == Status::Off {
                return;
            }
            self.admin_key.stop();
            self.st.admin_key = Status::Off;
        }
        self.dirty |= topic::VIEW;
    }

    pub fn admin_key_notice(&mut self, id: u64, notice: Notice) {
        let current = self.admin_key.stop.is_some() && id == self.admin_key.generation;
        let (next, open) = transition(self.st.admin_key, notice, current, Instant::now());
        if next != self.st.admin_key {
            if matches!(next, Status::Off | Status::Failed) {
                self.admin_key.stop();
            }
            self.st.admin_key = next;
            self.dirty |= topic::VIEW;
        }
        if open && allowed(self.st.cfg.general.win_key, self.run.trial, self.run.hands_off, self.screens.len()) {
            self.key(keys::Key::Win);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_and_session_approval_remain_independent() {
        use Setup::*;
        let cancel = || Err(ERROR_CANCELLED.to_hresult().into());
        assert_eq!(outcome(Off, None, Ok(Off)), (Off, false));
        assert_eq!(outcome(Off, None, Ok(Installed)), (Installed, true));
        assert_eq!(outcome(Off, Some(true), Ok(Installed)), (Installed, true));
        assert_eq!(outcome(Off, Some(true), cancel()), (Off, false));
        assert_eq!(outcome(Installed, Some(false), cancel()), (Installed, true));
        assert_eq!(outcome(Installed, Some(false), Ok(Off)), (Off, false));
        assert_eq!(outcome(Off, Some(true), Err(E_FAIL.into())), (Failed, false));
        for mode in [Off, Checking, Changing, Repair, Failed, Portable, Elevated] {
            assert!(!mode.automatic());
        }
    }

    #[test]
    fn held_helper_mutex_detects_release_and_does_not_block_keyboard_events() -> Result<()> {
        let id = format!("{:032x}", unsafe { CoCreateGuid()? }.to_u128());
        let events = Events::new(&id)?;
        let other = events.alive.try_clone()?;
        let (tx, rx) = std::sync::mpsc::channel();
        let (done, finish) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || unsafe {
            assert_eq!(WaitForSingleObject(raw(&other), 0), WAIT_OBJECT_0);
            tx.send(()).unwrap();
            finish.recv().unwrap();
            ReleaseMutex(raw(&other)).unwrap();
        });
        rx.recv().unwrap();
        unsafe {
            let waits = [raw(&events.stop), raw(&events.alive), raw(&events.tap)];
            assert_eq!(WaitForMultipleObjects(&waits, false, 0), WAIT_TIMEOUT);
            SetEvent(raw(&events.tap))?;
            assert_eq!(WaitForMultipleObjects(&waits, false, 0).0, WAIT_OBJECT_0.0 + 2);
            done.send(()).unwrap();
            t.join().unwrap();
            assert_eq!(WaitForMultipleObjects(&waits, false, 0).0, WAIT_OBJECT_0.0 + 1);
            ReleaseMutex(raw(&events.alive))?;
        }
        Ok(())
    }

    #[test]
    fn no_assistance_in_trials_or_when_windows_owns_its_shortcuts() {
        for win in [false, true] {
            for trial in [false, true] {
                for hands_off in [false, true] {
                    for screens in 0..=2 {
                        assert_eq!(allowed(win, trial, hands_off, screens), win && !trial && !hands_off && screens > 0);
                    }
                }
            }
        }
    }

    #[test]
    fn approval_is_per_session_and_old_messages_cannot_open_start() {
        use Status::*;
        let now = Instant::now();
        let key = Notice::Tap(now);
        for state in [Off, Waiting, Active, Failed] {
            for notice in [Notice::Ready, key, Notice::Failed, Notice::Cancelled] {
                assert_eq!(transition(state, notice, false, now), (state, false));
            }
            assert_eq!(transition(state, key, true, now), (state, state == Active));
            assert!(!transition(state, key, true, now + Duration::from_millis(500)).1);
        }
        assert_eq!(transition(Waiting, Notice::Ready, true, now), (Active, false));
        assert_eq!(transition(Waiting, Notice::Cancelled, true, now), (Off, false));
        assert_eq!(transition(Waiting, Notice::Failed, true, now), (Failed, false));
        assert_eq!(transition(Active, Notice::Failed, true, now), (Failed, false));
    }

    #[test]
    fn isolated_sessions_cannot_reuse_or_replay_events() -> Result<()> {
        let id = format!("{:032x}", unsafe { CoCreateGuid()? }.to_u128());
        assert!(valid_id(&id));
        assert!(Events::new("invalid").is_err());
        let events = Events::new(&id)?;
        assert!(Events::new(&id).is_err());
        let other = Events::new(&format!("{:032x}", unsafe { CoCreateGuid()? }.to_u128()))?;
        let signal = |handle: &OwnedHandle| unsafe { SetEvent(raw(handle)) };
        let ready = |handle: &OwnedHandle| unsafe { WaitForSingleObject(raw(handle), 0) == WAIT_OBJECT_0 };
        assert!(!events.stopped());
        assert!(!ready(&events.claim));
        assert!(!ready(&events.ready));
        for e in [&events.claim, &events.ready] {
            signal(e)?;
            assert!(ready(e) && ready(e));
        }
        assert!(!ready(&events.tap));
        signal(&events.tap)?;
        assert!(ready(&events.tap));
        assert!(!ready(&events.tap));
        assert!(!ready(&other.tap) && !ready(&other.claim) && !ready(&other.ready));
        signal(&events.stop)?;
        assert!(events.stopped());
        assert!(!other.stopped());
        Ok(())
    }

    #[test]
    fn session_events_have_distinct_local_names() {
        let good = "0123456789abcdef0123456789abcdef";
        assert!(valid_id(good));
        for id in ["", "123", &good[1..], &format!("a{good}"), &format!("{}\\", &good[1..])] {
            assert!(!valid_id(id));
        }
        let names: std::collections::HashSet<_> = (0..crate::win_events::EVENTS.len()).map(|i| event_name(good, i)).collect();
        assert_eq!(names.len(), 4);
        assert!(names.iter().all(|n| n.starts_with("Local\\")));
    }
}
