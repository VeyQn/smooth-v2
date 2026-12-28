//! Only stable releases of this fork are eligible. Checks never authorize a
//! restart. The single user action verifies the staged image again and starts
//! its successor before the current bar agrees to exit.
use crate::jobs::{Link, Msg};
use desktop_bar_platform::{
    clipboard::{local_destination, local_path},
    web,
};
use serde_json::Value;
use std::fs;
use std::io::{self, Read, Seek, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use windows::core::HSTRING;
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows::Win32::Storage::FileSystem::*;

const FILE: &str = "desktop-bar.exe";
pub type Version = (u32, u32, u32);

pub fn label((a, b, c): Version) -> String {
    format!("{a}.{b}.{c}")
}

pub fn version(s: &str) -> Option<Version> {
    let mut parts = s.split('.');
    let (a, b, c): Version = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    (s == format!("{a}.{b}.{c}")).then_some((a, b, c))
}

/// A small, local receipt is informational only. Recovery never treats
/// the receipt as trusted release metadata or an instruction to run a file.
fn receipt() -> std::path::PathBuf {
    desktop_bar_platform::util::data_dir().join("pending-update.txt")
}

fn record(path: &Path, target: Option<Version>) -> io::Result<()> {
    if !local_destination(&path.to_string_lossy()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if let Some(v) = target {
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        stage(&tmp, label(v).as_bytes(), || move_file(&tmp, path, true))
    } else if path.try_exists()? {
        fs::remove_file(path)
    } else {
        Ok(())
    }
}

fn outstanding(path: &Path, running: Version) -> Option<Version> {
    if !local_path(path.to_str()?) || fs::symlink_metadata(path).ok()?.len() > 32 {
        return None;
    }
    let mut value = String::new();
    fs::File::open(path).ok()?.take(33).read_to_string(&mut value).ok()?;
    version(&value).filter(|v| *v > running)
}

fn sha256(bytes: &[u8]) -> Option<[u8; 32]> {
    let mut hash = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut hash) }.is_ok().then_some(hash)
}

struct Release {
    id: u64,
    size: usize,
    hash: [u8; 32],
    version: Version,
}

fn release(json: &Value) -> Option<Release> {
    if json["draft"].as_bool()? || json["prerelease"].as_bool()? {
        return None;
    }
    let repo = web::REPOSITORY;
    let tag = json["tag_name"].as_str()?;
    let version = version(tag.strip_prefix('v')?)?;
    if json["html_url"].as_str()? != format!("https://github.com/{repo}/releases/tag/{tag}") {
        return None;
    }
    let mut matches = json["assets"].as_array()?.iter().filter(|a| a["name"] == FILE);
    let asset = matches.next()?;
    let id = asset["id"].as_u64()?;
    let size = usize::try_from(asset["size"].as_u64()?).ok()?;
    if matches.next().is_some()
        || id == 0
        || !(1..=web::MAX_ASSET_SIZE).contains(&size)
        || asset["state"] != "uploaded"
        || asset["url"].as_str()? != format!("https://api.github.com/repos/{repo}/releases/assets/{id}")
        || asset["browser_download_url"].as_str()? != format!("https://github.com/{repo}/releases/download/{tag}/{FILE}")
    {
        return None;
    }
    let hex = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut hash = [0; 32];
    for (i, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..][..2], 16).ok()?;
    }
    Some(Release { id, size, hash, version })
}

/// The rest of the app can hold or discard this, but cannot supply its own bytes.
pub struct Package {
    release: Release,
    image: Image,
}

enum Image {
    Fresh(Vec<u8>),
    Held(fs::File),
}

impl Package {
    pub fn version(&self) -> String {
        label(self.release.version)
    }

