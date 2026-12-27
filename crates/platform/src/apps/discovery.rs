//! Supplement AppsFolder on the existing background scanner. Only the two
//! desktop roots (no recursion), Start menu program links and local launch
//! manifests are inspected. Never enumerate the contents of a game library.
use super::{App, STEAM};
use crate::{clipboard::local_path, util};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use windows::core::{Interface, GUID, HSTRING};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::UI::Shell::*;

pub const EPIC: &str = "com.epicgames.launcher://apps/";

fn known(id: &GUID) -> Option<PathBuf> {
    let path = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None) }.ok().map(util::take)?;
    local_path(&path).then(|| PathBuf::from(path))
}

pub fn roots() -> Vec<(PathBuf, bool)> {
    [(&FOLDERID_Desktop, false), (&FOLDERID_PublicDesktop, false), (&FOLDERID_Programs, true), (&FOLDERID_CommonPrograms, true)]
        .into_iter()
        .filter_map(|(id, recurse)| Some((known(id)?, recurse)))
        .collect()
}

pub fn manifests() -> Option<PathBuf> {
    let path = known(&FOLDERID_ProgramData)?.join(r"Epic\EpicGamesLauncher\Data\Manifests");
    local_path(path.to_str()?).then_some(path)
}

fn bounded(path: &Path, limit: u64) -> Option<Vec<u8>> {
    if !local_path(path.to_str()?) {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > limit {
        return None;
    }
    let mut bytes = vec![];
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn token(s: &str) -> bool {
    !s.is_empty() && s.len() <= 160 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Only game launch actions are accepted. Never execute a .url file or
/// forward an arbitrary protocol, URL, arguments or executable from it.
pub fn launcher(url: &str) -> Option<String> {
    if let Some(n) = url.strip_prefix(STEAM).or_else(|| url.strip_prefix("steam://run/")) {
        let n = n.strip_suffix('/').unwrap_or(n);
        return (n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<u64>().is_ok_and(|n| n > 0)).then(|| format!("{STEAM}{n}"));
    }
    let (id, query) = url.strip_prefix(EPIC)?.split_once('?')?;
    let id = id.replace("%3a", ":").replace("%3A", ":");
    if !matches!(id.split(':').count(), 1 | 3) || !id.split(':').all(token) {
        return None;
    }
    let query = match query {
        "action=launch" => "action=launch",
        "action=launch&silent=true" | "silent=true&action=launch" => "action=launch&silent=true",
        _ => return None,
    };
    Some(format!("{EPIC}{}?{query}", id.replace(':', "%3A")))
}

fn read_url(bytes: &[u8]) -> Option<(String, Option<String>)> {
    let text = if let Some(wide) = bytes.strip_prefix(&[0xff, 0xfe]) {
        if !wide.len().is_multiple_of(2) {
            return None;
        }
        String::from_utf16(&wide.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect::<Vec<_>>()).ok()?
    } else {
        String::from_utf8_lossy(bytes).trim_start_matches('\u{feff}').to_owned()
    };
    let (mut inside, mut link, mut icon) = (false, None, None);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line.eq_ignore_ascii_case("[InternetShortcut]");
        } else if inside {
            let Some((key, value)) = line.split_once('=') else { continue };
            if key.eq_ignore_ascii_case("URL") {
                if link.is_some() {
                    return None;
                }
                link = Some(launcher(value)?);
            } else if key.eq_ignore_ascii_case("IconFile") {
                icon = Some(value.trim_matches('"').to_owned());
            }
        }
    }
    Some((link?, icon))
}

fn is_file(name: &str, extensions: &[&str]) -> bool {
    let path = Path::new(name);
    path.extension().is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x))) && local_path(name) && path.is_file()
}

fn url_app(path: &Path, name: String) -> Option<App> {
    let (id, icon) = read_url(&bounded(path, 32 * 1024)?)?;
    let local_icon = icon.filter(|f| is_file(f, &["ico", "exe"])).unwrap_or_default();
    Some(App { id, name, local_icon, ..Default::default() })
}

