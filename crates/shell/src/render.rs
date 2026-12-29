//! Draws any view into a file, without touching the screen: `desktop-bar --render home out.png`.
//! Used to look at the interface while working on it, and for the pictures in the docs.
use crate::state::*;
use crate::ui::*;
use crate::{layout, views};
use desktop_bar_compose::{Bitmap, Gfx, Painter};
use desktop_bar_core::agents::{Agent, Phase};
use desktop_bar_core::color::{rgb, Color, Palette};
use desktop_bar_core::config::{Agents, Config, Island, Size};
use desktop_bar_core::date::Date;
use desktop_bar_core::edit::TextBox;
use desktop_bar_core::feeds::{Sky, Town, Weather};
use desktop_bar_core::ics::Event;
use desktop_bar_core::removal::{Entry, Remove};
use desktop_bar_core::stash::{Picture, Sort, StashKind};
use desktop_bar_core::store::{OwnEvent, Todo};
use desktop_bar_core::tasks::Task;
use desktop_bar_core::usage::{Plan, Window};
use desktop_bar_core::{rect, Rect};
use desktop_bar_platform as os;
use desktop_bar_platform::image::Pixels;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::System::WinRT::*;

/// `what out.png [light] [en|pl|ru|…] [scale=1.5] [size=veyqn] [wall=picture.jpg] [accent=#rrggbb]`
/// With an accent the picture is used as it is, so that several views can be put back into one scene.
pub fn run(args: &[String]) -> Result<()> {
    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED)?;
        let _queue = CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })?;
        let has = |f: &str| args.iter().any(|a| a == f);
        let val = |f: &str| args.iter().find_map(|a| a.strip_prefix(f)?.strip_prefix('='));
        desktop_bar_core::i18n::set_language(args.iter().find(|a| desktop_bar_core::i18n::find(a).is_some()).map_or("en", |a| a.as_str()));
        let gfx = Gfx::new()?;
        gfx.shared.set_locale(desktop_bar_core::i18n::tag());
        let scale = val("scale").and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0);
        let size = match val("size") {
            Some("veyqn") => Size::Veyqn,
            Some("small") => Size::Small,
            Some("large") => Size::Large,
            Some("larger") => Size::Larger,
            _ => Size::Normal,
        };
        let scale = scale * size.factor();
        let mut st = demo(!has("light"), val("wall"), val("accent").and_then(Color::parse));
        if has("helper-active") {
            st.key_setup = crate::key_task::Setup::Installed;
            st.admin_key = crate::admin_key::Status::Active;
        }
        st.cfg.general.size = size;
        st.cfg.general.panel_size = st.cfg.general.size;
        let name = args.first().map_or("bar", |s| s.as_str());
        if name == "game-notification" {
            let n = st.notes.first().ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
            let ctx = preview_screen(size);
            let r = crate::game_note::bounds(&gfx, n, (ctx.w * scale) as i32, scale);
            let (w, h) = (r.w as u32, r.h as u32);
            let bgra = gfx.offscreen(w, h, scale, |p| crate::game_note::draw(p, &st, ctx, n))?;
            return os::image::save_png(std::path::Path::new(args.get(1).map_or("out.png", String::as_str)), &Pixels { w, h, bgra });
        }
        if name == "fullscreen-button" {
            let edge = if has("bottom") { desktop_bar_core::config::Edge::Bottom } else { desktop_bar_core::config::Edge::Top };
            let w = (crate::reveal::width(&gfx) * scale).ceil() as u32;
            let h = (36.0 * scale).ceil() as u32;
            let bgra = gfx.offscreen(w, h, scale, |p| crate::reveal::draw(p, st.pal, edge))?;
            return os::image::save_png(std::path::Path::new(args.get(1).map_or("out.png", String::as_str)), &Pixels { w, h, bgra });
        }
        if name == "layers" {
            let dir = std::path::PathBuf::from(args.get(1).map_or(".", |s| s.as_str()));
            let names: Vec<_> = args[2.min(args.len())..].iter().filter(|a| *a != "light" && desktop_bar_core::i18n::find(a).is_none() && !a.contains('=')).collect();
            // Sharp enough to be seen from up close.
            crate::icons::SIZE.store(256, std::sync::atomic::Ordering::Relaxed);
            let picture = |f: &str| val(f).and_then(|p| os::image::load(p, 512).ok()).map(|p| Bitmap::new(p.w, p.h, p.bgra));
            let icons = std::collections::HashMap::from([("Notes".to_string(), picture("icon"))]);
            let staged = || {
                let mut st = demo(!has("light"), None, val("accent").and_then(Color::parse));
                st.cfg.general.size = size;
                st.cfg.general.panel_size = st.cfg.general.size;
                if let Some(p) = val("cover").and_then(|p| os::image::load(p, 640).ok()) {
                    let tint = desktop_bar_core::color::accent(&p.rgba());
                    st.cover = Some((Arc::new(p.clone()), Bitmap::new(p.w, p.h, p.bgra), tint));
                }
                st
            };
            return layers(&gfx, staged, icons, &dir, &names, scale);
        }
        if name == "start-joined" {
            st.win11 = true;
            st.cfg.bar.order = vec![Island::Apps];
            st.cfg.bar.floating_panels = false;
            st.cfg.bar.edge = if has("bottom") { desktop_bar_core::config::Edge::Bottom } else { desktop_bar_core::config::Edge::Top };
            st.cfg.bar.start_pins = Some(st.apps.iter().take(3).map(|a| a.id.clone()).collect());
            let count = val("count").and_then(|s| s.parse().ok()).unwrap_or(9usize).min(60);
            st.tasks = st.tasks.iter().cycle().take(count).cloned().collect();
        }
        let Some(list) = pick(&mut st, name) else {
            eprintln!("unknown view: {name}");
            std::process::exit(2);
        };
        if matches!(name, "batteries" | "batteries-bar") {
            st.cfg.batteries.count = val("count").and_then(|n| n.parse::<u8>().ok()).unwrap_or(2).clamp(1, 5);
            if has("compact") {
                st.cfg.bar.set_island(Island::Batteries, true);
                let mut plan = st.cfg.bar.plan("");
                plan.set_width(Island::Batteries, desktop_bar_core::arrange::Width::Small);
                st.cfg.bar.save_plan("", plan);
            }
            if has("pinned") {
                st.cfg.batteries.pins = Some(st.batteries.items.iter().take(st.cfg.batteries.count as usize).map(|d| d.key()).collect());
            }
        }
        if has("badges") {
            st.cfg.home.notifications = true;
            st.notes_ready = true;
            let mut fresh = Vec::new();
            for (i, amount) in [(1, 3), (4, 24), (5, 108), (49, 2)] {
                let Some(t) = st.tasks.get(i) else { continue };
                for _ in 0..amount {
                    let mut note = st.notes[0].clone();
                    note.id = st.notes.len() as u32 + 1;
                    note.aumid = t.id.clone();
                    fresh.push(note.id);
                    st.notes.push(note);
                }
            }
            st.new_badges(&fresh);
            st.refresh_badges();
        }
        let out = args.get(1).cloned().unwrap_or("out.png".into());
        // The first pass finds out which pictures are needed.
        for _ in 0..2 {
            gfx.shared.cut();
            let (w, h, px) = if name == "start-joined" { paint_joined(&gfx, &st, scale)? } else { paint(&gfx, &st, &list, scale)? };
            let wanted: Vec<String> = st.wanted.borrow_mut().drain().collect();
            for k in wanted {
                let i = crate::icons::load(&k, None).map(|p| Bitmap::new(p.w, p.h, p.bgra));
                st.icons.borrow_mut().insert(k, i);
            }
            os::image::save_png(std::path::Path::new(&out), &Pixels { w, h, bgra: px })?;
        }
        for s in gfx.shared.cut() {
            eprintln!("does not fit: {s}");
        }
        Ok(())
    }
}

