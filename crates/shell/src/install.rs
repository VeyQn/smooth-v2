//! Current-user installation, Start menu shortcut, startup and optional Claude Code connection.
use crate::signin::{SignIn, ARG};
use crate::update::{self, Version};
use crate::win::{self, Call};
use desktop_bar_core::i18n::{self, tr};
use desktop_bar_core::{APP, APP_ID};
use desktop_bar_platform::{apps, clipboard::local_path, taskbar, util};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use windows::core::{Error, Result, HSTRING};
use windows::Win32::Foundation::{ERROR_CANCELLED, ERROR_PATH_NOT_FOUND, E_FAIL};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::WindowsAndMessaging::*;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Task Manager's switch for it.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const REMOVE: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\DesktopBar";
const EXE: &str = concat!(env!("CARGO_BIN_NAME"), ".exe");

fn run_enabled() -> bool {
    let off = util::reg_bytes(HKEY_CURRENT_USER, APPROVED, APP_ID).is_some_and(|b| b.first().is_some_and(|b| b & 1 != 0));
    !off && util::reg_text(HKEY_CURRENT_USER, RUN, APP_ID).is_some()
}

pub fn autostart() -> bool {
    run_enabled() || SignIn::connect().and_then(|s| s.enabled()).unwrap_or(false)
}

fn run_fallback(exe: &Path) -> Result<()> {
    util::reg_set_text(HKEY_CURRENT_USER, RUN, APP_ID, &format!("\"{}\" {ARG}", exe.display()))
}

fn enable_startup(exe: &Path) -> Result<()> {
    // The previous entry stays active until registration succeeds. Some
    // managed computers allow Run but disallow Task Scheduler registration.
    match SignIn::connect() {
        Ok(s) if s.enable(exe).is_ok() => util::reg_delete(HKEY_CURRENT_USER, RUN, APP_ID),
        Ok(s) if s.enabled().unwrap_or(false) => {
            // Never add a second launch beside an active, unmodifiable task.
            if !s.target()?.is_some_and(|p| same_path(&p, exe)) {
                return Err(Error::new(E_FAIL, tr("Could not change startup")));
            }
            util::reg_delete(HKEY_CURRENT_USER, RUN, APP_ID);
        }
        _ => run_fallback(exe)?,
    }
    util::reg_delete(HKEY_CURRENT_USER, APPROVED, APP_ID);
    Ok(())
}

pub fn set_autostart(on: bool) -> Result<()> {
    if on {
        // A second copy opened from Downloads should not leave a sign-in
        // action pointing at a file the user is likely to delete.
        let running = std::env::current_exe()?;
        let current = update::version(env!("CARGO_PKG_VERSION")).ok_or_else(|| Error::from(E_FAIL))?;
        return enable_startup(&update_destination(&running, current));
    }
    if let Ok(s) = SignIn::connect() {
        s.remove()?;
    }
    util::reg_delete(HKEY_CURRENT_USER, RUN, APP_ID);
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

pub fn installed_exe() -> Option<PathBuf> {
    Some(paths().ok()?.0.join(EXE))
}

pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    a == b || a.to_str().zip(b.to_str()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Startup {
    Off,
    Installed,
    Running,
    Other,
    Multiple,
    Unknown,
}

pub struct Info {
    pub installed: Option<Version>,
    pub running_installed: bool,
    pub updates_installed: bool,
    pub startup: Startup,
}

fn run_target(value: &str) -> Option<PathBuf> {
    let command = value.trim().strip_suffix(ARG)?.strip_suffix(' ')?.trim_end();
    let exe = command.strip_prefix('"')?.strip_suffix('"')?;
    (!exe.contains('"') && Path::new(exe).is_absolute()).then(|| PathBuf::from(exe))
}

fn classify_startup(targets: &[PathBuf], running: &Path, installed: Option<&Path>) -> Startup {
    match targets {
        [] => Startup::Off,
        [p] if installed.is_some_and(|exe| same_path(exe, p)) => Startup::Installed,
        [p] if same_path(p, running) => Startup::Running,
        [_] => Startup::Other,
        _ => Startup::Multiple,
    }
}

/// Compare only our own Startup registration and installed image. No paths
/// are kept by the UI. Task Scheduler access runs on a COM worker.
pub fn inspect() -> Info {
    let running = std::env::current_exe().unwrap_or_default();
    let path = installed_exe().filter(|p| local_path(&p.to_string_lossy()));
    let installed = path.as_deref().and_then(update::product_version);
    let installed_path = path.as_deref().filter(|_| installed.is_some());
    let task = SignIn::connect().and_then(|s| s.target());
    let run = run_enabled();
    let value = run.then(|| util::reg_text(HKEY_CURRENT_USER, RUN, APP_ID)).flatten().and_then(|s| run_target(&s));
    let startup = if run && value.is_none() || !run && task.is_err() {
        Startup::Unknown
    } else {
        let targets: Vec<_> = task.ok().flatten().into_iter().chain(value).collect();
        classify_startup(&targets, &running, installed_path)
    };
    let running_installed = installed_path.is_some_and(|p| same_path(p, &running));
    let updates_installed = installed_path.is_some_and(|p| update::version(env!("CARGO_PKG_VERSION")).is_some_and(|v| same_path(p, &update_destination(&running, v))));
    Info { installed, running_installed, updates_installed, startup }
}

/// Choose the same image for sign-in and updates. A registered installation
/// can lag behind a downloaded bar. Never downgrade it or cross profiles.
pub fn update_destination(running: &Path, current: Version) -> PathBuf {
    let Some(path) = installed_exe().filter(|p| !same_path(p, running) && manual_launch("", |key| std::env::var_os(key).is_some()) && local_path(&p.to_string_lossy())) else {
        return running.to_owned();
    };
    let registered = util::reg_text(HKEY_CURRENT_USER, REMOVE, "DisplayIcon").map(PathBuf::from);
    registered_copy(&path, registered.as_deref(), current, update::product_version(&path)).unwrap_or(running).to_owned()
}

fn registered_copy<'a>(installed: &'a Path, registered: Option<&Path>, current: Version, found: Option<Version>) -> Option<&'a Path> {
    (found.is_some_and(|v| v <= current) && registered.is_some_and(|p| same_path(installed, p))).then_some(installed)
}

