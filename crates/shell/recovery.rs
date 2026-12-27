//! A dedicated, low-memory waiter. No UI, network client, clipboard or settings.
//! Built into the main program by build.rs, independently of Cargo's dependency graph.
#![windows_subsystem = "windows"]

use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::windows::{
    ffi::{OsStrExt, OsStringExt},
    fs::{MetadataExt, OpenOptionsExt},
    io::{BorrowedHandle, RawHandle},
    process::CommandExt,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const DETACHED: u32 = 0x200 | 0x8; // CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS
const READ_SHARE: u32 = 1;
const OPEN_REPARSE: u32 = 0x0020_0000;
const REPARSE: u32 = 0x400;
const STD_INPUT: u32 = -10i32 as u32;
const STD_OUTPUT: u32 = -11i32 as u32;
const INSTANCE: &str = "DESKTOP_BAR_RECOVERY_INSTANCE";

#[link(name = "kernel32")]
extern "system" {
    fn GetStdHandle(slot: u32) -> RawHandle;
    fn GetProcessId(process: RawHandle) -> u32;
    fn QueryFullProcessImageNameW(process: RawHandle, flags: u32, name: *mut u16, size: *mut u32) -> i32;
    fn GetExitCodeProcess(process: RawHandle, code: *mut u32) -> i32;
    fn GetCurrentProcess() -> RawHandle;
    fn OpenMutexW(access: u32, inherit: i32, name: *const u16) -> RawHandle;
    fn CloseHandle(handle: RawHandle) -> i32;
    fn SetProcessWorkingSetSize(process: RawHandle, low: usize, high: usize) -> i32;
    fn WaitForSingleObject(object: RawHandle, millis: u32) -> u32;
    fn SetEvent(event: RawHandle) -> i32;
}

// When the user has already restarted the UI, the new instance owns any
// outstanding recovery. Do not even start a recovery command in that case.
fn relaunched() -> bool {
    let Some(name) = std::env::var_os(INSTANCE) else { return false };
    let name: Vec<_> = name.encode_wide().chain([0]).collect();
    let handle = unsafe { OpenMutexW(0x0010_0000, 0, name.as_ptr()) }; // SYNCHRONIZE
    if handle.is_null() {
        return false;
    }
    unsafe { CloseHandle(handle) };
    true
}

#[repr(C)]
#[derive(Default)]
struct AppBarData {
    size: u32,
    hwnd: usize,
    callback: u32,
    edge: u32,
    rect: [i32; 4],
    param: isize,
}
#[link(name = "shell32")]
extern "system" {
    fn SHAppBarMessage(message: u32, data: *mut AppBarData) -> usize;
}

fn native_auto_hide() -> bool {
    let mut data = AppBarData { size: size_of::<AppBarData>() as u32, ..Default::default() };
    unsafe { SHAppBarMessage(4, &mut data) & 1 != 0 } // ABM_GETSTATE, ABS_AUTOHIDE
}

// The launcher passes a restricted process handle and a private readiness
// event as the two inherited standard handles. Neither is a pipe or a filename.
fn forward(slot: u32) -> Option<Stdio> {
    let handle = unsafe { GetStdHandle(slot) };
    if handle.is_null() || handle as isize == -1 {
        return None;
    }
    let copy = unsafe { BorrowedHandle::borrow_raw(handle) }.try_clone_to_owned().ok()?;
    Some(Stdio::from(copy))
}

fn detach(me: &Path) -> Option<()> {
    // The intermediate helper exits so ending the bar's process tree cannot
    // also end the independent waiter. If creation fails we can wait here.
    Command::new(me).arg("--wait").creation_flags(DETACHED).stdin(forward(STD_INPUT)?).stdout(forward(STD_OUTPUT)?).stderr(Stdio::null()).spawn().ok()?;
    Some(())
}

fn image(process: RawHandle) -> Option<PathBuf> {
    let mut data = vec![0u16; 32_768];
    let mut n = data.len() as u32;
    if unsafe { QueryFullProcessImageNameW(process, 0, data.as_mut_ptr(), &mut n) } == 0 {
        return None;
    }
    let path = PathBuf::from(OsString::from_wide(&data[..n as usize]));
    path.is_absolute().then_some(path)
}

// A recovery command may only be run from the exact same file that was
// running when the waiter started. Locked reads reject both replacements
// and reparse points. Never launch a path supplied as an argument.
#[repr(C)]
#[derive(Default)]
struct FileInfo {
    attributes: u32,
    times: [u32; 6],
    volume: u32,
    size: [u32; 2],
    links: u32,
    index: [u32; 2],
}
#[link(name = "kernel32")]
extern "system" {
    fn GetFileInformationByHandle(file: RawHandle, data: *mut FileInfo) -> i32;
}
fn identity(file: &fs::File) -> Option<(u32, [u32; 2])> {
    use std::os::windows::io::AsRawHandle;
    let mut info = FileInfo::default();
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    (ok != 0 && info.attributes & REPARSE == 0).then_some((info.volume, info.index))
}

fn recover(launcher: &Path, me: &Path, original: (u32, [u32; 2]), code: u32, lived: Duration, settled: bool) -> Option<()> {
    let mut file = fs::File::options().read(true).share_mode(READ_SHARE).custom_flags(OPEN_REPARSE).open(launcher).ok()?;
    if identity(&file)? != original {
        return None;
    }
    let info = file.metadata().ok()?;
    if !info.is_file() || info.file_attributes() & REPARSE != 0 || info.len() > 40 << 20 {
        return None;
    }
    let helper = fs::read(me).ok()?;
    let mut contents = Vec::with_capacity(info.len() as usize);
    file.read_to_end(&mut contents).ok()?;
    if helper.is_empty() || !contents.windows(helper.len()).any(|b| b == helper) {
        return None;
    }
    let mut cmd = Command::new(launcher);
    cmd.env_remove(INSTANCE).arg("--recover").arg(code.to_string()).arg(lived.as_secs().to_string());
    if settled {
        cmd.arg("--settle");
    }
    cmd.creation_flags(DETACHED).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()?;
    Some(())
}

fn run() -> Option<()> {
    let me = std::env::current_exe().ok()?;
    let mut args = std::env::args_os().skip(1);
    let mode = args.next()?;
    if args.next().is_some() || (mode != "--detach" && mode != "--wait") {
        return None;
    }
    let process = unsafe { GetStdHandle(STD_INPUT) };
    let ready = unsafe { GetStdHandle(STD_OUTPUT) };
    let pid = unsafe { GetProcessId(process) };
    if pid == 0 || pid == std::process::id() {
        return None;
    }
    if mode == "--detach" && detach(&me).is_some() {
        return Some(());
    }
    let launcher = image(process)?;
    // Allow rename for an update but never permit writes in place while
    // the UI lives. Drop this reference immediately on normal shutdown.
    let original = fs::File::options().read(true).share_mode(READ_SHARE | 4).custom_flags(OPEN_REPARSE).open(&launcher).ok()?;
    let key = identity(&original)?;
    let note = me.parent()?.parent()?.parent()?.join("taskbar.txt");
    let started = Instant::now();
    let mut code = 1;
    unsafe {
        if SetEvent(ready) == 0 {
            return None;
        }
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        if WaitForSingleObject(process, u32::MAX) != 0 {
            return None;
        }
        let _ = GetExitCodeProcess(process, &mut code);
    }
    let lived = started.elapsed();
    drop(original);
    if relaunched() {
        return Some(());
    }
    let restored = !note.try_exists().unwrap_or(true);
    if restored && code == 0 {
        // Do not hold the UI image lock while Explorer finishes its native
        // auto-hide animation. This delay never applies to the normal taskbar.
        if !native_auto_hide() {
            return Some(());
        }
        std::thread::sleep(Duration::from_secs(2));
        if relaunched() {
            return Some(());
        }
    }
    recover(&launcher, &me, key, code, lived, restored && code == 0)
}

fn main() {
    if run().is_none() {
        std::process::exit(1);
    }
}
