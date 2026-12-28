//! Opt-in Windows key support for installed copies. Only the explicit
//! setup/remove entry point runs elevated. The normal bar can read and
//! request one fixed action, never supply the program, arguments or folder.
mod protected;
use crate::{guard, signin, win_events::WITH_BAR};
use std::path::PathBuf;
use windows::core::{Interface, Result, BSTR, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::VARIANT;

pub const ARG: &str = "--windows-key-setup";
const DESCRIPTION: &str = "Handles a Windows key tap in administrator apps only while Desktop Bar requests it.";
const SOURCE: &str = "Desktop Bar Windows Key v1/";
const FLAGS: i32 = TASK_DONT_ADD_PRINCIPAL_ACE.0;
const TIMEOUT: &str = "PT0S";

fn ensure(ok: bool) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(E_ACCESSDENIED.into())
    }
}

pub fn elevated() -> bool {
    unsafe {
        let mut t = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t).is_err() {
            return false;
        }
        let mut kind = TOKEN_ELEVATION_TYPE::default();
        let ok = GetTokenInformation(t, TokenElevationType, Some((&raw mut kind).cast()), size_of_val(&kind) as u32, &mut 0).is_ok();
        let _ = CloseHandle(t);
        ok && kind == TokenElevationTypeFull
    }
}

fn installed() -> bool {
    std::env::var_os("DESKTOP_BAR_HOME").is_none()
        && std::env::var_os("DESKTOP_BAR_TEST").is_none()
        && crate::install::installed_exe().zip(std::env::current_exe().ok()).is_some_and(|(path, exe)| crate::install::same_path(&path, &exe))
}

fn source_hash(s: &str) -> Result<&str> {
    s.strip_prefix(SOURCE).filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())).ok_or(E_ACCESSDENIED.into())
}

// COM string getters take an empty out parameter. Reusing an occupied
// BSTR would leak the previous allocation each time the task is checked.
fn read_text(get: impl FnOnce(*mut BSTR) -> Result<()>) -> Result<BSTR> {
    let mut text = BSTR::new();
    get(&mut text)?;
    Ok(text)
}

struct Task {
    service: ITaskService,
    root: ITaskFolder,
    dir: PathBuf,
    sid: String,
    name: BSTR,
}

impl Task {
    fn connect(sid: String) -> Result<Self> {
        let dir = protected::directory(&sid)?;
        let name = BSTR::from(format!("Desktop Bar - Windows Key - {sid}").as_str());
        unsafe {
            let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            let none = VARIANT::default();
            service.Connect(&none, &none, &none, &none)?;
            let root = service.GetFolder(&BSTR::from("\\"))?;
            Ok(Self { service, root, dir, sid, name })
        }
    }

    fn find(&self) -> Result<Option<IRegisteredTask>> {
        unsafe {
            match self.root.GetTask(&self.name) {
                Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(None),
                result => result.map(Some),
            }
        }
    }