/// After a user-approved restart, migrate only our own enabled sign-in
/// registration. Disabled sign-in and independent test profiles stay untouched.
pub fn repair_startup() {
    if !manual_launch("", |key| std::env::var_os(key).is_some()) {
        return;
    }
    let (Ok(exe), Some(installed)) = (std::env::current_exe(), installed_exe()) else { return };
    if same_path(&exe, &installed) && matches!(inspect().startup, Startup::Other | Startup::Multiple) {
        let _ = enable_startup(&installed);
    }
}

pub fn updated(exe: &Path, version: Version) {
    if installed_exe().is_some_and(|to| same_path(exe, &to)) && util::reg_text(HKEY_CURRENT_USER, REMOVE, "DisplayIcon").is_some_and(|icon| same_path(Path::new(&icon), exe)) {
        let _ = util::reg_set_text(HKEY_CURRENT_USER, REMOVE, "DisplayVersion", &update::label(version));
        if let Ok(info) = exe.metadata() {
            let _ = util::reg_set_u32(HKEY_CURRENT_USER, REMOVE, "EstimatedSize", (info.len() / 1024) as u32);
        }
    }
}

/// Wait for the UI to save its settings and give the taskbar back before touching either.
fn stop(expected: Option<u32>) -> Result<()> {
    let host = win::call_host(Call::Quit, expected);
    if (expected.is_some() && host != expected) || host.is_some_and(|pid| !crate::guard::ended(pid, Duration::from_secs(10))) {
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

fn host_version(pid: u32) -> Option<Version> {
    let path = util::process_path(pid)?;
    if !local_path(&path) {
        return None;
    }
    update::product_version(Path::new(&path))
}

fn manual_launch(mode: &str, configured: impl Fn(&str) -> bool) -> bool {
    mode.is_empty() && !["DESKTOP_BAR_TEST", "DESKTOP_BAR_HOME", "DESKTOP_BAR_SCREEN"].into_iter().any(configured)
}

fn upgrade_from(running: Option<Version>, incoming: Version) -> Option<Version> {
    running.filter(|v| *v < incoming)
}

/// Only an explicit launch of a newer local download may offer installation.
/// An idle host has already acquired the instance mutex. Sign-in, profile
/// overrides, trial runs and the installed app itself skip the prompt.
pub fn offer_upgrade(mode: &str, idle: bool) -> Option<Result<()>> {
    if !manual_launch(mode, |key| std::env::var_os(key).is_some()) {
        return None;
    }
    let incoming = update::version(env!("CARGO_PKG_VERSION"))?;
    let source = std::env::current_exe().ok()?;
    let (replacing, old) = if idle {
        let installed = installed_exe()?;
        if same_path(&source, &installed) || !local_path(installed.to_str()?) {
            return None;
        }
        (None, upgrade_from(update::product_version(&installed), incoming)?)
    } else {
        let pid = win::host_pid()?;
        let old = upgrade_from(host_version(pid), incoming)?;
        (Some((pid, old)), old)
    };
    if !local_path(source.to_str()?) || update::product_version(&source) != Some(incoming) {
        return None;
    }
    let cfg = desktop_bar_core::store::read(&crate::app::file("config.toml")).map(|s| desktop_bar_core::config::Config::parse(&s)).unwrap_or_default();
    i18n::set_language(i18n::resolve(&cfg.general.language, util::system_look().language));
    let (a, b, c) = old;
    let prompt = if idle {
        tr("Desktop Bar {} is installed. Upgrade to {}? Choose No to run this download once.")
    } else {
        tr("Desktop Bar {} is running. Install {} for this Windows account and restart Desktop Bar?")
    };
    let ask = prompt.replacen("{}", &format!("{a}.{b}.{c}"), 1).replace("{}", env!("CARGO_PKG_VERSION"));
    let detail = tr("Settings and pinned items are kept. Restarting clears unpinned clipboard history.");
    let message = HSTRING::from(format!("{ask}\n\n{detail}"));
    let choices = if idle { MB_YESNOCANCEL | MB_DEFBUTTON3 } else { MB_YESNO | MB_DEFBUTTON2 };
    let answer = unsafe { MessageBoxW(None, &message, &HSTRING::from(APP), choices | MB_ICONQUESTION | MB_SETFOREGROUND) };
    match answer {
        IDYES => Some(install_for(replacing)),
        IDNO if idle => None,
        _ => Some(Ok(())),
    }
}

pub fn install() -> Result<()> {
    install_for(None)
}

/// Copy this program to the user's programs, with a shortcut and an entry in Installed apps.
fn install_for(replacing: Option<(u32, Version)>) -> Result<()> {
    // Shortcuts are written by a COM object.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let (home, shortcut) = paths()?;
    let (from, to) = (std::env::current_exe()?, home.join(EXE));
    let incoming = update::version(env!("CARGO_PKG_VERSION")).ok_or_else(|| Error::from(E_FAIL))?;
    if !local_path(&from.to_string_lossy()) || update::product_version(&from) != Some(incoming) || replacing.is_some_and(|(pid, old)| host_version(pid) != Some(old)) {
        return Err(Error::new(E_FAIL, tr("Could not verify Desktop Bar. Please try again.")));
    }
    update::install_target(&to, incoming).map_err(|_| Error::new(E_FAIL, tr("Could not verify Desktop Bar. Please try again.")))?;
    let launch = !same_path(&from, &to) || replacing.is_some();
    if launch {
        stop(replacing.map(|(pid, _)| pid))?;
    }
    if !same_path(&from, &to) {
        wait_for_file(&to)?;
        std::fs::create_dir_all(&home)?;
    }
    let _installed = update::install_copy(if same_path(&from, &to) { &to } else { &from }, &to, incoming)?;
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
    if launch {
        // Only migrate an enabled registration. Respect opt-outs made in Windows.
        if autostart() {
            enable_startup(&to)?;
        } else if util::reg_text(HKEY_CURRENT_USER, RUN, APP_ID).is_some() {
            run_fallback(&to)?;
        }
        Command::new(&to).spawn()?;
    }
    Ok(())
}

/// Undo all of it. Settings and lists are deleted only when the user says so.
pub fn uninstall() -> Result<()> {
    let (home, shortcut) = paths()?;
    let to = home.join(EXE);
    let this_copy = same_path(&std::env::current_exe()?, &to);
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let helper = manual_launch("", |key| std::env::var_os(key).is_some()) && crate::key_task::needs_removal();
    // Only the installed copy can ask Windows to withdraw an approval.
    // Forward an explicit uninstall from a download before showing any
    // prompts or stopping the bar. Never launch a user copy elevated.
    if helper && !this_copy {
        if crate::key_task::elevated() || !local_path(&to.to_string_lossy()) || update::product_version(&to).is_none_or(|v| v < (0, 11, 6)) {
            return Err(E_FAIL.into());
        }
        Command::new(&to).arg("--uninstall").spawn()?;
        return Ok(());
    }
    let ask = |text: &str, kind| unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(APP), kind | MB_SETFOREGROUND) };
    if ask(tr("Remove Desktop Bar from this computer?"), MB_YESNO | MB_ICONQUESTION) != IDYES {
        return Ok(());
    }
    stop(None)?;
    let cleanup = if helper { crate::admin_key::uninstall() } else { Ok(()) };
    if let Err(e) = cleanup {
        if !crate::key_task::elevated() {
            let _ = Command::new(&to).spawn();
        }
        if e.code() == ERROR_CANCELLED.to_hresult() {
            return Ok(());
        }
        return Err(e);
    }
    desktop_bar_platform::banners::restore();
    taskbar::restore();
    crate::guard::cleanup();
    set_autostart(false)?;
    // Keep both the executable and the saved line if restoration needs attention.
    claude_undo().map_err(|e| Error::new(E_FAIL, e))?;
    if this_copy {
        schedule_removal(&to)?;
    } else {
        wait_for_file(&to)?;
        if to.try_exists()? {
            std::fs::remove_file(&to)?;
        }
        let _ = std::fs::remove_dir(&home);
    }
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

// Claude Code passes a large status payload to its chosen command. Keep only quota numbers.
pub use claude::{claude_line, claude_ready, claude_setup, claude_undo};
mod claude {
    use super::{tr, util, Path, PathBuf};
    use desktop_bar_core::config::{Config, Count};
    use serde_json::{json, Value};
    use std::fs;
    use std::io::{self, Read, Write};

    const FLAG: &str = "--desktop-bar-claude";

    fn saved_line() -> PathBuf {
        util::data_dir().join("claude-statusline.json")
    }
    fn settings() -> io::Result<PathBuf> {
        let dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(".claude"));
        if !dir.is_absolute() || !dir.is_dir() {
            return Err(io::Error::other(tr("Claude Code was not found on this computer")));
        }
        Ok(dir.join("settings.json"))
    }
    fn command() -> io::Result<String> {
        let path = util::short_path(&std::env::current_exe()?).replace('\\', "/");
        // The same line can pass through several different shells. Reject expansion characters.
        if path.chars().any(|c| c.is_control() || "\"$\x60%!^".contains(c)) {
            return Err(io::Error::other("Move Desktop Bar to a path without shell expansion characters."));
        }
        let path = if path.chars().any(|c| !c.is_alphanumeric() && !"/:._-".contains(c)) { format!("\"{path}\"") } else { path };
        Ok(format!("{path} {FLAG}"))
    }

    fn object(path: &Path) -> io::Result<Value> {
        let text = fs::read_to_string(path)?;
        let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
        if value.is_object() {
            Ok(value)
        } else {
            Err(io::Error::other(tr("This file cannot be read")))
        }
    }

    // Stage in the same directory without overwriting another application's settings.tmp.
    fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
        let temp = path.with_extension(format!("desktop-bar-{}.tmp", std::process::id()));
        let mut f = fs::File::create_new(&temp)?;
        let written = f.write_all(bytes).and_then(|()| f.sync_all());
        drop(f);
        let result = written.and_then(|()| fs::rename(&temp, path));
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }

    // Save only the original statusLine, never a copy of the rest of the user's settings.
    fn connect(path: &Path, saved: &Path, command: &str) -> io::Result<()> {
        if saved.try_exists()? {
            if connected(path, saved, command) {
                return Ok(());
            }
            disconnect(saved)?;
        }
        let created = !path.try_exists()?;
        let mut config = if created { json!({}) } else { object(path)? };
        let mut before = json!({});
        if let Some(line) = config.get("statusLine") {
            before["statusLine"] = line.clone();
        }
        let backup = json!({"settings": path, "command": command, "before": before, "created": created});
        config["statusLine"] = json!({"type":"command", "command":command});
        replace(saved, &serde_json::to_vec(&backup)?)?;
        replace(path, &serde_json::to_vec_pretty(&config)?)
    }

    fn disconnect(saved: &Path) -> io::Result<()> {
        // No record means no opt-in. In particular uninstall need not look for Claude Code.
        if !saved.try_exists()? {
            return Ok(());
        }
        let mut backup = object(saved)?;
        let damaged = || io::Error::other(tr("This file cannot be read"));
        let path = PathBuf::from(backup["settings"].as_str().ok_or_else(damaged)?);
        let command = backup["command"].as_str().ok_or_else(damaged)?;
        let created = backup["created"].as_bool().ok_or_else(damaged)?;
        if !path.is_absolute() || !path.ends_with("settings.json") || !command.ends_with(FLAG) || !backup["before"].is_object() {
            return Err(damaged());
        }
        if path.try_exists()? {
            let mut config = object(&path)?;
            // The user may have installed another line or edited unrelated settings in the meantime.
            if config["statusLine"]["command"] == command {
                if let Some(line) = backup["before"].get_mut("statusLine") {
                    config["statusLine"] = line.take();
                } else {
                    config.as_object_mut().unwrap().shift_remove("statusLine");
                }
                if created && config.as_object().unwrap().is_empty() {
                    fs::remove_file(&path)?;
                } else {
                    replace(&path, &serde_json::to_vec_pretty(&config)?)?;
                }
            }
        }
        fs::remove_file(saved)
    }

    pub fn claude_setup() -> Result<(), String> {
        let setup = || connect(&settings()?, &saved_line(), &command()?);
        setup().map_err(|e| e.to_string())
    }
    pub fn claude_undo() -> Result<(), String> {
        let undo = || {
            let saved = saved_line();
            if saved.try_exists()? {
                disconnect(&saved)?;
                let file = crate::jobs::claude_file();
                if file.try_exists()? {
                    fs::remove_file(file)?;
                }
            }
            Ok::<_, io::Error>(())
        };
        undo().map_err(|e| e.to_string())
    }
    fn connected(path: &Path, saved: &Path, command: &str) -> bool {
        let Ok(backup) = object(saved) else { return false };
        backup["command"] == command && backup["settings"].as_str().map(Path::new) == Some(path) && object(path).is_ok_and(|v| v["statusLine"]["command"] == command)
    }
    pub fn claude_ready() -> bool {
        let saved = saved_line();
        if !saved.is_file() {
            return false;
        }
        let (Ok(path), Ok(command)) = (settings(), command()) else { return false };
        connected(&path, &saved, &command)
    }

    fn limits(input: &[u8]) -> Option<String> {
        let data: Value = serde_json::from_slice(input).ok()?;
        let mut limits = json!({});
        for name in ["five_hour", "seven_day"] {
            let w = &data["rate_limits"][name];
            if w["used_percentage"].is_number() && w["resets_at"].is_number() {
                limits[name] = json!({"used_percentage":w["used_percentage"], "resets_at":w["resets_at"]});
            }
        }
        (!limits.as_object()?.is_empty()).then(|| json!({"rate_limits":limits}).to_string())
    }

    pub fn claude_line() {
        if !saved_line().is_file() {
            return;
        }
        let Ok(text) = fs::read_to_string(crate::app::file("config.toml")) else { return };
        let ai = Config::parse(&text).ai;
        if !ai.claude || !claude_ready() {
            return;
        }
        const MAX: u64 = 1 << 20;
        let mut input = Vec::new();
        if io::stdin().take(MAX + 1).read_to_end(&mut input).is_err() || input.len() > MAX as usize {
            return;
        }
        let mut out = String::from("Claude");
        if let Some(data) = limits(&input).filter(|_| claude_ready()) {
            let _ = replace(&crate::jobs::claude_file(), data.as_bytes());
            let left = if ai.count == Count::Left { " left" } else { "" };
            if let Some(plan) = desktop_bar_core::usage::claude(&data, util::now()) {
                for w in plan.windows {
                    out += &format!(" · {} {:.0}%{left}", if w.length < 86400 { "5h" } else { "7d" }, ai.shown(w.used / 100.0) * 100.0);
                }
            }
        }
        println!("{out}");
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn limits_keep_only_the_four_numeric_fields() {
            let expected = json!({
                "rate_limits": {
                    "five_hour":{"used_percentage":22.5,"resets_at":123},
                    "seven_day":{"used_percentage":40,"resets_at":456}
                }
            });
            let mut payload = expected.clone();
            payload["session_id"] = json!("private");
            payload["rate_limits"]["other"] = json!(1);
            payload["rate_limits"]["five_hour"]["project"] = json!("private");
            let clean = |v: &Value| limits(v.to_string().as_bytes()).map(|s| serde_json::from_str::<Value>(&s).unwrap());
            assert_eq!(clean(&payload), Some(expected));
            payload["rate_limits"]["five_hour"]["resets_at"] = json!({"note":"private"});
            assert_eq!(clean(&payload), Some(json!({"rate_limits":{"seven_day":{"used_percentage":40,"resets_at":456}}})));
            payload["rate_limits"]["seven_day"]["used_percentage"] = json!("private");
            assert_eq!(clean(&payload), None);
            assert_eq!(limits(b"malformed"), None);
        }

        #[test]
        fn connection_restores_only_its_own_line() {
            let dir = std::env::temp_dir().join(format!("desktop-bar-claude-test-{}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            let path = dir.join("settings.json");
            let saved = dir.join("saved.json");
            let command = format!("C:/Apps/desktop-bar.exe {FLAG}");
            let original = json!({"statusLine":{"type":"command","command":"previous command","padding":1},"env":{"unrelated":"private"}});
            fs::write(&path, original.to_string()).unwrap();
            disconnect(&saved).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), original.to_string());
            connect(&path, &saved, &command).unwrap();
            assert!(connected(&path, &saved, &command));
            assert!(!fs::read_to_string(&saved).unwrap().contains("private"));
            connect(&path, &saved, &command).unwrap();
            let mut edited = object(&path).unwrap();
            edited["env"]["unrelated"] = json!("later change");
            fs::write(&path, edited.to_string()).unwrap();
            disconnect(&saved).unwrap();
            assert_eq!(object(&path).unwrap()["statusLine"], original["statusLine"]);
            assert_eq!(object(&path).unwrap()["env"], edited["env"]);
            assert!(!saved.exists());

            connect(&path, &saved, &command).unwrap();
            fs::write(&path, "broken").unwrap();
            assert!(disconnect(&saved).is_err());
            assert!(saved.is_file());
            edited["statusLine"]["command"] = json!("new command");
            fs::write(&path, edited.to_string()).unwrap();
            assert!(!connected(&path, &saved, &command));
            disconnect(&saved).unwrap();
            assert_eq!(object(&path).unwrap(), edited);
            fs::remove_file(&path).unwrap();
            connect(&path, &saved, &command).unwrap();
            disconnect(&saved).unwrap();
            assert!(!path.exists());
            fs::remove_dir(&dir).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloads_only_share_startup_and_updates_with_a_matching_registration() {
        let exe = Path::new(r"C:\Programs\DesktopBar\desktop-bar.exe");
        let find = |registration, build| registered_copy(exe, registration, (0, 11, 0), build);
        let current = Some((0, 11, 0));
        assert_eq!(find(Some(Path::new(r"c:\programs\DesktopBar\DESKTOP-BAR.exe")), current), Some(exe));
        assert!(find(None, current).is_none());
        assert!(find(Some(Path::new(r"C:\Elsewhere\desktop-bar.exe")), current).is_none());
        assert_eq!(find(Some(exe), Some((0, 10, 14))), Some(exe));
        for other in [None, Some((0, 11, 1))] {
            assert!(find(Some(exe), other).is_none());
        }
    }

    #[test]
    fn startup_is_compared_without_reading_or_executing_any_other_target() {
        let app = PathBuf::from(r"C:\Program Files\DesktopBar\desktop-bar.exe");
        let run = PathBuf::from(r"C:\Downloads\desktop-bar.exe");
        let parse = |text: &str| run_target(&format!("{text} {ARG}"));
        let registered = parse(r#""C:\Program Files\DesktopBar\desktop-bar.exe""#).unwrap();
        assert_eq!(registered, app);
        assert!(parse(r#""C:\a.exe" --other"#).is_none());
        assert!(parse(r#""relative.exe""#).is_none());
        let classify = |paths: &[PathBuf]| classify_startup(paths, &run, Some(&app));
        assert_eq!(classify(&[]), Startup::Off);
        assert_eq!(classify(std::slice::from_ref(&run)), Startup::Running);
        assert_eq!(classify(std::slice::from_ref(&registered)), Startup::Installed);
        assert_eq!(classify(&[registered, run.clone()]), Startup::Multiple);
        assert_eq!(classify(&[r"C:\Elsewhere\desktop-bar.exe".into()]), Startup::Other);
    }

    #[test]
    fn manual_upgrade_requires_a_newer_local_build_on_the_default_profile() {
        assert!(manual_launch("", |_| false));
        for arg in [ARG, "--try", "--quit", "--install", "--recover"] {
            assert!(!manual_launch(arg, |_| false));
        }
        for key in ["DESKTOP_BAR_HOME", "DESKTOP_BAR_TEST", "DESKTOP_BAR_SCREEN"] {
            assert!(!manual_launch("", |var| var == key));
        }
        let next = (0, 10, 12);
        for old in [(0, 9, 99), (0, 10, 9), (0, 10, 11)] {
            assert_eq!(upgrade_from(Some(old), next), Some(old));
        }
        for old in [None, Some(next), Some((0, 10, 13)), Some((1, 0, 0))] {
            assert_eq!(upgrade_from(old, next), None);
        }
    }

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