/// Read a shortcut without asking the shell to resolve a missing target,
/// install software, or load a shortcut-supplied icon. Keep the .lnk as the
/// launcher so the user's explicit click preserves profiles and arguments.
fn link_app(path: &Path, name: String) -> Option<App> {
    let id = path.to_str()?;
    if !local_path(id) {
        return None;
    }
    let (target, args) = unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(id), STGM_READ).ok()?;
        let mut buf = vec![0; 32_768];
        link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32).ok()?;
        let raw = util::text(&buf);
        let count = ExpandEnvironmentStringsW(&HSTRING::from(&raw), Some(&mut buf));
        if count == 0 || count as usize > buf.len() {
            return None;
        }
        let target = util::text(&buf);
        if !is_file(&target, &["exe"]) {
            return None;
        }
        buf[0] = 0;
        link.GetArguments(&mut buf).ok()?;
        (target, util::text(&buf))
    };
    // Exclude links to documents, web pages and command interpreters.
    if !args.is_empty() {
        let exe = Path::new(&target).file_name()?.to_str()?.to_ascii_lowercase();
        if matches!(exe.as_str(), "cmd.exe" | "powershell.exe" | "pwsh.exe" | "rundll32.exe" | "explorer.exe" | "wscript.exe" | "cscript.exe" | "mshta.exe")
            || args.contains("://")
            || args.contains(r"\\")
            || Path::new(args.trim_matches('"')).is_absolute()
        {
            return None;
        }
    }
    Some(App { id: id.into(), name, local_icon: target.clone(), target: if args.is_empty() { target } else { String::new() }, ..Default::default() })
}

fn manifest(path: &Path) -> Option<App> {
    let doc: serde_json::Value = serde_json::from_slice(&bounded(path, 1024 * 1024)?).ok()?;
    if doc["bIsIncompleteInstall"] == true || doc["bIsLaunchable"] == false || doc["bIsApplication"] == false {
        return None;
    }
    let name = doc["DisplayName"].as_str()?.trim();
    if name.is_empty() || name.len() > 256 || name.contains(char::is_control) {
        return None;
    }
    let app = doc["AppName"].as_str()?;
    let uri = match (doc["CatalogNamespace"].as_str(), doc["CatalogItemId"].as_str()) {
        (Some(ns), Some(item)) if token(ns) && token(item) => format!("{EPIC}{ns}%3A{item}%3A{app}?action=launch&silent=true"),
        _ => format!("{EPIC}{app}?action=launch&silent=true"),
    };
    let id = launcher(&uri)?;
    let place = doc["InstallLocation"].as_str()?;
    let rel = Path::new(doc["LaunchExecutable"].as_str()?);
    if rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return None;
    }
    let target = Path::new(place).join(rel).to_str()?.replace('/', "\\");
    if !is_file(&target, &["exe"]) {
        return None;
    }
    Some(App { id, name: name.to_owned(), place: place.into(), local_icon: target.clone(), target, ..Default::default() })
}

fn identity(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).map(desktop_bar_core::search::fold).collect()
}

fn game_key(id: &str) -> &str {
    id.strip_prefix(EPIC).and_then(|s| s.split_once('?')).and_then(|(id, _)| id.rsplit("%3A").next()).unwrap_or(id)
}

fn merge(apps: &mut Vec<App>, extras: Vec<App>) {
    let mut names: HashSet<_> = apps.iter().map(|a| identity(&a.name)).collect();
    let mut targets: HashSet<_> = apps.iter().filter(|a| !a.target.is_empty()).map(|a| a.target.to_lowercase()).collect();
    let mut ids: HashSet<_> = apps.iter().map(|a| game_key(&a.id).to_lowercase()).collect();
    for app in extras {
        let name = identity(&app.name);
        let target = app.target.to_lowercase();
        let id = game_key(&app.id).to_lowercase();
        if name.is_empty() || ids.contains(&id) || names.contains(&name) || !target.is_empty() && targets.contains(&target) {
            continue;
        }
        ids.insert(id);
        names.insert(name);
        targets.insert(target);
        apps.push(app);
    }
}

/// A desktop notification can also be about a screenshot or document.
/// Compare just local shortcut names before scheduling a full refresh.
pub struct ShortcutSet {
    dir: PathBuf,
    names: HashSet<std::ffi::OsString>,
}
impl ShortcutSet {
    pub fn new(dir: PathBuf) -> Self {
        let mut set = Self { dir, names: HashSet::new() };
        set.changed();
        set
    }

    pub fn changed(&mut self) -> bool {
        if !self.dir.to_str().is_some_and(local_path) {
            return false;
        }
        let next = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .take(8192)
            .filter(|e| e.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("url")))
            .map(|e| e.file_name())
            .collect::<HashSet<_>>();
        if self.names == next {
            return false;
        }
        self.names = next;
        true
    }
}

