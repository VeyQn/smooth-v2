//! Private clipboard session. A path is an identifier until a picture is pinned.
//! Only an explicit hand-off to another application creates a normal PNG.
use desktop_bar_core::{
    date,
    stash::{Stash, StashKind},
    store,
};
use desktop_bar_platform::{
    clipboard::{local_destination, local_path},
    util,
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB},
        Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    },
};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const HANDOFF: &str = "stash-exports";
const TTL: Duration = Duration::from_secs(15 * 60);
static SESSION: Mutex<Option<Session>> = Mutex::new(None);

/// Windows user scope. Never fall back to writing a plaintext entry.
fn dpapi(bytes: &[u8], seal: bool) -> io::Result<Vec<u8>> {
    let src = CRYPT_INTEGER_BLOB { cbData: bytes.len().try_into().map_err(io::Error::other)?, pbData: bytes.as_ptr().cast_mut() };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: DPAPI reads src synchronously and returns a LocalAlloc buffer.
    // No machine-scope flag, prompts, extra keys or passphrases.
    unsafe {
        if seal {
            CryptProtectData(&src, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&src, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
        .map_err(io::Error::other)?;
        if out.pbData.is_null() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let data = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let copy = data.to_vec();
        if !seal {
            for b in data {
                std::ptr::write_volatile(b, 0);
            }
        }
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Ok(copy)
    }
}

fn plain_path(p: &Path) -> bool {
    match p.symlink_metadata() {
        Ok(m) => m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0,
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

fn hash_dir(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// Reject traversal, streams, unrelated files, links and junctions, even for
/// paths read from an old manifest. Only two historical layouts are valid.
fn relative<'a>(dir: &Path, p: &'a Path) -> Option<&'a Path> {
    let suffix = p.strip_prefix(dir).ok()?;
    let stem = suffix.file_stem()?.to_str()?;
    let name = suffix.file_name()?.to_str()?;
    if stem.is_empty() || name.contains([':', '\0']) || suffix.extension()? != "png" {
        return None;
    }
    let parent = suffix.parent()?.to_str()?;
    if !(if parent.is_empty() { hash_dir(stem) } else { hash_dir(parent) }) {
        return None;
    }
    if !plain_path(dir) || !plain_path(p.parent()?) || !plain_path(p) {
        return None;
    }
    Some(suffix)
}

pub fn managed_picture(p: &str) -> bool {
    local_destination(p) && relative(&util::data_dir().join("stash"), Path::new(p)).is_some()
}

fn write_sealed(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if !plain_path(path) || !plain_path(&path.with_extension("tmp")) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    store::write_atomic(path, &dpapi(bytes, true)?)
}

fn remove(dir: &Path, path: &Path) {
    if relative(dir, path).is_some() {
        let _ = fs::remove_file(path);
        if let Some(folder) = path.parent().filter(|p| *p != dir) {
            let _ = fs::remove_dir(folder);
        }
    }
}

/// Do not recursively delete directories or follow user-controlled paths.
fn sweep(dir: &Path, keep: impl Fn(&Path) -> bool) {
    if !plain_path(dir) {
        return;
    }
    let visit = |p: &Path| {
        if relative(dir, p).is_some() && !keep(p) {
            remove(dir, p);
        }
    };
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if hash_dir(&e.file_name().to_string_lossy()) && plain_path(&p) {
            for f in fs::read_dir(&p).into_iter().flatten().flatten() {
                visit(&f.path());
            }
        } else {
            visit(&p);
        }
    }
}

struct Session {
    root: PathBuf,
    // Preview, drag and paste can share one compressed image without
    // copying the full PNG or holding the session lock during decoding.
    memory: HashMap<String, Arc<Vec<u8>>>,
    disk: HashSet<String>,
}

impl Session {
    fn open(root: PathBuf) -> io::Result<(Self, Stash)> {
        if !local_destination(&root.to_string_lossy()) || !plain_path(&root) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        sweep(&root.join(HANDOFF), |_| false);
        let file = root.join("stash.dat");
        let old = root.join("stash.json");
        let dir = root.join("stash");
        if !plain_path(&file) || !plain_path(&old) || !plain_path(&dir) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let legacy = old.try_exists()?;
        let mut stash: Stash = if file.try_exists()? {
            serde_json::from_slice(&dpapi(&fs::read(&file)?, false)?)?
        } else if legacy {
            serde_json::from_slice(&fs::read(&old)?)?
        } else {
            Stash::default()
        };
        let before = stash.items.len();
        stash.forget_codes();
        let mut pins = stash.pinned();
        let mut session = Self { root, memory: HashMap::new(), disk: HashSet::new() };
        pins.items.retain(|i| match &i.kind {
            StashKind::Image(p) => local_path(p) && relative(&dir, Path::new(p)).is_some() && Path::new(p).is_file(),
            StashKind::Files(v) => !v.is_empty() && v.iter().all(|p| local_path(p)),
            StashKind::Text(_) => true,
            StashKind::Code { .. } => false,
        });
        for p in images(&pins) {
            if legacy {
                let raw = fs::read(p)?;
                if raw.starts_with(PNG) {
                    write_sealed(Path::new(p), &raw)?;
                }
            }
            session.disk.insert(p.clone());
        }
        if legacy || before != pins.items.len() {
            session.save(&pins)?;
        }
        if legacy {
            fs::remove_file(old)?;
        }
        // Crash recovery and removal of unpinned screenshots from older versions.
        sweep(&dir, |p| p.to_str().is_some_and(|p| session.disk.contains(p)));
        Ok((session, pins))
    }

    fn picture(&self, p: &str) -> Option<Arc<Vec<u8>>> {
        relative(&self.root.join("stash"), Path::new(p))?;
        if let Some(data) = self.memory.get(p) {
            return Some(data.clone());
        }
        if !self.disk.contains(p) {
            return None;
        }
        dpapi(&fs::read(p).ok()?, false).ok().filter(|b| b.starts_with(PNG)).map(Arc::new)
    }

    fn save(&mut self, stash: &Stash) -> io::Result<()> {
        let pins = stash.pinned();
        let dir = self.root.join("stash");
        let next: HashSet<_> = images(&pins).cloned().collect();
        for p in next.difference(&self.disk) {
            if relative(&dir, Path::new(p)).is_none() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let png = self.memory.get(p).ok_or(io::ErrorKind::NotFound)?;
            write_sealed(Path::new(p), png)?;
        }
        // An unpin returns the image to memory for the rest of the session.
        for p in self.disk.difference(&next) {
            if images(stash).any(|s| s == p) {
                let png = self.picture(p).ok_or(io::ErrorKind::InvalidData)?;
                self.memory.insert(p.clone(), png);
            }
        }
        let file = self.root.join("stash.dat");
        if pins.items.is_empty() {
            if file.try_exists()? {
                fs::remove_file(file)?;
            }
        } else {
            write_sealed(&file, &serde_json::to_vec(&pins)?)?;
        }
        for p in self.disk.difference(&next) {
            remove(&dir, Path::new(p));
        }
        self.memory.retain(|p, _| !next.contains(p));
        self.disk = next;
        Ok(())
    }

    fn handoff(&self, p: &str) -> Option<PathBuf> {
        let dir = self.root.join(HANDOFF);
        let path = dir.join(relative(&self.root.join("stash"), Path::new(p))?);
        relative(&dir, &path)?;
        Some(path)
    }

    fn export(&self, p: &str) -> Option<String> {
        let bytes = self.picture(p)?;
        let dest = self.handoff(p)?;
        fs::create_dir_all(dest.parent()?).ok()?;
        // A prior recipient may have edited or replaced the exported file.
        // Never follow or truncate it when handing out a fresh copy.
        if dest.try_exists().ok()? {
            fs::remove_file(&dest).ok()?;
        }
        let mut out = fs::File::create_new(&dest).ok()?;
        if out.write_all(&bytes).is_err() {
            drop(out);
            remove(&self.root.join(HANDOFF), &dest);
            return None;
        }
        Some(dest.to_str()?.to_owned())
    }
}

fn images(stash: &Stash) -> impl Iterator<Item = &String> {
    stash.items.iter().filter_map(|i| if let StashKind::Image(p) = &i.kind { Some(p) } else { None })
}

pub fn name(key: u64, label: &str) -> Option<String> {
    let session = SESSION.lock().ok()?;
    let s = session.as_ref()?;
    let dir = s.root.join("stash").join(format!("{key:016x}"));
    let known = s.memory.keys().chain(s.disk.iter()).find(|p| Path::new(p).parent() == Some(&dir));
    if let Some(path) = known {
        return Some(path.clone());
    }
    let file = dir.join(format!("{label} {}.png", date::stamp(util::local_now())));
    file.to_str().filter(|p| managed_picture(p)).map(str::to_owned)
}

pub fn remember(p: &str, bytes: Vec<u8>) {
    if let Some(s) = SESSION.lock().unwrap().as_mut() {
        if !s.disk.contains(p) && bytes.starts_with(PNG) {
            s.memory.insert(p.to_owned(), Arc::new(bytes));
        }
    }
}

pub fn picture(p: &str) -> Option<Arc<Vec<u8>>> {
    SESSION.lock().ok()?.as_ref()?.picture(p)
}

pub fn export(p: &str) -> Option<String> {
    SESSION.lock().ok()?.as_ref()?.export(p)
}

pub fn for_open(path: String) -> Option<String> {
    if managed_picture(&path) {
        export(&path)
    } else if path.starts_with(['\\', '/']) || path.as_bytes().get(1) == Some(&b':') {
        local_path(&path).then_some(path)
    } else {
        Some(path)
    }
}

pub fn forget(p: &str) {
    if let Some(s) = SESSION.lock().unwrap().as_mut() {
        s.memory.remove(p);
        if let Some(path) = s.handoff(p) {
            remove(&s.root.join(HANDOFF), &path);
        }
    }
}

pub fn load() -> io::Result<Stash> {
    let mut state = SESSION.lock().unwrap();
    let (session, pins) = Session::open(util::data_dir())?;
    *state = Some(session);
    Ok(pins)
}

pub fn save(stash: &Stash) -> io::Result<()> {
    SESSION.lock().unwrap().as_mut().ok_or(io::ErrorKind::NotConnected)?.save(stash)
}

pub fn clean_exports() {
    if let Some(s) = SESSION.lock().unwrap().as_ref() {
        sweep(&s.root.join(HANDOFF), |p| p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < TTL));
    }
}

pub fn end_session() {
    if let Some(s) = SESSION.lock().unwrap().take() {
        sweep(&s.root.join(HANDOFF), |_| false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox(test: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("desktop-bar-{test}-{}-{}", std::process::id(), util::now()));
        fs::create_dir(&p).unwrap();
        p
    }

    #[test]
    fn only_pins_survive_and_exports_are_temporary() {
        let root = sandbox("pins");
        let (mut s, mut stash) = Session::open(root.clone()).unwrap();
        let img = root.join(r"stash\0123456789abcdef\Screenshot 1.png");
        let p = img.to_str().unwrap();
        let data = [PNG, b"synthetic image"].concat();
        s.memory.insert(p.into(), Arc::new(data.clone()));
        assert!(Arc::ptr_eq(&s.picture(p).unwrap(), &s.picture(p).unwrap()));
        stash.push(StashKind::Text("ephemeral example".into()), 1, None);
        stash.push(StashKind::Image(p.into()), 2, None);
        s.save(&stash).unwrap();
        assert!(!img.exists() && !root.join("stash.dat").exists());
        stash.items[0].pinned = true;
        stash.push(StashKind::Text("permanent example".into()), 3, None);
        stash.items[0].pinned = true;
        s.save(&stash).unwrap();
        assert!(!fs::read(&img).unwrap().starts_with(PNG));
        assert!(!String::from_utf8_lossy(&fs::read(root.join("stash.dat")).unwrap()).contains("example"));
        let out = s.export(p).unwrap();
        assert_eq!(fs::read(&out).unwrap(), data);
        drop(s);
        let (mut s, mut stash) = Session::open(root.clone()).unwrap();
        assert_eq!(stash.items.len(), 2);
        assert!(stash.items.iter().all(|i| i.pinned));
        assert!(!Path::new(&out).exists());
        assert_eq!(s.picture(p).unwrap().as_slice(), data);
        for i in &mut stash.items {
            i.pinned = false;
        }
        s.save(&stash).unwrap();
        assert!(!img.exists() && !root.join("stash.dat").exists());
        assert_eq!(s.picture(p).unwrap().as_slice(), data);
        assert!(Session::open(root.clone()).unwrap().1.items.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migration_excludes_untrusted_paths_and_secrets() {
        let root = sandbox("migration");
        let dir = root.join("stash");
        fs::create_dir(&dir).unwrap();
        let safe = dir.join("0123456789abcdef.png");
        let stale = dir.join("fedcba9876543210.png");
        let other = root.join("photo.png");
        for path in [&safe, &stale, &other] {
            fs::write(path, PNG).unwrap();
        }
        assert!(relative(&dir, &dir.join(r"..\photo.png")).is_none());
        assert!(relative(&dir, &dir.join(r"0123456789abcdef\x.png:bad.png")).is_none());
        assert!(relative(&dir, &dir.join("notes.png")).is_none());
        let mut stash = Stash::default();
        for path in [&safe, &other] {
            stash.push(StashKind::Image(path.to_str().unwrap().into()), 1, None);
            stash.items[0].pinned = true;
        }
        stash.push(StashKind::Text("ordinary copy".into()), 2, None);
        stash.items[0].pinned = true;
        let json = serde_json::to_string(&stash).unwrap().replace("ordinary copy", "password=hunter234!");
        fs::write(root.join("stash.json"), json).unwrap();
        let (s, pins) = Session::open(root.clone()).unwrap();
        assert!(!root.join("stash.json").exists() && !stale.exists());
        assert_eq!(pins.items.len(), 1);
        assert_eq!(fs::read(other).unwrap(), PNG);
        assert_eq!(s.picture(safe.to_str().unwrap()).unwrap().as_slice(), PNG);
        assert!(!fs::read(safe).unwrap().starts_with(PNG));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn virtual_screenshot_preview_pin_drag_and_delete() {
        // Keep global session state and the Desktop Bar data folder isolated
        // from the other tests and from the developer's installed application.
        const CHILD: &str = "DESKTOP_BAR_STASH_TEST";
        if std::env::var_os(CHILD).is_none() {
            let root = sandbox("screenshot");
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "private_store::tests::virtual_screenshot_preview_pin_drag_and_delete"])
                .env(CHILD, &root)
                .env("DESKTOP_BAR_HOME", &root)
                .output()
                .unwrap();
            assert!(status.status.success(), "{} {}", String::from_utf8_lossy(&status.stdout), String::from_utf8_lossy(&status.stderr));
            assert!(root.join("checked").exists());
            fs::remove_dir_all(root).unwrap();
            return;
        }
        use desktop_bar_platform::image::{self, Pixels};
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
        let root = util::data_dir();
        assert_eq!(root, PathBuf::from(std::env::var_os(CHILD).unwrap()));
        assert!(root.starts_with(std::env::temp_dir()) && root.file_name().unwrap().to_string_lossy().starts_with("desktop-bar-screenshot-"));
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        let mut pins = load().unwrap();
        let pixel = Pixels { w: 2, h: 1, bgra: vec![12, 45, 89, 255, 6, 7, 8, 255] };
        let path = name(1234, "Screenshot").unwrap();
        assert!(managed_picture(&path));
        let png = image::png(&pixel).unwrap();
        remember(&path, png.clone());
        assert_eq!(name(1234, "Picture").unwrap(), path);
        pins.push(StashKind::Image(path.clone()), 1, None);
        assert_eq!(crate::icons::load(&format!("preview:{path}"), None), Some(pixel.clone()));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        pins.items[0].pinned = true;
        save(&pins).unwrap();
        end_session();
        let mut pins = load().unwrap();
        assert_eq!(crate::icons::load(&format!("big:{path}"), None), Some(pixel));
        let out = export(&path).unwrap();
        assert_eq!(fs::read(&out).unwrap(), png);
        assert_eq!(pins.remove(pins.items[0].id), std::slice::from_ref(&path));
        forget(&path);
        save(&pins).unwrap();
        assert!(!Path::new(&out).exists() && !Path::new(&path).exists() && picture(&path).is_none());
        end_session();
        unsafe { CoUninitialize() };
        fs::write(root.join("checked"), []).unwrap();
    }

    #[test]
    fn corrupt_pins_are_not_overwritten_or_downgraded() {
        let root = sandbox("invalid");
        let path = root.join("stash.dat");
        fs::write(&path, b"damaged").unwrap();
        assert!(Session::open(root.clone()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"damaged");
        fs::remove_dir_all(root).unwrap();
    }
}
