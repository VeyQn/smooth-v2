//! Doing what was asked for.
use crate::app::{App, Tick};
use crate::jobs;
use crate::overlay::Slot;
use crate::state::*;
use crate::surface::{Poke, STEP};
use crate::views::topic;
use desktop_bar_core::edit::TextBox;
use desktop_bar_core::i18n::tr;
use desktop_bar_core::removal::Remove;
use desktop_bar_core::stash::StashKind;
use desktop_bar_core::store::{OwnEvent, Todo};
use desktop_bar_core::{quickadd, Rect};
use desktop_bar_platform::{apps, audio, clipboard, media, net, notify, power, taskbar, tray, util, wallpaper, wins};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::RECT;

/// Where an action was started.
#[derive(Clone, Copy)]
pub struct At {
    pub monitor: isize,
    pub slot: Slot,
    pub from: Rect,
    pub x: f32,
    pub y: f32,
}

impl App {
    pub fn act(&mut self, a: Act, at: At) {
        // A menu is gone once something was chosen from it.
        if at.slot == Slot::Menu {
            self.close_menu();
        }
        let bar_button = || matches!(at.slot, Slot::Bar(_)) && self.screen(at.monitor).and_then(|s| s.surface(at.slot)).is_some_and(|s| matches!(s.what, What::Island(_)));
        match a {
            Act::None | Act::Slide(_) => {}
            // An action queued before a privacy setting changed must respect the new setting.
            Act::Open(What::Clips | What::Shot | What::Menu(Menu::Stash(_)))
            | Act::Paste(_)
            | Act::StashCopy(_)
            | Act::StashPin(_)
            | Act::StashDelete(_)
            | Act::StashClear
            | Act::Sort(_)
            | Act::Edit(_)
                if !self.st.cfg.feeds.clipboard => {}
            Act::Open(What::Shot) if !self.st.cfg.alerts.shots || self.st.shot.is_none() => {}
            Act::NotesClear | Act::NotesOpen if !self.st.cfg.home.notifications => {}
            Act::Open(What::Menu(m)) => {
                // A menu of the bar has nothing to do with the panel that is open next to it.
                if matches!(at.slot, Slot::Bar(_)) && self.shown.panel.as_ref().is_some_and(|p| p.monitor != at.monitor || bar_button()) {
                    self.close(false);
                }
                self.open_menu(What::Menu(m), at.monitor, at.slot, at.x, at.y)
            }
            // It must not take the keyboard from whatever the screenshot is for.
            Act::Open(What::Shot) => self.open_soft(What::Shot, at.monitor, at.from),
            Act::Open(w) => {
                let from = (matches!(w, What::Windows(_)) || bar_button()).then_some(at.from);
                self.open(w, Some(at.monitor), from)
            }
            Act::Toggle(w) => {
                if self.is_open(&w, at.monitor) && !self.soft {
                    self.close(true)
                } else {
                    // A hidden owner falls back to a popover at the actual button.
                    let from = bar_button().then_some(at.from);
                    self.open(w, Some(at.monitor), from)
                }
            }
            Act::Close => self.close(true),

            Act::Dock(action) => self.dock_action(action, at),
            Act::App(id) => self.app(&id, at.monitor),
            Act::Windows(id) => self.open(What::Windows(id), Some(at.monitor), Some(at.from)),
            Act::Launch(id) => {
                self.cancel_launch_focus();
                // Start and search should surface an existing window, including
                // single-instance apps which ignore a second launch.
                let mut windows = self.windows_of(&id, at.monitor);
                windows.retain(|&h| wins::exists(h));
                if let Some(h) = desktop_bar_core::tasks::to_show(&windows, self.st.active) {
                    self.close(false);
                    wins::activate(h);
                } else {
                    self.launch(id, false, at.monitor);
                }
            }
            Act::Admin(id) => self.launch(id, true, at.monitor),
            Act::NewWindow(id) => self.launch(id, false, at.monitor),
            Act::Pin(id) => {
                let v = self.st.pins().to_vec();
                self.st.dock.reveal(&id);
                self.set(|c| c.bar.pin(v, id));
            }
            Act::Unpin(id) => {
                let mut v = self.st.pins().to_vec();
                v.retain(|p| *p != id);
                self.set(|c| c.bar.pins = Some(v));
            }
            Act::StartPin(id, on) => {
                let mut v = crate::views::start::pinned(&self.st);
                v.retain(|p| *p != id);
                if on {
                    v.push(id);
                }
                self.set(|c| c.bar.start_pins = Some(v));
            }
            Act::Uninstall(id) => {
                self.expect();
                self.close(false);
                if let Some(a) = self.st.app(&id).cloned() {
                    if matches!(a.remove, Remove::Package(_)) {
                        self.say(&tr("Uninstalling {}").replace("{}", &a.name), "");
                    }
                    jobs::uninstall(&self.link, a);
                }
            }
            Act::HideApp(id) => self.set(|c| {
                if !c.bar.hidden_apps.contains(&id) {
                    c.bar.hidden_apps.push(id);
                }
            }),
            Act::ChooseIcon(id) => {
                self.close(false);
                jobs::choose_icon(&self.link, id);
            }
            Act::ResetIcon(id) => self.set(|c| {
                c.bar.icons.remove(&id);
            }),
            Act::CloseApp(id) => {
                for h in self.windows_of(&id, at.monitor) {
                    wins::close(h);
                }
            }
            Act::EndTask(id) => {
                if self.st.shares_process(&id) {
                    return;
                }
                let mut pids: Vec<u32> = self.st.wins.iter().filter(|w| self.st.owner.get(&w.hwnd) == Some(&id)).map(|w| w.pid).collect();
                pids.sort_unstable();
                pids.dedup();
                let failed = pids.into_iter().filter(|p| !wins::end_task(*p)).count();
                if failed > 0 {
                    self.say(tr("Windows did not allow it"), &self.st.app_name(&id));
                }
            }
            Act::EndProcess(pid) => {
                if !wins::end_task(pid) {
                    self.say(tr("Windows did not allow it"), "");
                }
            }
            Act::PreviewPage(at) => {
                match self.panel() {
                    Some(What::Windows(_)) => self.st.preview_start = at,
                    Some(What::Switcher) => self.st.selected = at.min(self.st.switch.len().saturating_sub(1)),
                    _ => return,
                }
                self.dirty |= topic::VIEW;
            }
            Act::Window(h) => {
                self.cancel_launch_focus();
                self.close(false);
                wins::activate(h);
            }
            Act::ShowDesktop => self.show_desktop(),
            Act::WindowButton(h, button, dismiss) => {
                if dismiss {
                    self.close(false);
                }
                desktop_bar_platform::thumbbar::click(h, button);
            }
            Act::CloseWindow(h) => {
                wins::close(h);
                self.st.wins.retain(|x| x.hwnd != h);
                self.st.switch.retain(|x| *x != h);
                self.switch_all.retain(|x| *x != h);
                self.st.selected = self.st.selected.min(self.st.switch.len().saturating_sub(1));
                self.dirty |= topic::ALL;
                self.after(Tick::Windows, 200);
            }

            Act::Media(c) => {
                if c == media::Cmd::Toggle {
                    // Do not wait for the player to answer.
                    if let Some(t) = &mut self.st.track {
                        (t.position, t.at, t.playing) = (t.now(), Instant::now(), !t.playing);
                        self.dirty |= topic::MEDIA;
                    }
                }
                let _ = self.to.media.send(c);
            }
            Act::Timer(s) => self.timer(s, false),
            Act::Focus => self.timer(self.st.cfg.home.focus_minutes * 60, true),
            Act::TimerPause => {
                if let Some(t) = &mut self.st.timer {
                    match t.paused.take() {
                        Some(left) => t.ends = Instant::now() + left,
                        None => t.paused = Some(t.left()),
                    }
                }
                self.cancel(Tick::Second);
                self.dirty |= topic::TIMER;
            }
            Act::TimerStop => {
                self.st.timer = None;
                self.cancel(Tick::Second);
                self.dirty |= topic::TIMER;
            }

            Act::Tab(t) => {
                self.set_field(None);
                self.st.tab = t;
                self.dirty |= topic::VIEW;
            }
            Act::AgendaTab(t) => {
                self.set_field(None);
                self.st.agenda_tab = t;
                self.dirty |= topic::VIEW;
            }
            Act::ShowEvent(day) => {
                if self.st.cfg.home.calendar {
                    self.open(What::Agenda, Some(at.monitor), None);
                    self.st.agenda_tab = AgendaTab::Calendar;
                    self.st.day = day;
                }
            }
            Act::Paste(id) => self.paste(id),
            Act::StashCopy(id) => self.copy_item(id),
            Act::Sort(s) => self.sort_clips(s),
            Act::Edit(p) => self.draw_on(p),
            Act::StashPin(id) => {
                if let Some(i) = self.st.stash.items.iter_mut().find(|i| i.id == id) {
                    i.pinned ^= true;
                    self.unsaved.stash = true;
                }
                self.forget_pictures(vec![]);
                self.save();
            }
            Act::StashDelete(id) => {
                self.unsaved.stash |= self.st.stash.get(id).is_some_and(|i| i.pinned);
                let gone = self.st.stash.remove(id);
                self.forget_pictures(gone);
                self.save();
            }
            Act::StashClear => {
                let gone = self.st.stash.clear();
                self.forget_pictures(gone);
            }
            Act::TodoDone(i) => {
                if let Some(t) = self.st.todos.get_mut(i) {
                    t.done ^= true;
                }
                self.todos_changed();
            }
            Act::TodoDelete(i) => {
                if i < self.st.todos.len() {
                    self.st.todos.remove(i);
                }
                self.todos_changed();
            }
            Act::Agent(id) => {
                if self.st.cfg.alerts.agents == desktop_bar_core::config::Agents::Off {
                    return;
                }
                if self.st.toast.as_ref().is_some_and(|t| t.to == To::Thread(id.clone())) {
                    self.st.toast = None;
                    self.dirty |= topic::NOTES;
                }
                if let Some(link) = desktop_bar_platform::agents::root().and_then(|r| desktop_bar_platform::agents::link(&r, &id)) {
                    self.act(Act::Url(link), at);
                }
            }
            Act::NoteOpen(id) => {
                let note = self.st.notes.iter().find(|n| n.id == id).or_else(|| self.st.toast.as_ref().map(|t| &t.note).filter(|n| n.id == id)).cloned();
                self.dismiss(id);
                match note {
                    Some(notify::Note { link: Some(l), .. }) => self.act(Act::Url(l), at),
                    Some(n) if !n.aumid.is_empty() => self.show(&self.st.sender(&n)),
                    _ => {}
                }
            }
            Act::NoteDismiss(id) => self.dismiss(id),
            Act::NotesOpen => {
                self.open(What::Agenda, Some(at.monitor), None);
                self.st.agenda_tab = AgendaTab::Notes;
            }
            Act::NotesClear => {
                self.to.notes(notify::Cmd::Clear);
                self.st.notes.clear();
                self.st.toast = None;
                self.dirty |= topic::NOTES;
            }
            Act::CopyCode => {
                if let Some(c) = self.st.code.clone().filter(|c| self.st.cfg.alerts.codes && c.until > Instant::now()) {
                    if !self.run.hands_off && clipboard::write_private_text(self.link_host(), &c.digits) {
                        self.st.code = Some(Code { copied: true, until: Instant::now() + Duration::from_millis(1800), ..c });
                        self.dirty |= topic::PILL;
                    }
                }
            }

            Act::Day(d) => {
                self.st.day = d;
                self.dirty |= topic::VIEW;
            }
            Act::Month => {
                self.st.month ^= true;
                self.dirty |= topic::VIEW;
            }
            Act::EventDelete(i) => {
                if i < self.st.own.len() {
                    self.st.own.remove(i);
                }
                self.events_changed();
            }
            Act::Field(f) => self.set_field(Some(f)),
            Act::Submit(f) => self.submit(f),
            Act::Result(i) => {
                if let Some(h) = self.st.results.get(i).cloned() {
                    self.act(h.act, at);
                }
            }

            Act::Session(s) => {
                self.close(false);
                self.save();
                match s {
                    Session::Lock => util::session::lock(),
                    Session::Sleep => util::session::sleep(),
                    Session::SignOut => util::session::sign_out(),
                    Session::Restart => util::session::restart(),
                    Session::ShutDown => util::session::shut_down(),
                }
            }

            Act::Wifi(on) => {
                self.st.net.wifi = Some(on);
                let _ = self.to.net.send(net::Cmd::WifiPower(on));
                if on {
                    self.after(Tick::Rescan, 0);
                }
                self.dirty |= topic::NET;
            }
            Act::RefreshWifi => self.after(Tick::Rescan, 0),
            Act::Bluetooth(on) => {
                self.st.net.bluetooth = Some(on);
                let _ = self.to.net.send(net::Cmd::BluetoothPower(on));
                self.dirty |= topic::NET;
            }
            Act::Connect(ssid, ask) => {
                if ask {
                    self.st.drafts.insert(Field::WifiPassword, TextBox::default());
                    self.st.wifi_ask = Some(ssid);
                    self.set_field(Some(Field::WifiPassword));
                    self.dirty |= topic::VIEW;
                } else {
                    self.forget_password();
                    let _ = self.to.net.send(net::Cmd::Connect(ssid, None));
                }
            }
            Act::Disconnect => {
                let _ = self.to.net.send(net::Cmd::Disconnect);
            }
            Act::Input(id) => {
                if !self.run.hands_off && self.panel() == Some(&What::Quick(Quick::Microphone)) && self.st.sound.inputs.iter().any(|d| d.id == id) {
                    let _ = self.to.audio.send(audio::Cmd::Input(id));
                }
            }
            Act::MicMute(id, muted) => {
                if !self.run.hands_off && matches!(self.panel(), Some(What::Quick(Quick::Main | Quick::Microphone))) && self.st.sound.mic.as_ref().is_some_and(|m| m.id == id) {
                    let _ = self.to.audio.send(audio::Cmd::Microphone(id, audio::MicChange::Mute(muted)));
                }
            }
            Act::Output(id) => {
                self.st.sound.device.clone_from(&id);
                let _ = self.to.audio.send(audio::Cmd::Device(id));
                self.dirty |= topic::SOUND;
            }
            Act::Mixer => {
                self.st.mixer ^= true;
                let _ = self.to.audio.send(audio::Cmd::Watch { sessions: self.st.mixer, microphone: true });
                self.dirty |= topic::SOUND;
            }
            Act::Mute => {
                self.st.sound.muted ^= true;
                let _ = self.to.audio.send(audio::Cmd::ToggleMute);
                self.dirty |= topic::SOUND;
            }
            Act::MuteApp(exe, on) => {
                for s in self.st.sound.sessions.iter_mut().filter(|s| s.exe == exe) {
                    s.muted = on;
                }
                let _ = self.to.audio.send(audio::Cmd::SessionMute(exe, on));
                self.dirty |= topic::SOUND;
            }
            Act::Mode(m) => {
                self.st.mode = Some(m);
                let _ = self.to.power.send(power::Pick::Mode(m));
                self.dirty |= topic::POWER;
            }
            Act::Plan(id) => {
                self.st.plans.iter_mut().for_each(|p| p.active = p.id == id);
                let _ = self.to.power.send(power::Pick::Plan(id));
                self.dirty |= topic::POWER;
            }

            Act::Tray(i) => {
                let again = self.tray_click.take().is_some_and(|(k, t)| k == i && t.elapsed() < tray::double_click_time());
                if !again {
                    self.tray_click = Some((i, Instant::now()));
                    self.later(Tick::TrayClick, tray::double_click_time().as_millis() as u64);
                }
                self.tray_icon(i, at, if again { tray::Click::Double } else { tray::Click::Left });
            }
            Act::TrayMenu(i) => self.tray_icon(i, at, tray::Click::Right),

            Act::Wallpaper(p) => util::thread("set wallpaper", move || {
                wallpaper::set(&p);
            }),
            Act::ScreenDay(d) => {
                self.st.screen_day = d.clamp(-59, 0);
                self.dirty |= topic::VIEW | topic::SCREEN;
            }
            Act::Screenshot => self.screenshot(),
            Act::Url(u) if u.starts_with("ms-screenclip:") => self.screenshot(),
            Act::Url(u) => {
                self.expect();
                self.close(false);
                util::thread("open", move || {
                    if let Some(path) = crate::private_store::for_open(u) {
                        util::open(&path);
                    }
                });
            }
            Act::Reveal(p) => {
                self.expect();
                self.close(false);
                util::thread("open", move || {
                    if let Some(path) = crate::private_store::for_open(p) {
                        util::reveal(&path);
                    }
                });
            }
            Act::Copy(t) => {
                if self.copy(&t) {
                    self.close(true);
                    self.say(tr("Copied"), if desktop_bar_core::stash::sensitive_text(&t) { "" } else { &t });
                }
            }
            Act::Set(f) => self.set(|c| f(c)),
            Act::RefreshDownloads => self.refresh_downloads(),
            Act::Bin(action) => self.bin_action(action),
            Act::RefreshBatteries => self.refresh_batteries(),
            Act::ChooseBattery(key) => self.choose_battery(key),
            Act::AdminKey(on) => self.set_admin_key(on),
            Act::AdminSetup(on) => self.change_key_setup(Some(on)),
            Act::OpenDownloads => self.open_downloads_folder(),
            Act::Download(path) => self.open_download(path, false),
            Act::RevealDownload(path) => self.open_download(path, true),
            Act::Arrange(edit) => self.edit_layout(edit),
            Act::CheckUpdates => self.check_updates(),
            Act::ShareStyle(export) => self.share_style(export),
            Act::StandardStyle => self.shared_style(Ok(Some(desktop_bar_core::preset::BarStyle::capture(&Default::default())))),
            Act::UndoStyle => {
                if let Some(old) = self.st.style_undo.take() {
                    self.set(|c| old.apply(c));
                }
            }
            Act::ResetAll(step) => self.reset_all(step),
            Act::InstallUpdate => self.request_update(),
            Act::Autostart(on) => {
                if let Err(e) = crate::install::set_autostart(on) {
                    self.say(tr("That did not work"), &e.message());
                }
                self.st.autostart = crate::install::autostart();
                self.dirty |= topic::VIEW;
            }
            Act::Claude(to) => {
                let done = if to == Claude::Code { crate::install::claude_setup() } else { crate::install::claude_undo() };
                match &done {
                    Ok(()) if to == Claude::Code => self.say("Claude Code", tr("Connected. The limits appear after its next answer.")),
                    Ok(()) => {}
                    Err(e) => self.say(tr("That did not work"), e),
                }
                if done.is_ok() || to == Claude::Off {
                    self.set(|c| c.ai.claude = to != Claude::Off);
                }
                self.after(Tick::Limits, 0);
                self.st.claude_ready = crate::install::claude_ready();
                self.dirty |= topic::VIEW | topic::LIMITS;
            }
            Act::ColorPicker => {
                self.close(false);
                crate::pick::colour(&self.link);
            }
            Act::Quit => self.quit(),
            Act::RestartExplorer => util::thread("explorer", || {
                let mut pids: Vec<u32> = taskbar::explorer_bars().into_iter().map(wins::pid).collect();
                pids.dedup();
                for p in pids {
                    wins::end(p);
                }
                // Windows usually starts it again by itself.
                std::thread::sleep(Duration::from_secs(3));
                if taskbar::explorer_bars().is_empty() {
                    util::run("explorer.exe", "", false);
                }
            }),
        }
    }

