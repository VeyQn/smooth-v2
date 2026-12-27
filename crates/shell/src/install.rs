//! Current-user installation, Start menu shortcut and automatic startup.
use crate::win::{call, Call};
use desktop_bar_core::i18n::tr;
use desktop_bar_core::{APP, APP_ID};
use desktop_bar_platform::{apps, taskbar, util};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use windows::core::{Error, Result, HSTRING};
use windows::Win32::Foundation::{ERROR_PATH_NOT_FOUND, E_FAIL};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::WindowsAndMessaging::*;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Task Manager's switch for it.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const REMOVE: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\DesktopBar";
const EXE: &str = concat!(env!("CARGO_BIN_NAME"), ".exe");

pub fn autostart() -> bool {
    let off = util::reg_bytes(HKEY_CURRENT_USER, APPROVED, APP_ID).is_some_and(|b| b.first().is_some_and(|b| b & 1 != 0));
    !off && util::reg_text(HKEY_CURRENT_USER, RUN, APP_ID).is_some()
}
pub fn set_autostart(on: bool) -> Result<()> {
    if on {
        util::reg_set_text(HKEY_CURRENT_USER, RUN, APP_ID, &format!("\"{}\"", std::env::current_exe()?.display()))?;
    } else {
        util::reg_delete(HKEY_CURRENT_USER, RUN, APP_ID);
    }
    util::reg_delete(HKEY_CURRENT_USER, APPROVED, APP_ID);
    Ok(())
}

/// A missing profile directory must never turn an install or uninstall into a change to the working directory.
fn locations(local: &Path, roaming: &Path) -> Result<(PathBuf, PathBuf)> {
    if !local.is_absolute() || !roaming.is_absolute() {
        return Err(ERROR_PATH_NOT_FOUND.to_hresult().into());
    }
    let home = local.join("Programs").join(APP_ID);
    let shortcut = roaming.join(r"Microsoft\Windows\Start Menu\Programs").join(format!("{APP_ID}.lnk"));
    Ok((home, shortcut))
}
fn paths() -> Result<(PathBuf, PathBuf)> {
    let folder = |var: &str| PathBuf::from(std::env::var_os(var).unwrap_or_default());
    locations(&folder("LOCALAPPDATA"), &folder("APPDATA"))
}

/// Wait for the UI to save its settings and give the taskbar back before touching either.
fn stop() -> Result<()> {
    if call(Call::Quit).is_some_and(|pid| !crate::guard::ended(pid, Duration::from_secs(10))) {
        return Err(Error::new(E_FAIL, tr("Desktop Bar is still running")));
    }
    Ok(())
}