    /// Do not retain a whole executable in the UI working set for days.
    /// The temporary image has no executable extension and no other open
    /// handles. Windows removes it on cancellation, exit or a crash.
    fn hold(&mut self, dir: &Path) -> io::Result<()> {
        let Image::Fresh(bytes) = &self.image else { return Ok(()) };
        let path = dir.join(format!("update-{}-{}.partial", std::process::id(), self.release.id));
        if !local_destination(&path.to_string_lossy()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut file = fs::File::options().create_new(true).read(true).write(true).share_mode(0).custom_flags((FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT).0).open(path)?;
        file.write_all(bytes)?;
        file.flush()?;
        self.image = Image::Held(file);
        Ok(())
    }

    fn stage(&self, path: &Path, use_file: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        match &self.image {
            Image::Fresh(bytes) => stage(path, bytes, use_file),
            Image::Held(file) => {
                let mut file = file;
                file.rewind()?;
                stage_reader(path, file.take(self.release.size as u64), use_file)
            }
        }
    }
}

pub enum Outcome {
    Available(Package),
    Current,
    Failed,
}

/// Automatic and manual checks lead to the same button. An ordinary quit
/// never installs an update. Only approve() may start a handoff.
#[derive(Default)]
pub enum Status {
    Disabled,
    #[default]
    Idle,
    Checking,
    Current,
    Failed,
    Ready(Package),
    Installing(Package),
}

#[derive(Default)]
pub struct Updates {
    pub status: Status,
    request: u64,
    pub interrupted: Option<Version>,
    pub retry: bool,
}

impl Updates {
    pub fn resume(&mut self) {
        let path = receipt();
        if let Some(running) = version(env!("CARGO_PKG_VERSION")) {
            self.interrupted = outstanding(&path, running);
            if self.interrupted.is_none() && outstanding(&path, (0, 0, 0)).is_some() {
                let _ = record(&path, None);
            }
        }
    }

    pub fn begin(&mut self, start: impl FnOnce(u64) -> bool) {
        if matches!(self.status, Status::Idle | Status::Current | Status::Failed) {
            self.request = self.request.wrapping_add(1);
            self.status = if start(self.request) { Status::Checking } else { Status::Failed };
        }
    }

    pub fn reset(&mut self) {
        if !matches!(self.status, Status::Disabled) {
            self.status = Status::Idle;
            self.retry = false;
        }
    }

    /// Return true only for a newly available automatic download. Stale
    /// completions may neither replace a package nor announce one.
    pub fn finish(&mut self, request: u64, result: Outcome, automatic: bool) -> bool {
        if request != self.request || !matches!(self.status, Status::Checking) {
            return false;
        }
        self.status = match result {
            Outcome::Available(package) => Status::Ready(package),
            Outcome::Current => Status::Current,
            Outcome::Failed => Status::Failed,
        };
        automatic && self.ready().is_some()
    }

    pub fn approve(&mut self) -> bool {
        if !matches!(self.status, Status::Ready(_)) {
            return false;
        }
        let Status::Ready(package) = std::mem::take(&mut self.status) else { unreachable!() };
        self.status = Status::Installing(package);
        self.retry = false;
        true
    }

    pub fn installing(&self) -> bool {
        matches!(self.status, Status::Installing(_))
    }

    pub fn next_check_ms(&self) -> Option<u64> {
        match self.status {
            Status::Current => Some(4 * 60 * 60_000),
            Status::Failed => Some(15 * 60_000),
            _ => None,
        }
    }

    pub fn failed_install(&mut self) {
        self.status = match std::mem::take(&mut self.status) {
            Status::Installing(package) => {
                self.retry = true;
                Status::Ready(package)
            }
            other => other,
        };
    }

    pub fn ready(&self) -> Option<&Package> {
        match &self.status {
            Status::Ready(package) => Some(package),
            _ => None,
        }
    }