    fn windows_of(&self, id: &str, monitor: isize) -> Vec<isize> {
        self.st.windows_on(id, monitor).iter().map(|w| w.hwnd).collect()
    }
    /// A click on an app: start it, bring it forward, put it away, or go to its next window.
    fn app(&mut self, id: &str, monitor: isize) {
        use desktop_bar_core::tasks::{click, Click};
        self.cancel_launch_focus();
        let mut windows = self.windows_of(id, monitor);
        windows.retain(|&h| wins::exists(h));
        let front = wins::foreground();
        let owner = if windows.contains(&front) { front } else { wins::root_owner(front) };
        let active = (owner != 0 && !wins::minimized(owner)).then_some(owner);
        match click(&windows, active) {
            Click::Launch => self.launch(id.to_string(), false, monitor),
            Click::Minimize(h) => {
                self.close(false);
                self.poke_clicked(id, Poke::Dip);
                wins::minimize(h);
            }
            Click::Raise(h) => {
                self.close(false);
                self.poke_clicked(id, Poke::Hop(STEP));
                wins::activate(h);
            }
        }
    }
    /// A click on something an app said: bring it forward. Unlike a click on its icon, this never puts it away.
    fn show(&mut self, id: &str) {
        self.cancel_launch_focus();
        // On whatever screen it is.
        let all: Vec<isize> = self.st.wins.iter().filter(|w| self.st.owner.get(&w.hwnd).is_some_and(|o| o == id) && wins::exists(w.hwnd)).map(|w| w.hwnd).collect();
        let Some(w) = desktop_bar_core::tasks::to_show(&all, self.st.active) else {
            return self.launch(id.to_string(), false, self.st.monitor);
        };
        self.close(false);
        self.poke_clicked(id, Poke::Hop(STEP));
        wins::activate(w);
    }
    fn launch(&mut self, id: String, admin: bool, monitor: isize) {
        self.expect();
        let pending = self.prepare_launch(monitor);
        self.close(false);
        self.starts(&id);
        let base = desktop_bar_core::tasks::launcher(&id).to_owned();
        let target = self.st.app(&base).map(|a| a.target.clone()).unwrap_or_else(|| base.clone());
        util::launch_thread(move || {
            // Keep processing input and answering Explorer while it settles.
            if pending {
                taskbar::finish(Duration::from_millis(80));
            }
            if let Some(args) = crate::window_groups::profile_command(&id, &target) {
                util::run(&target, &args, admin);
            } else {
                apps::launch(&base, admin);
            }
        });
    }
    fn timer(&mut self, secs: i64, focus: bool) {
        self.st.timer = Some(Timer { total: secs, ends: Instant::now() + Duration::from_secs(secs.max(1) as u64), paused: None, focus });
        self.cancel(Tick::Second);
        self.dirty |= topic::TIMER;
        if self.panel() == Some(&What::Start) {
            self.close(true);
        }
    }
    fn dismiss(&mut self, id: u32) {
        if id != 0 {
            self.to.notes(notify::Cmd::Remove(id));
            self.st.notes.retain(|n| n.id != id);
        }
        if self.st.toast.as_ref().is_some_and(|t| t.note.id == id) {
            self.st.toast = None;
        }
        self.dirty |= topic::NOTES;
    }
    fn tray_icon(&mut self, i: usize, at: At, c: tray::Click) {
        // Keyboard users can have their pointer on an entirely different monitor.
        if let (Some(t), Some(screen)) = (self.st.tray.get(i).cloned(), self.screen(at.monitor)) {
            let point = |x: f32, y: f32| (screen.m.x + (x * screen.scale).round() as i32, screen.m.y + (y * screen.scale).round() as i32);
            let (x, y) = point(at.x, at.y);
            let ((left, top), (right, bottom)) = (point(at.from.x, at.from.y), point(at.from.right(), at.from.bottom()));
            // Some programs open their menu with the left button too.
            if c == tray::Click::Right || self.shown.panel.is_none() {
                self.begin_tray_menu(screen.input, t.hwnd, tray::owner_pid(&t));
            }
            tray::click(&t, c, x, y, RECT { left, top, right, bottom });
        }
    }
    pub fn copy(&self, t: &str) -> bool {
        // Automatic checks leave the user's clipboard alone.
        if self.run.hands_off {
            return true;
        }
        clipboard::write_text(self.link_host(), t)
    }
    fn todos_changed(&mut self) {
        self.unsaved.todos = true;
        self.after(Tick::Save, 500);
        self.dirty |= topic::LISTS;
    }
    fn events_changed(&mut self) {
        self.unsaved.own = true;
        self.after(Tick::Save, 500);
        self.dirty |= topic::AGENDA;
    }