fn pick(st: &mut State, name: &str) -> Option<Vec<What>> {
    let page = |s: &str| Page::ALL.into_iter().find(|p| format!("{p:?}").to_lowercase() == s);
    let island = |s: &str| Island::ALL.iter().copied().find(|i| format!("{i:?}").to_lowercase() == s);
    if name.starts_with("settings-") {
        let size = st.cfg.general.size;
        st.cfg = Config::default();
        st.cfg.general.size = size;
        st.cfg.general.panel_size = st.cfg.general.size;
        st.accounts.clear();
        st.found = Default::default();
    }
    Some(vec![match name {
        "start-joined" => What::Start,
        "badges" => What::Island(Island::Apps),
        "bar" => {
            // Show the shipped arrangement and privacy defaults.
            st.cfg.bar = Default::default();
            st.tasks.retain(|t| !matches!(t.id.as_str(), "Notes" | "Microsoft.Paint_8wekyb3d8bbwe!App"));
            st.cfg.weather = Default::default();
            st.cfg.feeds = Default::default();
            st.cfg.ai = Default::default();
            st.accounts.clear();
            st.found = Default::default();
            st.events.clear();
            st.weather = None;
            st.track = None;
            st.own.clear();
            return Some(vec![]);
        }
        "bar-full" => return Some(vec![]),
        "bar-mac" | "bar-minimal" | "bar-productivity" | "bar-left" => {
            use desktop_bar_core::arrange::{Preset, Zone};
            st.cfg.bar = Default::default();
            match name {
                "bar-mac" => st.cfg.bar.use_preset("", Preset::Mac),
                "bar-minimal" => st.cfg.bar.use_preset("", Preset::Minimal),
                "bar-productivity" => st.cfg.bar.use_preset("", Preset::Productivity),
                _ => {
                    let mut plan = st.cfg.bar.plan("");
                    plan.place(Island::Apps, Zone::Left, 0);
                    plan.place(Island::Downloads, Zone::Right, 0);
                    plan.place(Island::Bin, Zone::Right, 1);
                    plan.set_joined(Island::Bin, true);
                    st.cfg.bar.save_plan("", plan);
                }
            }
            return Some(vec![]);
        }
        "downloads-circle" => What::Island(Island::Downloads),
        "batteries" | "batteries-empty" | "batteries-bar" => {
            if name != "batteries-empty" {
                st.batteries.items = crate::batteries::snapshot(
                    br#"[
                    {"name":"Studio Headphones","kind":"headset","via":"Bluetooth","percent":66},
                    {"name":"Arc Mouse","kind":"mouse","via":"2.4 GHz","percent":96},
                    {"name":"Wireless Keyboard","kind":"keyboard","via":"Bluetooth","percent":97},
                    {"name":"Arc Controller","kind":"gamepad","charging":true,"via":"USB","percent":98},
                    {"name":"Work Phone","kind":"phone","via":"Bluetooth","percent":100},
                    {"name":"Air Buds","kind":"headset","detail":"L 22%, R 19%, case 40%","percent":19,"state":"last_known"},
                    {"name":"Travel Keyboard","kind":"keyboard","via":"Bluetooth","percent":92,"state":"last_known"}
                ]"#,
                    0,
                )
                .unwrap();
            }
            if name == "batteries-bar" {
                What::Island(Island::Batteries)
            } else {
                What::Widget(Island::Batteries)
            }
        }
        "ai-circle" => What::Island(Island::Ai),
        "bin" | "bin-empty" | "bin-circle" | "bin-circle-empty" => {
            if name.ends_with("empty") {
                st.bin.items = Some(Vec::new());
            } else {
                let files = [("Studio draft.pdf", 900), ("Lake view.jpg", 3600), ("Brand files", 20000), ("Export.zip", 86400), ("Budget.xlsx", 129600), ("Notes.txt", 172800), ("Piano.wav", 259200)];
                st.bin.summary = os::recycle::Summary { count: files.len(), bytes: 46_890_631 };
                let utc = st.now + (st.now - os::util::to_local(st.now));
                st.bin.items = Some(
                    files
                        .into_iter()
                        .map(|(name, ago)| os::recycle::Entry {
                            name: name.into(),
                            id: name.into(),
                            folder: !name.contains('.'),
                            from: r"C:\Demo".into(),
                            ticks: ((utc - ago + 11_644_473_600) as u64) * 10_000_000,
                        })
                        .collect(),
                );
            }
            if name.contains("circle") {
                What::Island(Island::Bin)
            } else {
                What::Widget(Island::Bin)
            }
        }
        "home" => What::Home,
        "month" | "week" | "agenda" | "notes" | "clock-only" => {
            st.cfg.home.calendar = name != "clock-only";
            st.cfg.home.notifications = name != "clock-only";
            st.month = name != "week";
            st.agenda_tab = if name == "notes" { AgendaTab::Notes } else { AgendaTab::Calendar };
            What::Agenda
        }
        "stash" => {
            st.cfg.feeds.clipboard = true;
            st.cfg.home.stash = true;
            st.tab = Tab::Stash;
            What::Home
        }
        "start-recent" => {
            st.cfg.search.recent = true;
            What::Start
        }
        "start" => What::Start,
        "search" => {
            st.drafts.insert(Field::Search, TextBox::new("no"));
            st.field = Some(Field::Search);
            st.results = crate::search::results(st, "no");
            st.selected = 0;
            What::Start
        }
        "pill-copied" => {
            st.cfg.feeds.clipboard = true;
            st.copy_until = Some(Instant::now() + Duration::from_secs(60));
            What::Island(Island::Pill)
        }
        "code" | "pill-code" => {
            st.cfg.alerts.codes = true;
            st.code = Some(Code { digits: "482913".into(), from: "Messages".into(), copied: false, until: Instant::now() + Duration::from_secs(60) });
            if name == "code" {
                What::Code
            } else {
                What::Island(Island::Pill)
            }
        }
        "clips" | "clips-pictures" | "clips-search" | "clips-empty" | "shot" | "pill-shot" => {
            st.cfg.feeds.clipboard = true;
            st.cfg.alerts.shots = true;
            copy(st);
            if name.ends_with("pictures") {
                st.sort = Sort::Pictures;
            }
            if name.ends_with("search") {
                st.drafts.insert(Field::Clips, TextBox::new("the"));
            }
            if name.ends_with("empty") {
                st.stash = Default::default();
            }
            st.field = Some(Field::Clips);
            st.clips = st.stash.find(st.draft(Field::Clips), st.sort);
            st.selected = st.newest();
            match name {
                "shot" => What::Shot,
                "pill-shot" => {
                    (st.track, st.code) = (None, None);
                    What::Island(Island::Pill)
                }
                _ => What::Clips,
            }
        }
        "weather" => What::Weather,
        "settings-clipboard-on" => {
            st.cfg.feeds.clipboard = true;
            st.cfg.home.stash = true;
            st.cfg.alerts.shots = true;
            What::Settings(Page::Clipboard)
        }
        "downloads" | "widget-downloads" | "downloads-empty" | "downloads-offline" | "downloads-search" => {
            sample_downloads(st, name);
            What::Widget(Island::Downloads)
        }
        "layout" | "layout-minimal" | "layout-mac" | "layout-productivity" => {
            use desktop_bar_core::arrange::Preset;
            let size = st.cfg.general.size;
            st.cfg = Config::default();
            st.cfg.general.size = size;
            st.cfg.general.panel_size = st.cfg.general.size;
            st.cfg.bar.all_screens = true;
            st.displays = vec![(1, "DISPLAY1".into()), (2, "DISPLAY2".into())];
            match name {
                "layout-mac" => st.cfg.bar.use_preset("", Preset::Mac),
                "layout-minimal" => st.cfg.bar.use_preset("", Preset::Minimal),
                "layout-productivity" => st.cfg.bar.use_preset("", Preset::Productivity),
                _ => {
                    use desktop_bar_core::arrange::Zone;
                    let mut p = st.cfg.bar.plan("");
                    p.place(Island::Apps, Zone::Left, 0);
                    p.place(Island::Downloads, Zone::Right, 0);
                    p.show(Island::Bin, true);
                    p.place(Island::Bin, Zone::Right, 1);
                    p.set_joined(Island::Bin, true);
                    st.cfg.bar.save_plan("", p);
                    st.editor.selected = Some(Island::Bin);
                }
            }
            What::Settings(Page::Layout)
        }
        "about" | "settings-about" => {
            st.installation = Some(crate::install::Info {
                installed: crate::update::version(env!("CARGO_PKG_VERSION")),
                running_installed: true,
                updates_installed: true,
                startup: crate::install::Startup::Installed,
            });
            st.display_info = vec![
                DisplayInfo { width: 1920, height: 1080, scale: 100, reserved: 58, state: desktop_bar_core::i18n::tr("Space reserved") },
                DisplayInfo { width: 2560, height: 1440, scale: 150, reserved: 0, state: desktop_bar_core::i18n::tr("Fullscreen") },
            ];
            What::Settings(Page::About)
        }
        "switcher" => What::Switcher,
        "windows" => What::Windows("Notes".into()),
        "media-preview" | "media-paused" => {
            let id = "MSEdge";
            st.players.push(os::media::Player { key: 1, app: id.into(), playing: name == "media-preview", can_play_pause: true, can_prev: true, can_next: true });
            st.owner.insert(401, id.into());
            st.wins.push(os::wins::Win { hwnd: 401, title: "Northern Lights – The Quiet Hours".into(), aumid: id.into(), exe: String::new(), pid: 1, minimized: true, monitor: 1 });
            What::Windows(id.into())
        }
        "call-preview" => {
            let id = "MSEdge";
            st.owner.insert(401, id.into());
            st.wins.push(os::wins::Win { hwnd: 401, title: "#general-chat | Weekend plans".into(), aumid: id.into(), exe: String::new(), pid: 1, minimized: false, monitor: 1 });
            let keys =
                [("Camera", "Microsoft.Windows.Explorer"), ("Mute", r"C:\Windows\System32\notepad.exe"), ("Deafen", r"C:\Windows\System32\mstsc.exe"), ("Leave", r"C:\Windows\System32\Taskmgr.exe")];
            let keys = keys.iter().zip(0..).map(|((tip, icon), n)| {
                let p = crate::icons::load(icon, None);
                st.icons.borrow_mut().insert(crate::icons::button(401, Some(n)), p.map(|p| Bitmap::new(p.w, p.h, p.bgra.clone())));
                os::thumbbar::Button { id: n, tip: tip.to_string(), disabled: n == 3, ..Default::default() }
            });
            let keys = keys.collect();
            st.buttons.insert(401, keys);
            What::Windows(id.into())
        }
        "carried" => What::Carried(61),
        "quick-notes" | "alerts-on" => {
            st.cfg.home.notifications = true;
            st.cfg.alerts.in_pill = true;
            st.cfg.alerts.bar_only = true;
            st.notes_ready = true;
            if name == "quick-notes" {
                What::Quick(Quick::Main)
            } else {
                What::Settings(Page::Alerts)
            }
        }
        "quick" => What::Quick(Quick::Main),
        "tray-quick" | "tray-pins" | "tray-bar" => {
            for (id, label) in [
                ("Microsoft.Windows.Explorer", "Explorer"),
                (r"C:\Windows\System32\notepad.exe", "Notepad"),
                (r"C:\Windows\System32\Taskmgr.exe", "Task Manager"),
                ("MSEdge", "Microsoft Edge"),
                (r"C:\Windows\System32\SnippingTool.exe", "Snipping Tool"),
                (r"C:\Windows\System32\mstsc.exe", "Remote Desktop"),
            ] {
                let Some(p) = crate::icons::load(id, None) else { continue };
                let i = st.tray.len();
                st.icons.borrow_mut().insert(format!("tray:{i}"), Some(Bitmap::new(p.w, p.h, p.bgra.clone())));
                let mut icon = os::tray::Icon::default();
                icon.tip = label.into();
                icon.pin_key = id.into();
                icon.image = Some(Arc::new(p));
                st.tray.push(icon);
                if matches!(i, 0 | 2 | 3) {
                    st.cfg.bar.toggle_tray_pin(id);
                }
            }
            match name {
                "tray-bar" => {
                    st.cfg.bar.order.retain(|i| !matches!(i, Island::Wallpaper | Island::Github | Island::Ai));
                    st.tasks.retain(|t| matches!(t.id.as_str(), "Microsoft.Windows.Explorer" | "MSEdge" | "Notes"));
                    return Some(vec![]);
                }
                "tray-quick" => What::Quick(Quick::Main),
                _ => What::Quick(Quick::Tray),
            }
        }
        "wifi" | "wifi-refreshing" => {
            st.net.scanning = name == "wifi-refreshing";
            What::Quick(Quick::Wifi)
        }
        "bluetooth" => What::Quick(Quick::Bluetooth),
        "mixer" | "mixer-empty" => {
            st.mixer = true;
            if name == "mixer-empty" {
                st.sound.sessions.clear();
            }
            What::Quick(Quick::Main)
        }
        "sound" => What::Quick(Quick::Sound),
        "microphone" | "mic" => What::Quick(Quick::Microphone),
        "microphone-muted" => {
            if let Some(mic) = &mut st.sound.mic {
                mic.muted = true;
            }
            What::Quick(Quick::Microphone)
        }
        "microphone-none" => {
            st.sound.mic = None;
            st.sound.inputs.clear();
            What::Quick(Quick::Microphone)
        }
        "power" => What::Quick(Quick::Power),
        "dock" | "dock-folder" | "dock-edit" | "dock-import" | "dock-search" | "bar-dock" | "bar-compact" => {
            use crate::dock::Page as DockPage;
            let ids: Vec<_> = st.tasks.iter().map(|t| t.id.clone()).collect();
            let work = vec![ids[1].clone(), ids[2].clone(), ids[4].clone()];
            st.cfg.bar.pins = Some(st.taskbar_pins.clone());
            st.cfg.dock.save(None, "Work", work.clone(), &st.taskbar_pins);
            match name {
                "dock-folder" => st.dock.page = DockPage::Folder("Work".into()),
                "dock-edit" => {
                    st.dock.page = DockPage::Edit(Some("Work".into()));
                    st.dock.checked.extend(work);
                    st.drafts.insert(Field::FolderName, TextBox::new("Work"));
                }
                "dock-import" => {
                    st.dock.page = DockPage::Import;
                    st.dock.checked.insert(ids[5].clone());
                    st.dock.candidates = ids;
                }
                "dock-search" => {
                    st.drafts.insert(Field::DockSearch, TextBox::new("work"));
                }
                s if s.starts_with("bar-") => {
                    st.cfg.dock.compact = s == "bar-compact";
                    st.tasks.extend((0..50).map(|i| Task { id: format!("App {i}"), windows: vec![], pinned: false }));
                    return Some(vec![]);
                }
                _ => {}
            }
            What::Widget(Island::Apps)
        }
        "menu" => What::Menu(Menu::App("Notes".into())),
        "menu-start" => What::Menu(Menu::StartApp("Notes".into())),
        "menu-language" => What::Menu(Menu::Language),
        "menu-uninstall" => What::Menu(Menu::Uninstall("Notes".into())),
        "tip" => What::Tip("Visual Studio Code".into()),
        "welcome0" => What::Welcome(0),
        "welcome1" => What::Welcome(1),
        "welcome2" => What::Welcome(2),
        _ => match name.split_once('-') {
            Some(("settings", p)) => What::Settings(page(p)?),
            Some(("widget", "apps")) => {
                st.tasks.extend((0..20).map(|i| Task { id: format!("App {i}"), windows: vec![], pinned: true }));
                What::Widget(Island::Apps)
            }
            Some(("widget", i)) => What::Widget(island(i)?),
            Some(("pill", mode)) => {
                if mode != "music" {
                    st.track = None;
                }
                let soon = Instant::now() + Duration::from_secs(60);
                st.cfg.alerts.agents = Agents::All;
                st.events.clear();
                match mode {
                    "toast" => st.toast = st.notes.first().map(|n| Toast { note: n.clone(), until: soon, to: To::Sender }),
                    "agent" => st.agents = Some(vec![agent("Dark theme for the settings", Phase::Question)]),
                    "agents" => st.agents = Some(vec![agent("Dark theme for the settings", Phase::Working), agent("Release notes", Phase::Working)]),
                    "next" => st.own = vec![OwnEvent { title: "Design review".into(), start: st.now + 720 }],
                    "idle" => st.own.clear(),
                    "music" => {}
                    "volume" => st.volume_until = Some(soon),
                    "timer" => st.timer = Some(Timer { total: 1500, ends: Instant::now() + Duration::from_secs(1112), paused: None, focus: true }),
                    _ => return None,
                }
                What::Island(Island::Pill)
            }
            _ => return None,
        },
    }])
}