pub fn supplement(apps: &mut Vec<App>) {
    let mut extras = vec![];
    if let Some(dir) = manifests() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten().take(2048) {
            let path = e.path();
            if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("item")) {
                if let Some(app) = manifest(&path) {
                    extras.push(app);
                }
            }
        }
    }
    // Avoid loading an extra COM object for each link already listed by Windows.
    let registered: HashSet<_> = apps.iter().chain(&extras).map(|a| identity(&a.name)).collect();
    for (root, recurse) in roots() {
        let mut pending = vec![(root, 0)];
        let mut remaining = 8192;
        while let Some((dir, depth)) = pending.pop() {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten().take(remaining) {
                remaining -= 1;
                let path = entry.path();
                if recurse && depth < 8 && entry.file_type().is_ok_and(|t| t.is_dir()) && path.to_str().is_some_and(local_path) {
                    pending.push((path, depth + 1));
                    continue;
                }
                let Some(ext) = path.extension().and_then(|s| s.to_str()) else { continue };
                if !ext.eq_ignore_ascii_case("lnk") && !ext.eq_ignore_ascii_case("url") {
                    continue;
                }
                let Some(name) = path.file_stem().and_then(|s| s.to_str()) else { continue };
                if registered.contains(&identity(name)) {
                    continue;
                }
                let app = if ext.eq_ignore_ascii_case("lnk") { link_app(&path, name.into()) } else { url_app(&path, name.into()) };
                if let Some(app) = app {
                    extras.push(app);
                }
            }
            if remaining == 0 {
                break;
            }
        }
    }
    merge(apps, extras);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_only_local_game_launcher_actions() {
        let epic = "com.epicgames.launcher://apps/demo%3Astore%3Agame?action=launch&silent=true";
        let link = format!("[InternetShortcut]\r\nURL={epic}\r\nIconFile=game.exe\r\n");
        assert_eq!(read_url(link.as_bytes()), Some((epic.into(), Some("game.exe".into()))));
        let wide: Vec<u8> = std::iter::once(0xfeffu16).chain(link.encode_utf16()).flat_map(u16::to_le_bytes).collect();
        assert_eq!(read_url(&wide), read_url(link.as_bytes()));
        assert_eq!(launcher("steam://run/123/"), Some("steam://rungameid/123".into()));
        for url in [
            "https://example.invalid",
            "steam://run/42/args",
            "steam://uninstall/42",
            "com.epicgames.launcher://apps/Bad%20id?action=launch",
            "com.epicgames.launcher://apps/x?action=uninstall",
            "com.epicgames.launcher://apps/x?action=launch&extra=1",
        ] {
            assert!(launcher(url).is_none());
        }
        assert!(read_url(format!("{link}URL=steam://run/42").as_bytes()).is_none());
    }

    #[test]
    fn keeps_registered_apps_and_one_copy_of_each_game() {
        let make = |id: &str, name: &str, target: &str| App { id: id.into(), name: name.into(), target: target.into(), ..Default::default() };
        let mut installed = vec![make("native", "Editor", r"C:\Apps\Editor.exe")];
        merge(
            &mut installed,
            vec![
                make(r"C:\Links\Editor.lnk", "App", r"C:\Apps\editor.exe"),
                make("com.epicgames.launcher://apps/ns%3Aabc%3Aid?action=launch", "Game®", ""),
                make("com.epicgames.launcher://apps/id?action=launch&silent=true", "Other title", ""),
                make(r"C:\Links\Game.lnk", "Game", ""),
            ],
        );
        assert_eq!(installed.len(), 2);
        assert_eq!(installed[0].id, "native");
    }

    #[test]
    fn desktop_documents_do_not_trigger_rescans() {
        let dir = std::env::temp_dir().join(format!("desktop-bar-shortcuts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut shortcuts = ShortcutSet::new(dir.clone());
        let image = dir.join("capture.png");
        std::fs::write(&image, b"").unwrap();
        assert!(!shortcuts.changed());
        let link = dir.join("play.url");
        std::fs::write(&link, b"").unwrap();
        assert!(shortcuts.changed());
        assert!(!shortcuts.changed());
        std::fs::remove_file(link).unwrap();
        assert!(shortcuts.changed());
        std::fs::remove_file(image).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn local_program_links_keep_their_launch_identity() {
        let root = std::env::temp_dir().join(format!("desktop-bar-links-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("Editor.lnk");
        let exe = std::env::current_exe().unwrap();
        unsafe {
            windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok().unwrap();
        }
        super::super::write_link(&path, exe.to_str().unwrap(), "--profile=demo", "editor").unwrap();
        let app = link_app(&path, "Editor".into()).unwrap();
        assert!(app.target.is_empty());
        assert_eq!(app.id, path.to_string_lossy());
        assert!(app.local_icon.eq_ignore_ascii_case(&exe.to_string_lossy()));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
        unsafe {
            windows::Win32::System::Com::CoUninitialize();
        }
    }
}