    fn definition(&self, hash: &str) -> Result<ITaskDefinition> {
        let user = BSTR::from(self.sid.as_str());
        unsafe {
            let d = self.service.NewTask(0)?;
            let info = d.RegistrationInfo()?;
            info.SetDescription(&BSTR::from(DESCRIPTION))?;
            info.SetSource(&BSTR::from(format!("{SOURCE}{hash}").as_str()))?;
            let principal = d.Principal()?;
            principal.SetUserId(&user)?;
            principal.SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)?;
            principal.SetRunLevel(TASK_RUNLEVEL_HIGHEST)?;
            // No triggers, saved passwords, supplied parameters or background schedule.
            let settings = d.Settings()?;
            settings.SetHidden(VARIANT_FALSE)?;
            settings.SetAllowDemandStart(VARIANT_TRUE)?;
            settings.SetMultipleInstances(TASK_INSTANCES_IGNORE_NEW)?;
            settings.SetDisallowStartIfOnBatteries(VARIANT_FALSE)?;
            settings.SetStopIfGoingOnBatteries(VARIANT_FALSE)?;
            settings.SetExecutionTimeLimit(&BSTR::from(TIMEOUT))?;
            settings.SetPriority(5)?;
            let action: IExecAction = d.Actions()?.Create(TASK_ACTION_EXEC)?.cast()?;
            action.SetPath(&BSTR::from(self.dir.join(protected::FILE).to_str().ok_or(E_INVALIDARG)?))?;
            action.SetArguments(&BSTR::from(WITH_BAR))?;
            action.SetWorkingDirectory(&BSTR::from(self.dir.to_str().ok_or(E_INVALIDARG)?))?;
            Ok(d)
        }
    }

    /// Read the SID from the serialized principal. On some systems the
    /// UserId accessor resolves to just a local account name.
    fn inspect(&self, d: &ITaskDefinition) -> Result<String> {
        unsafe {
            let info = d.RegistrationInfo()?;
            ensure(read_text(|out| info.Description(out))? == DESCRIPTION)?;
            let hash = source_hash(&read_text(|out| info.Source(out))?.to_string())?.to_owned();
            let mut level = TASK_RUNLEVEL_TYPE::default();
            let mut login = TASK_LOGON_TYPE::default();
            let principal = d.Principal()?;
            principal.RunLevel(&mut level)?;
            principal.LogonType(&mut login)?;
            ensure(level == TASK_RUNLEVEL_HIGHEST && login == TASK_LOGON_INTERACTIVE_TOKEN)?;
            let xml = read_text(|out| d.XmlText(out))?.to_string();
            ensure(xml.contains(&format!("<UserId>{}</UserId>", self.sid)))?;
            let mut count = 0;
            d.Triggers()?.Count(&mut count)?;
            ensure(count == 0)?;
            let actions = d.Actions()?;
            actions.Count(&mut count)?;
            ensure(count == 1)?;
            let act: IExecAction = actions.get_Item(1)?.cast()?;
            ensure(read_text(|out| act.Arguments(out))? == WITH_BAR)?;
            ensure(read_text(|out| act.Path(out))? == self.dir.join(protected::FILE).to_str().ok_or(E_INVALIDARG)?)?;
            ensure(read_text(|out| act.WorkingDirectory(out))? == self.dir.to_str().ok_or(E_INVALIDARG)?)?;
            let settings = d.Settings()?;
            let mut flag = VARIANT_FALSE;
            settings.Hidden(&mut flag)?;
            ensure(!flag.as_bool())?;
            settings.AllowDemandStart(&mut flag)?;
            ensure(flag.as_bool())?;
            Ok(hash)
        }
    }

    fn verify(&self, t: &IRegisteredTask) -> Result<std::fs::File> {
        unsafe {
            let hash = self.inspect(&t.Definition()?)?;
            ensure(t.Enabled()?.as_bool())?;
            protected::verify(&self.dir, &hash)
        }
    }

    fn install(&self) -> Result<()> {
        // Older compatible helpers survive normal bar updates. Nothing
        // downloaded by the updater can replace the approved executable.
        let (flag, hash) = match self.find()? {
            None => (TASK_CREATE, guard::digest(guard::key_image())?),
            Some(t) => {
                let hash = self.inspect(&unsafe { t.Definition()? })?;
                if self.verify(&t).is_ok() {
                    return Ok(());
                }
                let hash = if self.dir.join(protected::FILE).try_exists()? {
                    protected::verify(&self.dir, &hash)?;
                    hash
                } else {
                    guard::digest(guard::key_image())?
                };
                (TASK_UPDATE, hash)
            }
        };
        let d = self.definition(&hash)?;
        self.inspect(&d)?;
        let created = protected::install(&self.dir, &self.sid, &hash)?;
        // Permit this account read/execute only. Do not grant the principal
        // a second, writable ACE. Only Administrators and SYSTEM can edit.
        let acl = format!("O:BAG:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FRFX;;;{})", self.sid);
        let t = unsafe {
            self.root.RegisterTaskDefinition(&self.name, &d, flag.0 | FLAGS, &VARIANT::from(self.sid.as_str()), &VARIANT::default(), TASK_LOGON_INTERACTIVE_TOKEN, &VARIANT::from(acl.as_str()))
        };
        match t {
            Ok(t) => {
                self.verify(&t)?;
                Ok(())
            }
            Err(e) => {
                if created {
                    let _ = protected::remove(&self.dir, &hash);
                }
                Err(e)
            }
        }
    }

    fn remove(&self) -> Result<()> {
        let task = self.find()?;
        let hash = match &task {
            Some(t) => self.inspect(&unsafe { t.Definition()? })?,
            None => guard::digest(guard::key_image())?,
        };
        let present = self.dir.join(protected::FILE).try_exists()?;
        if present {
            protected::verify(&self.dir, &hash)?;
        }
        if let Some(task) = task {
            // Our normal stop event is sent before requesting removal.
            // Don't terminate the host or unrelated scheduled work.
            ensure(unsafe { task.State()? } != TASK_STATE_RUNNING)?;
            unsafe {
                self.root.DeleteTask(&self.name, 0)?;
            }
        }
        if present {
            protected::remove(&self.dir, &hash)?;
        }
        Ok(())
    }
}

