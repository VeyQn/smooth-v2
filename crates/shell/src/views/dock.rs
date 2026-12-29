//! The app grid and folder editor share the same scrollable popup. Clicks
//! in the two selection lists select only. Only grid tiles can start apps.
use crate::dock::{self, Action, Page};
use crate::state::{Act, Field, IconRef, Menu, State, What};
use crate::ui::{draw_sprite, g, Ctx, Drawn, Kind, Role, Ui};
use desktop_bar_compose::{Bitmap, Painter};
use desktop_bar_core::color::{Color, Palette};
use desktop_bar_core::dock::Item;
use desktop_bar_core::i18n::tr;
use desktop_bar_core::tasks::Task;
use desktop_bar_core::{rect, Rect};
use std::rc::Rc;

const PAD: f32 = 12.0;
const ROW: f32 = 44.0;
const TILE: f32 = 84.0;
/// The switch below all apps.
const SWITCH: f32 = 46.0;

pub fn folder_icon<'a>(st: &State, tasks: impl Iterator<Item = &'a Task>, opacity: f32) -> Drawn {
    let icons = tasks.take(4).filter_map(|t| st.icon(st.cfg.bar.icons.get(&t.id).unwrap_or(&t.id))).collect();
    Drawn::Folder(icons, opacity)
}

pub fn draw_folder(p: &Painter, c: &Palette, r: Rect, icons: &[Rc<Bitmap>], alpha: f32) {
    let k = r.w / 32.0;
    let tile = |x: f32, y: f32, w: f32, h: f32| rect(r.x + x * k, r.y + y * k, w * k, h * k);
    let light = c.accent.mix(Color::WHITE, 0.58).alpha(alpha);
    let base = c.accent.mix(Color::BLACK, 0.22).alpha(alpha);
    p.fill(tile(0.0, 0.5, 15.0, 11.0), 4.0 * k, base);
    p.fill(tile(0.0, 3.0, 32.0, 27.5), 6.0 * k, base);
    p.fill_gradient(tile(0.0, 5.0, 32.0, 26.0), 5.0 * k, &[(0.0, light), (1.0, c.accent.alpha(alpha))], false);
    if icons.is_empty() {
        p.icon(g::APPS, tile(3.0, 5.0, 26.0, 26.0), 16.0 * k, c.on_accent.alpha(alpha));
    }
    for (n, icon) in icons.iter().enumerate() {
        let box_ = match icons.len() {
            1 => tile(7.0, 9.0, 18.0, 18.0),
            2 => tile(2.5 + n as f32 * 14.0, 11.5, 13.0, 13.0),
            _ => tile(4.5 + (n % 2) as f32 * 12.0, 6.5 + (n / 2) as f32 * 12.0, 11.0, 11.0),
        };
        p.image_fit(icon, box_, alpha);
    }
}

pub(super) fn grid(ctx: Ctx, count: usize) -> (usize, f32) {
    let columns = (((ctx.w - 2.0 * PAD - 24.0) / TILE) as usize).clamp(1, 5);
    (columns, count.div_ceil(columns) as f32 * TILE)
}

