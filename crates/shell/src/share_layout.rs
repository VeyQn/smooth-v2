//! Share one display's arrangement. No settings, executable paths, pins,
//! monitor identifiers or account data are part of the interchange format.
use crate::{app::App, jobs::Msg};
use desktop_bar_core::{arrange::Plan, config::Island, i18n::tr};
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
fn pick(export: bool) -> windows::core::Result<String> {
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
            dialog.SetFileName(w!("Desktop Bar.layout.json"))?;
        }
        dialog.Show(None)?;
        Ok(util::take(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?))
    }
}

fn read(mut file: impl Read) -> Option<Box<Plan>> {
    let mut bytes = vec![];
    file.by_ref().take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    let plan: Plan = serde_json::from_slice(&bytes).ok()?;
    let mut items = std::collections::BTreeSet::new();
    if plan.order.is_empty() || plan.order.iter().any(|&i| i == Island::Github || !items.insert(i)) || plan.order == [Island::Tray] || plan.gap > 20 {
        return None;
    }
    Some(Box::new(plan))
}

fn transfer(path: &str, export: Option<Plan>) -> Result<Option<Box<Plan>>, ()> {
    let target = Path::new(path);
    if !target.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")) {
        return Err(());
    }
    if let Some(plan) = export {
        if !clipboard::local_destination(path) {
            return Err(());
        }
        let data = serde_json::to_vec_pretty(&plan).map_err(|_| ())?;
        // Only the exact file accepted in the Windows Save dialog may be replaced.
        let mut file = std::fs::File::create(target).map_err(|_| ())?;
        file.write_all(&data).and_then(|_| file.sync_all()).map_err(|_| ())?;
        Ok(None)
    } else {
        if !clipboard::local_path(path) {
            return Err(());
        }
        read(std::fs::File::open(target).map_err(|_| ())?).map(Some).ok_or(())
    }
}

impl App {
    pub fn share_plan(&mut self, key: String, export: bool) {
        let snapshot = export.then(|| self.st.cfg.bar.plan(&key));
        let link = self.link.clone();
        util::launch_thread(move || match pick(export) {
            Ok(path) => link.send(Msg::LayoutShared(key, transfer(&path, snapshot))),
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_bar_core::{arrange::Preset, config::Bar};
    #[test]
    fn share_only_one_layout() {
        let mut bar = Bar::default();
        bar.pins = Some(vec!["example-private-app".into()]);
        bar.use_preset("Example Screen", Preset::Mac);
        let plan = bar.plan("Example Screen");
        let text = serde_json::to_string_pretty(&plan).unwrap();
        assert!(!text.contains("Example Screen") && !text.contains("private-app"));
        assert_eq!(*read(text.as_bytes()).unwrap(), plan);
        for bad in [r#"{"order":["apps"], "command":"pass"}"#, r#"{"order":["cpu","cpu"]}"#, r#"{"order":["github"]}"#, "{}"] {
            assert!(read(bad.as_bytes()).is_none());
        }
        assert!(read(std::io::repeat(b' ')).is_none());
    }
}
