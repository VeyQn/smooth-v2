//! Non-elevated side of the optional Windows key helper. Only a direct
//! Shortcuts action can request UAC. Nothing here is saved to preferences.
use crate::app::App;
use crate::jobs::{Link, Msg};
use crate::views::topic;
use crate::win_events::{event_name, valid_id};
use desktop_bar_platform::keys;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::{Duration, Instant};
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;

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
        Ok(Self { stop: new_event(id, 0, true)?, ready: new_event(id, 1, true)?, tap: new_event(id, 2, false)?, claim: new_event(id, 3, true)? })
    }

    fn stopped(&self) -> bool {
        unsafe { WaitForSingleObject(raw(&self.stop), 0) != WAIT_TIMEOUT }
    }
}

fn launch(host: usize, id: &str, events: &Events) -> Result<OwnedHandle> {
    let (path, lock) = crate::guard::windows_key()?;
    if events.stopped() {
        return Err(ERROR_CANCELLED.to_hresult().into());
    }
    let file = HSTRING::from(path.as_os_str());
    let args = HSTRING::from(format!("{host} {id}"));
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
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
        let result = ShellExecuteExW(&mut exe);
        CoUninitialize();
        result?;
        if exe.hProcess.is_invalid() {
            return Err(E_FAIL.into());
        }
        let process = OwnedHandle::from_raw_handle(exe.hProcess.0);
        let wait = WaitForMultipleObjects(&[raw(&events.stop), raw(&process), raw(&events.ready)], false, 8000);
        drop(lock);
        if wait.0 != WAIT_OBJECT_0.0 + 2 {
            return Err(E_FAIL.into());
        }
        Ok(process)
    }
}

fn monitor(events: Events, host: usize, id: String, generation: u64, link: Link) {
    let post = |notice| link.send(Msg::AdminKey(generation, notice));
    let process = match launch(host, &id, &events) {
        Ok(p) => p,
        Err(e) => {
            let _ = unsafe { SetEvent(raw(&events.stop)) };
            post(if e.code() == ERROR_CANCELLED.to_hresult() { Notice::Cancelled } else { Notice::Failed });
            return;
        }
    };
    post(Notice::Ready);
    let waits = [raw(&events.stop), raw(&process), raw(&events.tap)];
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
}

impl Control {
    fn start(&mut self, host: isize, link: Link) -> Result<()> {
        let id = format!("{:032x}", unsafe { CoCreateGuid()? }.to_u128());
        let events = Events::new(&id)?;
        let stop = events.stop.try_clone()?;
        let claim = events.claim.try_clone()?;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        std::thread::Builder::new().name("windows-key".into()).stack_size(512 * 1024).spawn(move || monitor(events, host as usize, id, generation, link))?;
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
    pub fn set_admin_key(&mut self, on: bool) {
        if on {
            if !allowed(self.st.cfg.general.win_key, self.run.trial, self.run.hands_off, self.screens.len()) || self.admin_key.stop.is_some() {
                return;
            }
            self.st.admin_key = if self.admin_key.start(self.link_host(), self.link.clone()).is_ok() { Status::Waiting } else { Status::Failed };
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
