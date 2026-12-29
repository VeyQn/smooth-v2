//! App dock navigation. Folder members reference existing pins, including
//! distinct window groups. Nothing in the folder name can launch a command.
use crate::acts::At;
use crate::app::App;
use crate::jobs::Msg;
use crate::overlay::Slot;
use crate::state::{Act, Field, State, What};
use crate::views::topic;
use desktop_bar_core::config::Island;
use desktop_bar_core::dock::{Item, Viewport};
use desktop_bar_core::edit::TextBox;
use desktop_bar_core::tasks::{Shortcut, Task};
use desktop_bar_platform::{apps, util};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub enum Page {
    #[default]
    All,
    Folder(String),
    Edit(Option<String>),
    Import,
}

impl Page {
    pub fn action(self) -> Act {
        Act::Dock(Action::Show(self))
    }

    pub fn field(&self) -> Option<Field> {
        match self {
            Self::All | Self::Folder(_) => Some(Field::DockSearch),
            Self::Edit(_) => Some(Field::FolderName),
            Self::Import => None,
        }
    }
}

#[derive(Clone)]
pub enum Action {
    Show(Page),
    New(String),
    Pick(String),
    Apply,
    Ungroup(String),
}

#[derive(Default)]
pub struct DockState {
    views: RefCell<HashMap<isize, Viewport>>,
    pub page: Page,
    pub checked: HashSet<String>,
    pub candidates: Vec<String>,
    pub loading: bool,
    generation: u64,
}

impl DockState {
    pub fn view(&self, screen: isize, items: &[Item], slots: usize, active: isize) -> Range<usize> {
        self.views.borrow_mut().entry(screen).or_default().view(items, slots, active)
    }

    /// Every screen scrolls to an app that was just pinned.
    pub fn reveal(&mut self, id: &str) {
        self.views.get_mut().values_mut().for_each(|v| v.reveal(id));
    }

    pub fn wheel(&mut self, screen: isize, count: usize, slots: usize, delta: i32) -> bool {
        self.views.get_mut().entry(screen).or_default().wheel(count, slots, delta)
    }

    fn reset(&mut self) {
        self.page = Page::All;
        self.checked.clear();
        self.candidates.clear();
        self.loading = false;
        self.generation = self.generation.wrapping_add(1);
    }
}

