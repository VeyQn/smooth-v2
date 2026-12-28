//! Share a display's arrangement or a separate appearance preset.
//! Both formats exclude executable paths, pins, display IDs and account data.
use crate::{app::App, jobs::Msg};
use desktop_bar_core::{arrange::Plan, config::Island, i18n::tr, preset::BarStyle};
use desktop_bar_platform::{clipboard, util};
use std::io::{Read, Write};
use std::path::Path;
use windows::{
    core::{w, Interface},
    Win32::{
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
};

const LIMIT: u64 = 32 * 1024;
fn pick(export: bool, style: bool) -> windows::core::Result<String> {
    unsafe {
        let dialog: IFileDialog = if export {
            let save: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            save.cast()?
        } else {
            let open: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            open.cast()?
        };
        let options = dialog.GetOptions()? | FOS_DONTADDTORECENT | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR | FOS_NODEREFERENCELINKS;
        dialog.SetOptions(options | if export { FOS_OVERWRITEPROMPT } else { FOS_FILEMUSTEXIST })?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Desktop Bar (*.json)"), pszSpec: w!("*.json") }])?;
        dialog.SetDefaultExtension(w!("json"))?;
        if export {
            dialog.SetFileName(if style { w!("Desktop Bar.style.json") } else { w!("Desktop Bar.layout.json") })?;
        }
        dialog.Show(None)?;
        Ok(util::take(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?))
    }
}

fn read<T>(mut file: impl Read, parse: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
    let mut bytes = vec![];
    file.by_ref().take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    parse(&bytes)
}

fn plan(bytes: &[u8]) -> Option<Box<Plan>> {
    let plan: Plan = serde_json::from_slice(bytes).ok()?;
    let mut items = std::collections::BTreeSet::new();
    if plan.order.is_empty() || plan.order.iter().any(|&i| i == Island::Github || !items.insert(i)) || plan.order == [Island::Tray] || plan.gap > 20 {
        return None;
    }
    Some(Box::new(plan))
}

fn transfer<T>(path: &str, export: Option<serde_json::Result<Vec<u8>>>, parse: impl FnOnce(&[u8]) -> Option<T>) -> Result<Option<T>, ()> {
    let target = Path::new(path);
    if !target.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")) {
        return Err(());
    }
    if let Some(data) = export {
        if !clipboard::local_destination(path) {
            return Err(());
        }
        let data = data.map_err(|_| ())?;
        if data.len() as u64 > LIMIT {
            return Err(());
        }
        // Complete the write before replacing the file approved in Save.
        let temp = target.with_extension(format!("desktop-bar-{}.tmp", std::process::id()));
        let mut file = std::fs::File::options().write(true).create_new(true).open(&temp).map_err(|_| ())?;
        let result = file.write_all(&data).and_then(|_| file.sync_all());
        drop(file);
        if result.and_then(|_| std::fs::rename(&temp, target)).is_err() {
            let _ = std::fs::remove_file(temp);
            return Err(());
        }
        Ok(None)
    } else {
        if !clipboard::local_path(path) {
            return Err(());
        }
        read(std::fs::File::open(target).map_err(|_| ())?, parse).map(Some).ok_or(())
    }
}

impl App {
    pub fn share_plan(&mut self, key: String, export: bool) {
        let snapshot = export.then(|| serde_json::to_vec_pretty(&self.st.cfg.bar.plan(&key)));
        let link = self.link.clone();
        util::launch_thread(move || match pick(export, false) {
            Ok(path) => link.send(Msg::LayoutShared(key, transfer(&path, snapshot, plan))),
            Err(e) if e.code() == windows::core::HRESULT::from_win32(1223) => {}
            Err(_) => link.send(Msg::LayoutShared(key, Err(()))),
        });
    }
    pub fn shared_plan(&mut self, key: String, result: Result<Option<Box<Plan>>, ()>) {
        match result {
            Ok(Some(p)) => self.set(|cfg| cfg.bar.save_plan(&key, *p)),
            Ok(None) => {}
            Err(()) => self.say(tr("Bar"), tr("That did not work")),
        }
    }

    pub fn share_style(&mut self, export: bool) {
        let snapshot = export.then(|| serde_json::to_vec_pretty(&BarStyle::capture(&self.st.cfg)));
        let link = self.link.clone();
        util::launch_thread(move || match pick(export, true) {
            Ok(path) => link.send(Msg::StyleShared(transfer(&path, snapshot, BarStyle::parse))),
            Err(e) if e.code() == windows::core::HRESULT::from_win32(1223) => {}
            Err(_) => link.send(Msg::StyleShared(Err(()))),
        });
    }

    pub fn shared_style(&mut self, result: Result<Option<BarStyle>, ()>) {
        match result {
            Ok(Some(style)) => {
                let previous = BarStyle::capture(&self.st.cfg);
                if previous != style {
                    self.set(|c| style.apply(c));
                    self.st.style_undo = Some(previous);
                }
            }
            Ok(None) => {}
            Err(()) => self.say(tr("Bar preset"), tr("That did not work")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_bar_core::{arrange::Preset, config::Bar};

    #[test]
    fn presets_can_be_shared_over_existing_files_without_crossing_formats() {
        use desktop_bar_core::config::{Config, Edge};
        use std::fs;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("Desktop Bar {stamp} — test"));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("Desktop Bar.style.json");
        let name = file.to_str().unwrap();
        let save = |style| transfer(name, Some(serde_json::to_vec_pretty(&style)), BarStyle::parse);
        let mut config = Config::default();
        let top = BarStyle::capture(&config);
        config.bar.edge = Edge::Bottom;
        let bottom = BarStyle::capture(&config);
        let load = || transfer(name, None, BarStyle::parse).unwrap().unwrap();
        assert!(save(&top).unwrap().is_none());
        assert_eq!(load(), top);
        let temp = file.with_extension(format!("desktop-bar-{}.tmp", std::process::id()));
        fs::write(&temp, "other").unwrap();
        assert!(save(&bottom).is_err());
        assert_eq!(load(), top);
        assert_eq!(fs::read(&temp).unwrap(), b"other");
        fs::remove_file(&temp).unwrap();
        assert!(save(&bottom).unwrap().is_none());
        assert_eq!(load(), bottom);
        assert!(transfer(name, None, plan).is_err());
        assert!(transfer(&format!("{name}.exe"), Some(serde_json::to_vec(&top)), BarStyle::parse).is_err());
        fs::remove_file(file).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn share_only_one_layout() {
        let mut bar = Bar::default();
        bar.pins = Some(vec!["example-private-app".into()]);
        bar.use_preset("Example Screen", Preset::Mac);
        let original = bar.plan("Example Screen");
        let text = serde_json::to_string_pretty(&original).unwrap();
        assert!(!text.contains("Example Screen") && !text.contains("private-app"));
        assert_eq!(*read(text.as_bytes(), plan).unwrap(), original);
        assert!(read(text.as_bytes(), BarStyle::parse).is_none());
        for bad in [r#"{"order":["apps"], "command":"pass"}"#, r#"{"order":["cpu","cpu"]}"#, r#"{"order":["github"]}"#, "{}"] {
            assert!(read(bad.as_bytes(), plan).is_none());
        }
        assert!(read(std::io::repeat(b' '), plan).is_none());
        assert!(read(std::io::repeat(b' '), BarStyle::parse).is_none());
    }
}