/// Rendering never reads the account's Downloads folder.
fn sample_downloads(st: &mut State, mode: &str) {
    let dir = r"C:\Downloads";
    let utc = |t: i64| t + (t - os::util::to_local(t));
    let now = st.now;
    let samples = [
        ("Design review.pdf", 2_735_633, 0, 16 * 60 + 18),
        ("Coastline.png", 5_132_001, 0, 14 * 60 + 24),
        ("Studio assets.zip", 19_672_081, 0, 11 * 60 + 5),
        ("Field recordings", 0, 1, 20 * 60 + 12),
        ("Rain on glass.mp3", 7_336_001, 1, 18 * 60 + 42),
        ("Monthly expenses.xlsx", 81_000, 1, 10 * 60 + 36),
        ("Product launch workspace with a very long name to check truncation.mov", 94_100_020, 2, 740),
        ("Installer.exe", 4_210_225, 3, 720),
    ];
    let mut files: Vec<_> = samples
        .into_iter()
        .map(|(name, size, days, minutes)| os::downloads::Entry { name: name.into(), path: format!(r"{dir}\{name}"), size, folder: size == 0, modified: utc(Date::of(now).add(-days).at(minutes)) })
        .collect();
    match mode {
        "downloads-offline" => {
            st.downloads.failed = true;
            return;
        }
        "downloads-empty" => files.clear(),
        "downloads-search" => {
            st.drafts.insert(Field::Downloads, TextBox::new("workspace"));
            files.retain(|f| f.name.contains("workspace"));
        }
        _ => {}
    }
    st.downloads.listing = Some(os::downloads::Listing { dir: dir.into(), total: files.len(), files });
}

