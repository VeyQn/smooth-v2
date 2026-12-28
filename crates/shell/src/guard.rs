//! One visible UI, with an independent waiting process for Explorer recovery.
use desktop_bar_platform::{clipboard::local_destination, taskbar, util};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::windows::{
    fs::{MetadataExt, OpenOptionsExt},
    io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::CommandExt,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use windows::core::HSTRING;
use windows::Win32::Foundation::*;
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::*;

pub const PANIC: u32 = 101;
#[derive(Clone, Copy)]
struct Image {
    folder: &'static str,
    name: &'static str,
    bytes: &'static [u8],
}
const RECOVERY: Image = Image { folder: "Recovery", name: "desktop-bar-recovery.exe", bytes: include_bytes!(concat!(env!("OUT_DIR"), "/desktop-bar-recovery.exe")) };
const WIN_KEY: Image = Image { folder: "WindowsKey", name: "desktop-bar-win-key.exe", bytes: include_bytes!(concat!(env!("OUT_DIR"), "/desktop-bar-win-key.exe")) };

pub(crate) fn key_image() -> &'static [u8] {
    WIN_KEY.bytes
}

pub(crate) fn digest(bytes: &[u8]) -> io::Result<String> {
    use std::fmt::Write;
    let mut hash = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut hash) }.ok().map_err(io::Error::other)?;
    let mut key = String::with_capacity(64);
    for byte in hash {
        write!(key, "{byte:02x}").unwrap();
    }
    Ok(key)
}

fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

fn local(path: &Path) -> io::Result<()> {
    if !path.to_str().is_some_and(local_destination) {
        return Err(denied());
    }
    match path.symlink_metadata() {
        Ok(info) if info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(denied()),
    }
}

pub(crate) fn open_image(path: &Path) -> io::Result<(File, Vec<u8>)> {
    local(path)?;
    let mut file = File::options().read(true).share_mode(FILE_SHARE_READ.0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || meta.len() > 4 << 20 {
        return Err(denied());
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.map_err(io::Error::other)?;
    if info.nNumberOfLinks != 1 {
        return Err(denied());
    }
    let mut contents = Vec::with_capacity(meta.len() as usize);
    file.read_to_end(&mut contents)?;
    Ok((file, contents))
}

// Each helper version has its own path. A previous version can finish restoring
// Explorer while a new installation starts. Never overwrite an unexpected file.
fn prepare(base: &Path, image: Image) -> io::Result<(PathBuf, File)> {
    local(base)?;
    let root = base.join(image.folder);
    let folder = root.join(digest(image.bytes)?);
    local(&root)?;
    local(&folder)?;
    fs::create_dir_all(&folder)?;
    let path = folder.join(image.name);
    local(&path)?;
    if !path.try_exists()? {
        let temp = folder.join(format!("new-{}.tmp", std::process::id()));
        let mut file = File::options().write(true).create_new(true).share_mode(0).open(&temp)?;
        let result = file.write_all(image.bytes).and_then(|_| file.sync_all());
        drop(file);
        let published = result.and_then(|()| unsafe { MoveFileExW(&HSTRING::from(temp.as_os_str()), &HSTRING::from(path.as_os_str()), MOVEFILE_WRITE_THROUGH) }.map_err(io::Error::other));
        if let Err(error) = published {
            let _ = fs::remove_file(&temp);
            if !path.try_exists()? {
                return Err(error);
            }
        }
    }
    // Keep the file locked against replacement until the waiter confirms that
    // it owns a process handle. A stale image is never a launch candidate.
    let (lock, bytes) = open_image(&path)?;
    if bytes != image.bytes {
        return Err(denied());
    }
    Ok((path, lock))
}

/// Return true only when a verified helper could not yet be removed.
fn prune(root: &Path, image: Image, keep: Option<&Path>) -> bool {
    if local(root).is_err() {
        return false;
    }
    let Ok(entries) = fs::read_dir(root) else { return false };
    let mut busy = false;
    for entry in entries.flatten() {
        let dir = entry.path();
        if keep == Some(dir.as_path()) || local(&dir).is_err() {
            continue;
        }
        let name = entry.file_name();
        let Some(key) = name.to_str().filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())) else { continue };
        let path = dir.join(image.name);
        let Ok((lock, bytes)) = open_image(&path) else { continue };
        if digest(&bytes).ok().as_deref() != Some(key) {
            continue;
        }
        drop(lock);
        match fs::remove_file(path) {
            Ok(()) => {
                let _ = fs::remove_dir(dir);
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32) => busy = true,
            Err(_) => {}
        }
    }
    if keep.is_none() {
        let _ = fs::remove_dir(root);
    }
    busy
}