    pub fn restart(&self) -> io::Result<()> {
        let Status::Installing(package) = &self.status else { return Err(io::ErrorKind::InvalidInput.into()) };
        let current = version(env!("CARGO_PKG_VERSION")).ok_or(io::ErrorKind::InvalidData)?;
        let running = std::env::current_exe()?;
        let exe = crate::install::update_destination(&running, current);
        let installed = product_version(&exe).filter(|v| *v <= current).ok_or(io::ErrorKind::InvalidData)?;
        // A receipt is only a version number. Never use it to choose a
        // launch path or to infer approval after a crash.
        let _ = record(&receipt(), Some(package.release.version));
        install_at(package, &exe, installed, crate::restart::launch)?;
        crate::install::updated(&exe, package.release.version);
        Ok(())
    }
}

impl Release {
    fn verify(self, bytes: Vec<u8>) -> Option<Package> {
        if bytes.len() != self.size || sha256(&bytes)? != self.hash {
            return None;
        }
        Some(Package { release: self, image: Image::Fresh(bytes) })
    }
}

fn download(current: &str, metadata: Option<Vec<u8>>, fetch: impl FnOnce(u64, usize) -> Option<Vec<u8>>) -> Outcome {
    let json = metadata.and_then(|raw| serde_json::from_slice(&raw).ok());
    let (Some(current), Some(details)) = (version(current), json.as_ref().and_then(release)) else {
        return Outcome::Failed;
    };
    // Only valid metadata from this fork can establish that we're up to date.
    if details.version <= current {
        return Outcome::Current;
    }
    fetch(details.id, details.size).and_then(|bytes| details.verify(bytes)).map_or(Outcome::Failed, Outcome::Available)
}

/// False means no worker was started and no completion will arrive.
pub fn check(link: &Link, id: u64) -> bool {
    let link = link.clone();
    std::thread::Builder::new()
        .name("updates".into())
        .stack_size(512 * 1024)
        .spawn(move || {
            let mut outcome = download(env!("CARGO_PKG_VERSION"), web::release_metadata().ok(), |id, size| web::release_asset(id, size).ok());
            if let Outcome::Available(p) = &mut outcome {
                // A read-only portable profile can still use the in-memory
                // path. Never reuse an arbitrary file left on disk.
                let _ = p.hold(&desktop_bar_platform::util::data_dir());
            }
            link.send(Msg::Update(id, outcome));
        })
        .is_ok()
}

// Check the product metadata emitted by build.rs. An existing backup is only
// eligible for rotation if it is an older Desktop Bar binary.
pub fn product_version(path: &Path) -> Option<Version> {
    let info = fs::symlink_metadata(path).ok()?;
    if !info.is_file() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return None;
    }
    // The version APIs may return this process's mapped resources when
    // called with its original launch path, even after a successful swap.
    // Ask for the resolved file, keeping the on-disk checks above.
    let path = HSTRING::from(path.canonicalize().ok()?.as_os_str());
    unsafe {
        let mut kind = 0;
        GetBinaryTypeW(&path, &mut kind).ok()?;
        // SCS_64BIT_BINARY or SCS_32BIT_BINARY, matching the running program.
        if kind != if cfg!(target_pointer_width = "64") { 6 } else { 0 } {
            return None;
        }
        let size = GetFileVersionInfoSizeW(&path, None);
        if !(1..=1 << 20).contains(&size) {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr().cast()).ok()?;
        let field = |name: &str| {
            // winresource writes neutral-language UTF-16 strings.
            let key = HSTRING::from(format!(r"\StringFileInfo\000004b0\{name}"));
            let (mut ptr, mut count) = (std::ptr::null_mut(), 0);
            VerQueryValueW(data.as_ptr().cast(), &key, &mut ptr, &mut count).ok().ok()?;
            let offset = (ptr as usize).checked_sub(data.as_ptr() as usize)?;
            let field = data.get(offset..)?.get(..(count as usize).checked_mul(2)?)?;
            let wide: Vec<_> = field.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect();
            String::from_utf16(wide.strip_suffix(&[0])?).ok()
        };
        if field("ProductName")? != desktop_bar_core::APP || field("OriginalFilename")? != FILE {
            return None;
        }
        version(&field("ProductVersion")?)
    }
}

/// Stage beside the app. Only clean up a file this call created.
fn stage(path: &Path, bytes: &[u8], use_file: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    stage_reader(path, bytes, use_file)
}

fn stage_reader(path: &Path, mut reader: impl Read, use_file: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    let mut file = fs::File::options().write(true).create_new(true).share_mode(0).open(path)?;
    let written = io::copy(&mut reader, &mut file).and_then(|_| file.sync_all());
    drop(file);
    written.and_then(|_| use_file()).inspect_err(|_| drop(fs::remove_file(path)))
}

fn move_file(from: &Path, to: &Path, rotate: bool) -> io::Result<()> {
    let mut flags = MOVEFILE_WRITE_THROUGH;
    if rotate {
        flags |= MOVEFILE_REPLACE_EXISTING;
    }
    unsafe { MoveFileExW(&HSTRING::from(from.as_os_str()), &HSTRING::from(to.as_os_str()), flags) }.map_err(io::Error::other)
}