/// The guard can still be using the executable after the UI has exited.
fn wait_for_file(file: &Path) -> Result<()> {
    for _ in 0..60 {
        if !file.try_exists()? || std::fs::OpenOptions::new().write(true).open(file).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(Error::new(E_FAIL, tr("Desktop Bar is still running")))
}

/// Copy this program to the user's programs, with a shortcut and an entry in Installed apps.
pub fn install() -> Result<()> {
    // Shortcuts are written by a COM object.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let (home, shortcut) = paths()?;
    let (from, to) = (std::env::current_exe()?, home.join(EXE));
    if from != to {
        stop()?;
        wait_for_file(&to)?;
        std::fs::create_dir_all(&home)?;
        std::fs::copy(&from, &to)?;
    }
    let path = to.to_string_lossy();
    apps::write_link(&shortcut, &path, "", tr("A shell for Windows 11"))?;
    let size = to.metadata().map(|m| m.len() / 1024).unwrap_or(0) as u32;
    for (k, v) in [
        ("DisplayName", APP),
        ("DisplayVersion", env!("CARGO_PKG_VERSION")),
        ("DisplayIcon", &path),
        ("InstallLocation", &home.to_string_lossy()),
        ("UninstallString", &format!("\"{path}\" --uninstall")),
    ] {
        util::reg_set_text(HKEY_CURRENT_USER, REMOVE, k, v)?;
    }
    for (k, v) in [("EstimatedSize", size), ("NoModify", 1), ("NoRepair", 1)] {
        util::reg_set_u32(HKEY_CURRENT_USER, REMOVE, k, v)?;
    }
    if from != to {
        // From now on Windows starts the installed copy, not the downloaded one.
        if util::reg_text(HKEY_CURRENT_USER, RUN, APP_ID).is_some() {
            util::reg_set_text(HKEY_CURRENT_USER, RUN, APP_ID, &format!("\"{path}\""))?;
        }
        Command::new(&to).spawn()?;
    }
    Ok(())
}

/// Undo all of it. Settings and lists are deleted only when the user says so.
pub fn uninstall() -> Result<()> {
    let ask = |text: &str, kind| unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(APP), kind | MB_SETFOREGROUND) };
    if ask(tr("Remove Desktop Bar from this computer?"), MB_YESNO | MB_ICONQUESTION) != IDYES {
        return Ok(());
    }
    let (home, shortcut) = paths()?;
    let to = home.join(EXE);
    let this_copy = std::env::current_exe()? == to;
    stop()?;
    taskbar::restore();
    if this_copy {
        schedule_removal(&to)?;
    } else {
        wait_for_file(&to)?;
        if to.try_exists()? {
            std::fs::remove_file(&to)?;
        }
        let _ = std::fs::remove_dir(&home);
    }
    set_autostart(false)?;
    let _ = std::fs::remove_file(shortcut);
    util::reg_delete_tree(HKEY_CURRENT_USER, REMOVE);
    // Never remove a portable profile or Explorer's pending recovery record.
    let data = util::data_dir();
    let ours = std::env::var_os("DESKTOP_BAR_HOME").is_none() && data.is_dir() && !taskbar::hidden();
    if ours && ask(tr("Delete your settings, notes and lists too?"), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) == IDYES {
        std::fs::remove_dir_all(&data)?;
    } else if ours {
        desktop_bar_core::store::forget(&data);
    }
    ask(tr("Desktop Bar has been removed."), MB_OK | MB_ICONINFORMATION);
    Ok(())
}

/// Windows locks a running program. Pass the file as data so even special characters in a profile name stay literal.
fn schedule_removal(file: &Path) -> Result<()> {
    const CLEANUP: &str = r#"
        Wait-Process -Id $env:DESKTOP_BAR_UNINSTALL_PID -ErrorAction SilentlyContinue
        $file = $env:DESKTOP_BAR_UNINSTALL_FILE
        for ($i = 0; $i -lt 60; $i++) {
            try {
                [IO.File]::Delete($file)
                break
            } catch [IO.IOException], [UnauthorizedAccessException] {
                Start-Sleep -Milliseconds 100
            }
        }
        try { [IO.Directory]::Delete([IO.Path]::GetDirectoryName($file)) } catch [IO.IOException] {}
    "#;
    let root = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default());
    if !root.is_absolute() {
        return Err(ERROR_PATH_NOT_FOUND.to_hresult().into());
    }
    Command::new(root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", CLEANUP])
        .env("DESKTOP_BAR_UNINSTALL_PID", std::process::id().to_string())
        .env("DESKTOP_BAR_UNINSTALL_FILE", file)
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()?;
    Ok(())
}

pub fn failed(e: &Error) {
    if std::env::var_os("DESKTOP_BAR_TEST").is_some() {
        return eprintln!("{e}");
    }
    unsafe {
        MessageBoxW(None, &HSTRING::from(e.message()), &HSTRING::from(APP), MB_OK | MB_ICONERROR);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_paths_stay_in_the_expected_profile_folders() {
        let local = Path::new(r"C:\Users\Sample User\AppData\Local");
        let roaming = Path::new(r"C:\Users\Sample User\AppData\Roaming");
        let (home, link) = locations(local, roaming).unwrap();
        assert_eq!(home.join(EXE), local.join(r"Programs\DesktopBar\desktop-bar.exe"));
        assert_eq!(link, roaming.join(r"Microsoft\Windows\Start Menu\Programs\DesktopBar.lnk"));
        for missing in [Path::new(""), Path::new("relative"), Path::new(r"C:relative")] {
            assert!(locations(missing, roaming).is_err());
            assert!(locations(local, missing).is_err());
        }
    }
}
