//! What each piece of glass shows. Views only read the state; clicking returns an `Act`.
pub mod agenda;
pub mod bar;
pub mod batteries;
pub mod bin;
pub mod clips;
#[cfg(test)]
mod coverage;
pub mod dock;
pub mod downloads;
pub mod editor;
pub mod home;
pub mod menu;
pub mod quick;
pub mod settings;
pub mod start;
pub mod switcher;
pub mod welcome;
pub mod widgets;

use crate::state::*;
use crate::ui::{Ctx, ScrollContent, Ui};
use desktop_bar_compose::painter::Shared;

/// Parts of the state. A view is painted again only when one of its parts changed.
pub mod topic {
    pub const CLOCK: u32 = 1;
    pub const MEDIA: u32 = 1 << 1;
    pub const SOUND: u32 = 1 << 2;
    pub const NET: u32 = 1 << 3;
    pub const POWER: u32 = 1 << 4;
    pub const STATS: u32 = 1 << 5;
    pub const APPS: u32 = 1 << 6;
    pub const ICONS: u32 = 1 << 7;
    pub const NOTES: u32 = 1 << 8;
    pub const TRAY: u32 = 1 << 9;
    pub const WEATHER: u32 = 1 << 10;
    pub const AGENDA: u32 = 1 << 11;
    pub const LISTS: u32 = 1 << 12;
    pub const TIMER: u32 = 1 << 13;
    pub const SEARCH: u32 = 1 << 14;
    pub const LIMITS: u32 = 1 << 15;
    pub const GITHUB: u32 = 1 << 16;
    pub const SCREEN: u32 = 1 << 17;
    pub const WALL: u32 = 1 << 18;
    pub const EDIT: u32 = 1 << 19;
    pub const PRIVACY: u32 = 1 << 20;
    pub const PILL: u32 = 1 << 21;
    pub const VIEW: u32 = 1 << 22;
    pub const PLAYERS: u32 = 1 << 24;
    pub const BIN: u32 = 1 << 25;
    pub const BATTERIES: u32 = 1 << 26;
    pub const ALL: u32 = u32::MAX;
}

/// What a surface is called, for those who cannot see it.
pub fn title(st: &State, w: &What) -> String {
    use desktop_bar_core::i18n::tr;
    match w {
        What::Home => tr("Home").into(),
        What::Agenda => tr("Date and time").into(),
        What::Start => tr("Start").into(),
        What::Code => tr("Login code").into(),
        What::Clips => tr("Clipboard").into(),
        What::Shot => tr("Screenshot").into(),
        What::Quick(_) => tr("Quick settings").into(),
        What::Weather => tr("Weather").into(),
        What::Windows(id) => st.app_name(id),
        What::Carried(w) => st.wins.iter().find(|x| x.hwnd == *w).map_or(String::new(), |x| x.title.clone()),
        What::Settings(_) => tr("Settings").into(),
        What::Welcome(_) => desktop_bar_core::APP.into(),
        What::Switcher => tr("Switch windows").into(),
        What::Menu(Menu::Uninstall(id)) => menu::question(st, id),
        What::Menu(_) => tr("Menu").into(),
        What::Tip(t) => t.clone(),
        What::Island(i) | What::Widget(i) => settings::island_name(*i).into(),
    }
}

pub fn topics(w: &What) -> u32 {
    use desktop_bar_core::config::Island as I;
    use topic::*;
    match w {
        What::Island(I::Pill) => PILL | MEDIA | TIMER | NOTES | ICONS | AGENDA | CLOCK | SOUND | LISTS,
        What::Island(I::Status) => CLOCK | NET | SOUND | POWER | WEATHER | PRIVACY,
        What::Island(I::Tray) => TRAY | ICONS,
        What::Island(I::ShowDesktop | I::Downloads) => 0,
        What::Widget(I::Downloads) => CLOCK | EDIT | VIEW,
        What::Island(I::Bin) => BIN,
        What::Widget(I::Bin) => BIN | CLOCK | VIEW,
        What::Island(I::Batteries) | What::Widget(I::Batteries) => BATTERIES | VIEW,
        What::Island(I::Apps) => APPS | ICONS,
        What::Widget(I::Apps) => APPS | ICONS | EDIT | VIEW,
        What::Island(I::Memory | I::Cpu | I::Gpu | I::Disk | I::Network) => STATS,
        What::Widget(I::Memory | I::Cpu | I::Gpu | I::Disk | I::Network) => STATS | ICONS,
        What::Island(I::Ai) | What::Widget(I::Ai) => LIMITS | CLOCK,
        What::Island(I::Github) | What::Widget(I::Github) => GITHUB,
        What::Island(I::ScreenTime) | What::Widget(I::ScreenTime) => SCREEN | ICONS | VIEW,
        What::Island(I::Wallpaper) | What::Widget(I::Wallpaper) => WALL | ICONS,
        What::Widget(_) => VIEW,
        What::Home => MEDIA | TIMER | ICONS | CLOCK | LISTS | EDIT | VIEW,
        What::Agenda => NOTES | ICONS | AGENDA | CLOCK | EDIT | VIEW,
        What::Start => SEARCH | ICONS | APPS | EDIT | VIEW,
        What::Code => PILL | VIEW,
        What::Clips => LISTS | ICONS | EDIT | VIEW | CLOCK,
        What::Shot => PILL | LISTS | ICONS | VIEW,
        What::Switcher => APPS | VIEW | ICONS | EDIT,
        What::Quick(_) => SOUND | NET | POWER | TRAY | ICONS | VIEW | EDIT | TIMER | NOTES,
        What::Weather => WEATHER,
        What::Windows(_) => APPS | ICONS | PLAYERS | MEDIA | VIEW,
        What::Carried(_) => APPS | ICONS,
        What::Menu(_) => VIEW,
        What::Tip(_) => 0,
        What::Settings(Page::Alerts | Page::Privacy) => VIEW | EDIT | ICONS | NOTES,
        What::Settings(_) | What::Welcome(_) => VIEW | EDIT | ICONS,
    }
}

