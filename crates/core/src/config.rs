//! Settings. One TOML file; anything missing or wrong falls back to its default.
use crate::color::Color;
use crate::feeds::Town;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

macro_rules! choice {
    ($(#[$m:meta])* $n:ident { $($v:ident),+ }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum $n { #[default] $($v),+ }
        impl $n { pub const ALL: &'static [$n] = &[$($n::$v),+]; }
    };
}

choice!(Edge { Bottom, Top });
choice!(
    /// Which open apps the bar of a screen shows, when there is one on every screen. `MainAndOwn`: all of them on the
    /// main one, elsewhere those with a window there. `Own`: on each those with a window there; pins stay on the main one.
    AppsOn { Everywhere, MainAndOwn, Own }
);
choice!(
    /// When the bar leaves by itself.
    Hide { Never, Covered, Always }
);
choice!(
    /// Which limit of an account stands for all of them.
    Number { Fullest, Session, Week }
);
choice!(
    /// What the numbers and rings of the AI limits stand for.
    Count { Left, Used }
);
choice!(
    /// How much of the AI limits the bar shows: only rings, one inside the other, or also words.
    Detail { Rings, Numbers, Names }
);
choice!(
    /// Which news of the agents in T3 Code the pill tells: none, only when one cannot go on alone, or also when one is done.
    Agents { Off, Needed, All }
);
choice!(
    /// Where an AI account is shown.
    Seat { Bar, Panel, Hidden }
);
choice!(
    /// What the disk island tells: the space that is left, or how busy the drive is.
    DiskShows { Free, Activity }
);
choice!(Glass { Live, Wallpaper, Solid });
choice!(Theme { Dark, Light, Auto });
choice!(MotionStyle { Springy, Calm });
choice!(MotionSpeed { Normal, Relaxed, Snappy });
choice!(Clock { Auto, H24, H12 });
choice!(Units { Celsius, Fahrenheit });
choice!(Size { Normal, Veyqn, Small, Large, Larger });

impl Size {
    pub fn factor(self) -> f32 {
        match self {
            Size::Veyqn => 0.8,
            Size::Small => 0.88,
            Size::Normal => 1.0,
            Size::Large => 1.14,
            Size::Larger => 1.3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Island {
    Status,
    Pill,
    Apps,
    Downloads,
    Bin,
    Batteries,
    Memory,
    Cpu,
    Gpu,
    Disk,
    Network,
    Ai,
    Github,
    ScreenTime,
    Wallpaper,
    Tray,
    ShowDesktop,
}

impl Island {
    pub const ALL: &'static [Island] = &[
        Island::Status,
        Island::Pill,
        Island::Apps,
        Island::Downloads,
        Island::Bin,
        Island::Batteries,
        Island::Memory,
        Island::Cpu,
        Island::Gpu,
        Island::Disk,
        Island::Network,
        Island::Ai,
        Island::Github,
        Island::ScreenTime,
        Island::Wallpaper,
        Island::Tray,
        Island::ShowDesktop,
    ];
    /// Essential islands are never dropped automatically when space is tight.
    pub fn fixed(self) -> bool {
        matches!(self, Island::Pill | Island::Apps | Island::Status)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub look: Look,
    pub bar: Bar,
    pub dock: crate::dock::Dock,
    pub batteries: BatteryDisplay,
    pub home: Home,
    pub weather: WeatherCfg,
    pub search: SearchCfg,
    pub alerts: Alerts,
    pub games: Games,
    pub feeds: Feeds,
    pub history: crate::stash::HistoryLimits,
    pub ai: Ai,
}

/// Local choices only. Shared layouts do not include this section. No
/// readings, hardware IDs or raw device names are saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BatteryDisplay {
    /// In automatic mode, take this many live devices with the lowest levels.
    pub count: u8,
    /// Explicit selection order. An empty selection stays empty.
    pub pins: Option<Vec<i64>>,
}

impl Default for BatteryDisplay {
    fn default() -> Self {
        Self { count: 2, pins: None }
    }
}

impl BatteryDisplay {
    pub const MAX: usize = 5;

    fn repair(&mut self) {
        self.count = self.count.clamp(1, Self::MAX as u8);
        if let Some(pins) = &mut self.pins {
            let mut seen = std::collections::HashSet::new();
            pins.retain(|id| seen.len() < Self::MAX && seen.insert(*id));
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    /// Look only for verified Desktop Bar releases in this fork.
    pub auto_update: bool,
    /// `auto`, or the code of one of the languages in `i18n`.
    pub language: String,
    pub name: String,
    /// How large the bar is. Everything that opens from it has a size of its own.
    pub size: Size,
    /// Menus, panels and Settings.
    pub panel_size: Size,
    pub alt_tab_size: Size,
    pub replace_taskbar: bool,
    pub win_key: bool,
    pub alt_tab: bool,
    pub media_keys: bool,
    /// Win+V opens our list of copied things.
    pub clips_key: bool,
    pub clock: Clock,
    pub week_starts_monday: bool,
    pub welcomed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub theme: Theme,
    pub glass: Glass,
    /// 0.3 (clear) – 0.95 (nearly solid).
    pub tint: f32,
    /// `#rrggbb`; empty follows the wallpaper.
    pub accent: String,
    pub font: String,
    pub style: MotionStyle,
    pub speed: MotionSpeed,
    /// Off: everything arrives at once, whatever the three below say.
    pub animations: bool,
    pub hover_animations: bool,
    pub click_animations: bool,
    /// The Start icon lies on its side while Start is open.
    pub start_turn: bool,
    pub marquee: bool,
    pub album_colour: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bar {
    pub edge: Edge,
    /// A missing version in a saved layout predates the Downloads button.
    #[serde(default)]
    layout_version: u32,
    pub order: Vec<Island>,
    pub layouts: crate::arrange::Layouts,
    pub all_screens: bool,
    /// Only with a bar on every screen.
    pub apps_on: AppsOn,
    /// Open panels beside the bar without moving its islands.
    pub floating_panels: bool,
    /// Dismiss a panel after the pointer has deliberately moved away.
    pub auto_close_panels: bool,
    pub hide: Hide,
    /// Only while the bar never hides.
    pub reserve_space: bool,
    /// App icon size in device-independent pixels.
    pub icon_size: f32,
    pub magnify: bool,
    pub middle_click_closes: bool,
    pub labels: bool,
    pub disk: DiskShows,
    /// App ids. `None` until the first change: then the taskbar's own pins are used.
    pub pins: Option<Vec<String>>,
    pub hidden_apps: Vec<String>,
    pub icons: BTreeMap<String, String>,
    pub start_pins: Option<Vec<String>>,
    /// Persistent notification icon identities, in the order they were pinned.
    pub tray_pins: Vec<String>,
}

impl Bar {
    /// Whoever pins an app wants to see it, also after hiding it once.
    pub fn pin(&mut self, mut pins: Vec<String>, id: String) {
        self.hidden_apps.retain(|h| *h != id);
        if !pins.contains(&id) {
            pins.push(id);
        }
        self.pins = Some(pins);
    }
    pub fn set_island(&mut self, island: Island, show: bool) {
        self.mark_custom();
        if !show {
            self.order.retain(|i| *i != island);
        } else if !self.order.contains(&island) {
            if island == Island::Bin {
                let at = self.order.iter().position(|i| *i == Island::Downloads).or_else(|| self.order.iter().position(|i| *i == Island::Apps)).map_or(self.order.len(), |n| n + 1);
                self.order.insert(at, island);
            } else if island == Island::Downloads {
                let at = self.order.iter().position(|i| *i == Island::Apps).map_or(self.order.len(), |n| n + 1);
                self.order.insert(at, island);
            } else {
                self.order.push(island);
            }
        }
    }

    pub fn toggle_tray_pin(&mut self, key: &str) {
        self.toggle_tray_pin_on("", key);
    }

    pub fn toggle_tray_pin_on(&mut self, display: &str, key: &str) {
        if self.tray_pins.iter().any(|k| k == key) {
            self.tray_pins.retain(|k| k != key);
        } else {
            self.tray_pins.push(key.to_owned());
            if self.has_override(display) {
                let mut p = self.plan(display);
                if !p.order.contains(&Island::Tray) {
                    let z = p.zone(Island::Status);
                    let index = p.order.iter().take_while(|&&i| i != Island::Status).filter(|&&i| p.zone(i) == z).count();
                    p.place(Island::Tray, z, index);
                    self.save_plan(display, p);
                }
            } else if !self.order.contains(&Island::Tray) {
                let at = self.order.iter().position(|i| *i == Island::Status).unwrap_or(0);
                self.order.insert(at, Island::Tray);
            }
        }
    }
}

impl Bar {
    pub const ICON_SIZE_MIN: f32 = 16.0;
    pub const ICON_SIZE_MAX: f32 = 32.0;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Home {
    pub media: bool,
    pub spectrum: bool,
    pub timer: bool,
    pub stash: bool,
    pub todo: bool,
    pub notifications: bool,
    pub calendar: bool,
    pub focus_minutes: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeatherCfg {
    pub town: Option<Town>,
    pub units: Units,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchCfg {
    pub files: bool,
    pub recent: bool,
    /// Every app below the pins in Start; without it the search still finds them.
    pub all_apps: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alerts {
    pub do_not_disturb: bool,
    pub in_pill: bool,
    pub bar_only: bool,
    pub badges: bool,
    pub codes: bool,
    pub seconds: u32,
    pub agents: Agents,
    /// Screenshots wait in the pill for a moment, to be dragged somewhere.
    pub shots: bool,
    /// Brief, content-free feedback for text accepted by clipboard history.
    pub copy_feedback: bool,
    pub muted: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Games {
    pub step_aside: bool,
    pub reveal_button: bool,
    pub exes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Feeds {
    pub github: String,
    pub calendars: Vec<String>,
    pub clipboard: bool,
    /// The presence of a widget (including an imported one) is never consent.
    pub screen_time: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ai {
    /// Read what T3 Code knows.
    pub t3: bool,
    /// Read what the Claude app and Claude Code tell.
    pub claude: bool,
    pub codex: bool,
    /// Local JSON files with additional limits.
    pub sources: Vec<String>,
    pub number: Number,
    pub count: Count,
    pub detail: Detail,
    pub warn: bool,
    /// By account. For the others see `usage::seats`.
    pub accounts: BTreeMap<String, Seat>,
}

impl Default for General {
    fn default() -> Self {
        Self {
            auto_update: true,
            language: crate::i18n::AUTO.into(),
            name: String::new(),
            size: Size::Normal,
            panel_size: Size::Normal,
            alt_tab_size: Size::Normal,
            replace_taskbar: true,
            win_key: true,
            alt_tab: true,
            media_keys: true,
            clips_key: true,
            clock: Clock::Auto,
            week_starts_monday: true,
            welcomed: false,
        }
    }
}
impl Default for Look {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            glass: Glass::Live,
            tint: 0.34,
            accent: String::new(),
            font: String::new(),
            style: MotionStyle::Springy,
            speed: MotionSpeed::Relaxed,
            animations: true,
            hover_animations: true,
            click_animations: true,
            start_turn: true,
            marquee: true,
            album_colour: true,
        }
    }
}
impl Default for Bar {
    fn default() -> Self {
        use Island::*;
        Self {
            edge: Edge::Top,
            layout_version: 2,
            layouts: Default::default(),
            order: vec![Disk, Memory, Cpu, Gpu, Status, Pill, Apps, Downloads, Bin, Ai, ShowDesktop],
            all_screens: true,
            apps_on: AppsOn::Everywhere,
            floating_panels: true,
            auto_close_panels: false,
            hide: Hide::Never,
            reserve_space: true,
            icon_size: 26.0,
            magnify: false,
            middle_click_closes: false,
            labels: true,
            disk: DiskShows::Free,
            pins: None,
            hidden_apps: vec![],
            icons: BTreeMap::new(),
            start_pins: None,
            tray_pins: vec![],
        }
    }
}
impl Default for Home {
    fn default() -> Self {
        Self { media: true, spectrum: true, timer: true, stash: false, todo: true, notifications: false, calendar: true, focus_minutes: 25 }
    }
}
impl Default for WeatherCfg {
    fn default() -> Self {
        Self { town: None, units: Units::Celsius }
    }
}
impl Default for SearchCfg {
    fn default() -> Self {
        Self { files: false, recent: false, all_apps: true }
    }
}
impl Default for Alerts {
    fn default() -> Self {
        Self { do_not_disturb: false, in_pill: false, bar_only: false, badges: true, codes: false, seconds: 6, agents: Agents::Off, shots: false, copy_feedback: true, muted: vec![] }
    }
}
impl Default for Games {
    fn default() -> Self {
        Self { step_aside: true, reveal_button: true, exes: vec![] }
    }
}
impl Default for Ai {
    fn default() -> Self {
        Self { t3: false, claude: false, codex: false, sources: vec![], number: Number::Fullest, count: Count::Left, detail: Detail::Rings, warn: true, accounts: BTreeMap::new() }
    }
}
impl Ai {
    pub fn enabled(&self) -> bool {
        self.t3 || self.claude || self.codex || !self.sources.is_empty()
    }
    /// What to show for a limit of which this share, 0–1, is used.
    pub fn shown(&self, used: f32) -> f32 {
        match self.count {
            Count::Left => 1.0 - used,
            Count::Used => used,
        }
    }
}
impl Config {
    /// One bad value must not throw away the whole file, so each section is read on its own.
    pub fn parse(text: &str) -> Config {
        let Ok(t) = text.parse::<toml::Table>() else { return Config::default() };
        fn section<T: for<'a> Deserialize<'a> + Default + Serialize>(t: &toml::Table, k: &str) -> T {
            let Some(v) = t.get(k) else { return T::default() };
            if let Ok(x) = v.clone().try_into() {
                return x;
            }
            // Drop the keys that do not parse, keep the rest.
            let mut good = toml::Table::new();
            for (key, val) in v.as_table().into_iter().flatten() {
                let mut one = toml::Table::new();
                one.insert(key.clone(), val.clone());
                if toml::Value::Table(one).try_into::<T>().is_ok() {
                    good.insert(key.clone(), val.clone());
                }
            }
            toml::Value::Table(good).try_into().unwrap_or_default()
        }
        let mut c = Config {
            general: section(&t, "general"),
            look: section(&t, "look"),
            bar: section(&t, "bar"),
            dock: section(&t, "dock"),
            batteries: section(&t, "batteries"),
            home: section(&t, "home"),
            weather: section(&t, "weather"),
            search: section(&t, "search"),
            alerts: section(&t, "alerts"),
            games: section(&t, "games"),
            feeds: section(&t, "feeds"),
            history: section(&t, "history"),
            ai: section(&t, "ai"),
        };
        c.repair();
        c
    }
    /// Does anything need the notifications of other programs? If not, nobody reads them.
    pub fn reads_notifications(&self) -> bool {
        self.home.notifications || self.alerts.in_pill || self.alerts.codes
    }
    pub fn screen_time(&self) -> bool {
        self.feeds.screen_time
    }
    /// Every setting as in a new installation. The welcome does not come back.
    pub fn reset(&mut self) {
        let welcomed = self.general.welcomed;
        *self = Config::default();
        self.general.welcomed = welcomed;
        self.repair();
    }
    pub fn repair(&mut self) {
        // Old preferences must never turn online providers back on.
        self.feeds.github.clear();
        self.feeds.calendars.clear();
        self.history.repair();
        self.batteries.repair();
        self.ai.sources.retain(|s| s.as_bytes().get(1) == Some(&b':') && matches!(s.as_bytes().get(2), Some(b'/' | b'\\')));
        self.bar.order.retain(|i| *i != Island::Github);
        // A language this version does not have, from a newer one or a typo, follows the system.
        if crate::i18n::find(&self.general.language).is_none() {
            self.general.language = crate::i18n::AUTO.into();
        }
        let mut seen = std::collections::HashSet::new();
        self.bar.order.retain(|i| seen.insert(*i));
        for (must, at) in [(Island::Pill, self.bar.order.len() / 2), (Island::Status, 0), (Island::Apps, usize::MAX)] {
            if !self.bar.order.contains(&must) && !self.bar.opted_out(must) {
                let mut at = at.min(self.bar.order.len());
                if must == Island::Apps && self.bar.order.last() == Some(&Island::ShowDesktop) {
                    at -= 1;
                }
                self.bar.order.insert(at, must);
            }
        }
        if self.bar.layout_version == 0 {
            self.bar.set_island(Island::Downloads, true);
            self.bar.layout_version = 1;
        }
        if self.bar.layout_version < 2 {
            self.bar.set_island(Island::Bin, true);
            self.bar.layout_version = 2;
        }
        self.bar.repair_plans();
        self.dock.repair(self.bar.pins.as_deref());
        self.look.tint = if self.look.tint.is_finite() { self.look.tint.clamp(0.3, 0.95) } else { Look::default().tint };
        self.bar.icon_size = if self.bar.icon_size.is_finite() { self.bar.icon_size.clamp(Bar::ICON_SIZE_MIN, Bar::ICON_SIZE_MAX).round() } else { 26.0 };
        if !matches!(self.look.accent.as_str(), "" | "windows") && Color::parse(&self.look.accent).is_none() {
            self.look.accent.clear();
        }
        self.alerts.seconds = self.alerts.seconds.clamp(2, 60);
        self.home.focus_minutes = self.home.focus_minutes.clamp(1, 240);
    }
    pub fn load(path: &Path) -> Config {
        let Some(t) = crate::store::read(path) else { return Config::default() };
        if t.parse::<toml::Table>().is_err() {
            // A slip made by hand would otherwise be lost for good with the next change.
            let _ = std::fs::copy(path, path.with_extension("broken.toml"));
        }
        Config::parse(&t)
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::store::write_atomic(path, text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pinning_shows_an_app_that_was_hidden() {
        let mut b = Bar { hidden_apps: vec!["editor".into(), "other".into()], ..Default::default() };
        let pins = vec!["files".to_string(), "editor".into()];
        b.pin(pins.clone(), "editor".into());
        assert_eq!((b.pins.as_ref(), b.hidden_apps.as_slice()), (Some(&pins), &["other".to_string()][..]));
        b.pin(pins, "new".into());
        assert_eq!(b.pins.unwrap(), ["files", "editor", "new"]);
    }
    #[test]
    fn both_resets_keep_the_way_to_the_desktop() {
        let mut c = Config::default();
        c.bar.set_island(Island::ShowDesktop, false);
        assert!(!c.bar.order.contains(&Island::ShowDesktop));
        let mut layout = c.clone();
        layout.bar.reset_plan("");
        assert_eq!(layout.bar.order.last(), Some(&Island::ShowDesktop));
        // Hiding it is still a choice that lasts.
        assert!(!Config::parse(&toml::to_string_pretty(&c).unwrap()).bar.order.contains(&Island::ShowDesktop));
        c.reset();
        assert_eq!(c.bar.order.last(), Some(&Island::ShowDesktop));
    }
    #[test]
    fn a_reset_is_a_new_installation_without_the_welcome() {
        let mut c = Config::default();
        c.general.welcomed = true;
        c.general.name = "Sample".into();
        c.general.size = Size::Small;
        c.general.alt_tab_size = Size::Larger;
        c.feeds.clipboard = true;
        c.bar.pins = Some(vec!["example".into()]);
        c.bar.set_island(Island::Network, true);
        c.reset();
        let mut fresh = Config::default();
        fresh.repair();
        fresh.general.welcomed = true;
        assert_eq!(c, fresh);
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
    }
    #[test]
    fn battery_choices_round_trip_and_respect_the_five_slot_limit() {
        let parse = |s: &str| Config::parse(&format!("[batteries]\n{s}")).batteries;
        assert_eq!(Config::parse("").batteries, BatteryDisplay { count: 2, pins: None });
        for count in 1..=5 {
            assert_eq!(parse(&format!("count = {count}")).count, count);
        }
        assert_eq!(parse("count = 0").count, 1);
        assert_eq!(parse("count = 99").count, 5);
        assert_eq!(parse("count = 4\npins = [\"wrong\"]"), BatteryDisplay { count: 4, pins: None });
        assert_eq!(parse("pins = [4, 4, 2, 8, 3, -1, 90]").pins, Some(vec![4, 2, 8, 3, -1]));
        for pins in [None, Some(vec![]), Some(vec![20, 72, -945, i64::MAX, i64::MIN])] {
            let mut cfg = Config::default();
            cfg.batteries.pins = pins;
            let saved = toml::to_string(&cfg).unwrap();
            assert_eq!(Config::parse(&saved).batteries, cfg.batteries);
        }
    }
    #[test]
    fn history_limits_keep_legacy_defaults_and_validate_each_field() {
        use crate::stash::HistoryLimits;
        let legacy = Config::parse("[feeds]\nclipboard = true");
        assert!(legacy.feeds.clipboard);
        assert_eq!(legacy.history, HistoryLimits { text_and_files: 150, pictures: 60, hours: 72 });
        let chosen = Config::parse("[history]\ntext_and_files = 50\npictures = 15\nhours = 24");
        assert_eq!(chosen.history, HistoryLimits { text_and_files: 50, pictures: 15, hours: 24 });
        assert_eq!(Config::parse(&toml::to_string(&chosen).unwrap()).history, chosen.history);
        let malformed = Config::parse("[history]\ntext_and_files = 0\npictures = 120\nhours = -99");
        assert_eq!(malformed.history, HistoryLimits { pictures: 120, ..Default::default() });
    }

    #[test]
    fn downloads_follow_apps_once_for_new_and_legacy_layouts() {
        use Island::*;
        assert!(Bar::default().order.windows(2).any(|pair| pair == [Apps, Downloads]));
        assert!(!Downloads.fixed() && Island::ALL.contains(&Downloads));
        let mut c = Config::parse("[bar]\norder = ['cpu', 'apps', 'status', 'pill', 'show-desktop']\nedge = 'top'");
        c.repair();
        assert_eq!(c.bar.order, [Cpu, Apps, Downloads, Bin, Status, Pill, ShowDesktop]);
        assert_eq!(c.bar.edge, Edge::Top);
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
        let repaired = Config::parse("[bar]\norder = ['status', 'pill', 'show-desktop']");
        assert_eq!(repaired.bar.order, [Status, Pill, Apps, Downloads, Bin, ShowDesktop]);
    }

    #[test]
    fn fullscreen_reveal_defaults_on_and_can_be_disabled_independently() {
        let cfg = Config::parse("[games]\nstep_aside=false");
        assert!(cfg.games.reveal_button && !cfg.games.step_aside);
        let off = Config::parse("[games]\nreveal_button=false");
        assert!(!off.games.reveal_button && off.games.step_aside);
        assert_eq!(Config::parse(&toml::to_string_pretty(&off).unwrap()), off);
    }

    #[test]
    fn downloads_can_stay_hidden_or_move_without_displacing_show_desktop() {
        use Island::*;
        let mut c = Config::parse("[bar]\norder = ['downloads', 'status', 'pill', 'apps', 'downloads', 'show-desktop']");
        assert_eq!(c.bar.order, [Downloads, Bin, Status, Pill, Apps, ShowDesktop]);
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
        c.bar.set_island(Downloads, false);
        c.repair();
        let mut saved = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(saved.bar.order, [Bin, Status, Pill, Apps, ShowDesktop]);
        saved.bar.set_island(Downloads, true);
        assert_eq!(saved.bar.order, [Bin, Status, Pill, Apps, Downloads, ShowDesktop]);
    }

    #[test]
    fn middle_click_keeps_the_old_default_and_remembers_the_choice() {
        let mut c = Config::parse("[bar]\nmagnify = false");
        assert!(!c.bar.middle_click_closes);
        c.bar.middle_click_closes = true;
        let saved = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert!(saved.bar.middle_click_closes);
        assert!(!saved.bar.magnify);
    }

    #[test]
    fn defaults_allow_playback_without_starting_history_or_feeds() {
        let c = Config::default();
        assert!(c.home.media && c.home.spectrum);
        assert!(!c.feeds.clipboard && !c.alerts.shots && !c.screen_time());
        assert!(!c.search.files && !c.search.recent && !c.reads_notifications());
        assert!(c.weather.town.is_none() && c.feeds.github.is_empty() && c.feeds.calendars.is_empty());
        assert!(!c.ai.enabled() && c.alerts.agents == Agents::Off);
        let c = Config::parse("[home]\nmedia = false\n[bar]\norder = [\"screen-time\"]");
        assert!(!c.home.media && !c.screen_time());
        assert!(c.bar.order.contains(&Island::ScreenTime));
        assert!(Config::parse("[feeds]\nscreen_time=true").screen_time());
    }
    #[test]
    fn legacy_feeds_stay_off_and_updating_is_independent() {
        let c = Config::parse(
            r#"
[general]
auto_update = false
[feeds]
github = "profile"
calendars = ["https://example.invalid/events"]
clipboard = true
[ai]
sources = ["https://example.invalid/data", 'D:\local.json']
[bar]
order = ["github", "apps"]
"#,
        );
        assert!(Config::default().general.auto_update);
        assert!(!c.general.auto_update && c.feeds.clipboard);
        assert!(c.feeds.github.is_empty() && c.feeds.calendars.is_empty());
        assert!(!c.bar.order.contains(&Island::Github));
        assert_eq!(c.ai.sources, [r"D:\local.json"]);
    }

    #[test]
    fn veyqn_is_opt_in_and_does_not_rewrite_icon_preferences() {
        assert_eq!(Config::default().general.size, Size::Normal);
        let mut c = Config::parse("[general]\nsize = 'veyqn'\n[bar]\nicon_size = 28.0");
        assert_eq!(c.general.size, Size::Veyqn);
        assert_eq!((c.general.panel_size, c.general.alt_tab_size), (Size::Normal, Size::Normal), "a small bar must not shrink the rest");
        assert!(c.general.size.factor() < Size::Small.factor());
        assert_eq!(c.bar.icon_size, 28.0);
        for &size in Size::ALL {
            c.general.size = size;
            c.general.panel_size = size;
            c.general.alt_tab_size = size;
            let saved = toml::to_string_pretty(&c).unwrap();
            assert_eq!(Config::parse(&saved), c);
        }
    }

    #[test]
    fn round_trip() {
        let mut c = Config::default();
        c.bar.icons.insert("app".into(), "C:\\x.png".into());
        c.weather.town = Some(Town { name: "Łódź".into(), region: "PL".into(), lat: 51.7, lon: 19.4 });
        c.bar.pins = Some(vec!["a".into()]);
        assert!(Config::parse("[bar]\nall_screens = false").bar.floating_panels);
        assert!(!Config::parse("[bar]\nfloating_panels = false").bar.auto_close_panels);
        c.bar.floating_panels = false;
        c.bar.auto_close_panels = true;
        assert_eq!(c.bar.order.last(), Some(&Island::ShowDesktop));
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
        c.bar.order.pop();
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
    }

    #[test]
    fn tray_pins_keep_their_order_and_their_place_on_the_bar() {
        let mut c = Config::parse("[bar]\norder = [\"status\", \"pill\", \"apps\"]");
        assert!(c.bar.tray_pins.is_empty() && !c.bar.order.contains(&Island::Tray));
        c.bar.toggle_tray_pin("app:chat:1");
        c.bar.toggle_tray_pin("guid:2222");
        assert_eq!(c.bar.tray_pins, ["app:chat:1", "guid:2222"]);
        assert!(c.bar.order.windows(2).any(|pair| pair == [Island::Tray, Island::Status]));
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
        c.bar.toggle_tray_pin("app:chat:1");
        assert_eq!(c.bar.tray_pins, ["guid:2222"]);
        c.bar.order.rotate_left(1);
        c.bar.toggle_tray_pin("guid:2222");
        c.bar.toggle_tray_pin("app:chat:1");
        assert_eq!(c.bar.order.last(), Some(&Island::Tray));
        assert_eq!(c.bar.order.iter().filter(|i| **i == Island::Tray).count(), 1);
    }
    #[test]
    fn languages_round_trip() {
        for lang in ["auto", "en", "pl", "ru"] {
            let c = Config::parse(&format!("[general]\nlanguage = \"{lang}\"\n"));
            assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
            assert_eq!(c.general.language, lang);
        }
        assert_eq!(Config::parse("[general]\nlanguage = \"unknown\"\n").general.language, "auto");
    }
    #[test]
    fn one_bad_value_costs_one_value() {
        let c = Config::parse("[look]\ntint = \"lots\"\nglass = \"solid\"\n[general]\nname = \"Ola\"\nsize = \"gigantic\"\n[bar]\norder = [\"cpu\", \"cpu\"]\n");
        assert_eq!((c.look.glass, c.look.tint, c.general.name.as_str(), c.general.size), (Glass::Solid, Look::default().tint, "Ola", Size::Normal));
        for must in [Island::Pill, Island::Apps, Island::Status] {
            assert_eq!(c.bar.order.iter().filter(|i| **i == must).count(), 1);
        }
        assert_eq!(Config::parse("not toml ["), Config::default());
    }
    #[test]
    fn limits_count_down_unless_told_otherwise() {
        let ai = |s: &str| Config::parse(s).ai;
        assert_eq!((ai("").shown(0.25), ai("[ai]\ncount = \"used\"\n").shown(0.25)), (0.75, 0.25));
    }
    #[test]
    fn a_broken_file_is_kept() {
        let p = std::env::temp_dir().join(format!("desktop-bar-{}.toml", std::process::id()));
        std::fs::write(&p, "[look\ntint = 0.5").unwrap();
        assert_eq!(Config::load(&p), Config::default());
        let copy = p.with_extension("broken.toml");
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "[look\ntint = 0.5");
        let _ = (std::fs::remove_file(p), std::fs::remove_file(copy));
    }
    #[test]
    fn values_are_clamped() {
        let c = Config::parse("[look]\ntint = 9.0\naccent = \"red\"\n[alerts]\nseconds = 0\n");
        assert_eq!((c.look.tint, c.look.accent.as_str(), c.alerts.seconds), (0.95, "", 2));
        assert_eq!(Config::parse("[look]\naccent = \"windows\"\n").look.accent, "windows");
    }
}