/// Somebody has been copying for a while; the pictures are the ones Windows comes with.
fn copy(st: &mut State) {
    let utc = os::util::now();
    let mut put = |k, ago, p| {
        st.stash.push(k, utc - ago, p);
    };
    let mut at = 86400 * 3;
    for (i, name) in [
        "Screen\\img105",
        "Wallpaper\\ThemeB\\img25",
        "Wallpaper\\ThemeC\\img30",
        "Screen\\img104",
        "Wallpaper\\ThemeD\\img33",
        "Wallpaper\\ThemeA\\img21",
        "Wallpaper\\Windows\\img19",
        "Screen\\img101",
    ]
    .into_iter()
    .enumerate()
    {
        let path = format!("C:\\Windows\\Web\\{name}.jpg");
        if let Ok(Pixels { w, h, .. }) = os::image::load(&path, 4096) {
            let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
            put(StashKind::Image(path), at, Some(Picture { w, h, bytes, shot: i % 2 == 1 }));
            at /= 3;
        }
    }
    put(StashKind::Text("#2f7cf6".into()), 400, None);
    put(
        StashKind::Text("The harbour office opens at eight. Bring the blue folder and both sets of keys, and ask for the tide table at the desk.\n\nThe boat leaves from the second pier.".into()),
        200,
        None,
    );
    put(StashKind::Files(vec![r"C:\Windows\notepad.exe".into(), r"C:\Windows\win.ini".into()]), 120, None);
    put(StashKind::Text("https://example.org/notes".into()), 50, None);
    if let Some(i) = st.stash.items.iter().find(|i| i.shot()) {
        st.shot = Some(Shot { id: i.id, until: Instant::now() + Duration::from_secs(60), away: false });
    }
}

