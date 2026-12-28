//! A visible, non-elevated logon task for the current user's interactive session.
use std::path::Path;
use windows::core::{Interface, Result, BSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::System::Variant::VARIANT;

const DESCRIPTION: &str = "Start Desktop Bar at sign-in for this account.";
pub const ARG: &str = "--startup";

pub(crate) fn current_user() -> Result<String> {
    // The SID follows an account rename. No password or session token is stored.
    #[repr(C)]
    struct Buffer {
        user: TOKEN_USER,
        sid: [u8; SECURITY_MAX_SID_SIZE as usize],
    }
    let mut info = Buffer { user: TOKEN_USER::default(), sid: [0; SECURITY_MAX_SID_SIZE as usize] };
    unsafe {
        let mut handle = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle)?;
        let read = GetTokenInformation(handle, TokenUser, Some((&raw mut info).cast()), size_of::<Buffer>() as u32, &mut 0);
        let _ = CloseHandle(handle);
        read?;
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(info.user.User.Sid, &mut text)?;
        let sid = text.to_string();
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(sid?)
    }
}

pub struct SignIn {
    service: ITaskService,
    folder: ITaskFolder,
    sid: String,
    name: BSTR,
}

impl SignIn {
    /// Call from an initialized COM apartment (settings or installation).
    pub fn connect() -> Result<Self> {
        let sid = current_user()?;
        let name = BSTR::from(format!("Desktop Bar - Sign-in - {sid}").as_str());
        unsafe {
            let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            let none = VARIANT::default();
            service.Connect(&none, &none, &none, &none)?;
            let folder = service.GetFolder(&BSTR::from("\\"))?;
            Ok(Self { service, folder, sid, name })
        }
    }

    fn owned(&self) -> Result<Option<IRegisteredTask>> {
        unsafe {
            let task = match self.folder.GetTask(&self.name) {
                Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Ok(None),
                other => other?,
            };
            let definition = task.Definition()?;
            let mut description = BSTR::new();
            definition.RegistrationInfo()?.Description(&mut description)?;
            let actions = definition.Actions()?;
            let mut count = 0;
            actions.Count(&mut count)?;
            if count != 1 || description != DESCRIPTION {
                return Ok(None);
            }
            let mut arg = BSTR::new();
            actions.get_Item(1)?.cast::<IExecAction>()?.Arguments(&mut arg)?;
            Ok((arg == ARG).then_some(task))
        }
    }

    pub fn enabled(&self) -> Result<bool> {
        let Some(task) = self.owned()? else { return Ok(false) };
        Ok(unsafe { task.Enabled()? }.as_bool())
    }

    /// Only inspect our own enabled logon action. The path is used for
    /// comparison locally and is never included in diagnostics.
    pub fn target(&self) -> Result<Option<std::path::PathBuf>> {
        let Some(task) = self.owned()? else { return Ok(None) };
        unsafe {
            if !task.Enabled()?.as_bool() {
                return Ok(None);
            }
            let mut path = BSTR::new();
            task.Definition()?.Actions()?.get_Item(1)?.cast::<IExecAction>()?.Path(&mut path)?;
            Ok(Some(std::path::PathBuf::from(path.to_string())))
        }
    }

    fn definition(&self, exe: &Path) -> Result<ITaskDefinition> {
        let Some(path) = exe.to_str().filter(|_| exe.is_absolute()) else { return Err(E_INVALIDARG.into()) };
        let user = BSTR::from(self.sid.as_str());
        unsafe {
            let task = self.service.NewTask(0)?;
            task.RegistrationInfo()?.SetDescription(&BSTR::from(DESCRIPTION))?;
            let principal = task.Principal()?;
            principal.SetUserId(&user)?;
            principal.SetRunLevel(TASK_RUNLEVEL_LUA)?;
            principal.SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)?;
            let trigger: ILogonTrigger = task.Triggers()?.Create(TASK_TRIGGER_LOGON)?.cast()?;
            trigger.SetUserId(&user)?;
            let settings = task.Settings()?;
            settings.SetMultipleInstances(TASK_INSTANCES_IGNORE_NEW)?;
            settings.SetDisallowStartIfOnBatteries(VARIANT_FALSE)?;
            settings.SetStopIfGoingOnBatteries(VARIANT_FALSE)?;
            settings.SetExecutionTimeLimit(&BSTR::from("PT0S"))?;
            settings.SetPriority(5)?;
            let action: IExecAction = task.Actions()?.Create(TASK_ACTION_EXEC)?.cast()?;
            action.SetPath(&BSTR::from(path))?;
            action.SetArguments(&BSTR::from(ARG))?;
            Ok(task)
        }
    }

    pub fn enable(&self, exe: &Path) -> Result<()> {
        let flags = if self.owned()?.is_some() { TASK_UPDATE } else { TASK_CREATE };
        let definition = self.definition(exe)?;
        let user = VARIANT::from(self.sid.as_str());
        let none = VARIANT::default();
        unsafe {
            let task = self.folder.RegisterTaskDefinition(&self.name, &definition, flags.0, &user, &none, TASK_LOGON_INTERACTIVE_TOKEN, &none)?;
            if !task.Enabled()?.as_bool() {
                return Err(E_FAIL.into());
            }
        }
        Ok(())
    }

    pub fn remove(&self) -> Result<()> {
        if self.owned()?.is_some() {
            unsafe { self.folder.DeleteTask(&self.name, 0)? };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signin_definition_is_interactive_and_has_no_delay_or_expiry() {
        // In-memory only. Never register a task on the test machine.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            {
                let user = current_user().unwrap();
                let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).unwrap();
                let none = VARIANT::default();
                if service.Connect(&none, &none, &none, &none).is_ok() {
                    let sign_in = SignIn::connect().unwrap();
                    assert!(sign_in.definition(Path::new("relative.exe")).is_err());
                    let task = sign_in.definition(Path::new(r"C:\A folder\desktop-bar.exe")).unwrap();
                    let mut xml = BSTR::new();
                    task.XmlText(&mut xml).unwrap();
                    let xml = xml.to_string();
                    assert!(xml.contains(&user) && xml.contains("<LogonTrigger>"));
                    assert!(!xml.contains("<Delay>") && !xml.contains("HighestAvailable"));
                    assert!(xml.contains("InteractiveToken") && xml.contains("PT0S"));
                    assert!(xml.contains(r"C:\A folder\desktop-bar.exe") && xml.contains(ARG));
                }
            }
            CoUninitialize();
        }
    }
}