pub fn cleanup() {
    let base = util::data_dir();
    if local(&base).is_ok() {
        // Uninstall only. The waiter can still be finishing native auto-hide.
        for attempt in 0..=25 {
            let recovering = prune(&base.join(RECOVERY.folder), RECOVERY, None);
            let assisting = prune(&base.join(WIN_KEY.folder), WIN_KEY, None);
            if !(recovering || assisting) || attempt == 25 {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Extract only on request. Keep the verified file locked through the
/// Windows approval prompt and until the new process reports ready.
pub fn windows_key() -> io::Result<(PathBuf, File)> {
    let base = util::data_dir();
    let (path, lock) = prepare(&base, WIN_KEY)?;
    prune(&base.join(WIN_KEY.folder), WIN_KEY, path.parent());
    Ok((path, lock))
}

pub fn start() -> windows::core::Result<()> {
    let base = util::data_dir();
    let (path, lock) = prepare(&base, RECOVERY)?;
    // Private inherited handles cannot be guessed or reused by a different PID.
    // The event makes startup fail closed if the waiter cannot attach.
    let parent = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, std::process::id())? };
    let parent = unsafe { OwnedHandle::from_raw_handle(parent.0) };
    let event = unsafe { CreateEventW(None, true, false, None)? };
    let ready = unsafe { OwnedHandle::from_raw_handle(event.0) };
    let mut child = Command::new(&path)
        .arg("--detach")
        .env("DESKTOP_BAR_RECOVERY_INSTANCE", instance_name().to_os_string())
        .creation_flags(CREATE_NEW_PROCESS_GROUP.0 | DETACHED_PROCESS.0)
        .stdin(Stdio::from(parent))
        .stdout(Stdio::from(ready.try_clone()?))
        .stderr(Stdio::null())
        .spawn()?;
    let result = unsafe { WaitForSingleObject(event, 5000) };
    drop(lock);
    let _ = child.try_wait();
    if result != WAIT_OBJECT_0 {
        return Err(E_FAIL.into());
    }
    prune(&base.join(RECOVERY.folder), RECOVERY, path.parent());
    Ok(())
}

fn should_restart(code: u32, lived: Duration) -> bool {
    let stopped = [STATUS_CONTROL_C_EXIT, STATUS_DLL_INIT_FAILED_LOGOFF, STATUS_SYSTEM_SHUTDOWN].iter().any(|s| s.0 as u32 == code);
    !stopped && lived > Duration::from_secs(60) && (code == PANIC || code >= 0xC000_0000)
}

/// Only the waiter requests recovery. Do not compete with a newer instance.
/// Explorer restoration is intentionally done by the existing platform code.
pub fn recover() {
    let mut args = std::env::args().skip(2);
    let (Some(code), Some(seconds)) = (args.next().and_then(|s| s.parse().ok()), args.next().and_then(|s| s.parse().ok())) else { return };
    let settled = args.next().as_deref() == Some("--settle");
    if running() {
        return;
    }
    desktop_bar_platform::wins::FrameEdges::recover();
    desktop_bar_platform::banners::restore();
    taskbar::restore();
    let second = Duration::from_secs(1);
    if !settled {
        std::thread::sleep(second * 2);
    }
    if running() {
        return;
    }
    taskbar::settle();
    if should_restart(code, Duration::from_secs(seconds)) && !running() && std::env::current_exe().and_then(|exe| Command::new(exe).spawn()).is_ok() {
        return;
    }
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
    fn extraction_and_cleanup_only_trust_the_expected_local_file() {
        // Test the executable as inert data in an isolated folder. Neither a
        // process nor Explorer is involved.
        let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let base = std::env::temp_dir().join(format!("desktop-bar-test-{}-{id}", std::process::id()));
        fs::create_dir(&base).unwrap();
        for image in [RECOVERY, WIN_KEY] {
            let root = base.join(image.folder);
            let (path, lock) = prepare(&base, image).unwrap();
            assert_eq!(fs::read(&path).unwrap(), image.bytes);
            assert!(fs::write(&path, b"replace").is_err());
            assert!(prune(&root, image, None));
            assert!(path.exists());
            drop(lock);
            let alias = base.join("alias");
            fs::hard_link(&path, &alias).unwrap();
            assert!(prepare(&base, image).is_err());
            prune(&root, image, None);
            assert!(path.exists());
            fs::remove_file(alias).unwrap();
            drop(prepare(&base, image).unwrap());
            prune(&root, image, path.parent());
            assert!(path.exists());
            fs::write(&path, b"unexpected data").unwrap();
            assert!(prepare(&base, image).is_err());
            prune(&root, image, None);
            assert_eq!(fs::read(&path).unwrap(), b"unexpected data");
            fs::remove_file(&path).unwrap();
            drop(prepare(&base, image).unwrap());
            assert!(!prune(&root, image, None));
            assert!(!root.exists());
        }
        fs::remove_dir(base).unwrap();
    }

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