/// The parts of views, each in a file of its own and without the glass, for putting them together elsewhere.
/// `layers.json` says where everything goes. A view can have a value: `pill-volume:0.4`, `search:timer 10`.
fn layers(gfx: &Rc<Gfx>, demo: impl Fn() -> State, mut icons: std::collections::HashMap<String, Option<Rc<Bitmap>>>, dir: &std::path::Path, names: &[&String], scale: f32) -> Result<()> {
    let _ = std::fs::create_dir_all(dir);
    let sh = &gfx.shared;
    let four = |r: Rect| serde_json::json!([r.x, r.y, r.w, r.h]);
    let hex = |c: Color| serde_json::json!([c.r, c.g, c.b, c.a]);
    let mut all = serde_json::Map::new();
    for (n, full) in names.iter().enumerate() {
        let (name, value) = full.split_once(':').unwrap_or((full, ""));
        let mut st = demo();
        let Some(list) = pick(&mut st, name) else {
            eprintln!("unknown view: {name}");
            continue;
        };
        let number = value.parse::<f32>().ok().filter(|v| v.is_finite());
        match (name, number) {
            ("pill-volume", Some(v)) => st.sound.volume = v.clamp(0.0, 1.0),
            ("pill-timer", Some(v)) => st.timer = Some(Timer { total: 600, ends: Instant::now() + Duration::from_secs_f32(v.clamp(0.0, 600.0)), paused: None, focus: false }),
            ("switcher", Some(v)) => {
                st.selected = v as usize;
                st.switch.truncate(6);
            }
            ("search", _) if !value.is_empty() => {
                st.drafts.insert(Field::Search, TextBox::new(value));
                st.results = crate::search::results(&st, value);
                st.selected = 0;
            }
            _ => {}
        }
        let mut ctx = preview_screen(st.cfg.general.size);
        let whole = list.is_empty();
        let parts: Vec<(What, Rect)> = if whole {
            layout::islands(&st, sh, &mut ctx, None).places.into_iter().map(|(i, r)| (What::Island(i), r)).collect()
        } else {
            let s = views::size(&st, sh, ctx, &list[0]);
            vec![(list[0].clone(), rect(0.0, 0.0, s.0, s.1))]
        };
        for (what, r) in parts {
            let key = match &what {
                What::Island(i) if whole => format!("{full}/{}", format!("{i:?}").to_lowercase()),
                _ => full.to_string(),
            };
            let file = |k: &str| format!("{n}{}{k}.png", if whole { key.rsplit('/').next().unwrap_or("") } else { "" });
            let mut out = Out::default();
            // Twice: the first time finds out which pictures are needed.
            for _ in 0..2 {
                st.icons.borrow_mut().extend(icons.clone());
                let (w, h) = ((r.w * scale).ceil() as u32, (r.h * scale).ceil() as u32);
                let bgra = gfx.offscreen(w, h, scale, |p| {
                    p.inner(rect(0.0, 0.0, r.w, r.h), |p| {
                        let mut ui = Ui::new(p, &st, ctx);
                        views::draw(&mut ui, &what);
                        out = ui.out;
                    });
                    if let Some((a, h)) = out.body {
                        p.clip(a);
                        p.inner(rect(a.x, a.y, a.w, h), |p| views::body(&mut Ui::new(p, &st, ctx), &what, out.content));
                        p.unclip();
                    }
                })?;
                os::image::save_png(&dir.join(file("")), &Pixels { w, h, bgra })?;
                for k in st.wanted.borrow_mut().drain() {
                    icons.entry(k.clone()).or_insert_with(|| crate::icons::load(&k, None).map(|p| Bitmap::new(p.w, p.h, p.bgra)));
                }
            }
            let mut sprites = vec![];
            for (i, s) in out.sprites.iter().enumerate() {
                let (w, h) = ((s.r.w * scale * 1.5).ceil() as u32, (s.r.h * scale * 1.5).ceil() as u32);
                let bgra = gfx.offscreen(w, h, scale * 1.5, |p| s.paint(p, &st.pal, p.area(), scale))?;
                let name = file(&format!("-{i}"));
                os::image::save_png(&dir.join(&name), &Pixels { w, h, bgra })?;
                sprites.push(serde_json::json!({ "key": s.key, "at": four(s.r), "file": name }));
            }
            let view = serde_json::json!({
                "file": file(""), "at": four(r), "radius": views::radius(&what, r.h), "sprites": sprites,
                "ring": out.ring.map(|(r, q)| serde_json::json!([r.x, r.y, r.w, r.h, q])),
                "wave": out.wave.map(|(r, c)| serde_json::json!({ "at": four(r), "colour": hex(c) })),
                "caret": out.caret.map(four),
                "windows": out.thumbs.iter().map(|(h, r)| serde_json::json!({ "id": h, "at": four(*r) })).collect::<Vec<_>>(),
                "spots": out.spots.iter().map(|s| serde_json::json!({ "name": s.label, "at": four(s.r) })).collect::<Vec<_>>(),
            });
            all.insert(key, view);
        }
        let p = &st.pal;
        all.insert("palette".into(), serde_json::json!({ "accent": hex(p.accent), "text": hex(p.text), "dim": hex(p.dim), "rim": hex(p.rim), "top": hex(p.tint.0), "bottom": hex(p.tint.1) }));
    }
    let _ = std::fs::write(dir.join("layers.json"), serde_json::Value::Object(all).to_string());
    Ok(())
}

