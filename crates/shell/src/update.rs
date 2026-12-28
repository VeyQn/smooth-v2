//! Check public releases of this fork in the background. Installation only
//! happens on exit and never starts the downloaded binary.
use crate::jobs::{Link, Msg};
use desktop_bar_platform::{
    clipboard::{local_destination, local_path},
    web,
};
use serde_json::Value;
use std::fs;
use std::io::{self, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use windows::core::HSTRING;
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows::Win32::Storage::FileSystem::*;

const FILE: &str = "desktop-bar.exe";
pub type Version = (u32, u32, u32);

pub fn version(s: &str) -> Option<Version> {
    let mut parts = s.split('.');
    let (a, b, c): Version = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    (s == format!("{a}.{b}.{c}")).then_some((a, b, c))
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
    bytes: Vec<u8>,
}

impl Package {
    pub fn version(&self) -> String {
        let (a, b, c) = self.release.version;
        format!("{a}.{b}.{c}")
    }
}

pub enum Outcome {
    Available(Package),
    Current,
    Failed,
}

/// The verified package stays in memory until the user quits or changes
/// the automatic update preference. Only Ready can be installed.
#[derive(Default)]
pub enum Status {
    Disabled,
    #[default]
    Idle,
    Checking,
    Current,
    Failed,
    Available(Package),
    Ready(Package),
}

#[derive(Default)]
pub struct Updates {
    pub status: Status,
    request: u64,
}

impl Updates {
    pub fn begin(&mut self, start: impl FnOnce(u64) -> bool) {
        if matches!(self.status, Status::Idle | Status::Current | Status::Failed) {
            self.request = self.request.wrapping_add(1);
            self.status = if start(self.request) { Status::Checking } else { Status::Failed };
        }
    }

    pub fn reset(&mut self) {
        if !matches!(self.status, Status::Disabled) {
            self.status = Status::Idle;
        }
    }

    pub fn finish(&mut self, request: u64, result: Outcome, automatic: bool) {
        // Ignore a cancelled request even if a new one is already running.
        if request != self.request || !matches!(self.status, Status::Checking) {
            return;
        }
        self.status = match result {
            Outcome::Available(p) if automatic => Status::Ready(p),
            Outcome::Available(p) => Status::Available(p),
            Outcome::Current => Status::Current,
            Outcome::Failed => Status::Failed,
        };
    }

    pub fn approve(&mut self) {
        self.status = match std::mem::take(&mut self.status) {
            Status::Available(package) => Status::Ready(package),
            other => other,
        };
    }

    pub fn ready(&self) -> Option<&Package> {
        match &self.status {
            Status::Ready(package) => Some(package),
            _ => None,
        }
    }
}

impl Release {
    fn verify(self, bytes: Vec<u8>) -> Option<Package> {
        if bytes.len() != self.size || sha256(&bytes)? != self.hash {
            return None;
        }
        Some(Package { release: self, bytes })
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
            let outcome = download(env!("CARGO_PKG_VERSION"), web::release_metadata().ok(), |id, size| web::release_asset(id, size).ok());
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
    let path = HSTRING::from(path.as_os_str());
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
    let mut file = fs::File::options().write(true).create_new(true).share_mode(0).open(path)?;
    let written = file.write_all(bytes).and_then(|_| file.sync_all());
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

/// Windows allows renaming a running executable. Keep it as the backup even
/// after a successful update. Never overwrite a file that appears at the app path.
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

pub fn install(package: &Package) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let current = version(env!("CARGO_PKG_VERSION"));
    if !local_path(&exe.to_string_lossy()) || current.is_none() || product_version(&exe) != current {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Unexpected application path or version"));
    }
    let staged = exe.with_extension(format!("new-{}.exe", std::process::id()));
    let backup = exe.with_extension("previous.exe");
    stage(&staged, &package.bytes, || {
        // Keep the verified file locked against writes through the swap.
        let _lock = verified_file(&staged, &package.release)?;
        replace(&exe, &staged, &backup)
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
mod tests {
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

    fn verified() -> Outcome {
        download("1.9.0", Some(example().to_string().into_bytes()), |_, _| Some(b"abc".to_vec()))
    }

    #[test]
    fn manual_checks_need_consent_when_automatic_updates_are_off() {
        let mut u = Updates::default();
        u.begin(|_| true);
        u.begin(|_| panic!("duplicate request"));
        u.finish(u.request, verified(), false);
        assert!(matches!(u.status, Status::Available(_)));
        assert!(u.ready().is_none());
        u.approve();
        assert_eq!(u.ready().unwrap().version(), "1.10.0");
        u.begin(|_| panic!("already downloaded"));
        u.reset();
        assert!(u.ready().is_none());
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
        u.begin(|_| true);
        u.finish(u.request, Outcome::Current, false);
        assert!(matches!(u.status, Status::Current));
        u.status = Status::Disabled;
        u.reset();
        u.begin(|_| panic!("disabled"));
        u.finish(u.request, verified(), true);
        assert!(matches!(u.status, Status::Disabled));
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