fn tiles<'a>(st: &'a State, tasks: &'a [Task]) -> Vec<Item<'a>> {
    if st.dock.page == Page::All && st.draft(Field::DockSearch).trim().is_empty() {
        st.cfg.dock.project(tasks)
    } else {
        tasks.iter().map(Item::App).collect()
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let (mut cols, _) = grid(ctx, 0);
    let height = match &st.dock.page {
        Page::Edit(_) => 180.0 + ROW * dock::choices(st).len().clamp(3, 7) as f32,
        Page::Import => 136.0 + ROW * 7.0,
        // Keep the grid still while the user narrows the search.
        Page::Folder(name) => {
            let count = st.cfg.dock.find(name).map_or(0, |f| f.apps.len());
            cols = cols.min(count.max(3));
            108.0 + grid(ctx, count).1.clamp(TILE, TILE * 4.0)
        }
        Page::All => 108.0 + SWITCH + grid(ctx, st.tasks_on(ctx.monitor).len()).1.clamp(TILE * 2.0, TILE * 4.0),
    };
    ((cols as f32 * TILE + PAD * 2.0).min((ctx.w - 24.0).max(1.0)), height.min((ctx.h - 90.0).max(1.0)))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    let mut head = a.cut_top(32.0);
    let page = &st.dock.page;
    if *page != Page::All {
        ui.icon_button(head.cut_left(30.0), g::BACK, tr("Back"), Page::All.action()).tip = Some(tr("Back").into());
        head.cut_left(4.0);
    } else {
        head.cut_left(7.0);
    }
    ui.icon_button(head.cut_right(30.0), g::CLOSE, tr("Close"), Act::Close);
    let title = match page {
        Page::All => {
            let text = tr("New app folder");
            let w = ui.p.measure(text, 13.0, 600).ceil() + 46.0;
            let btn = Page::Edit(None).action();
            if head.w >= w + ui.p.measure(tr("All apps"), 17.0, 600) + 20.0 {
                ui.button(head.cut_right(w), Some(g::ADD), text, Kind::Normal, btn);
            } else {
                ui.icon_button(head.cut_right(32.0), g::ADD, text, btn).tip = Some(text.into());
            }
            tr("All apps")
        }
        Page::Folder(name) => {
            ui.icon_button(head.cut_right(32.0), g::EDIT, tr("Edit folder"), Page::Edit(Some(name.clone())).action()).tip = Some(tr("Edit folder").into());
            name
        }
        Page::Edit(None) => tr("New app folder"),
        Page::Edit(Some(_)) => tr("Edit folder"),
        Page::Import => tr("Windows taskbar pins"),
    };
    ui.text(title, head, 17.0, 600, c.text);
    a.cut_top(8.0);
    if let Some(field) = page.field() {
        let (hint, glyph) = if field == Field::FolderName { (tr("Folder name"), g::FOLDER) } else { (tr("Search apps"), g::SEARCH) };
        ui.field(a.cut_top(36.0), field, hint, Some(glyph), 13.0);
        a.cut_top(8.0);
    }
    if matches!(page, Page::Edit(_) | Page::Import) {
        let available = dock::choices(st).len();
        let mut foot = a.cut_bottom(34.0);
        if let Page::Edit(Some(name)) = page {
            let q = tr("Ungroup apps");
            let width = ui.p.measure(q, 13.0, 600) + 22.0;
            if width < foot.w * 0.55 {
                ui.button(foot.cut_left(width), None, q, Kind::Normal, Act::Dock(Action::Ungroup(name.clone())));
            } else {
                ui.icon_button(foot.cut_left(34.0), g::UNPIN, q, Act::Dock(Action::Ungroup(name.clone()))).tip = Some(q.into());
            }
            foot.cut_left(8.0);
        }
        let label = if *page == Page::Import { tr("Pin to the bar") } else { tr("Save folder") };
        let enabled = dock::can_apply(st);
        let label = format!("{label}  ·  {}", st.dock.checked.len());
        if enabled {
            ui.button(foot, None, &label, Kind::Primary, Act::Dock(Action::Apply));
        } else {
            ui.p.fill(foot, 14.0, c.card);
            ui.center(&label, foot, 13.0, 600, c.faint);
        }
        a.cut_bottom(8.0);
        let hint = match page {
            Page::Import => tr("Review and add pins without changing Windows"),
            Page::Edit(old) if !st.draft(Field::FolderName).trim().is_empty() && !st.cfg.dock.can_name(old.as_deref(), st.draft(Field::FolderName)) => tr("Use a unique name up to 32 characters"),
            _ => tr("Group pinned apps into folders"),
        };
        if a.h > 94.0 {
            let hint_box = a.cut_top(30.0).inset(6.0, 0.0);
            ui.text(hint, hint_box, 12.5, 400, c.dim);
        }
        if available == 0 {
            let text = if st.dock.loading {
                tr("Windows taskbar pins")
            } else if *page == Page::Import {
                tr("Nothing found")
            } else {
                tr("Pin to the bar")
            };
            ui.empty(a, g::PIN, text, if st.dock.loading { "…" } else { "" });
        } else {
            ui.out.body = Some((a, available as f32 * ROW));
        }
    } else {
        // On a very low screen the apps need the room; Settings has it too.
        if *page == Page::All && a.h >= SWITCH + TILE {
            let r = a.cut_bottom(SWITCH - 6.0);
            a.cut_bottom(6.0);
            let label = tr("Show all apps on the bar");
            let on = st.cfg.dock.all_apps;
            ui.p.fill(r, 14.0, c.card);
            ui.text(label, rect(r.x + 14.0, r.y, r.w - 78.0, r.h), 13.0, 400, c.text);
            ui.toggle(r, 12.0, 14.0, on, label, Act::Set(Rc::new(|c| c.dock.all_apps ^= true)));
        }
        let tasks = dock::matches(st, ui.ctx.monitor);
        let (_, h) = grid(ui.ctx, tiles(st, &tasks).len());
        if h == 0.0 {
            ui.empty(a, g::SEARCH, tr("Nothing found"), st.draft(Field::DockSearch));
        } else {
            ui.out.body = Some((a, h));
        }
    }
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    if matches!(st.dock.page, Page::Edit(_) | Page::Import) {
        for id in dock::choices(st) {
            let r = a.cut_top(ROW).inset(0.0, 1.5);
            let already = st.dock.page == Page::Import && st.pins().contains(id);
            let on = already || st.dock.checked.contains(id);
            let label = st.app_name(id);
            let detail = if already { tr("Pinned") } else { st.cfg.dock.owner(id).map_or("", |f| f.name.as_str()) };
            // Every tile of the virtualized list must report the same spots.
            if !already {
                let s = ui.spot(r, &label, 12.0, Act::Dock(Action::Pick(id.clone())));
                s.role = Role::Toggle(on);
                s.detail = detail.to_string();
            }
            if !ui.p.sees(r) {
                continue;
            }
            if on {
                ui.p.fill(r, 12.0, if already { c.card } else { c.accent.alpha(0.13) });
            }
            let mut q = r.inset(10.0, 0.0);
            let icon = st.cfg.bar.icons.get(id).unwrap_or(id);
            ui.picture(&IconRef::App(icon.clone()), q.cut_left(28.0).center(24.0, 24.0));
            q.cut_left(9.0);
            let circle = q.cut_right(22.0).center(18.0, 18.0);
            if on {
                ui.p.fill(circle, 9.0, if already { c.track } else { c.accent });
                ui.p.icon(g::CHECK, circle, 10.0, if already { c.dim } else { c.on_accent });
            } else {
                ui.p.stroke(circle, 9.0, 1.5, c.faint);
            }
            q.cut_right(6.0);
            if !detail.is_empty() {
                let width = (ui.p.measure(detail, 12.0, 400) + 6.0).min(q.w * 0.4);
                ui.right(detail, q.cut_right(width), 12.0, 400, c.dim);
            }
            ui.text(&label, q, 13.5, 500, if already { c.dim } else { c.text });
        }
        return;
    }
    let tasks = dock::matches(st, ui.ctx.monitor);
    let entries = tiles(st, &tasks);
    let cols = ((a.w / TILE).round() as usize).clamp(1, 5);
    for row in entries.chunks(cols) {
        for (entry, r) in row.iter().zip(a.cut_top(TILE).columns(cols, 0.0)) {
            let r = r.inset(2.0, 2.0);
            let icon = rect(r.cx() - 18.0, r.y + 10.0, 36.0, 36.0);
            let (name, action, alt) = match entry {
                Item::App(t) => {
                    let id = st.cfg.bar.icons.get(&t.id).unwrap_or(&t.id);
                    ui.picture(&IconRef::App(id.clone()), icon);
                    (st.app_name(&t.id), Act::App(t.id.clone()), Act::Open(What::Menu(Menu::App(t.id.clone()))))
                }
                Item::Group(name, members) => {
                    if ui.p.sees(icon) {
                        draw_sprite(ui.p, &c, &folder_icon(st, members.iter().copied(), 1.0), icon);
                    }
                    (name.to_string(), Page::Folder(name.to_string()).action(), Page::Edit(Some(name.to_string())).action())
                }
            };
            let badge = st.badge(entry);
            if ui.p.sees(icon) {
                crate::ui::draw_badge(ui.p, &c, badge, icon);
            }
            let label = badge.label(&name);
            let s = ui.spot(r, &label, 14.0, action);
            s.alt = alt;
            s.tip = Some(label);
            let caption = rect(r.x, r.bottom() - 23.0, r.w, 18.0);
            let size = if ui.p.measure(&name, 11.5, 400) > caption.w { 10.5 } else { 11.5 };
            ui.center(&name, caption, size, 400, c.text);
            if entry.any(|t| !t.windows.is_empty()) {
                let col = if entry.any(|t| st.alert(t)) { c.warn } else { c.accent };
                let width = if entry.any(|t| t.windows.contains(&st.active)) { 14.0 } else { 6.0 };
                ui.p.fill(rect(r.cx() - width / 2.0, r.y + 50.0, width, 3.0), 1.5, col);
            }
        }
    }
}