fn agent(title: &str, phase: Phase) -> Agent {
    Agent { id: title.into(), title: title.into(), project: "Notes".into(), run: String::new(), phase }
}

fn glass(p: &mut Painter, st: &State, r: Rect, radius: f32) {
    p.fill_gradient(r, radius, &[(0.0, st.pal.tint.0), (1.0, st.pal.tint.1)], false);
    p.stroke(r, radius, 1.0, st.pal.rim);
}

/// One view the way the compositor would show it.
pub fn view(p: &mut Painter, st: &State, ctx: Ctx, w: &What, r: Rect) -> Out {
    let mut out = Out::default();
    p.inner(r, |p| {
        let mut ui = Ui::new(p, st, ctx);
        views::draw(&mut ui, w);
        out = ui.out;
        if let Some((r, q)) = out.ring {
            p.stroke(r, q, 2.0, st.pal.accent);
        }
        for s in &out.sprites {
            s.paint(p, &st.pal, s.r, p.scale);
        }
        if let Some((r, c)) = out.wave {
            for (i, level) in [0.54, 0.88, 0.64, 0.96, 0.43, 0.63, 0.26].into_iter().enumerate() {
                let h = r.h * level;
                let x = r.x + (i as f32 + 0.5) * r.w / 7.0;
                p.fill(rect(x - 1.25, r.cy() - h / 2.0, 2.5, h), 1.25, c);
            }
        }
        if let Some((r, t, s)) = &out.marquee {
            p.text(t, *r, *s);
        }
        if let Some(r) = out.caret {
            p.fill(r, 0.8, st.pal.accent);
        }
        for (_, r) in &out.thumbs {
            p.fill_gradient(*r, 9.0, &[(0.0, rgb(0x2b3350)), (1.0, rgb(0x10131f))], false);
        }
        if let Some((r, h)) = out.body {
            p.clip(r);
            p.inner(rect(r.x, r.y, r.w, h), |p| {
                let mut ui = Ui::new(p, st, ctx);
                views::body(&mut ui, w, out.content);
                let o = ui.out;
                if let Some((r, q)) = o.ring {
                    p.stroke(r, q, 2.0, st.pal.accent);
                }
                if let Some(c) = o.caret {
                    p.fill(c, 0.8, st.pal.accent);
                }
            });
            p.unclip();
        }
    });
    out
}
fn preview_screen(size: Size) -> Ctx {
    Ctx { apps: 10, monitor: 1, w: 1920.0 / size.factor(), h: 1080.0 / size.factor() }
}

fn paint_joined(gfx: &Rc<Gfx>, st: &State, scale: f32) -> Result<(u32, u32, Vec<u8>)> {
    use desktop_bar_compose::Shape;
    let mut ctx = preview_screen(st.cfg.general.size);
    let natural = views::size(st, &gfx.shared, ctx, &What::Start);
    let row = layout::start_row(st, &gfx.shared, &mut ctx, natural);
    let dock = row.places.iter().find(|(i, _)| *i == Island::Apps).unwrap().1;
    let panel = row.adjacent.unwrap();
    let (dx, dy) = (24. - dock.x.min(panel.x), 24. - dock.y.min(panel.y));
    let (a, b) = (dock.offset(dx, dy), panel.offset(dx, dy));
    let (w, h) = (((a.right().max(b.right()) + 24.) * scale).ceil() as u32, ((a.bottom().max(b.bottom()) + 24.) * scale).ceil() as u32);
    let pixels = gfx.offscreen(w, h, scale, |p| {
        p.fill_gradient(p.area(), 0., &[(0., rgb(0x252849)), (1., rgb(0x805c78))], true);
        let apps = What::Island(Island::Apps);
        let cap = views::radius(&apps, a.h);
        let end = if a.w == b.w { cap } else { views::radius(&What::Start, b.h) };
        p.joined(Shape { rect: a, radius: cap }, Shape { rect: b, radius: end }, st.pal.solid, st.pal.rim);
        view(p, st, ctx, &apps, a);
        view(p, st, ctx, &What::Start, b);
    })?;
    Ok((w, h, pixels))
}

fn paint(gfx: &Rc<Gfx>, st: &State, list: &[What], scale: f32) -> Result<(u32, u32, Vec<u8>)> {
    let sh = &gfx.shared;
    let mut ctx = preview_screen(st.cfg.general.size);
    let (w, h) = match list.first() {
        None => (ctx.w, 130.0 / st.cfg.general.size.factor()),
        Some(x) => {
            let s = views::size(st, sh, ctx, x);
            (s.0 + 80.0, s.1 + 80.0)
        }
    };
    let (pw, ph) = ((w * scale) as u32, (h * scale) as u32);
    let px = gfx.offscreen(pw, ph, scale, |p| {
        match &st.wallpaper {
            Some(b) => p.image(b, p.area(), 0.0, 1.0),
            None => p.fill_gradient(p.area(), 0.0, &[(0.0, rgb(0x3a4a7a)), (1.0, rgb(0xb0688c))], true),
        }
        match list.first() {
            None => {
                let all = layout::islands(st, sh, &mut ctx, None).places;
                for (i, r) in all {
                    let r = if st.cfg.bar.edge == desktop_bar_core::config::Edge::Bottom { r.offset(0.0, h - ctx.h) } else { r };
                    let what = What::Island(i);
                    glass(p, st, r, views::radius(&what, r.h));
                    view(p, st, ctx, &what, r);
                }
            }
            Some(x) => {
                let r = rect(40.0, 40.0, w - 80.0, h - 80.0);
                glass(p, st, r, views::radius(x, r.h));
                view(p, st, ctx, x, r);
            }
        }
    })?;
    Ok((pw, ph, px))
}