/// Windows allows renaming a running executable. Keep the backup until
/// the successor starts. Never overwrite a file that appears at the app path.
fn replace(exe: &Path, staged: &Path, backup: &Path) -> io::Result<()> {
    let rotate = backup.try_exists()?;
    if rotate && !matches!((product_version(backup), product_version(exe)), (Some(old), Some(now)) if old < now) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "Unexpected backup file"));
    }
    move_file(exe, backup, rotate)?;
    if let Err(error) = move_file(staged, exe, false) {
        move_file(backup, exe, false)?;
        return Err(error);
    }
    Ok(())
}

fn verified_file(staged: &Path, release: &Release) -> io::Result<fs::File> {
    let mut file = fs::File::options().read(true).share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(staged)?;
    let info = file.metadata()?;
    if info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || info.len() != release.size as u64 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Unexpected staged file"));
    }
    let mut bytes = Vec::with_capacity(release.size);
    io::Read::read_to_end(&mut file, &mut bytes)?;
    if sha256(&bytes) != Some(release.hash) || product_version(staged) != Some(release.version) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Update did not pass verification"));
    }
    Ok(file)
}

/// The verified staging handle stays open without write sharing. Prove
/// that its file is still at the destination without asking the old
/// process to re-read its own mapped version after the rename.
fn pin_replacement(path: &Path, verified: &fs::File, share: u32) -> io::Result<fs::File> {
    let pin = fs::File::options().read(true).share_mode(share).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path)?;
    if !crate::restart::same_image(verified, &pin) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Unexpected replacement file"));
    }
    Ok(pin)
}

fn install_at(package: &Package, exe: &Path, current: Version, launch: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    if !local_path(&exe.to_string_lossy()) || package.release.version <= current || product_version(exe) != Some(current) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Unexpected application path or version"));
    }
    let staged = exe.with_extension(format!("new-{}.exe", std::process::id()));
    let backup = exe.with_extension("previous.exe");
    package.stage(&staged, || {
        // Keep the verified file locked against writes through the swap.
        let verified = verified_file(&staged, &package.release)?;
        if product_version(exe) != Some(current) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        replace(exe, &staged, &backup)?;
        // Pin the final path against writes and renames through CreateProcess
        // and the child's acknowledgement. A blocked launch is recoverable
        // while the original bar still owns its windows and instance lock.
        let start = || {
            let _pin = pin_replacement(exe, &verified, FILE_SHARE_READ.0)?;
            launch(exe)
        };
        if let Err(error) = start() {
            // Never roll a different file back over a concurrent installation.
            let _lock = pin_replacement(exe, &verified, (FILE_SHARE_READ | FILE_SHARE_DELETE).0)?;
            if product_version(&backup) != Some(current) {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            move_file(exe, &staged, false)?;
            if let Err(restore) = move_file(&backup, exe, false) {
                let _ = move_file(&staged, exe, false);
                return Err(restore);
            }
            return Err(error);
        }
        Ok(())
    })
}

/// An exiting host can apply a pending update, so check again after it exits.
pub fn install_target(path: &Path, incoming: Version) -> io::Result<Option<Version>> {
    if local_destination(&path.to_string_lossy()) {
        if !path.try_exists()? {
            return Ok(None);
        }
        if let Some(old) = product_version(path).filter(|v| *v <= incoming) {
            return Ok(Some(old));
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "The installation path is unsafe or contains a different or newer application"))
}

