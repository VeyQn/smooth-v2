//! Everything the interface can show, and everything it can ask for.
use desktop_bar_compose::Bitmap;
use desktop_bar_core::agents::{Agent, Phase};
use desktop_bar_core::color::{Color, Palette};
use desktop_bar_core::config::{Agents, AppsOn, Config, Island};
use desktop_bar_core::date::{minutes, Date};
use desktop_bar_core::edit::TextBox;
use desktop_bar_core::feeds::Weather;
use desktop_bar_core::ics::Event;
use desktop_bar_core::stash::{Sort, Stash};
use desktop_bar_core::store::{OwnEvent, ScreenTime, Todo};
use desktop_bar_core::tasks::Task;
use desktop_bar_core::usage::Plan;
use desktop_bar_platform as os;
use desktop_bar_platform::image::Pixels;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Something that can be shown in a piece of glass.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Island(Island),
    Home,
    /// The date and time button's independent calendar and history.
    Agenda,
    Start,
    Code,
    /// What was copied, to choose from.
    Clips,
    /// The screenshot that was just taken.
    Shot,
    Switcher,
    Quick(Quick),
    Widget(Island),
    Weather,
    /// The windows of one app.
    Windows(String),
    /// One of them, taken from there by the pointer.
    Carried(isize),
    Menu(Menu),
    Tip(String),
    Settings(Page),
    Welcome(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quick {
    Main,
    Tray,
    Wifi,
    Bluetooth,
    Sound,
    Microphone,
    Power,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Menu {
    App(String),
    StartApp(String),
    /// Asks first: many uninstallers do not.
    Uninstall(String),
    File(String),
    Bar,
    Power,
    /// The languages to choose from.
    Language,
    /// Page selector on displays too small for the settings sidebar.
    Pages,
    Stash(u64),
    /// A program that may have nothing but its icon in the notification area.
    Tray(Option<u32>, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Look,
    Bar,
    Layout,
    Home,
    Search,
    Alerts,
    Keys,
    Ai,
    Clipboard,
    Privacy,
    About,
}
impl Page {
    pub const ALL: [Page; 12] = [Page::General, Page::Look, Page::Bar, Page::Layout, Page::Home, Page::Search, Page::Alerts, Page::Keys, Page::Ai, Page::Clipboard, Page::Privacy, Page::About];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Stash,
    Todo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgendaTab {
    Calendar,
    Notes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Field {
    Search,
    Downloads,
    DockSearch,
    FolderName,
    Todo,
    Agenda,
    Timer,
    WifiPassword,
    /// A file or address with limits.
    Limits,
    Name,
    Font,
    Filter,
    /// The search in what was copied.
    Clips,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Slide {
    Volume,
    MicLevel(String),
    Brightness(isize),
    App(String),
    Seek,
    Tint,
    IconSize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    Lock,
    Sleep,
    SignOut,
    Restart,
    ShutDown,
}

/// A change to the settings.
pub type Change = Rc<dyn Fn(&mut Config)>;

/// Which programs of Claude tell its limits. Claude Code has to be connected; the app is read as well then.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Claude {
    Off,
    App,
    Code,
}

/// Steps of putting every setting back.
#[derive(Clone, Copy, PartialEq)]
pub enum Reset {
    Ask,
    Cancel,
    Confirm,
    Undo,
}

/// What happens when something is clicked.
#[derive(Clone)]
pub enum Act {
    None,
    Open(What),
    Toggle(What),
    Close,
    App(String),
    Windows(String),
    Launch(String),
    Admin(String),
    NewWindow(String),
    Pin(String),
    Unpin(String),
    StartPin(String, bool),
    Uninstall(String),
    HideApp(String),
    ChooseIcon(String),
    ResetIcon(String),
    CloseApp(String),
    EndTask(String),
    EndProcess(u32),
    Window(isize),
    PreviewPage(usize),
    ShowDesktop,
    CloseWindow(isize),
    /// A button of a window's preview, and whether the preview goes away with it.
    WindowButton(isize, u32, bool),
    Media(os::media::Cmd),
    Timer(i64),
    Focus,
    TimerPause,
    TimerStop,
    Tab(Tab),
    AgendaTab(AgendaTab),
    ShowEvent(Date),
    /// Copy it and put it where the user was writing.
    Paste(u64),
    StashCopy(u64),
    StashPin(u64),
    StashDelete(u64),
    StashClear,
    Sort(Sort),
    /// Draw on a picture.
    Edit(String),
    TodoDone(usize),
    TodoDelete(usize),
    NoteOpen(u32),
    /// Show a thread of T3 Code.
    Agent(String),
    NoteDismiss(u32),
    NotesOpen,
    NotesClear,
    CopyCode,
    Day(Date),
    Month,
    EventDelete(usize),
    Field(Field),
    Submit(Field),
    Slide(Slide),
    Result(usize),
    Session(Session),
    Wifi(bool),
    RefreshWifi,
    Bluetooth(bool),
    Connect(String, bool),
    Disconnect,
    Output(String),
    Input(String),
    MicMute(String, bool),
    Mixer,
    Mute,
    MuteApp(String, bool),
    Mode(os::power::Mode),
    Plan(u128),
    Tray(usize),
    TrayMenu(usize),
    Wallpaper(String),
    ScreenDay(i64),
    Url(String),
    Reveal(String),
    Copy(String),
    Set(Change),
    Download(String),
    RevealDownload(String),
    OpenDownloads,
    RefreshDownloads,
    Bin(crate::bin::Action),
    RefreshBatteries,
    ChooseBattery(i64),
    AdminKey(bool),
    AdminSetup(bool),
    Dock(crate::dock::Action),
    Arrange(crate::editor::Edit),
    CheckUpdates,
    StandardStyle,
    UndoStyle,
    ResetAll(Reset),
    ShareStyle(bool),
    InstallUpdate,
    Autostart(bool),
    Claude(Claude),
    Screenshot,
    ColorPicker,
    Quit,
    RestartExplorer,
}

#[derive(Clone, Debug, PartialEq)]
pub enum IconRef {
    Glyph(char),
    App(String),
    File(String),
}

#[derive(Clone)]
pub struct Hit {
    pub title: String,
    pub sub: String,
    pub icon: IconRef,
    pub act: Act,
    pub kind: &'static str,
    /// Further things to do: glyph, name, action.
    pub more: Vec<(char, &'static str, Act)>,
    pub score: i32,
}

#[derive(Clone, Debug)]
pub struct Timer {
    pub total: i64,
    pub ends: Instant,
    pub paused: Option<Duration>,
    pub focus: bool,
}
impl Timer {
    pub fn left(&self) -> Duration {
        self.paused.unwrap_or_else(|| self.ends.saturating_duration_since(Instant::now()))
    }
}

/// Something the pill says for a few seconds.
#[derive(Clone, Debug)]
pub struct Toast {
    pub note: os::notify::Note,
    pub until: Instant,
    /// Where a click leads.
    pub to: To,
}
#[derive(Clone, Debug, PartialEq)]
pub enum To {
    /// Whoever sent it.
    Sender,
    /// A thread of T3 Code.
    Thread(String),
    /// Opens About. Only the settings button approves the restart.
    Update,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    pub digits: String,
    pub from: String,
    pub copied: bool,
    pub until: Instant,
}

/// A screenshot the pill has on offer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub id: u64,
    pub until: Instant,
    /// Its picture is still on the way there.
    pub away: bool,
}

/// What the pill is showing while closed; the first that applies.
#[derive(Clone, Debug, PartialEq)]
pub enum Pill {
    /// Agents that wait or work, when there is nothing else to tell.
    Agents,
    Volume,
    Toast,
    Shot,
    Code,
    Timer,
    Media,
    /// When it starts, and its title.
    Next(i64, String),
    Idle,
}

#[derive(PartialEq)]
pub struct DisplayInfo {
    pub width: i32,
    pub height: i32,
    pub scale: i32,
    pub reserved: i32,
    pub state: &'static str,
}

pub struct State {
    pub cfg: Config,
    pub win11: bool,
    pub look: os::util::SystemLook,
    pub pal: Palette,
    /// Taken from the wallpaper.
    pub accent: Color,
    /// Local time in seconds.
    pub now: i64,

    pub apps: Vec<os::apps::App>,
    pub wins: Vec<os::wins::Win>,
    /// Window → app id.
    pub owner: HashMap<isize, String>,
    pub groups: crate::window_groups::WindowGroups,
    pub names: HashMap<String, String>,
    pub active: isize,
    pub attention: HashSet<isize>,
    pub badges: crate::badges::Badges,
    pub tasks: Vec<Task>,
    pub order: Vec<String>,
    pub taskbar_pins: Vec<String>,
    /// The same pins as Windows keeps them.
    pub shortcuts: Vec<desktop_bar_core::tasks::Shortcut>,
    pub icons: RefCell<HashMap<String, Option<Rc<Bitmap>>>>,
    pub icon_sweep: Option<Instant>,
    pub wanted: RefCell<HashSet<String>>,

    pub track: Option<os::media::Track>,
    pub players: Vec<os::media::Player>,
    /// What programs put under the previews of their windows.
    pub buttons: std::collections::HashMap<isize, Vec<os::thumbbar::Button>>,
    pub cover: Option<(Arc<Pixels>, Rc<Bitmap>, Option<Color>)>,
    pub levels: [f32; os::audio::BANDS],
    pub keyboard_language: (String, String),
    pub sound: os::audio::Sound,
    pub mixer: bool,
    pub net: os::net::Net,
    pub battery: Option<os::power::Battery>,
    pub screens: Vec<os::power::Screen>,
    pub mode: Option<os::power::Mode>,
    pub plans: Vec<os::power::Plan>,
    pub in_use: os::privacy::InUse,

    pub stats: os::stats::Stats,
    pub cpu: VecDeque<f32>,
    pub gpu: VecDeque<f32>,
    pub traffic: VecDeque<(f32, f32)>,
    pub top: Vec<os::stats::Process>,

    pub notes: Vec<os::notify::Note>,
    pub notes_denied: bool,
    pub notes_ready: bool,
    pub toast: Option<Toast>,
    /// The threads of T3 Code, once they are known.
    pub agents: Option<Vec<Agent>>,
    pub code: Option<Code>,
    pub shot: Option<Shot>,
    pub volume_until: Option<Instant>,
    pub copy_until: Option<Instant>,
    pub tray: Vec<os::tray::Icon>,

    pub weather: Option<Weather>,
    pub events: Vec<Event>,
    pub own: Vec<OwnEvent>,
    pub todos: Vec<Todo>,
    pub stash: Stash,
    pub screen: ScreenTime,
    pub accounts: Vec<Plan>,
    pub found: crate::jobs::Found,
    pub github: Vec<(Date, u8, u32)>,
    pub wallpaper: Option<Rc<Bitmap>>,
    pub wallpapers: Vec<String>,
    pub recent: Vec<(String, String)>,
    pub timer: Option<Timer>,

    // The interface itself.
    pub editor: crate::editor::Editor,
    pub tab: Tab,
    pub agenda_tab: AgendaTab,
    pub day: Date,
    pub month: bool,
    pub drafts: BTreeMap<Field, TextBox>,
    pub field: Option<Field>,
    pub results: Vec<Hit>,
    /// What the list of copied things shows, and which part of them.
    pub clips: Vec<u64>,
    pub sort: Sort,
    /// Which of them, in search, in that list and in the switcher.
    pub selected: usize,
    pub screen_day: i64,
    pub wifi_ask: Option<String>,
    pub switch: Vec<isize>,
    pub preview_start: usize,
    pub displays: Vec<(isize, String)>,
    pub monitor: isize,
    /// The main one of the screens with a bar.
    pub main: isize,
    pub claude_ready: bool,
    pub autostart: bool,
    pub admin_key: crate::admin_key::Status,
    pub key_setup: crate::key_task::Setup,
    pub updates: crate::update::Updates,
    pub installation: Option<crate::install::Info>,
    pub install_query: u64,
    pub display_info: Vec<DisplayInfo>,
    pub style_undo: Option<desktop_bar_core::preset::BarStyle>,
    /// The settings before a reset, until one of them is changed again.
    pub reset_undo: Option<Box<desktop_bar_core::config::Config>>,
    pub reset_confirm: bool,
    pub downloads: crate::downloads::Downloads,
    pub bin: crate::bin::Bin,
    pub batteries: crate::batteries::Batteries,
    pub dock: crate::dock::DockState,
}

impl State {
    /// Only the currently managed displays count. A saved override can
    /// outlive the monitor or be set aside by single-bar mode.
    pub fn order_on(&self, monitor: isize) -> &[Island] {
        self.cfg.bar.order_on(self.display_key(monitor))
    }
    pub fn uses(&self, island: Island) -> bool {
        self.displays.iter().any(|(m, _)| self.order_on(*m).contains(&island))
    }
    pub fn record_screen(&self) -> bool {
        self.cfg.screen_time() && self.uses(Island::ScreenTime)
    }
    pub fn display_key(&self, monitor: isize) -> &str {
        // Single-bar mode edits the default plan. Keep display overrides on
        // disk so switching back to multiple screens restores each one.
        if !self.cfg.bar.all_screens {
            return "";
        }
        self.displays.iter().find(|(id, _)| *id == monitor).map_or("", |(_, key)| key.as_str())
    }

    pub fn new(cfg: Config, look: os::util::SystemLook) -> State {
        let accent = desktop_bar_core::color::rgb(0x7aa2f7);
        let now = os::util::local_now();
        State {
            win11: os::util::win11(),
            pal: Palette::new(true, accent, cfg.look.tint),
            cfg,
            look,
            accent,
            now,
            apps: vec![],
            wins: vec![],
            owner: Default::default(),
            groups: Default::default(),
            names: Default::default(),
            active: 0,
            attention: Default::default(),
            badges: Default::default(),
            agents: None,
            tasks: vec![],
            order: vec![],
            taskbar_pins: vec![],
            shortcuts: vec![],
            icons: Default::default(),
            icon_sweep: None,
            wanted: Default::default(),
            track: None,
            players: vec![],
            buttons: Default::default(),
            cover: None,
            levels: Default::default(),
            keyboard_language: Default::default(),
            sound: Default::default(),
            mixer: false,
            net: Default::default(),
            battery: None,
            screens: vec![],
            mode: None,
            plans: vec![],
            in_use: Default::default(),
            stats: Default::default(),
            cpu: Default::default(),
            gpu: Default::default(),
            traffic: Default::default(),
            top: vec![],
            notes: vec![],
            notes_denied: false,
            notes_ready: false,
            toast: None,
            code: None,
            shot: None,
            volume_until: None,
            copy_until: None,
            tray: vec![],
            weather: None,
            events: vec![],
            own: vec![],
            todos: vec![],
            stash: Default::default(),
            screen: Default::default(),
            accounts: vec![],
            found: Default::default(),
            github: vec![],
            wallpaper: None,
            wallpapers: vec![],
            recent: vec![],
            timer: None,
            editor: Default::default(),
            tab: Tab::Stash,
            agenda_tab: AgendaTab::Calendar,
            day: Date::of(now),
            month: true,
            drafts: Default::default(),
            field: None,
            results: vec![],
            clips: vec![],
            sort: Sort::All,
            selected: 0,
            screen_day: 0,
            wifi_ask: None,
            switch: vec![],
            preview_start: 0,
            displays: Vec::new(),
            monitor: 0,
            main: 0,
            claude_ready: false,
            autostart: false,
            admin_key: Default::default(),
            key_setup: Default::default(),
            installation: None,
            install_query: 0,
            display_info: Vec::new(),
            style_undo: None,
            reset_undo: None,
            reset_confirm: false,
            updates: Default::default(),
            downloads: Default::default(),
            bin: Default::default(),
            batteries: Default::default(),
            dock: Default::default(),
        }
    }
    pub fn today(&self) -> Date {
        Date::of(self.now)
    }
    pub fn h24(&self) -> bool {
        use desktop_bar_core::config::Clock;
        match self.cfg.general.clock {
            Clock::Auto => self.look.h24,
            Clock::H24 => true,
            Clock::H12 => false,
        }
    }
    pub fn clock(&self, minutes: i64) -> String {
        desktop_bar_core::date::clock(minutes, self.h24())
    }
    pub fn draft(&self, f: Field) -> &str {
        self.drafts.get(&f).map_or("", |t| t.text.as_str())
    }
    /// Which of the listed clips to begin with: the one copied last. Those kept for good stand above
    /// it. In a search the best is always the first.
    pub fn newest(&self) -> usize {
        let kept = |id: &u64| self.stash.get(*id).is_some_and(|i| i.pinned);
        self.clips.iter().position(|id| !kept(id)).filter(|_| self.draft(Field::Clips).trim().is_empty()).unwrap_or(0)
    }
    /// The picture for an app or file, or nothing yet; a missing one is asked for.
    pub fn icon(&self, key: &str) -> Option<Rc<Bitmap>> {
        if let Some(icon) = self.groups.picture(key) {
            return Some(icon);
        }
        let mut key = desktop_bar_core::tasks::launcher(key);
        if os::apps::is_game(key) || key.get(key.len().saturating_sub(4)..).is_some_and(|ext| ext.eq_ignore_ascii_case(".lnk")) {
            if let Some(source) = self.app(key).map(|a| &a.local_icon).filter(|s| !s.is_empty()) {
                key = source;
            }
        }
        let icons = self.icons.borrow();
        match icons.get(key) {
            Some(i) => i.clone(),
            None => {
                self.wanted.borrow_mut().insert(key.to_string());
                None
            }
        }
    }
    /// The app behind a notification. Some programs send theirs under a name of their own.
    pub fn sender(&self, n: &os::notify::Note) -> String {
        let (id, name) = (&n.aumid, &n.app);
        let under = |a: &str| id.strip_prefix(a).is_some_and(|r| r.starts_with('.'));
        let app = self.apps.iter().find(|a| a.id == *id).or_else(|| self.apps.iter().filter(|a| under(&a.id)).max_by_key(|a| a.id.len()));
        app.or_else(|| self.apps.iter().find(|a| !name.is_empty() && a.name == *name)).map_or(id, |a| &a.id).clone()
    }
    /// Never offer to kill another profile or app hosted by this process.
    pub fn shares_process(&self, id: &str) -> bool {
        self.wins.iter().any(|w| self.owner.get(&w.hwnd).is_some_and(|s| s == id) && self.wins.iter().any(|other| w.pid == other.pid && self.owner.get(&other.hwnd).is_some_and(|s| s != id)))
    }

    pub fn window_icon(&self, h: isize) -> IconRef {
        let id = self.owner.get(&h).cloned().unwrap_or_default();
        IconRef::App(self.cfg.bar.icons.get(&id).cloned().or_else(|| self.groups.icon_for(h)).unwrap_or(id))
    }
    pub fn app_name(&self, id: &str) -> String {
        if let Some((tag, base)) = desktop_bar_core::tasks::group_parts(id) {
            let name = self.app_name(base);
            if let Some(n) = tag.strip_prefix("profile").and_then(|n| n.parse::<u32>().ok()) {
                return format!("{name} · {n}");
            }
            if let Some(w) = self.wins.iter().find(|w| self.owner.get(&w.hwnd).is_some_and(|o| o == id)) {
                return w.title.clone();
            }
            return name;
        }
        if let Some(a) = self.app(id) {
            return a.name.clone();
        }
        self.names.get(id).cloned().unwrap_or_else(|| os::util::file_stem(id))
    }
    pub fn app(&self, id: &str) -> Option<&os::apps::App> {
        self.apps.iter().find(|a| a.id == id)
    }
    pub fn pins(&self) -> &[String] {
        self.cfg.bar.pins.as_deref().unwrap_or(&self.taskbar_pins)
    }
    /// Whether the bar of a screen leaves out what is on the others.
    fn own_only(&self, monitor: isize) -> bool {
        let b = &self.cfg.bar;
        b.all_screens && (b.apps_on == AppsOn::Own || b.apps_on == AppsOn::MainAndOwn && monitor != self.main)
    }
    /// The app buttons of one screen.
    pub fn tasks_on(&self, monitor: isize) -> std::borrow::Cow<'_, [Task]> {
        // Most screens can measure a long dock without copying every app ID
        // and window list on every tick.
        if !self.own_only(monitor) {
            return std::borrow::Cow::Borrowed(&self.tasks);
        }
        desktop_bar_core::tasks::only(&self.tasks, monitor == self.main, |h| self.wins.iter().any(|w| w.hwnd == h && w.monitor == monitor)).into()
    }
    /// Those of them on the bar itself. The others are in the panel with all apps.
    pub fn bar_tasks(&self, monitor: isize) -> std::borrow::Cow<'_, [Task]> {
        let all = self.tasks_on(monitor);
        if self.cfg.dock.all_apps || all.iter().all(|t| !t.windows.is_empty()) {
            return all;
        }
        all.iter().filter(|t| !t.windows.is_empty()).cloned().collect::<Vec<_>>().into()
    }
    /// The windows an app button of that screen stands for, front to back. If they are all elsewhere, those.
    pub fn windows_on(&self, id: &str, monitor: isize) -> Vec<&os::wins::Win> {
        let all: Vec<_> = self.wins.iter().filter(|w| self.owner.get(&w.hwnd).is_some_and(|o| o == id)).collect();
        let own: Vec<_> = all.iter().copied().filter(|w| w.monitor == monitor).collect();
        if own.is_empty() || !self.own_only(monitor) {
            all
        } else {
            own
        }
    }
    // A transient label in the existing island. It never participates in
    // measuring the row or takes over an interactive preview.
    pub fn copy_feedback(&self) -> bool {
        self.copy_until.is_some_and(|t| t > Instant::now())
            && self.cfg.feeds.clipboard
            && self.cfg.alerts.copy_feedback
            && !self.cfg.alerts.do_not_disturb
            && !self.timer.as_ref().is_some_and(|t| t.focus && t.paused.is_none())
            && matches!(self.pill(), Pill::Idle | Pill::Media | Pill::Next(..) | Pill::Agents | Pill::Timer)
    }
    pub fn pill(&self) -> Pill {
        let now = Instant::now();
        let toast = self.toast.as_ref().map(|t| t.until).filter(|t| *t > now);
        let shot = self.shot.map(|s| s.until).filter(|t| *t > now && self.cfg.feeds.clipboard && self.cfg.alerts.shots);
        if self.volume_until.is_some_and(|t| t > now) {
            Pill::Volume
        } else if shot.is_some() && shot > toast {
            // Of these two whichever came last.
            Pill::Shot
        } else if toast.is_some() {
            Pill::Toast
        } else if self.cfg.alerts.codes && self.code.as_ref().is_some_and(|c| c.until > now) {
            Pill::Code
        } else if self.timer.is_some() {
            Pill::Timer
        } else if self.cfg.home.media && self.track.as_ref().is_some_and(|t| t.playing) {
            Pill::Media
        } else if let Some((start, title)) = self.next_event() {
            Pill::Next(start, title.into())
        } else if !self.busy_agents().is_empty() {
            Pill::Agents
        } else if self.cfg.home.media && self.track.is_some() {
            Pill::Media
        } else {
            Pill::Idle
        }
    }
    /// T3 Code, if it is installed.
    pub fn t3(&self) -> Option<&os::apps::App> {
        self.apps.iter().find(|a| a.name.starts_with("T3 Code"))
    }
    /// The agents that wait for the user, or else those at work, if that is of interest.
    pub fn busy_agents(&self) -> Vec<&Agent> {
        if self.cfg.alerts.agents == Agents::Off {
            return vec![];
        }
        let all = || self.agents.iter().flatten();
        let waiting: Vec<_> = all().filter(|a| a.phase.waits()).collect();
        if waiting.is_empty() && self.cfg.alerts.agents == Agents::All {
            all().filter(|a| a.phase == Phase::Working).collect()
        } else {
            waiting
        }
    }
    /// Does a program want the user?
    pub fn alert(&self, t: &Task) -> bool {
        t.windows.iter().any(|w| self.attention.contains(w))
            || self.cfg.alerts.agents != Agents::Off && !t.windows.is_empty() && self.t3().is_some_and(|a| a.id == t.id) && self.agents.iter().flatten().any(|a| a.phase.waits())
    }
    /// Notification pop-ups and codes have independent permissions. Neither
    /// grants access to history in the clock panel.
    pub fn active_agenda(&self) -> Option<AgendaTab> {
        match (self.cfg.home.calendar, self.cfg.home.notifications) {
            (true, true) => Some(self.agenda_tab),
            (true, false) => Some(AgendaTab::Calendar),
            (false, true) => Some(AgendaTab::Notes),
            (false, false) => None,
        }
    }

    /// The first event starting within the hour, own ones included.
    fn next_event(&self) -> Option<(i64, &str)> {
        if !self.cfg.home.calendar {
            return None;
        }
        let events = self.events.iter().filter(|e| !e.all_day).map(|e| (e.start, e.title.as_str()));
        // Without a time they are kept at midnight.
        let own = self.own.iter().filter(|e| minutes(e.start) != 0).map(|e| (e.start, e.title.as_str()));
        events.chain(own).filter(|e| (self.now - 300..=self.now + 3600).contains(&e.0)).min_by_key(|e| e.0)
    }
    /// Borrow entries so the month view can count its dots without copying or sorting calendars.
    pub fn day_events(&self, day: Date) -> impl Iterator<Item = (i64, i64, &str, &str, Option<usize>)> {
        let (a, b) = (day.at(0), day.add(1).at(0));
        let feeds = self.events.iter().filter(move |e| e.start < b && e.end.max(e.start.saturating_add(1)) > a).map(move |e| {
            let (start, end) = if e.all_day { (a, b) } else { (e.start, e.end) };
            (start, end, e.title.as_str(), e.place.as_str(), None)
        });
        let own = self.own.iter().enumerate().filter(move |(_, e)| e.start >= a && e.start < b).map(|(i, e)| (e.start, e.start, e.title.as_str(), "", Some(i)));
        feeds.chain(own)
    }
    /// Preserve the original index of each local event so deleting a sorted row removes the right entry.
    pub fn agenda(&self, day: Date) -> Vec<(i64, i64, String, String, Option<usize>)> {
        let mut v: Vec<_> = self.day_events(day).map(|(start, end, title, place, i)| (start, end, title.to_owned(), place.to_owned(), i)).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.cmp(&b.2)));
        v
    }
    pub fn unread(&self) -> usize {
        self.notes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inactive_displays_neither_record_screen_time_nor_poll_for_their_widgets() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        st.displays = vec![(1, "A".into()), (2, "B".into())];
        let mut p = st.cfg.bar.plan("B");
        p.show(Island::ScreenTime, true);
        st.cfg.bar.save_plan("B", p);
        st.cfg.bar.use_preset("", desktop_bar_core::arrange::Preset::Minimal);
        assert!(st.uses(Island::Cpu));
        assert!(!st.record_screen());
        st.cfg.feeds.screen_time = true;
        assert!(st.record_screen());
        st.cfg.bar.all_screens = false;
        assert!(!st.record_screen() && !st.uses(Island::Cpu));
        st.cfg.bar.all_screens = true;
        st.displays.pop();
        assert!(!st.record_screen() && !st.uses(Island::Cpu));
    }

    #[test]
    fn single_bar_and_editor_share_the_default_without_losing_an_override() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        st.displays.push((1, "Primary".into()));
        st.editor.display = "Primary".into();
        let mut plan = st.cfg.bar.plan("");
        plan.locked = true;
        st.cfg.bar.save_plan("Primary", plan);
        for all in [true, false, true] {
            st.cfg.bar.all_screens = all;
            let key = st.display_key(1);
            assert_eq!(key, st.editor.key(&st));
            assert_eq!(st.cfg.bar.plan(key).locked, all);
            assert_eq!(st.display_key(2), "");
        }
    }

    #[test]
    fn a_second_screen_shows_what_is_on_it() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        st.main = 1;
        for (hwnd, id, monitor) in [(10, "a", 1), (11, "a", 2), (12, "b", 1)] {
            st.wins.push(os::wins::Win { hwnd, title: "x".into(), aumid: id.into(), exe: String::new(), pid: 1, minimized: false, monitor });
            st.owner.insert(hwnd, id.into());
        }
        let task = |id: &str, windows: &[isize], pinned| Task { id: id.into(), windows: windows.to_vec(), pinned };
        st.tasks = vec![task("pin", &[], true), task("a", &[10, 11], false), task("b", &[12], false)];
        let shown = |st: &State, m| st.tasks_on(m).iter().map(|t| format!("{}{}", t.id, t.windows.len())).collect::<Vec<_>>().join(" ");
        let windows = |st: &State, id, m| st.windows_on(id, m).iter().map(|w| w.hwnd).collect::<Vec<_>>();
        assert_eq!((shown(&st, 1), shown(&st, 2)), ("pin0 a2 b1".into(), "pin0 a2 b1".into()));
        st.cfg.bar.apps_on = AppsOn::MainAndOwn;
        assert_eq!((shown(&st, 1), shown(&st, 2)), ("pin0 a2 b1".into(), "a1".into()));
        assert_eq!((windows(&st, "a", 1), windows(&st, "a", 2)), (vec![10, 11], vec![11]));
        assert_eq!(windows(&st, "b", 2), [12], "better the one elsewhere than a second one");
        st.cfg.bar.apps_on = AppsOn::Own;
        assert_eq!((shown(&st, 1), shown(&st, 2)), ("pin0 a1 b1".into(), "a1".into()));
        // With a single bar nothing may go missing.
        st.cfg.bar.all_screens = false;
        assert_eq!(shown(&st, 1), "pin0 a2 b1");
    }
    #[test]
    fn text_feedback_expires_and_yields_to_interactive_previews() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let until = Instant::now() + std::time::Duration::from_secs(30);
        st.copy_until = Some(until);
        assert!(!st.copy_feedback());
        st.cfg.feeds.clipboard = true;
        assert!(st.copy_feedback());
        st.cfg.alerts.copy_feedback = false;
        assert!(!st.copy_feedback());
        st.cfg.alerts.copy_feedback = true;
        st.cfg.alerts.do_not_disturb = true;
        assert!(!st.copy_feedback());
        st.cfg.alerts.do_not_disturb = false;
        st.volume_until = Some(until);
        assert!(!st.copy_feedback());
        st.volume_until = None;
        st.cfg.alerts.shots = true;
        st.shot = Some(Shot { id: 42, until, away: false });
        assert!(!st.copy_feedback());
        st.shot = None;
        st.cfg.alerts.codes = true;
        st.code = Some(Code { digits: "1234".into(), from: String::new(), copied: false, until });
        assert!(!st.copy_feedback());
        st.code = None;
        assert!(st.copy_feedback());
        st.copy_until = Some(Instant::now());
        assert!(!st.copy_feedback());
    }
    #[test]
    fn turning_off_clipboard_or_codes_hides_pending_previews() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let until = Instant::now() + std::time::Duration::from_secs(30);
        st.shot = Some(Shot { id: 42, until, away: false });
        st.code = Some(Code { digits: "1234".into(), from: String::new(), copied: false, until });
        st.cfg.feeds.clipboard = true;
        st.cfg.alerts.shots = true;
        st.cfg.alerts.codes = true;
        assert_eq!(st.pill(), Pill::Shot);
        st.cfg.alerts.shots = false;
        assert_eq!(st.pill(), Pill::Code);
        st.cfg.alerts.shots = true;
        st.cfg.feeds.clipboard = false;
        assert_eq!(st.pill(), Pill::Code);
        st.cfg.alerts.codes = false;
        assert_eq!(st.pill(), Pill::Idle);
    }
    #[test]
    fn a_holiday_lasts_all_day() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let d = Date::new(2026, 12, 24);
        st.events = vec![Event { title: "Holiday".into(), place: String::new(), start: d.at(0), end: d.add(2).at(0), all_day: true }];
        for day in [d, d.add(1)] {
            let v = st.agenda(day);
            assert_eq!((v.len(), v[0].0, v[0].1), (1, day.at(0), day.add(1).at(0)));
        }
        assert!(st.agenda(d.add(2)).is_empty());
    }
    #[test]
    fn the_pill_shows_events_of_your_own() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let d = Date::new(2026, 12, 24);
        let own = |title: &str, start| OwnEvent { title: title.into(), start };
        st.now = d.at(14 * 60 + 30);
        st.own = vec![own("Later", d.at(16 * 60)), own("Dentist", d.at(15 * 60))];
        assert_eq!(st.pill(), Pill::Next(d.at(15 * 60), "Dentist".into()));
        let agenda = st.agenda(d);
        assert_eq!(agenda[0].2, "Dentist");
        assert_eq!(agenda[0].4, Some(1));
        assert!(st.agenda(d.add(1)).is_empty());
        st.cfg.home.calendar = false;
        assert_eq!(st.pill(), Pill::Idle);
        st.cfg.home.calendar = true;
        st.events = vec![Event { title: "Call".into(), place: String::new(), start: d.at(14 * 60 + 45), end: d.at(15 * 60), all_day: false }];
        assert_eq!(st.pill(), Pill::Next(d.at(14 * 60 + 45), "Call".into()));
        assert_eq!(st.day_events(d).take(3).count(), 3);
        let agenda = st.agenda(d);
        assert_eq!(agenda[0].4, None);
        assert_eq!(agenda[1].4, Some(1));
        // One without a time is kept at midnight, and does not start then.
        st.now = d.at(23 * 60 + 30);
        st.own = vec![own("Birthday", d.add(1).at(0))];
        assert_eq!(st.next_event(), None);
    }
}