/// Resolve Windows pins to known app identities or the validated, plain
/// executable from the platform scan. Never import a command line, a raw
/// shortcut or a URI supplied by a .lnk file. Keep existing pins in place.
fn candidates(pins: &[Shortcut], installed: &[apps::App]) -> Vec<String> {
    let mut out = vec![];
    for pin in pins {
        let known = installed
            .iter()
            .find(|a| !pin.id.is_empty() && a.id.eq_ignore_ascii_case(&pin.id))
            .or_else(|| installed.iter().find(|a| !pin.program.is_empty() && a.target.eq_ignore_ascii_case(&pin.program)));
        // Start can additionally discover links and game URLs. A shortcut
        // cannot opt a URL or a command file into this import by declaring it
        // as an AppUserModelID. Only use non-path shell identities here.
        let identity = known.map(|a| &a.id).filter(|id| !id.is_empty() && !id.contains([':', '/', '\\']));
        let executable = (!pin.program.is_empty() && pin.program.to_ascii_lowercase().ends_with(".exe")).then_some(&pin.program);
        let Some(id) = identity.or(executable) else { continue };
        if !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

/// Win and a number count what is on the bar, like on the Windows taskbar.
pub fn numbered(st: &State, monitor: isize, index: usize, new: bool) -> Option<Act> {
    entry(st, &st.bar_tasks(monitor), index, new)
}

fn entry(st: &State, tasks: &[Task], index: usize, new: bool) -> Option<Act> {
    let entries = st.cfg.dock.project(tasks);
    match entries.get(index)? {
        Item::Group(name, _) => Some(Page::Folder(name.to_string()).action()),
        Item::App(t) => Some(if new { Act::NewWindow(t.id.clone()) } else { Act::App(t.id.clone()) }),
    }
}

pub fn matches(st: &State, monitor: isize) -> Vec<Task> {
    let mut tasks = st.tasks_on(monitor).into_owned();
    if let Page::Folder(name) = &st.dock.page {
        let Some(folder) = st.cfg.dock.find(name) else { return vec![] };
        tasks.retain(|t| t.pinned && folder.apps.contains(&t.id));
    }
    let query = st.draft(Field::DockSearch).trim().to_lowercase();
    if !query.is_empty() {
        tasks.retain(|t| {
            st.app_name(&t.id).to_lowercase().contains(&query)
                || st.cfg.dock.owner(&t.id).is_some_and(|f| f.name.to_lowercase().contains(&query))
                || t.windows.iter().any(|h| st.wins.iter().any(|w| w.hwnd == *h && w.title.to_lowercase().contains(&query)))
        });
    }
    tasks
}

pub fn choices(st: &State) -> Vec<&String> {
    match &st.dock.page {
        Page::Edit(_) => st.pins().iter().filter(|id| !st.cfg.bar.hidden_apps.contains(id)).collect(),
        Page::Import => st.dock.candidates.iter().collect(),
        _ => vec![],
    }
}

pub fn can_apply(st: &State) -> bool {
    if st.dock.checked.is_empty() {
        return false;
    }
    match &st.dock.page {
        Page::Edit(old) => st.cfg.dock.can_name(old.as_deref(), st.draft(Field::FolderName)),
        Page::Import => st.dock.candidates.iter().any(|id| st.dock.checked.contains(id) && !st.pins().contains(id)),
        _ => false,
    }
}

impl App {
    pub fn close_dock(&mut self) {
        self.st.dock.reset();
        self.st.drafts.remove(&Field::DockSearch);
        self.st.drafts.remove(&Field::FolderName);
    }

    fn show_dock(&mut self, page: Page, at: At) {
        let widget = What::Widget(Island::Apps);
        let same = self.shown.panel.as_ref().filter(|p| p.what == widget && p.monitor == at.monitor);
        if same.is_some() && self.st.dock.page == page && at.slot == Slot::Bar(Island::Apps) {
            self.close(true);
            return;
        }
        let from = if at.slot == Slot::Bar(Island::Apps) {
            Some(at.from)
        } else if let Some(open) = same {
            // Back, search and an in-grid folder all belong to this same menu.
            Some(open.from)
        } else {
            // Win+number acts on the main monitor, even if the pointer is elsewhere.
            self.screen(at.monitor).and_then(|s| s.button(Some(Island::Apps), &widget, &page))
        };
        self.open(widget, Some(at.monitor), from);
        self.close_dock();
        if let Page::Edit(Some(name)) = &page {
            if let Some(folder) = self.st.cfg.dock.find(name) {
                self.st.dock.checked.extend(folder.apps.iter().cloned());
                self.st.drafts.insert(Field::FolderName, TextBox::new(name));
            }
        }
        if page == Page::Import && !self.run.hands_off {
            self.st.dock.loading = true;
            let generation = self.st.dock.generation;
            let link = self.link.clone();
            util::thread("dock-pins", move || link.send(Msg::DockPins(generation, apps::dock_pins())));
        }
        let field = page.field();
        self.st.dock.page = page;
        self.set_field(field);
        self.dirty |= topic::VIEW;
    }

    pub fn dock_pins_ready(&mut self, generation: u64, pins: Vec<Shortcut>) {
        if self.st.dock.generation != generation || !self.st.dock.loading || self.st.dock.page != Page::Import {
            return;
        }
        self.st.dock.candidates = candidates(&pins, &self.st.apps);
        self.st.dock.loading = false;
        self.dirty |= topic::VIEW;
    }

    pub fn submit_dock(&mut self) {
        if self.panel() != Some(&What::Widget(Island::Apps)) {
            return;
        }
        let at = self.keyboard();
        match self.st.dock.page {
            Page::All if self.st.draft(Field::DockSearch).trim().is_empty() => {
                if let Some(action) = entry(&self.st, &self.st.tasks_on(at.monitor), 0, false) {
                    self.act(action, at);
                }
            }
            Page::All | Page::Folder(_) => {
                if let Some(t) = matches(&self.st, at.monitor).first() {
                    self.act(Act::App(t.id.clone()), at);
                }
            }
            _ => self.dock_action(Action::Apply, at),
        }
    }

    pub fn dock_action(&mut self, action: Action, at: At) {
        match action {
            Action::Show(page) => self.show_dock(page, at),
            Action::New(id) => {
                if self.st.pins().contains(&id) {
                    self.show_dock(Page::Edit(None), at);
                    self.st.dock.checked.insert(id);
                }
            }
            _ if self.panel() != Some(&What::Widget(Island::Apps)) => {}
            Action::Pick(id) => {
                if choices(&self.st).contains(&&id) && !(self.st.dock.page == Page::Import && self.st.pins().contains(&id)) {
                    if !self.st.dock.checked.remove(&id) {
                        self.st.dock.checked.insert(id);
                    }
                    self.dirty |= topic::VIEW;
                }
            }
            Action::Apply if can_apply(&self.st) => {
                let mut pins = self.st.pins().to_vec();
                let chosen = &self.st.dock.checked;
                match self.st.dock.page.clone() {
                    Page::Edit(old) => {
                        let name = self.st.draft(Field::FolderName).trim().to_string();
                        let apps = pins.iter().filter(|id| chosen.contains(*id)).cloned().collect();
                        self.set(|c| {
                            if c.dock.save(old.as_deref(), &name, apps, &pins) {
                                c.bar.pins = Some(pins);
                            }
                        });
                        self.show_dock(Page::Folder(name), at);
                    }
                    Page::Import => {
                        for id in &self.st.dock.candidates {
                            if chosen.contains(id) && !pins.contains(id) {
                                pins.push(id.clone());
                            }
                        }
                        let shown = chosen.clone();
                        self.set(|c| {
                            c.bar.hidden_apps.retain(|id| !shown.contains(id));
                            c.bar.pins = Some(pins);
                        });
                        self.show_dock(Page::All, at);
                    }
                    _ => {}
                }
            }
            Action::Ungroup(name) if self.st.dock.page == Page::Edit(Some(name.clone())) => {
                self.set(|c| c.dock.folders.retain(|f| f.name != name));
                self.show_dock(Page::All, at);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn example() -> State {
        let mut st = State::new(Default::default(), desktop_bar_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let pins = vec!["Editor".into(), "Files".into(), "Terminal".into()];
        st.tasks = pins.iter().map(|id: &String| Task { id: id.clone(), pinned: true, ..Default::default() }).collect();
        st.cfg.dock.save(None, "Work", pins[..2].to_vec(), &pins);
        st.cfg.bar.pins = Some(pins);
        st
    }
    #[test]
    fn search_and_shortcuts_keep_all_members_reachable() {
        let mut st = example();
        // Nothing runs, so nothing is on the bar until all apps are.
        assert!(numbered(&st, 1, 0, false).is_none());
        assert!(entry(&st, &st.tasks_on(1), 1, false).is_some());
        assert_eq!(matches(&st, 1).len(), 3);
        st.tasks[2].windows = vec![7];
        assert!(matches!(numbered(&st, 1, 0, false), Some(Act::App(id)) if id == "Terminal"));
        st.cfg.dock.all_apps = true;
        assert!(matches!(numbered(&st, 1, 0, false), Some(Act::Dock(Action::Show(Page::Folder(name)))) if name == "Work"));
        assert!(matches!(numbered(&st, 1, 1, false), Some(Act::App(id)) if id == "Terminal"));
        st.drafts.insert(Field::DockSearch, TextBox::new("fileS"));
        assert_eq!(matches(&st, 1).len(), 1);
        st.drafts.insert(Field::DockSearch, TextBox::new("work"));
        assert_eq!(matches(&st, 1).len(), 2);
        st.dock.page = Page::Folder("Work".into());
        st.drafts.insert(Field::DockSearch, TextBox::new("Terminal"));
        assert!(matches(&st, 1).is_empty());
        st.cfg.dock.folders.clear();
        assert!(matches(&st, 1).is_empty());
    }
    #[test]
    fn windows_review_uses_recognized_ids_and_ignores_shortcut_names() {
        let local = apps::App { id: "Editor".into(), target: r"C:\Tools\editor.exe".into(), ..Default::default() };
        let pins = [
            Shortcut { id: "editor".into(), ..Default::default() },
            Shortcut { program: r"C:\Tools\Editor.exe".into(), ..Default::default() },
            Shortcut { id: "https://example.invalid".into(), file: r"C:\Apps\Shortcut.lnk".into(), ..Default::default() },
        ];
        let link = apps::App { id: r"C:\Apps\Shortcut.lnk".into(), ..Default::default() };
        let malformed = [Shortcut { id: link.id.clone(), program: "arbitrary.cmd".into(), ..Default::default() }];
        assert_eq!(candidates(&pins, &[local]), ["Editor"]);
        assert!(candidates(&malformed, &[link]).is_empty());
    }
    #[test]
    fn scrolling_is_per_screen() {
        let mut st = example();
        let tasks: Vec<_> = (0..12).map(|i| Task { id: i.to_string(), ..Default::default() }).collect();
        let rows = st.cfg.dock.project(&tasks);
        st.dock.view(1, &rows, 4, 0);
        assert!(st.dock.wheel(1, rows.len(), 4, -240));
        assert_eq!(st.dock.view(1, &rows, 4, 0), 2..6);
        assert_eq!(st.dock.view(2, &rows, 4, 0), 0..4);
    }
}