/// Publish only this image to the per-user installation. Never copy over a file
/// in place. Hold a read lock on the exact installed bytes through process start.
pub fn install_copy(source: &Path, target: &Path, incoming: Version) -> io::Result<fs::File> {
    let lock = |path: &Path| fs::File::options().read(true).share_mode(FILE_SHARE_READ.0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path);
    let image = lock(source)?;
    if product_version(source) != Some(incoming) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Unexpected source application"));
    }
    if source == target {
        return Ok(image);
    }
    let bytes = fs::read(source)?;
    let staged = target.with_extension(format!("install-{}.exe", std::process::id()));
    let backup = target.with_extension(format!("old-{}.exe", std::process::id()));
    let previous = install_target(target, incoming)?;
    stage(&staged, &bytes, || {
        if previous.is_some() {
            move_file(target, &backup, false)?;
        }
        // A competing installer may have changed the destination. Check the
        // actual displaced image and never overwrite a racing file.
        let swap = if previous.is_some() && product_version(&backup) != previous {
            Err(io::Error::new(io::ErrorKind::AlreadyExists, "The installed application changed"))
        } else {
            move_file(&staged, target, false)
        };
        if swap.is_err() && previous.is_some() {
            move_file(&backup, target, false)?;
        }
        swap
    })?;
    let installed = lock(target)?;
    if !local_path(&target.to_string_lossy()) || product_version(target) != Some(incoming) || fs::read(target)? != bytes {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "The installed file did not match the application"));
    }
    if previous.is_some() && product_version(&backup) == previous {
        let _ = fs::remove_file(backup);
    }
    Ok(installed)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{SystemTime, UNIX_EPOCH};

    const ABC: &str = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn example() -> Value {
        json!({
            "draft": false, "prerelease": false, "tag_name": "v1.10.0",
            "html_url": "https://github.com/k1ri2o/smooth-v2/releases/tag/v1.10.0",
            "assets": [{
                "state": "uploaded", "name": "desktop-bar.exe", "id": 123, "size": 3, "digest": ABC,
                "url": "https://api.github.com/repos/k1ri2o/smooth-v2/releases/assets/123",
                "browser_download_url": "https://github.com/k1ri2o/smooth-v2/releases/download/v1.10.0/desktop-bar.exe"
            }]
        })
    }

    #[test]
    fn only_stable_versions_of_the_fork() {
        let mut j = example();
        assert_eq!(release(&j).unwrap().version, (1, 10, 0));
        for key in ["draft", "prerelease"] {
            for invalid in [Value::Bool(true), Value::Null] {
                j[key] = invalid;
                assert!(release(&j).is_none());
                j[key] = Value::Bool(false);
            }
        }
        for tag in ["1.10.0", "v01.10.0", "v1.10.0-rc.1", "v1.10.0+dev", "v1.10", "v1.10.0.0", "vv1.10.0", "v1.10.0 "] {
            j["tag_name"] = json!(tag);
            j["html_url"] = json!(format!("https://github.com/k1ri2o/smooth-v2/releases/tag/{tag}"));
            j["assets"][0]["browser_download_url"] = json!(format!("https://github.com/k1ri2o/smooth-v2/releases/download/{tag}/desktop-bar.exe"));
            assert!(release(&j).is_none(), "{tag}");
        }
    }

    #[test]
    fn current_and_older_releases_need_no_asset_download() {
        for current in ["1.10.0", "1.11.0"] {
            let outcome = download(current, Some(example().to_string().into_bytes()), |_, _| panic!("unexpected asset download"));
            assert!(matches!(outcome, Outcome::Current));
        }
    }

    #[test]
    fn failed_checks_never_report_up_to_date() {
        let mut other = example();
        other["html_url"] = json!("https://github.com/another/smooth-v2/releases/tag/v1.10.0");
        let mut broken = example();
        broken["assets"][0]["digest"] = Value::Null;
        for metadata in [None, Some(b"{".to_vec()), Some(other.to_string().into_bytes()), Some(broken.to_string().into_bytes())] {
            let outcome = download("1.10.0", metadata, |_, _| panic!("unexpected asset download"));
            assert!(matches!(outcome, Outcome::Failed));
        }
    }

    #[test]
    fn only_a_verified_newer_download_is_available() {
        let check = |bytes| {
            download("1.9.0", Some(example().to_string().into_bytes()), |id, size| {
                assert_eq!((id, size), (123, 3));
                bytes
            })
        };
        for invalid in [None, Some(b"ab".to_vec()), Some(b"abd".to_vec())] {
            assert!(matches!(check(invalid), Outcome::Failed));
        }
        let Outcome::Available(package) = check(Some(b"abc".to_vec())) else { panic!("valid release rejected") };
        assert_eq!(package.version(), "1.10.0");
    }

    pub(crate) fn verified() -> Outcome {
        download("1.9.0", Some(example().to_string().into_bytes()), |_, _| Some(b"abc".to_vec()))
    }

    #[test]
    fn every_download_waits_for_one_click_even_with_automatic_checks() {
        for background in [true, false] {
            let mut u = Updates::default();
            u.begin(|_| true);
            u.begin(|_| panic!("duplicate request"));
            assert_eq!(u.finish(u.request, verified(), background), background);
            assert!(!u.finish(u.request, Outcome::Current, true), "duplicate response");
            assert_eq!(u.next_check_ms(), None);
            assert_eq!(u.ready().unwrap().version(), "1.10.0");
            assert!(!u.installing());
            u.begin(|_| panic!("already downloaded"));
            assert!(u.approve());
            assert!(!u.approve());
            assert!(u.installing());
            assert_eq!(u.next_check_ms(), None);
            u.failed_install();
            assert!(u.retry);
            assert!(!u.installing());
            assert!(u.approve(), "failed launch must be retryable");
            assert!(!u.retry);
            u.reset();
            assert!(u.ready().is_none());
            assert!(!u.approve());
        }
    }

    #[test]
    fn cancelled_checks_cannot_populate_a_later_request() {
        let mut u = Updates::default();
        u.begin(|_| true);
        let cancelled = u.request;
        u.reset();
        u.begin(|_| true);
        u.finish(cancelled, verified(), true);
        assert!(matches!(u.status, Status::Checking));
        u.finish(u.request, verified(), true);
        assert!(u.ready().is_some());
        u.reset();
        u.finish(u.request, verified(), true);
        assert!(u.ready().is_none());
    }

    #[test]
    fn failed_checks_can_retry_but_trial_sessions_stay_offline() {
        let mut u = Updates::default();
        u.begin(|_| false);
        assert!(matches!(u.status, Status::Failed));
        assert_eq!(u.next_check_ms(), Some(15 * 60_000));
        u.begin(|_| true);
        assert_eq!(u.next_check_ms(), None);
        u.finish(u.request, Outcome::Current, false);
        assert!(matches!(u.status, Status::Current));
        assert_eq!(u.next_check_ms(), Some(4 * 60 * 60_000));
        u.status = Status::Disabled;
        u.reset();
        u.begin(|_| panic!("disabled"));
        u.finish(u.request, verified(), true);
        assert!(matches!(u.status, Status::Disabled));
        assert_eq!(u.next_check_ms(), None);
    }

    #[test]
    fn reject_unexpected_assets_and_incomplete_metadata() {
        for (key, value) in [
            ("name", json!("different.exe")),
            ("state", json!("starter")),
            ("id", json!(0)),
            ("size", json!(0)),
            ("size", json!(web::MAX_ASSET_SIZE + 1)),
            ("url", json!("https://api.github.com/repos/another/smooth-v2/releases/assets/123")),
            ("browser_download_url", json!("https://github.com/another/smooth-v2/releases/download/v1.10.0/desktop-bar.exe")),
            ("digest", Value::Null),
            ("digest", json!("sha256:ab12")),
            ("digest", json!(ABC.replace("sha256:", "sha1:"))),
            ("digest", json!(ABC.replace("ba78", "zzzz"))),
        ] {
            let mut j = example();
            j["assets"][0][key] = value;
            assert!(release(&j).is_none(), "{key}");
        }
        let mut j = example();
        let asset = j["assets"][0].clone();
        j["assets"].as_array_mut().unwrap().push(asset);
        assert!(release(&j).is_none());
    }

    #[test]
    fn require_exact_size_and_sha256() {
        let verify = |b: &[u8]| release(&example()).unwrap().verify(b.to_vec()).is_some();
        assert!(verify(b"abc"));
        assert!(!verify(b"ab"));
        assert!(!verify(b"abd"));
    }

    #[test]
    fn an_interrupted_install_survives_a_restart_without_trusting_receipt_contents() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("desktop-bar-receipt-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("pending.txt");
        let running = (0, 10, 14);
        let next = (0, 11, 0);
        record(&path, Some(next))?;
        assert_eq!(outstanding(&path, running), Some(next));
        assert_eq!(outstanding(&path, next), None);
        assert_eq!(outstanding(&path, (1, 0, 0)), None);
        for invalid in ["0.11.0\nmalformed", "0.11.00", r"C:\other.exe", ""] {
            fs::write(&path, invalid)?;
            assert_eq!(outstanding(&path, running), None);
        }
        record(&path, Some(next))?;
        record(&path, None)?;
        assert!(!path.exists());
        fs::remove_dir(dir)
    }

    #[test]
    fn a_held_download_is_exclusive_and_cancel_discards_it() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("desktop-bar-held-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let Outcome::Available(mut package) = verified() else { panic!() };
        let path = dir.join(format!("update-{}-123.partial", std::process::id()));
        fs::write(&path, b"other")?;
        assert!(package.hold(&dir).is_err());
        assert_eq!(fs::read(&path)?, b"other");
        fs::remove_file(&path)?;
        package.hold(&dir)?;
        assert!(fs::read(&path).is_err());
        assert!(fs::remove_file(&path).is_err());
        assert!(matches!(package.image, Image::Held(_)));
        let staged = dir.join("stage.exe");
        for _ in 0..2 {
            assert!(package
                .stage(&staged, || {
                    assert_eq!(fs::read(&staged)?, b"abc");
                    verified_file(&staged, &package.release).map(drop)
                })
                .is_err());
            assert!(!staged.exists());
        }
        drop(package);
        assert!(!path.exists());
        fs::remove_dir(dir)
    }

    #[test]
    fn pin_after_rename_rejects_an_identical_copy_and_a_hard_link() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("desktop-bar-pinned-image-{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&dir)?;
        let original = dir.join("new");
        let current = dir.join("current");
        let other = dir.join("other");
        fs::write(&original, b"example")?;
        let verified = fs::File::options().read(true).share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0).open(&original)?;
        fs::rename(&original, &current)?;
        let pin = pin_replacement(&current, &verified, FILE_SHARE_READ.0)?;
        assert!(fs::rename(&current, &other).is_err());
        drop(pin);
        fs::hard_link(&current, &other)?;
        assert!(pin_replacement(&current, &verified, FILE_SHARE_READ.0).is_err());
        fs::remove_file(&other)?;
        fs::rename(&current, &other)?;
        fs::copy(&other, &current)?;
        assert!(pin_replacement(&current, &verified, FILE_SHARE_READ.0).is_err());
        drop(verified);
        fs::remove_file(current)?;
        fs::remove_file(other)?;
        fs::remove_dir(dir)
    }

    #[test]
    fn upgrade_an_older_disposable_install_with_the_held_release() -> io::Result<()> {
        let Some(previous) = std::env::var_os("DESKTOP_BAR_VERIFY_PREVIOUS") else { return Ok(()) };
        let previous = std::env::current_dir()?.join(previous);
        let candidate = std::env::current_dir()?.join(std::env::var_os("DESKTOP_BAR_VERIFY_EXE").expect("candidate required"));
        assert!(local_path(&candidate.to_string_lossy()) && local_path(&previous.to_string_lossy()));
        let current = product_version(&previous).expect("previous product");
        let next = product_version(&candidate).expect("candidate product");
        assert!(next > current);
        let bytes = fs::read(candidate)?;
        let release = Release { id: 1, size: bytes.len(), hash: sha256(&bytes).unwrap(), version: next };
        let mut package = release.verify(bytes.clone()).unwrap();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("desktop-bar-upgrade-{}-{now}", std::process::id()));
        fs::create_dir(&dir)?;
        let exe = dir.join(FILE);
        let backup = dir.join("desktop-bar.previous.exe");
        let old = fs::read(previous)?;
        fs::write(&exe, &old)?;
        package.hold(&dir)?;
        // Denied replacement must leave the old image usable and the
        // held package available for a fresh verification and retry.
        let busy = fs::File::options().read(true).share_mode(FILE_SHARE_READ.0).open(&exe)?;
        assert!(install_at(&package, &exe, current, |_| panic!("locked target")).is_err());
        assert_eq!(fs::read(&exe)?, old);
        assert!(!backup.exists());
        drop(busy);
        // Even a fully verified package must roll back if the new process
        // cannot start. No executable is launched by this unit test.
        let blocked = install_at(&package, &exe, current, |path| {
            assert_eq!(fs::read(path)?, bytes);
            assert!(fs::remove_file(path).is_err());
            Err(io::ErrorKind::PermissionDenied.into())
        });
        assert_eq!(blocked.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&exe)?, old);
        assert!(!backup.exists());
        install_at(&package, &exe, current, |p| {
            assert_eq!(p, exe);
            assert_eq!(product_version(p), Some(next));
            Ok(())
        })?;
        assert_eq!(fs::read(&exe)?, bytes);
        assert_eq!(fs::read(&backup)?, old);
        assert!(install_at(&package, &exe, current, |_| panic!("target already updated")).is_err());
        assert!(install_copy(&backup, &exe, current).is_err());
        assert_eq!(product_version(&exe), Some(next));
        drop(package);
        fs::remove_file(exe)?;
        fs::remove_file(backup)?;
        fs::remove_dir(dir)
    }

    #[test]
    fn verify_product_and_swap_disposable_copies() -> io::Result<()> {
        let Some(source) = std::env::var_os("DESKTOP_BAR_VERIFY_EXE") else { return Ok(()) };
        let source = std::env::current_dir()?.join(source);
        assert!(local_path(&source.to_string_lossy()));
        let version = product_version(&source).expect("Desktop Bar product metadata");
        let bytes = fs::read(&source)?;
        let release = Release { id: 1, size: bytes.len(), hash: sha256(&bytes).unwrap(), version };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("desktop-bar-verify-{}-{now}", std::process::id()));
        fs::create_dir(&dir)?;
        let exe = dir.join(FILE);
        let backup = dir.join("desktop-bar.previous.exe");
        let staged = dir.join("desktop-bar.new.exe");
        // Never launch anything or pass the source to any file-changing operation.
        fs::write(&exe, &bytes)?;
        let app = fs::File::options().read(true).share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0).open(&exe)?;
        assert!(replace(&exe, &staged, &backup).is_err());
        assert_eq!(product_version(&exe), Some(version));
        assert!(!backup.exists());
        stage(&staged, &bytes, || {
            let _lock = verified_file(&staged, &release)?;
            assert!(fs::File::options().write(true).open(&staged).is_err());
            replace(&exe, &staged, &backup)
        })?;
        drop(app);
        assert_eq!(product_version(&exe), Some(version));
        assert_eq!(product_version(&backup), Some(version));
        assert!(!staged.exists());
        fs::remove_file(exe)?;
        fs::remove_file(backup)?;

        // A manual installer uses only its own bytes. It must refuse a
        // downgrade, a different application and a colliding staging path.
        let target = dir.join(FILE);
        assert_eq!(install_target(&target, version)?, None);
        fs::write(&target, b"other")?;
        assert!(install_copy(&source, &target, version).is_err());
        assert_eq!(fs::read(&target)?, b"other");
        fs::remove_file(&target)?;
        let lock = install_copy(&source, &target, version)?;
        assert!(fs::remove_file(&target).is_err());
        assert!(fs::File::options().write(true).open(&target).is_err());
        drop(lock);
        assert!(install_target(&target, (0, 0, 0)).is_err());
        let conflict = target.with_extension(format!("install-{}.exe", std::process::id()));
        fs::write(&conflict, b"other")?;
        assert!(install_copy(&source, &target, version).is_err());
        assert_eq!(fs::read(&conflict)?, b"other");
        fs::remove_file(conflict)?;
        drop(install_copy(&source, &target, version)?);
        assert_eq!(fs::read(&target)?, bytes);
        fs::remove_file(target)?;
        fs::remove_dir(dir)
    }

    #[test]
    fn stage_and_rollback_use_only_scratch_files() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("desktop-bar-stage-{}-{now}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let exe = dir.join("current.txt");
        let backup = dir.join("previous.txt");
        let staged = dir.join("new.txt");
        fs::write(&exe, "old").unwrap();
        // A missing staged file forces the second move to fail.
        assert!(replace(&exe, &staged, &backup).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"old");
        assert!(!backup.exists());
        // An existing staging path or unrelated backup must survive untouched.
        fs::write(&staged, "other").unwrap();
        assert!(stage(&staged, b"new", || panic!("reused staging file")).is_err());
        assert_eq!(fs::read(&staged).unwrap(), b"other");
        fs::remove_file(&staged).unwrap();
        fs::write(&backup, "other").unwrap();
        let swap = || stage(&staged, b"new", || replace(&exe, &staged, &backup));
        assert!(swap().is_err());
        assert!(!staged.exists());
        assert_eq!(fs::read(&backup).unwrap(), b"other");
        fs::remove_file(&backup).unwrap();
        swap().unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert_eq!(fs::read(&backup).unwrap(), b"old");
        assert!(!staged.exists());
        fs::remove_file(exe).unwrap();
        fs::remove_file(backup).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