/// A surface has a panel and a scrollable body. Changing tabs replaces its contents.
pub struct Key {
    shell: String,
    content: String,
}

/// How much of a surface a change replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// The same list: paint in place.
    InPlace,
    /// The same panel keeps its header and replaces its list.
    Content,
    /// A different page replaces all the content.
    Page,
}

pub fn change(old: &Key, new: &Key) -> Change {
    if old.shell != new.shell {
        Change::Page
    } else if old.content != new.content {
        Change::Content
    } else {
        Change::InPlace
    }
}

pub fn key(st: &State, w: &What) -> Key {
    use desktop_bar_core::config::Island as I;
    let (shell, content) = match w {
        What::Island(I::Pill) if st.copy_feedback() => ("text-copied".into(), String::new()),
        What::Island(I::Pill) => (
            match st.pill() {
                Pill::Media => format!("m{}", st.track.as_ref().map_or("", |t| t.title.as_str())),
                Pill::Shot => format!("s{}", st.shot.map_or(0, |s| s.id)),
                Pill::Toast => st.toast.as_ref().map_or(String::new(), |t| format!("t{}{}", t.note.id, t.note.title)),
                p => format!("{p:?}"),
            },
            String::new(),
        ),
        What::Island(i) => (format!("{i:?}"), String::new()),
        What::Widget(I::Apps) => (format!("dock{:?}", st.dock.page), st.draft(Field::DockSearch).to_owned()),
        What::Home => ("home".into(), format!("{:?}", st.tab)),
        What::Agenda => ("agenda".into(), format!("{:?}", st.active_agenda())),
        What::Clips => ("clips".into(), format!("{:?}", st.sort)),
        // The results and the app grid have distinct scroll positions.
        What::Start => (format!("start{}", st.draft(Field::Search).trim().is_empty()), String::new()),
        What::Settings(p) => ("settings".into(), format!("{p:?}")),
        w => (format!("{w:?}"), String::new()),
    };
    Key { shell, content }
}

/// Size in units of the interface, before scaling.
pub fn size(st: &State, sh: &Shared, ctx: Ctx, w: &What) -> (f32, f32) {
    match w {
        What::Island(i) => bar::size(st, sh, ctx, *i),
        What::Home => home::size(st, ctx),
        What::Agenda => agenda::size(st, ctx),
        What::Start => start::size(st, ctx),
        What::Code => bar::CODE_SIZE,
        What::Clips => clips::size(ctx),
        What::Shot => clips::shot_size(st),
        What::Switcher => switcher::size(st, ctx),
        What::Quick(q) => quick::size(st, ctx, *q),
        What::Widget(_) | What::Weather | What::Windows(_) => widgets::size(st, ctx, w),
        What::Carried(_) => widgets::PREVIEW,
        What::Menu(m) => menu::size(st, sh, ctx, m),
        What::Tip(t) if t.contains('\n') => {
            let lines = t.lines().take(5);
            let w = lines.clone().map(|s| sh.measure(s, 12.5, 400, None).0).fold(0.0f32, f32::max);
            ((w.ceil() + 24.0).min(442.0).min(ctx.w - 24.0), lines.count() as f32 * 21.0 + 14.0)
        }
        What::Tip(t) => (sh.measure(t, 12.5, 400, None).0.min(420.0).ceil() + 22.0 + if swatch(t).is_some() { 22.0 } else { 0.0 }, 30.0),
        What::Settings(_) => (settings::W.min(ctx.w - 24.0), settings::H.min(ctx.h - 90.0)),
        What::Welcome(_) => welcome::SIZE,
    }
}

/// Whether one simply takes the place of the other, as colours under a moving pointer do.
pub fn flows(a: &What, b: &What) -> bool {
    matches!((a, b), (What::Tip(a), What::Tip(b)) if swatch(a).is_some() && swatch(b).is_some())
}
/// A tip that names a colour shows it too.
fn swatch(t: &str) -> Option<desktop_bar_core::color::Color> {
    t.starts_with('#').then(|| desktop_bar_core::color::Color::parse(t)).flatten()
}

