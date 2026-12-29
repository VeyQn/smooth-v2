//! Exercise the hit targets returned by the real painter, including the
//! scrollable surface. No user settings, clipboard or desktop are involved.
use super::*;
use crate::ui::Out;
use desktop_bar_compose::Gfx;
use desktop_bar_core::{
    config::{Edge, Island, Size},
    rect, Rect,
};
use windows::Win32::System::WinRT::*;

fn targets(st: &State, ctx: Ctx, w: &What, area: Rect, out: &Out, issues: &mut Vec<String>) {
    for s in &out.spots {
        let r = s.r;
        if r.x < -0.5 || r.y < -0.5 || r.right() > area.w + 0.5 || r.bottom() > area.h + 0.5 || r.h < 12.0 || r.w < 10.0 {
            issues.push(format!("{w:?} {:.0}x{:.0} {:?} {:?} {:?} outside {area:?}", ctx.w, ctx.h, st.cfg.general.size, s.label, r));
        }
    }
}

#[test]
fn scaled_desktops_keep_controls_reachable() -> windows::core::Result<()> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
    let _apt = Apartment;
    let _queue =
        unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
    let gfx = Gfx::new()?;
    let mut st = State::new(Default::default(), desktop_bar_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
    st.win11 = true;
    st.batteries.items = crate::batteries::snapshot(
        br#"[{"name":"Headphones","percent":66},{"name":"Test mouse","percent":96},{"name":"Controller","percent":100,"charging":true},{"name":"Keyboard","percent":0},{"name":"Phone","state":"unknown"}]"#,0
    ).unwrap();
    st.installation = Some(crate::install::Info { installed: Some((0, 10, 14)), running_installed: false, updates_installed: false, startup: crate::install::Startup::Multiple });
    st.display_info =
        vec![DisplayInfo { width: 1920, height: 1080, scale: 100, reserved: 58, state: "Space reserved" }, DisplayInfo { width: 2560, height: 1440, scale: 150, reserved: 0, state: "Fullscreen" }];
    st.style_undo = Some(desktop_bar_core::preset::BarStyle::capture(&st.cfg));
    st.reset_undo = Some(Box::default());
    st.cfg.home.notifications = true;
    st.cfg.feeds.clipboard = true;
    st.stats.disks = vec![Default::default(); 6];
    st.screens.push(desktop_bar_platform::power::Screen { monitor: 2, level: 0.4 });
    st.sound.inputs = vec![desktop_bar_platform::audio::Device::default(); 12];
    st.apps = (0..10).map(|n| desktop_bar_platform::apps::App { id: format!("test{n}"), name: format!("Test{n}"), ..Default::default() }).collect();
    st.drafts.insert(Field::Search, desktop_bar_core::edit::TextBox::new("test"));
    st.results = crate::search::results(&st, "test");
    st.selected = 6;
    for i in 0..12 {
        use desktop_bar_core::stash::{Picture, StashKind};
        st.stash.push(StashKind::Image(format!("example-{i}.png")), 10 + i, Some(Picture { w: 640, h: 480, bytes: 42, shot: true }));
        let mut icon = desktop_bar_platform::tray::Icon::default();
        icon.pin_key = format!("item{i}");
        icon.image = Some(std::sync::Arc::new(desktop_bar_platform::image::Pixels { w: 1, h: 1, bgra: vec![0; 4] }));
        st.tray.push(icon);
    }
    st.clips = st.stash.items.iter().map(|i| i.id).collect();
    st.shot = Some(Shot { id: st.clips[6], until: std::time::Instant::now() + std::time::Duration::from_secs(60), away: false });
    for hwnd in 1..=16 {
        st.wins.push(desktop_bar_platform::wins::Win { hwnd, title: "Test".into(), aumid: String::new(), exe: String::new(), pid: 1, minimized: false, monitor: 2 });
        st.owner.insert(hwnd, "example".into());
        st.switch.push(hwnd);
    }
    st.sound.sessions = vec![desktop_bar_platform::audio::Session { exe: String::new(), volume: 0.5, muted: false, playing: true }; 10];
    st.code = Some(Code { from: "Sample".into(), digits: "12345678".into(), copied: false, until: st.shot.unwrap().until });
    let mut pages = vec![What::Start, What::Clips, What::Home, What::Agenda, What::Weather, What::Code];
    pages.extend([0, 1, 2].map(What::Welcome));
    pages.extend(
        [
            Menu::Language,
            Menu::Bar,
            Menu::Power,
            Menu::Pages,
            Menu::App("example".into()),
            Menu::StartApp("test0".into()),
            Menu::Uninstall("test0".into()),
            Menu::File("example.txt".into()),
            Menu::Stash(st.clips[0]),
            Menu::Tray(Some(1), "item1".into()),
        ]
        .map(What::Menu),
    );
    pages.extend([Quick::Main, Quick::Wifi, Quick::Bluetooth, Quick::Sound, Quick::Microphone, Quick::Power, Quick::Tray].map(What::Quick));
    pages.extend(
        [Island::Memory, Island::Cpu, Island::Gpu, Island::Network, Island::Disk, Island::Apps, Island::ScreenTime, Island::Downloads, Island::Bin, Island::Batteries, Island::Ai].map(What::Widget),
    );
    pages.extend(Page::ALL.map(What::Settings));
    pages.extend([What::Shot, What::Windows("example".into()), What::Switcher]);
    let mut issues = vec![];
    for (width, height, dpi, size) in [
        (1920., 1080., 1., Size::Normal),
        (1366., 768., 1.5, Size::Normal),
        (1920., 1080., 2., Size::Normal),
        (1920., 1080., 1.5, Size::Larger),
        (1366., 768., 1.25, Size::Larger),
        (1366., 768., 1.5, Size::Larger),
        (1366., 768., 2.0, Size::Larger),
        (1280., 720., 2.0, Size::Larger),
        (1080., 1920., 1.5, Size::Large),
        (1080., 1920., 2.0, Size::Larger),
        (1280., 720., 1.0, Size::Small),
        (1280., 720., 1.75, Size::Veyqn),
        (1024., 768., 1.5, Size::Small),
        (1600., 900., 1.75, Size::Large),
        (1440., 900., 1.25, Size::Veyqn),
        (3840., 2160., 2.0, Size::Normal),
    ] {
        st.cfg.general.size = size;
        let scale = dpi * size.factor();
        let ctx = Ctx { apps: 5, monitor: 2, w: width / scale, h: height / scale };
        for edge in [Edge::Top, Edge::Bottom] {
            // Both forms of each reset have to fit.
            st.reset_confirm = edge == Edge::Top;
            st.editor.confirm = edge == Edge::Top;
            st.cfg.bar.edge = edge;
            st.admin_key = if edge == Edge::Top { crate::admin_key::Status::Off } else { crate::admin_key::Status::Active };
            st.key_setup = if edge == Edge::Top { crate::key_task::Setup::Off } else { crate::key_task::Setup::Installed };
            st.cfg.batteries.pins = (edge == Edge::Bottom).then(|| vec![st.batteries.items[2].key(), 123]);
            st.updates.reset();
            if edge == Edge::Bottom {
                let mut request = 0;
                st.updates.begin(|id| {
                    request = id;
                    true
                });
                st.updates.finish(request, crate::update::tests::verified(), false);
            }
            st.mixer = edge == Edge::Bottom;
            let from = rect(1., 1., 30., 30.);
            gfx.offscreen(950, 650, 1.0, |p| {
                for w in &pages {
                    let requested = super::size(&st, &gfx.shared, ctx, w);
                    let r = match w {
                        w if crate::overlay::in_the_middle(w) => crate::layout::middle(ctx, requested),
                        What::Menu(_) => crate::layout::at(&st, ctx, 0., 0., requested),
                        _ => crate::layout::popover(&st, ctx, from, requested),
                    };
                    assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= ctx.w + 0.01 && r.bottom() <= ctx.h + 0.01, "{w:?}: {r:?}");
                    let canvas = rect(0., 0., r.w, r.h);
                    let mut out = Out::default();
                    p.inner(canvas, |p| {
                        let mut ui = Ui::new(p, &st, ctx);
                        draw(&mut ui, w);
                        out = ui.out;
                    });
                    targets(&st, ctx, w, canvas, &out, &mut issues);
                    let mut list = Out::default();
                    if let Some((viewport, h)) = out.body {
                        if viewport.h < 28.0 || viewport.w < 30.0 || viewport.bottom() > r.h + 0.5 || viewport.right() > r.w + 0.5 {
                            issues.push(format!("{w:?} invalid viewport {viewport:?} on {canvas:?}"));
                        }
                        let content = rect(0., 0., viewport.w, h);
                        p.inner(content, |p| {
                            let mut ui = Ui::new(p, &st, ctx);
                            body(&mut ui, w, out.content);
                            list = ui.out;
                        });
                        assert!(list.body.is_none(), "{w:?} nested scrolling surface");
                        targets(&st, ctx, w, content, &list, &mut issues);
                    }
                    match w {
                        What::Settings(Page::Keys) => {
                            assert_eq!(list.spots.iter().filter(|s| matches!(s.act, Act::AdminKey(on) if on == (edge == Edge::Top))).count(), 1);
                            assert_eq!(list.spots.iter().filter(|s| matches!(s.act, Act::AdminSetup(on) if on == (edge == Edge::Top))).count(), 1);
                        }
                        What::Settings(Page::About | Page::Privacy) => {
                            let offered = edge == Edge::Bottom;
                            assert_eq!(list.spots.iter().filter(|s| matches!(s.act, Act::InstallUpdate)).count(), usize::from(offered));
                            assert_eq!(list.spots.iter().filter(|s| matches!(s.act, Act::CheckUpdates)).count(), usize::from(!offered));
                        }
                        What::Widget(Island::Batteries) => {
                            assert!(out.spots.iter().any(|s| matches!(s.act, Act::RefreshBatteries)));
                            assert!(out.spots.iter().any(|s| matches!(&s.act, Act::Url(url) if url == "ms-settings:bluetooth")));
                            let picks: Vec<_> = list.spots.iter().filter(|s| matches!(s.act, Act::ChooseBattery(_))).collect();
                            assert_eq!(picks.len(), if edge == Edge::Top { 5 } else { 6 });
                            assert_eq!(picks.iter().filter(|s| s.role == crate::ui::Role::Toggle(true)).count(), 2);
                            assert_eq!(out.spots.iter().filter(|s| matches!(s.act, Act::Set(_))).count(), if edge == Edge::Top { 5 } else { 1 });
                        }
                        What::Settings(Page::Bar) => {
                            let label = desktop_bar_core::i18n::tr("Device batteries");
                            let add = list.spots.iter().find(|s| s.label == label).expect("Bar settings must expose device batteries");
                            assert!(matches!(add.role, crate::ui::Role::Toggle(false)));
                            let Act::Set(enable) = &add.act else { panic!("missing battery switch") };
                            let mut with_batteries = st.cfg.clone();
                            enable(&mut with_batteries);
                            assert!(with_batteries.bar.order_on(st.display_key(ctx.monitor)).contains(&Island::Batteries));
                            let label = desktop_bar_core::i18n::tr("Close panels when the pointer leaves");
                            let toggle = list.spots.iter().find(|s| s.label == label).expect("Bar settings must expose pointer dismissal");
                            assert!(matches!(toggle.role, crate::ui::Role::Toggle(false)));
                            let Act::Set(change) = &toggle.act else { panic!("missing pointer dismissal action") };
                            let mut copy = st.cfg.clone();
                            change(&mut copy);
                            assert!(copy.bar.auto_close_panels);
                            assert_eq!(copy.bar.floating_panels, st.cfg.bar.floating_panels);
                            change(&mut copy);
                            assert_eq!(copy, st.cfg);
                        }
                        What::Clips => {
                            assert!(out.spots.iter().any(|s| matches!(s.act, Act::Paste(_)) && s.r.w >= 64.0 && s.r.h >= 34.0));
                        }
                        What::Windows(_) | What::Switcher => {
                            let windows = out.spots.iter().filter(|s| matches!(s.act, Act::Window(_))).count();
                            assert!(windows > 0);
                            assert_eq!(windows, out.thumbs.len(), "{w:?}: every visible entry has live preview space");
                            assert_eq!(windows < 16, out.spots.iter().any(|s| matches!(s.act, Act::PreviewPage(_))));
                            if w == &What::Switcher {
                                assert!(out.spots.iter().any(|s| matches!(s.act, Act::Window(7))));
                            }
                        }
                        What::Quick(Quick::Main) => {
                            assert!(out.spots.iter().any(|s| matches!(s.act, Act::Session(Session::Lock)) && s.r.h >= 35.9));
                            assert!(out.spots.iter().any(|s| matches!(s.act, Act::Open(What::Menu(Menu::Power))) && s.r.h >= 35.9));
                            assert!(out.spots.iter().any(|s| matches!(s.act, Act::Open(What::Settings(Page::General))) && s.r.h >= 35.9));
                            assert!(out.spots.iter().chain(&list.spots).any(|s| matches!(s.act, Act::NotesOpen) && s.r.h >= 37.9));
                            assert_eq!(out.spots.iter().chain(&list.spots).filter(|s| matches!(s.act, Act::Tray(_))).count(), 12);
                        }
                        What::Start => {
                            assert!(out.spots.iter().chain(&list.spots).any(|s| matches!(s.act, Act::Result(6)) && s.r.h >= 46.9));
                            assert!(out.ring.or(list.ring).is_some());
                        }
                        _ => {}
                    }
                }
            })?;
        }
    }
    // A tap on the device picker can change the number of badges before
    // the containing group is allowed to grow or shrink. Test the actual
    // hit rectangles in every position, including a five-to-one change.
    let ctx = Ctx { apps: 5, monitor: 2, w: 1920., h: 1080. };
    st.cfg.batteries.pins = None;
    use Island::{Batteries, Bin, Downloads};
    for order in [[Batteries, Downloads, Bin], [Downloads, Batteries, Bin], [Downloads, Bin, Batteries]] {
        st.cfg.bar.order = order.to_vec();
        let mut plan = st.cfg.bar.plan("");
        for i in &order[1..] {
            plan.set_joined(*i, true);
        }
        assert_eq!(plan.group(order[0]), order);
        st.cfg.bar.save_plan("", plan.clone());
        for initial in 1..=5 {
            st.cfg.batteries.count = initial;
            let (wide, tight) = bar::widths(&st, &gfx.shared, ctx, order[0], &plan);
            for w in [wide, tight] {
                for next in 1..=5 {
                    st.cfg.batteries.count = next;
                    gfx.offscreen(w.ceil() as u32, 40, 1.0, |p| {
                        let mut ui = Ui::new(p, &st, ctx);
                        draw(&mut ui, &What::Island(order[0]));
                        let buttons = &ui.out.spots;
                        assert_eq!(buttons.len(), 3);
                        assert!(buttons.iter().all(|b| b.r.w >= 32.0 && b.r.right() <= w.ceil() + 0.01));
                        assert!(buttons.windows(2).all(|b| b[0].r.right() <= b[1].r.x + 0.01));
                    })?;
                }
            }
        }
    }
    issues.sort();
    issues.dedup();
    assert!(issues.is_empty(), "{} issues\n{}", issues.len(), issues.join("\n"));
    Ok(())
}
