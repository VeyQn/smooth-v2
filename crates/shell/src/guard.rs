//! A second, tiny process that waits for the first one to end. However that happens, the
//! Windows taskbar comes back.
use desktop_bar_platform::{taskbar, util};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;

/// What a program that has panicked ends with.
pub const PANIC: u32 = 101;

fn spawn(how: &str, pid: u32) -> windows::core::Result<()> {
    // Its own process group, so closing a console does not take it along.
    Command::new(std::env::current_exe()?).args([how, &pid.to_string()]).creation_flags(CREATE_NEW_PROCESS_GROUP.0 | DETACHED_PROCESS.0).spawn()?;
    Ok(())
}
pub fn start() -> windows::core::Result<()> {
    spawn("--guard", std::process::id())
}
/// The guard is started by a process that ends at once. That way it belongs to nobody, and
/// "End process tree" in Task Manager does not reach it.
pub fn detach(pid: u32) {
    if spawn("--watch", pid).is_err() {
        // Even when Windows refuses the second process we can still restore on a crash.
        watch(pid);
    }
}

fn should_restart(code: u32, lived: Duration) -> bool {
    let stopped = [STATUS_CONTROL_C_EXIT, STATUS_DLL_INIT_FAILED_LOGOFF, STATUS_SYSTEM_SHUTDOWN].iter().any(|s| s.0 as u32 == code);
    !stopped && lived > Duration::from_secs(60) && (code == PANIC || code >= 0xC000_0000)
}

/// The guard itself.
pub fn watch(pid: u32) {
    let code = unsafe {
        let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return taskbar::restore();
        };
        // Holds almost nothing in memory while it waits.
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        let started = Instant::now();
        WaitForSingleObject(p, INFINITE);
        let mut code = 0;
        let _ = GetExitCodeProcess(p, &mut code);
        let _ = CloseHandle(p);
        (code, started.elapsed())
    };
    // The next copy may be there already. It looks after the taskbar itself.
    if !running() {
        taskbar::restore();
    }
    let second = Duration::from_secs(1);
    std::thread::sleep(second * 2);
    if running() {
        return;
    }
    taskbar::settle();
    // Come back after a crash, but not in circles, and not when somebody ended it on purpose.
    let (code, lived) = code;
    if should_restart(code, lived) && std::env::current_exe().and_then(|exe| Command::new(exe).spawn()).is_ok() {
        return;
    }
    // Explorer itself may be down, or just starting. Wait until there is a taskbar to give back,
    // unless another copy has taken over.
    for _ in 0..600 {
        if !taskbar::hidden() {
            break;
        }
        std::thread::sleep(second);
        if running() {
            break;
        }
        taskbar::restore();
        if !taskbar::hidden() {
            std::thread::sleep(second * 2);
            if !running() {
                taskbar::settle();
            }
        }
    }
}

/// Use the same profile identifier for the mutex and the host window. Never put a user's path in the window title.
pub fn instance_name() -> HSTRING {
    profile_name(&util::data_dir())
}
fn profile_name(dir: &Path) -> HSTRING {
    let absolute = std::path::absolute(dir).unwrap_or_else(|_| dir.to_owned());
    let normal = absolute.components().collect::<std::path::PathBuf>();
    let id = normal.to_string_lossy().to_lowercase().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    HSTRING::from(format!("Local\\DesktopBarShell-{id:016x}"))
}
fn running() -> bool {
    unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &instance_name()).map(|m| CloseHandle(m)).is_ok() }
}
/// `true` when this is the only instance using this data folder.
pub fn alone() -> bool {
    unsafe {
        let Ok(m) = CreateMutexW(None, false, &instance_name()) else { return false };
        // Kept open until the process ends, but not if it belongs to somebody else: it would outlive them.
        let ours = GetLastError() != ERROR_ALREADY_EXISTS;
        if !ours {
            let _ = CloseHandle(m);
        }
        ours
    }
}
/// Wait for a process to end, but not for longer than that.
pub fn ended(pid: u32, time: Duration) -> bool {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
        let gone = WaitForSingleObject(p, time.as_millis() as u32) == WAIT_OBJECT_0;
        let _ = CloseHandle(p);
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_restart_after_a_sustained_run_and_a_real_crash() {
        let minute = Duration::from_secs(60);
        for code in [0, 1, STATUS_CONTROL_C_EXIT.0 as u32, STATUS_DLL_INIT_FAILED_LOGOFF.0 as u32, STATUS_SYSTEM_SHUTDOWN.0 as u32] {
            assert!(!should_restart(code, minute * 2));
        }
        for code in [PANIC, STATUS_ACCESS_VIOLATION.0 as u32] {
            assert!(!should_restart(code, minute));
            assert!(should_restart(code, minute * 2));
        }
    }

    #[test]
    fn one_instance_per_folder_without_exposing_the_path() {
        let id = profile_name(Path::new(r"C:\Users\Example\My Profile"));
        assert_eq!(id, profile_name(Path::new("c:/users/example/my profile/")));
        assert_ne!(id, profile_name(Path::new(r"C:\Users\Example\Other")));
        assert!(!id.to_string_lossy().to_lowercase().contains("example"));
    }
}