    /// Enter in a field, or the button next to it.
    pub fn submit(&mut self, f: Field) {
        let text = if f == Field::WifiPassword { self.st.drafts.remove(&f).map(|d| d.text).unwrap_or_default() } else { self.st.draft(f).trim().to_string() };
        let clear = |a: &mut App| {
            a.st.drafts.insert(f, TextBox::default());
            a.dirty |= topic::EDIT;
        };
        match f {
            Field::DockSearch | Field::FolderName => self.submit_dock(),
            Field::Downloads => {
                if let Some(first) = self.st.downloads.files().first() {
                    self.open_download(first.path.clone(), false);
                }
            }
            Field::Search | Field::Filter | Field::Clips => {}
            Field::Todo | Field::Agenda => {
                let today = self.st.today();
                // On another day's page a day has to be named only to mean a different one.
                let page = if f == Field::Agenda { self.st.day } else { today };
                let Some(e) = quickadd::parse(&text, today, page) else { return };
                let day = e.day;
                match (f, e.minutes) {
                    (Field::Todo, None) => {
                        self.st.todos.push(Todo { text: e.title, done: false, day });
                        self.todos_changed();
                    }
                    (_, m) => {
                        self.st.own.push(OwnEvent { title: e.title, start: day.at(m.unwrap_or(0)) });
                        self.events_changed();
                        if self.st.cfg.home.calendar {
                            // A timed to-do becomes a calendar event. Show where it landed.
                            if f == Field::Todo {
                                self.open(What::Agenda, Some(self.st.monitor), None);
                            }
                            self.st.agenda_tab = AgendaTab::Calendar;
                            self.st.day = day;
                        }
                    }
                }
                clear(self);
            }
            Field::Timer => {
                if let Some(s) = quickadd::duration(&text) {
                    clear(self);
                    self.set_field(None);
                    self.timer(s, false);
                }
            }
            Field::WifiPassword => {
                if let Some(ssid) = self.st.wifi_ask.take() {
                    let _ = self.to.net.send(net::Cmd::Connect(ssid, Some(text)));
                }
                clear(self);
                self.set_field(None);
                self.dirty |= topic::VIEW;
            }
            Field::Limits => {
                // Explorer copies paths in quotes.
                let from = text.trim().trim_matches('"').to_string();
                if clipboard::local_path(&from) && std::path::Path::new(&from).is_file() {
                    clear(self);
                    self.set_field(None);
                    self.set(|c| {
                        if !c.ai.sources.contains(&from) {
                            c.ai.sources.push(from)
                        }
                    });
                } else if !from.is_empty() {
                    self.say(tr("There is no such file"), &from);
                }
            }
            Field::Name | Field::Font => self.set_field(None),
        }
    }
    /// Local display settings take effect on blur.
    pub fn commit_field(&mut self) {
        let Some(f) = self.st.field else { return };
        let t = self.st.draft(f).trim().to_string();
        match f {
            Field::Name => self.set(|c| c.general.name = t),
            Field::Font => self.set(|c| c.look.font = t),
            _ => {}
        }
    }

    /// The colour under the pointer, and the click that takes it.
    pub fn picked(&mut self, p: Option<(desktop_bar_core::color::Color, i32, i32, bool)>) {
        self.shown.picker = None;
        self.dirty |= topic::VIEW;
        let Some((c, x, y, taken)) = p else { return };
        let hex = c.hex();
        if taken {
            if self.copy(&hex) {
                self.keep(StashKind::Text(hex.clone()));
                self.say(tr("Copied"), &hex);
            }
        } else {
            self.cursor_tip(hex, x, y);
        }
    }

    /// To-dos ticked off before today have done their duty.
    pub fn tidy(&mut self) {
        let today = self.st.today();
        self.st.todos.retain(|t| !(t.done && t.day < today));
        let old = self.st.now - 90 * 86400;
        self.st.own.retain(|e| e.start > old);
    }
}
