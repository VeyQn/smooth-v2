//! An explicit, verified upgrade hands the single instance to its successor.
//! No paths or process IDs come from a file, a command line or a network response.
use crate::update::{product_version, version};
use desktop_bar_platform::clipboard::local_path;
use std::fs::File;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Console::*;
use windows::Win32::System::Threading::*;

pub const ARG: &str = "--after-update";

fn event() -> io::Result<OwnedHandle> {
    let handle = unsafe { CreateEventW(None, true, false, None) }.map_err(io::Error::other)?;
    Ok(unsafe { OwnedHandle::from_raw_handle(handle.0) })
}

/// The new image is still pinned against substitution by update::install_at.
/// Neither side has to guess how long the other one will take to exit.
pub fn launch(path: &Path) -> io::Result<()> {
    let parent = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, std::process::id()) }.map_err(io::Error::other)?;
    let parent = unsafe { OwnedHandle::from_raw_handle(parent.0) };
    let ready = event()?;
    let go = event()?;
    let child = Command::new(path).arg(ARG).stdin(Stdio::from(parent)).stdout(Stdio::from(ready.try_clone()?)).stderr(Stdio::from(go.try_clone()?)).spawn()?;
    let signals = [HANDLE(ready.as_raw_handle()), HANDLE(child.as_raw_handle())];
    if unsafe { WaitForMultipleObjects(&signals, false, 8000) } != WAIT_OBJECT_0 {
        // No go signal means even a late child must exit without taking over.
        return Err(io::Error::other("The replacement did not acknowledge startup"));
    }
    unsafe { SetEvent(HANDLE(go.as_raw_handle())) }.map_err(io::Error::other)
}

#[derive(PartialEq, Debug)]
struct Identity(u32, u32, u32);

fn identity(file: &File) -> Option<Identity> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
    (info.nNumberOfLinks == 1 && info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY).0 == 0).then_some(Identity(
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

pub fn same_image(a: &File, b: &File) -> bool {
    identity(a).is_some_and(|id| identity(b) == Some(id))
}

/// Keep the old image available until the replacement has created its host,
/// graphics and recovery process. Refuse a renamed, linked or substituted file.
pub struct Previous {
    path: PathBuf,
    original: File,
}

impl Previous {
    fn capture(exe: &Path, running: crate::update::Version) -> Option<Self> {
        let path = exe.with_extension("previous.exe");
        if !local_path(path.to_str()?) {
            return None;
        }
        let original = File::options().read(true).share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(&path).ok()?;
        identity(&original)?;
        (product_version(&path)? < running).then_some(Self { path, original })
    }

    /// Mark only the exact displaced file for deletion by its handle.
    pub fn retire(self) {
        if !self.path.to_str().is_some_and(local_path) {
            return;
        }
        let Ok(old) = File::options().access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0).share_mode(FILE_SHARE_READ.0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(&self.path) else { return };
        if same_image(&self.original, &old) {
            let info = FILE_DISPOSITION_INFO { DeleteFile: true };
            let _ = unsafe { SetFileInformationByHandle(HANDLE(old.as_raw_handle()), FileDispositionInfo, (&raw const info).cast(), size_of_val(&info) as u32) };
        }
    }
}

/// Private inherited handles are the same mechanism used by the recovery
/// helper. Passing the flag by hand cannot stop another instance or start one.
pub fn accept() -> Option<Previous> {
    let exe = std::env::current_exe().ok()?;
    let running = version(env!("CARGO_PKG_VERSION"))?;
    unsafe {
        let parent = GetStdHandle(STD_INPUT_HANDLE).ok()?;
        let ready = GetStdHandle(STD_OUTPUT_HANDLE).ok()?;
        let go = GetStdHandle(STD_ERROR_HANDLE).ok()?;
        let pid = GetProcessId(parent);
        if pid == 0 || pid == std::process::id() || WaitForSingleObject(parent, 0) != WAIT_TIMEOUT || product_version(&exe) != Some(running) {
            return None;
        }
        let previous = Previous::capture(&exe, running)?;
        SetEvent(ready).ok()?;
        if WaitForMultipleObjects(&[go, parent], false, 10000) != WAIT_OBJECT_0 || WaitForSingleObject(parent, 30000) != WAIT_OBJECT_0 {
            return None;
        }
        let mut code = 1;
        GetExitCodeProcess(parent, &mut code).ok()?;
        if code != 0 || product_version(&exe) != Some(running) {
            return None;
        }
        for (slot, handle) in [(STD_INPUT_HANDLE, parent), (STD_OUTPUT_HANDLE, ready), (STD_ERROR_HANDLE, go)] {
            if SetStdHandle(slot, HANDLE::default()).is_ok() {
                let _ = CloseHandle(handle);
            }
        }
        Some(previous)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn retiring_only_deletes_the_exact_older_image() -> io::Result<()> {
        let Some(path) = std::env::var_os("DESKTOP_BAR_VERIFY_EXE") else { return Ok(()) };
        let dir = std::env::temp_dir().join(format!("desktop-bar-retire-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let exe = dir.join("desktop-bar.exe");
        let backup = exe.with_extension("previous.exe");
        fs::copy(path, &backup)?;
        let current = product_version(&backup).unwrap();
        assert!(Previous::capture(&exe, current).is_none());
        let newer = (current.0 + 1, 0, 0);
        let old = Previous::capture(&exe, newer).unwrap();
        let saved = dir.join("saved.exe");
        fs::rename(&backup, &saved)?;
        fs::copy(&saved, &backup)?;
        old.retire();
        assert!(backup.exists() && saved.exists());
        let link = dir.join("link.exe");
        fs::hard_link(&backup, &link)?;
        assert!(Previous::capture(&exe, newer).is_none());
        fs::remove_file(link)?;
        Previous::capture(&exe, newer).unwrap().retire();
        assert!(!backup.exists());
        fs::remove_file(saved)?;
        fs::remove_dir(dir)
    }
}