// This early exit path has no UI, clipboard, file arguments, update logic,
// configuration reads or hooks. UAC must have approved this same account.
pub fn manage(args: &[String]) -> Result<()> {
    ensure(elevated() && installed())?;
    let [mode, expected] = args else { return Err(E_INVALIDARG.into()) };
    let sid = signin::current_user()?;
    ensure(*expected == sid)?;
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let result = Task::connect(sid).and_then(|task| match mode.as_str() {
        "install" => task.install(),
        "remove" => task.remove(),
        _ => Err(E_INVALIDARG.into()),
    });
    unsafe { CoUninitialize() };
    result
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Setup {
    #[default]
    Off,
    Checking,
    Installed,
    Changing,
    Repair,
    Failed,
    RemovalFailed,
    Portable,
    Elevated,
}
impl Setup {
    pub fn automatic(self) -> bool {
        matches!(self, Self::Installed | Self::RemovalFailed)
    }
    pub fn busy(self) -> bool {
        matches!(self, Self::Checking | Self::Changing)
    }
}

/// Non-elevated, read-only discovery after the bar has drawn. Most machines
/// do not have a helper and do not need a Task Scheduler connection.
pub fn probe() -> Setup {
    if !installed() {
        return Setup::Portable;
    }
    if elevated() {
        return Setup::Elevated;
    }
    let Ok(sid) = signin::current_user() else { return Setup::Off };
    let Ok(dir) = protected::directory(&sid) else { return Setup::Off };
    if !dir.try_exists().unwrap_or(false) {
        return Setup::Off;
    }
    let state = || -> Result<Setup> {
        let task = Task::connect(sid)?;
        let t = task.find()?.ok_or(E_FAIL)?;
        task.verify(&t)?;
        Ok(Setup::Installed)
    };
    state().unwrap_or(Setup::Repair)
}

/// Only a real installation or a recognized task warrants a removal prompt.
/// A failed lookup, unsupported system, or empty folder is not consent.
pub fn needs_removal() -> bool {
    let Ok(sid) = signin::current_user() else { return false };
    let Ok(dir) = protected::directory(&sid) else { return false };
    if dir.join(protected::FILE).is_file() {
        return true;
    }
    let Ok(task) = Task::connect(sid) else { return false };
    let Ok(Some(t)) = task.find() else { return false };
    unsafe { t.Definition() }.is_ok_and(|d| task.inspect(&d).is_ok())
}

/// Called on the worker only after publishing a fresh host nonce. There is
/// intentionally no "runas" fallback on startup, including after failures.
pub fn request() -> Result<std::fs::File> {
    ensure(installed() && !elevated())?;
    let task = Task::connect(signin::current_user()?)?;
    let t = task.find()?.ok_or(E_FAIL)?;
    let lock = task.verify(&t)?;
    unsafe {
        let mut session = 0;
        ProcessIdToSessionId(GetCurrentProcessId(), &mut session)?;
        ensure(session > 0 && session <= i32::MAX as u32)?;
        // Do not race the final few milliseconds of a previous bar's exit.
        for _ in 0..20 {
            if !matches!(t.State()?, TASK_STATE_RUNNING | TASK_STATE_QUEUED) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        t.RunEx(&VARIANT::default(), TASK_RUN_USE_SESSION_ID.0, session as i32, &BSTR::new())?;
    }
    Ok(lock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_helper_hash_is_pinned_independently_of_the_current_release() {
        for digest in ["a".repeat(64), "2".repeat(64), guard::digest(guard::key_image()).unwrap()] {
            assert_eq!(source_hash(&format!("{SOURCE}{digest}")).unwrap(), digest);
            assert!(source_hash(&format!("{SOURCE}{digest} ")).is_err());
            assert!(source_hash(&format!("Other/{digest}")).is_err());
        }
        assert!(source_hash(SOURCE).is_err());
        assert!(source_hash(&format!("{SOURCE}{}", "z".repeat(64))).is_err());
    }

    #[test]
    fn no_implicit_registration_and_no_user_supplied_program_or_task_arguments() {
        assert!(manage(&[]).is_err());
        assert!(manage(&["bad".into(), "other".into()]).is_err());
        assert!(!installed(), "test binaries must always be isolated");
        assert_eq!(probe(), Setup::Portable);
        assert!(request().is_err());
    }

    #[test]
    fn on_demand_task_is_interactive_and_only_runs_one_fixed_helper() {
        // Edit only in-memory definitions. No task is registered or run.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            {
                let sid = signin::current_user().unwrap();
                let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).unwrap();
                let none = VARIANT::default();
                if service.Connect(&none, &none, &none, &none).is_ok() {
                    let task = Task::connect(sid.clone()).unwrap();
                    assert!(task.dir.ends_with(format!("Desktop Bar Windows Key - {sid}")));
                    let hash = guard::digest(guard::key_image()).unwrap();
                    let build = || task.definition(&hash).unwrap();
                    let d = build();
                    assert_eq!(task.inspect(&d).unwrap(), hash);
                    let mut xml = BSTR::new();
                    d.XmlText(&mut xml).unwrap();
                    let xml = xml.to_string();
                    for s in ["InteractiveToken", "HighestAvailable", "PT0S", "desktop-bar-win-key.exe", WITH_BAR] {
                        assert!(xml.contains(s), "expected {s}");
                    }
                    for s in ["$(Arg", "<LogonTrigger>", "<TimeTrigger>", "<BootTrigger>", "<Hidden>true", "<Password>", "desktop-bar.exe", "AppData"] {
                        assert!(!xml.contains(s), "unexpected {s}");
                    }
                    assert_eq!(FLAGS, TASK_DONT_ADD_PRINCIPAL_ACE.0);
                    let roundtrip = service.NewTask(0).unwrap();
                    roundtrip.SetXmlText(&BSTR::from(xml.as_str())).unwrap();
                    assert_eq!(task.inspect(&roundtrip).unwrap(), hash);
                    let action = |d: &ITaskDefinition| d.Actions().unwrap().get_Item(1).unwrap().cast::<IExecAction>().unwrap();
                    action(&d).SetPath(&BSTR::from(r"C:\Windows\notepad.exe")).unwrap();
                    assert!(task.inspect(&d).is_err());
                    let d = build();
                    action(&d).SetWorkingDirectory(&BSTR::from(r"C:\")).unwrap();
                    assert!(task.inspect(&d).is_err());
                    let d = build();
                    action(&d).SetArguments(&BSTR::from("--different")).unwrap();
                    assert!(task.inspect(&d).is_err());
                    let d = build();
                    d.Settings().unwrap().SetHidden(VARIANT_TRUE).unwrap();
                    assert!(task.inspect(&d).is_err());
                    let d = build();
                    d.Principal().unwrap().SetRunLevel(TASK_RUNLEVEL_LUA).unwrap();
                    assert!(task.inspect(&d).is_err());
                    let d = build();
                    d.Triggers().unwrap().Create(TASK_TRIGGER_LOGON).unwrap();
                    assert!(task.inspect(&d).is_err());
                    let d = build();
                    d.Settings().unwrap().SetAllowDemandStart(VARIANT_FALSE).unwrap();
                    assert!(task.inspect(&d).is_err());
                    let d = build();
                    d.RegistrationInfo().unwrap().SetSource(&BSTR::from("other")).unwrap();
                    assert!(task.inspect(&d).is_err());
                }
            }
            CoUninitialize();
        }
    }
}