/// A made-up day, so that every view has something to show.
fn demo(dark: bool, wall: Option<&str>, accent: Option<Color>) -> State {
    let mut cfg = Config::default();
    cfg.bar.order = vec![Island::Wallpaper, Island::Github, Island::Cpu, Island::Memory, Island::Status, Island::Pill, Island::Apps, Island::Downloads, Island::Ai, Island::Disk, Island::ShowDesktop];
    cfg.weather.town = Some(Town { name: "Kraków".into(), region: "Małopolskie, Polska".into(), lat: 50.0, lon: 20.0 });
    cfg.feeds.github = "ada".into();
    cfg.bar.hidden_apps = vec!["Hidden".into()];
    let mut st = State::new(cfg, os::util::SystemLook { dark, transparency: true, animations: true, h24: true, language: "en", accent: None });
    let day = Date::new(2026, 5, 14);
    (st.now, st.day) = (day.at(16 * 60 + 29), day);
    let picture = match wall {
        Some(f) => os::image::load(f, if accent.is_some() { 4096 } else { 480 }).ok(),
        None => None,
    };
    if let (None, Some(a)) = (&picture, accent) {
        st.accent = a;
        st.cfg.bar.order.retain(|i| *i != Island::Wallpaper);
    }
    if let Some(mut p) = picture {
        match accent {
            Some(a) => {
                st.accent = a;
                st.cfg.bar.order.retain(|i| *i != Island::Wallpaper);
            }
            None => {
                st.accent = desktop_bar_core::color::accent(&p.rgba()).unwrap_or(st.accent);
                p.blur(9);
            }
        }
        st.wallpaper = Some(Bitmap::new(p.w, p.h, p.bgra));
    }
    st.pal = Palette::new(dark, st.accent, st.cfg.look.tint);
    let app = |id: &str, name: &str, t: &str| os::apps::App { id: id.into(), name: name.into(), target: t.into(), ..Default::default() };
    st.apps = vec![
        app("Microsoft.Windows.Explorer", "Explorer", ""),
        app("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "Notepad", ""),
        app("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "Calculator", ""),
        app("Microsoft.Paint_8wekyb3d8bbwe!App", "Paint", ""),
        app("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "Terminal", ""),
        app("MSEdge", "Microsoft Edge", ""),
        app("Notes", "Notes", ""),
        app("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", "Settings", ""),
    ];
    let notes = &mut st.apps[6];
    (notes.target, notes.remove) = (r"C:\Program Files\Notes\notes.exe".into(), Remove::Entry(Entry { name: "Notes".into(), ..Default::default() }));
    let ids: Vec<String> = st.apps.iter().map(|a| a.id.clone()).collect();
    st.taskbar_pins = ids[..5].to_vec();
    st.tasks = ids
        .iter()
        .enumerate()
        .map(|(i, id)| Task { id: id.clone(), windows: if i % 2 == 0 { (0..1 + i as isize / 3).map(|k| (i * 10) as isize + k + 1).collect() } else { vec![] }, pinned: i < 5 })
        .collect();
    for t in &st.tasks {
        for w in &t.windows {
            st.owner.insert(*w, t.id.clone());
            let title = match w {
                1 => "Pictures",
                21 => "Calculator",
                41 => "cargo build",
                42 => "~/projects",
                61 => "Packing list",
                62 => "Recipes",
                _ => "Ideas for the garden",
            };
            st.wins.push(os::wins::Win { hwnd: *w, title: title.into(), aumid: t.id.clone(), exe: String::new(), pid: 1, minimized: w % 4 == 3, monitor: 1 });
        }
    }
    st.active = 21;
    st.attention.insert(61);
    st.switch = st.wins.iter().map(|w| w.hwnd).collect();
    st.selected = 1;
    let mut cover = vec![];
    for y in 0..96u32 {
        for x in 0..96u32 {
            let d = ((x as f32 - 60.0).hypot(y as f32 - 38.0) / 26.0).min(1.0);
            cover.extend_from_slice(&[(150.0 - 70.0 * d) as u8, (120.0 + 60.0 * (1.0 - d)) as u8, (240.0 - 60.0 * d - y as f32 * 0.6) as u8, 255]);
        }
    }
    let cover = Arc::new(Pixels { w: 96, h: 96, bgra: cover });
    let tint = desktop_bar_core::color::accent(&cover.rgba());
    st.cover = Some((cover.clone(), Bitmap::new(96, 96, cover.bgra.clone()), tint));
    st.track = Some(os::media::Track {
        app: "MSEdge".into(),
        title: "Northern Lights".into(),
        artist: "The Quiet Hours".into(),
        cover: Some(cover),
        playing: true,
        position: 83.0,
        duration: 214.0,
        at: Instant::now(),
        can_next: true,
        can_prev: true,
        can_seek: true,
        sources: 2,
    });
    let dev = |id: &str, name: &str, h| os::audio::Device { id: id.into(), name: name.into(), headphones: h };
    let ses = |exe: &str, volume, muted| os::audio::Session { exe: exe.into(), volume, muted, playing: true };
    st.keyboard_language = ("EN-US".into(), "English (United States)".into());
    st.sound = os::audio::Sound {
        volume: 0.62,
        muted: false,
        device: "a".into(),
        devices: vec![dev("a", "Headphones", true), dev("b", "Desk speakers", false)],
        mic: Some(os::audio::Microphone { id: "desk".into(), volume: 0.78, muted: false }),
        inputs: vec![dev("desk", "USB microphone", false), dev("array", "Microphone array", false), dev("headset", "Headset microphone", true)],
        sessions: vec![ses(r"C:\Windows\explorer.exe", 0.8, false), ses(r"C:\Windows\notepad.exe", 0.4, true), ses("", 0.5, false)],
    };
    let wifi = |s: &str, signal, secure, known, connected| os::net::Wifi { ssid: s.into(), signal, secure, known, connected, profile: String::new() };
    let bt = |n: &str, connected, battery| os::net::Bluetooth { name: n.into(), connected, battery, kind: os::net::Accessory::infer(n) };
    st.net = os::net::Net {
        online: true,
        name: "Lighthouse".into(),
        wireless: true,
        bars: 3,
        wifi: Some(true),
        scanning: false,
        bluetooth: Some(true),
        networks: vec![wifi("Lighthouse", 90, true, true, true), wifi("Harbour Guest", 70, false, false, false), wifi("Library", 40, true, false, false)],
        blocked: false,
        failed: Some("Harbour Guest".into()),
        devices: vec![bt("Headphones", true, Some(80)), bt("Keyboard", false, None)],
    };
    st.wifi_ask = Some("Library".into());
    st.battery = Some(os::power::Battery { percent: 78, charging: false, plugged: false, saver: false, minutes: Some(312) });
    st.screens = vec![os::power::Screen { monitor: 1, level: 0.7 }];
    st.mode = Some(os::power::Mode::Balanced);
    st.plans = vec![os::power::Plan { id: 1, name: "Balanced".into(), active: true }, os::power::Plan { id: 2, name: "High performance".into(), active: false }];
    const GB: u64 = 1 << 30;
    let disk = |letter, label: &str, free, total, busy| os::stats::Disk { letter, label: label.into(), free: free * GB, total: total * GB, busy };
    st.stats = os::stats::Stats {
        cpu: 0.41,
        mem_used: 27 * GB,
        mem_total: 32 * GB,
        disks: vec![disk('C', "", 296, 953, 0.23), disk('D', "Games", 120, 1862, 0.04)],
        down: 1.4e6,
        up: 9.2e4,
        gpu: Some(os::gpu::Gpu { name: "NVIDIA GeForce RTX 3060".into(), load: 0.37, mem_used: 7 * GB, mem_total: 12 * GB }),
    };
    st.gpu = (0..60).map(|i| 0.3 + 0.12 * (i as f32 * 0.22).sin()).collect();
    st.cpu = (0..60).map(|i| 0.25 + 0.2 * (i as f32 * 0.35).sin().abs() + if i % 13 == 0 { 0.25 } else { 0.0 }).collect();
    st.traffic = (0..60).map(|i| (6e5 + 5e5 * (i as f32 * 0.3).sin(), 1e5 + 8e4 * (i as f32 * 0.5).cos())).collect();
    st.top = [("explorer", 0.12, 900), ("notepad", 0.06, 420), ("regedit", 0.02, 300), ("write", 0.01, 210), ("hh", 0.01, 120), ("splwow64", 0.0, 80)]
        .iter()
        .map(|p| os::stats::Process { exe: format!(r"C:\Windows\{}.exe", p.0), cpu: p.1, memory: p.2 << 20 })
        .collect();
    let utc = os::util::now();
    let note = |id, app: &str, aumid: &str, title: &str, body: &str, ago| os::notify::Note {
        id,
        app: app.into(),
        aumid: aumid.into(),
        title: title.into(),
        body: body.into(),
        at: utc - ago,
        face: None,
        link: None,
    };
    st.notes = vec![
        note(1, "Mail", "MSEdge", "Olek Kowal", "Are we still on for tomorrow? I can bring the prints.", 240),
        note(2, "Calendar", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "Design review", "Starts in 15 minutes in the small room", 3000),
    ];
    for (t, k) in [
        (500, StashKind::Text("https://example.org/notes".into())),
        (90, StashKind::Files(vec![r"C:\Windows\notepad.exe".into(), "b".into()])),
        (40, StashKind::Text("Meet at the north entrance, 13:00".into())),
        (5, StashKind::Code { code: "482913".into(), from: "Messages".into() }),
    ] {
        st.stash.push(k, utc - t, None);
    }
    if let Some(item) = st.stash.items.get_mut(1) {
        item.pinned = true;
    }
    st.todos = [("Send the invoice", false), ("Water the plants", false), ("Book train tickets", true)].iter().map(|t| Todo { text: t.0.into(), done: t.1, day }).collect();
    let ev = |t: &str, place: &str, d: i64, m: i64, len: i64| Event { title: t.into(), place: place.into(), start: day.add(d).at(m), end: day.add(d).at(m + len), all_day: false };
    st.events = vec![ev("Design review", "Small room", 0, 990, 45), ev("Dinner with Ola", "", 0, 1140, 90), ev("Dentist", "", 2, 600, 30), ev("Release day", "", 4, 540, 60)];
    st.own = vec![OwnEvent { title: "Call the bank".into(), start: day.at(17 * 60 + 30) }];
    st.weather = Some(Weather {
        temp: 17.0,
        feels: 15.4,
        wind: 14.0,
        humidity: 62.0,
        sky: Sky::Partly,
        day: true,
        hours: (0..24).map(|i| (((16 + i) % 24) as u8, 17.0 - i as f32 * 0.4, if i % 5 == 3 { Sky::Rain } else { Sky::Partly }, i as f32 * 7.0 % 60.0)).collect(),
        days: (0..7).map(|i| (day.add(i), 6.0 + i as f32, 15.0 + (i % 3) as f32 * 2.0, [Sky::Partly, Sky::Rain, Sky::Clear][i as usize % 3])).collect(),
    });
    let win = |label: &str, used, left, length| Window { label: label.into(), used, resets_at: utc + left, length };
    let plan = |id: &str, name: &str, maker: &str, windows, ago| Plan { id: id.into(), name: name.into(), maker: maker.into(), windows, seen: utc - ago, spare: 0 };
    st.accounts = vec![
        plan("claude", "Claude", "Claude", vec![win("", 58.0, 7200, 18000), win("", 34.0, 4 * 86400, 7 * 86400)], 0),
        plan("codex", "Codex", "Codex", vec![win("", 81.0, 9000, 18000), win("", 61.0, 2 * 86400, 7 * 86400)], 4000),
    ];
    st.found = crate::jobs::Found { t3: Some(2), claude: true, ..Default::default() };
    st.github = (0..200).map(|i| (day.add(i - 199), [0, 2, 1, 3, 4, 0, 1][(i * i) as usize % 7], (i * i) as u32 % 7 * 2)).map(|(d, l, n)| (d, l, if l == 0 { 0 } else { n.max(1) })).collect();
    for d in 0..7 {
        for (i, a) in ids.iter().enumerate().take(5) {
            st.screen.add(day.add(-d), a, 900 * (5 - i as i64) + d * 700);
        }
    }
    st.recent = vec![("notepad.exe".into(), r"C:\Windows\notepad.exe".into()), ("win.ini".into(), r"C:\Windows\win.ini".into())];
    // Keep screenshots reproducible without displaying files from the user’s wallpaper folders.
    st.wallpapers =
        [r"Windows\img0", r"ThemeA\img20", r"ThemeA\img21", r"ThemeB\img25", r"ThemeC\img30", r"ThemeD\img33"].into_iter().map(|name| format!(r"C:\Windows\Web\Wallpaper\{name}.jpg")).collect();
    st
}