/// Corner radius of the glass.
pub fn radius(w: &What, h: f32) -> f32 {
    match w {
        What::Island(_) => (h / 2.0).min(24.0),
        What::Menu(_) => 18.0,
        What::Carried(_) => 15.0,
        What::Tip(_) => 11.0,
        What::Widget(_) | What::Weather | What::Windows(_) => 24.0,
        _ => 28.0,
    }
}

pub fn draw(ui: &mut Ui, w: &What) {
    // Fixed-height pages need a scroll surface when the available space
    // is smaller than the entire page. Use the same draw code and actions.
    use desktop_bar_core::config::Island::*;
    if matches!(w, What::Widget(Memory | Cpu | Gpu | Network | Disk | ScreenTime | Github) | What::Weather | What::Menu(_) | What::Welcome(_) | What::Code | What::Shot) {
        let natural = size(ui.st, ui.p.shared(), ui.ctx, w).1;
        if ui.p.area().h + 0.01 < natural {
            ui.out.body = Some((ui.p.area(), natural));
            ui.out.content = ScrollContent::Page;
            return;
        }
    }
    paint(ui, w);
}

fn paint(ui: &mut Ui, w: &What) {
    match w {
        What::Island(i) => bar::draw(ui, *i),
        What::Home => home::draw(ui),
        What::Agenda => agenda::draw(ui),
        What::Start => start::draw(ui),
        What::Code => bar::code(ui),
        What::Clips => clips::draw(ui),
        What::Shot => clips::shot(ui),
        What::Switcher => switcher::draw(ui),
        What::Quick(q) => quick::draw(ui, *q),
        What::Widget(_) | What::Weather | What::Windows(_) | What::Carried(_) => widgets::draw(ui, w),
        What::Menu(m) => menu::draw(ui, m),
        What::Tip(t) if t.contains('\n') => {
            let mut a = ui.p.area().inset(11.0, 7.0);
            for line in t.lines().take(5) {
                ui.text(line, a.cut_top(21.0), 12.5, 400, ui.c.text);
            }
        }
        What::Tip(t) => {
            let mut a = ui.p.area();
            if let Some(c) = swatch(t) {
                a.cut_left(9.0);
                ui.p.fill(a.cut_left(16.0).center(16.0, 16.0), 5.0, c);
            }
            ui.center(t, a.inset(6.0, 0.0), 12.5, 400, ui.c.text)
        }
        What::Settings(p) => settings::draw(ui, *p),
        What::Welcome(n) => welcome::draw(ui, *n),
    }
}

/// The scrolled part, if `draw` declared one. The area is as wide as the window onto it.
pub fn body(ui: &mut Ui, w: &What, content: ScrollContent) {
    match content {
        ScrollContent::Page => return paint(ui, w),
        ScrollContent::QuickGrid => return quick::grid(ui, ui.p.area(), true),
        ScrollContent::Microphone => return quick::input_devices(ui, ui.p.area(), true),
        ScrollContent::List => {}
    }
    match w {
        What::Home => home::body(ui),
        What::Agenda => agenda::body(ui),
        What::Start => start::body(ui),
        What::Clips => clips::body(ui),
        What::Quick(q) => quick::body(ui, *q),
        What::Settings(p) => settings::body(ui, *p),
        What::Widget(_) | What::Weather | What::Windows(_) => widgets::body(ui, w),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_list_changes_under_the_same_chrome() {
        let look = desktop_bar_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        let home = key(&st, &What::Home);
        st.tab = Tab::Todo;
        let todo = key(&st, &What::Home);
        assert_eq!(change(&home, &todo), Change::Content);
        st.cfg.home.calendar = true;
        st.cfg.home.notifications = true;
        let calendar = key(&st, &What::Agenda);
        assert_eq!(change(&todo, &calendar), Change::Page);
        st.agenda_tab = AgendaTab::Notes;
        let notes = key(&st, &What::Agenda);
        assert_eq!(change(&calendar, &notes), Change::Content);
        assert_eq!(change(&todo, &key(&st, &What::Home)), Change::InPlace);
        st.tab = Tab::Stash;
        assert_eq!(change(&notes, &key(&st, &What::Agenda)), Change::InPlace);
        assert_eq!(change(&key(&st, &What::Settings(Page::General)), &key(&st, &What::Settings(Page::Look))), Change::Content);
        let clips = key(&st, &What::Clips);
        st.sort = desktop_bar_core::stash::Sort::Pictures;
        assert_eq!(change(&clips, &key(&st, &What::Clips)), Change::Content);
        assert_eq!(change(&key(&st, &What::Quick(Quick::Main)), &key(&st, &What::Quick(Quick::Wifi))), Change::Page);
        assert_eq!(change(&key(&st, &What::Welcome(0)), &key(&st, &What::Welcome(1))), Change::Page);
        assert_eq!(change(&home, &key(&st, &What::Settings(Page::General))), Change::Page);
    }
}
