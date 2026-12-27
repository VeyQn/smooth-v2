//! Check public releases of this fork in the background. Installation only
//! happens on exit and never starts the downloaded binary.
use crate::jobs::{Link, Msg};
use desktop_bar_platform::{clipboard::local_path, util::thread, web};
use serde_json::Value;
use std::fs;
use std::io::{self, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use windows::core::HSTRING;
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows::Win32::Storage::FileSystem::*;

const FILE: &str = "desktop-bar.exe";
type Version = (u32, u32, u32);

fn version(s: &str) -> Option<Version> {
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

fn release(json: &Value, current: Version) -> Option<Release> {
    if json["draft"].as_bool()? || json["prerelease"].as_bool()? {
        return None;
    }
    let repo = web::REPOSITORY;
    let tag = json["tag_name"].as_str()?;
    let newer = version(tag.strip_prefix('v')?)?;
    if newer <= current || json["html_url"].as_str()? != format!("https://github.com/{repo}/releases/tag/{tag}") {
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
    Some(Release { id, size, hash, version: newer })
}

/// The rest of the app can hold or discard this, but cannot supply its own bytes.
pub struct Package {
    release: Release,
    bytes: Vec<u8>,
}

impl Release {
    fn verify(self, bytes: Vec<u8>) -> Option<Package> {
        if bytes.len() != self.size || sha256(&bytes)? != self.hash {
            return None;
        }
        Some(Package { release: self, bytes })
    }
}

fn download() -> Option<Package> {
    let json = serde_json::from_slice(&web::release_metadata().ok()?).ok()?;
    let details = release(&json, version(env!("CARGO_PKG_VERSION"))?)?;
    let bytes = web::release_asset(details.id, details.size).ok()?;
    details.verify(bytes)
}

pub fn check(link: &Link) {
    let link = link.clone();
    thread("updates", move || {
        if let Some(package) = download() {
            link.send(Msg::Update(package));
        }
    });
}

// Check the product metadata emitted by build.rs. An existing backup is only
// eligible for rotation if it is an older Desktop Bar binary.
fn product_version(path: &Path) -> Option<Version> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{SystemTime, UNIX_EPOCH};

    const CURRENT: Version = (1, 9, 0);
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
    fn only_newer_stable_versions_of_the_fork() {
        let mut j = example();
        assert_eq!(release(&j, CURRENT).unwrap().version, (1, 10, 0));
        assert!(release(&j, (1, 10, 0)).is_none());
        assert!(release(&j, (1, 11, 0)).is_none());
        for key in ["draft", "prerelease"] {
            for invalid in [Value::Bool(true), Value::Null] {
                j[key] = invalid;
                assert!(release(&j, CURRENT).is_none());
                j[key] = Value::Bool(false);
            }
        }
        for tag in ["1.10.0", "v01.10.0", "v1.10.0-rc.1", "v1.10.0+dev", "v1.10", "v1.10.0.0", "vv1.10.0", "v1.10.0 "] {
            j["tag_name"] = json!(tag);
            j["html_url"] = json!(format!("https://github.com/k1ri2o/smooth-v2/releases/tag/{tag}"));
            j["assets"][0]["browser_download_url"] = json!(format!("https://github.com/k1ri2o/smooth-v2/releases/download/{tag}/desktop-bar.exe"));
            assert!(release(&j, CURRENT).is_none(), "{tag}");
        }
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
            assert!(release(&j, CURRENT).is_none(), "{key}");
        }
        let mut j = example();
        let asset = j["assets"][0].clone();
        j["assets"].as_array_mut().unwrap().push(asset);
        assert!(release(&j, CURRENT).is_none());
    }

    #[test]
    fn require_exact_size_and_sha256() {
        let verify = |b: &[u8]| release(&example(), CURRENT).unwrap().verify(b.to_vec()).is_some();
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
