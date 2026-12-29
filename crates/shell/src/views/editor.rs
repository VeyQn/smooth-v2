//! A full-width page inside Settings. The three lanes always show the requested
//! order, including widgets temporarily collapsed on a crowded monitor.
use super::settings::island_name;
use crate::editor::{can_hide, zone_items, Edit, Target};
use crate::state::{Act, Page, What};
use crate::ui::{g, Kind, Role, Ui};
use desktop_bar_core::arrange::{Plan, Preset, Width, Zone};
use desktop_bar_core::color::{rgb, Color};
use desktop_bar_core::config::Island;
use desktop_bar_core::i18n::tr;
use desktop_bar_core::{rect, Rect};

const ZONES: [Zone; 3] = [Zone::Left, Zone::Center, Zone::Right];
const PRESETS: [Preset; 4] = [Preset::Custom, Preset::Minimal, Preset::Productivity, Preset::Mac];

fn zone(z: Zone) -> &'static str {
    match z {
        Zone::Left => tr("Left"),
        Zone::Center => tr("Center"),
        Zone::Right => tr("Right"),
    }
}

fn glyph(i: Island) -> char {
    match i {
        Island::Apps => g::APPS,
        Island::Status => g::CLOCK,
        Island::Pill => g::PLAY,
        Island::Tray => g::UP,
        Island::Downloads => '\u{E896}',
        Island::Bin => g::DELETE,
        Island::Batteries => g::BATTERY[7],
        Island::Memory => g::MEMORY,
        Island::Cpu => g::CPU,
        Island::Gpu => g::GPU,
        Island::Disk => g::DISK,
        Island::Network => g::NETWORK,
        Island::Ai => g::BOLT,
        Island::Github => g::CODE,
        Island::ScreenTime => g::TIMER,
        Island::Wallpaper => g::PICTURE,
        Island::ShowDesktop => g::SCREEN,
    }
}

fn action(e: Edit) -> Act {
    Act::Arrange(e)
}

pub fn draw(ui: &mut Ui) {
    let st = ui.st;
    let mut a = ui.p.area().inset(22.0, 16.0);
    let mut head = a.cut_top(40.0);
    ui.icon_button(head.cut_left(34.0).center(32.0, 32.0), g::BACK, tr("Back"), Act::Open(What::Settings(Page::Bar)));
    head.cut_left(6.0);
    ui.icon_button(head.cut_right(34.0).center(32.0, 32.0), g::CLOSE, tr("Close"), Act::Close);
    head.cut_right(16.0);
    let key = st.editor.key(st);
    if st.cfg.bar.all_screens && !st.displays.is_empty() {
        let mut items = vec![(tr("Default").to_owned(), key.is_empty(), action(Edit::Display(String::new())))];
        for (n, (_, k)) in st.displays.iter().enumerate() {
            items.push((format!("{} {}", tr("Display"), n + 1), key == k, action(Edit::Display(k.clone()))));
        }
        let w = (head.w * 0.66).min(items.len() as f32 * 110.0);
        let mut line = head.cut_right(w).center(w, 34.0);
        if w / items.len() as f32 >= 86.0 {
            ui.segments(line, &items);
        } else {
            let current = items.iter().position(|v| v.1).unwrap_or(0);
            let prev = &items[(current + items.len() - 1) % items.len()];
            let next = &items[(current + 1) % items.len()];
            ui.icon_button(line.cut_left(32.0), g::LEFT, &prev.0, prev.2.clone());
            ui.icon_button(line.cut_right(32.0), g::RIGHT, &next.0, next.2.clone());
            ui.center(&items[current].0, line, 13.0, 600, ui.c.text);
        }
    }
    ui.text(tr("Edit layout"), head, 19.0, 600, ui.c.text);
    a.cut_top(12.0);
    ui.out.body = Some((a, height(a.w)));
}

fn height(w: f32) -> f32 {
    526.0 + if w < 650.0 { 104.0 } else { 0.0 }
}

pub fn body(ui: &mut Ui) {
    let st = ui.st;
    let c = ui.c;
    let key = st.editor.key(st);
    let p = st.cfg.bar.plan(key);
    let mut a = ui.p.area();
    let tight = a.w < 650.0;
    let chosen = st.editor.choice(&p);
    let gap = 10.0;

    let cards = a.cut_top(94.0).columns(PRESETS.len(), gap);
    for (preset, area) in PRESETS.into_iter().zip(cards) {
        let mut bar = st.cfg.bar.clone();
        bar.use_preset(key, preset);
        preset_card(ui, area, preset, preset == p.preset, &bar.plan(key));
    }

    let mut intro = a.cut_top(48.0);
    let confirm = st.editor.confirm;
    let reset = if confirm { tr("Confirm reset") } else { tr("Reset layout") };
    let w = ui.p.measure(reset, 13.0, 600).ceil() + 42.0;
    let button = intro.cut_right(w).center(w, 30.0);
    ui.button(button, Some(g::REFRESH), reset, if confirm { Kind::Primary } else { Kind::Normal }, action(Edit::Reset));
    if confirm {
        let w = ui.p.measure(tr("Cancel"), 13.0, 600).ceil() + 22.0;
        ui.button(intro.cut_right(w).center(w, 30.0), None, tr("Cancel"), Kind::Normal, action(Edit::Pick(chosen)));
    }
    intro.cut_right(12.0);
    let hint = if confirm && !key.is_empty() { tr("Use the default layout on this display") } else { tr("Drag widgets between sections or select one to customize it.") };
    ui.text(hint, intro.inset(3.0, 0.0), 13.0, 400, c.dim);

    let tracks = a.cut_top(92.0);
    for (z, lane) in ZONES.into_iter().zip(lanes(tracks, &p)) {
        draw_lane(ui, &p, chosen, lane, z);
    }

    a.cut_top(gap);
    selection(ui, a.cut_top(if tight { 142.0 } else { 100.0 }), &p, chosen);
    a.cut_top(gap);
    shelf(ui, a.cut_top(52.0), &p);
    a.cut_top(gap);
    options(ui, a.cut_top(if tight { 122.0 } else { 60.0 }), &p);
    a.cut_top(gap);

    let mut foot = a.cut_top(36.0);
    for (name, export, icon) in [(tr("Export"), true, '\u{E898}'), (tr("Import"), false, '\u{E896}')] {
        let w = (ui.p.measure(name, 13.0, 600).ceil() + 48.0).max(100.0);
        ui.button(foot.cut_right(w), Some(icon), name, Kind::Normal, action(Edit::Share(export)));
        foot.cut_right(8.0);
    }
    let status = if !key.is_empty() && !st.cfg.bar.has_override(key) { tr("Using the default layout") } else { tr("Changes are saved automatically.") };
    if foot.w > 32.0 {
        ui.p.icon(g::CHECK, foot.cut_left(20.0), 13.0, c.good);
        foot.cut_left(6.0);
        ui.text(status, foot, 12.5, 400, c.dim);
    }
}

/// The preset illustrations reflect the actual zones and widget counts,
/// including the user's saved custom arrangement.
fn preset_card(ui: &mut Ui, area: Rect, preset: Preset, active: bool, plan: &Plan) {
    let c = ui.c;
    let (name, a, b) = match preset {
        Preset::Custom => (tr("Custom"), c.accent.mix(rgb(0x3952aa), 0.6), rgb(0x987be5)),
        Preset::Minimal => (tr("Minimal"), rgb(0x226061), rgb(0x7dc5a3)),
        Preset::Productivity => (tr("Productivity"), rgb(0x395697), rgb(0x61b9da)),
        Preset::Mac => ("macOS", rgb(0xaa4e83), rgb(0xf69f68)),
    };
    ui.p.fill(area, 16.0, if active { c.accent.alpha(0.18) } else { c.card });
    if active {
        ui.p.stroke(area, 16.0, 1.6, c.accent);
    }
    let mut inner = area.inset(7.0, 7.0);
    let art = inner.cut_top(50.0);
    ui.p.fill_gradient(art, 10.0, &[(0.0, a), (1.0, b)], true);
    let items = |z| zone_items(plan, z);
    let weight = |i| match i {
        Island::Apps => 35.0,
        Island::Status | Island::Pill => 17.0,
        _ => 7.0,
    };
    let width = |z| items(z).into_iter().map(|i| weight(i) + 3.0).sum::<f32>();
    let occupied = ZONES.into_iter().map(width).sum::<f32>();
    let k = ((art.w - 15.0) / occupied.max(1.0)).min(1.28);
    let start = art.x + 8.0;
    let end = art.right() - 8.0 - width(Zone::Right) * k;
    let center = (art.cx() - width(Zone::Center) * k * 0.5).min(end - width(Zone::Center) * k).max(start + width(Zone::Left) * k);
    for (z, mut x) in ZONES.into_iter().zip([start, center, end]) {
        for i in items(z) {
            let w = weight(i) * k;
            let r = rect(x, art.cy() - 5.0, w, 10.0);
            if !plan.joined(i) {
                let span = (plan.group(i).iter().map(|&j| weight(j) + 3.0).sum::<f32>() - 3.0) * k;
                ui.p.fill(rect(r.x, r.y, span, r.h), 5.0, rgb(0x111425).alpha(0.85));
            }
            if i == Island::Apps {
                for (j, col) in [0x86ccff, 0xffb367, 0x8ee4cc, 0xe19cea].into_iter().enumerate() {
                    ui.p.circle(x + (j as f32 + 1.0) * w / 5.0, art.cy(), (w / 15.0).min(2.7), rgb(col));
                }
            } else if w > 12.0 {
                ui.p.fill(r.center(w * 0.52, 2.0), 1.0, Color::WHITE.alpha(0.75));
            } else {
                ui.p.circle(r.cx(), r.cy(), (w * 0.24).min(1.8), Color::WHITE.alpha(0.85));
            }
            x += (weight(i) + 3.0) * k;
        }
    }
    inner.cut_top(4.0);
    inner.cut_left(6.0);
    if active {
        ui.p.icon(g::CHECK, inner.cut_right(22.0), 13.0, c.accent);
    }
    ui.text(name, inner, 13.0, 600, c.text);
    ui.spot(area, name, 16.0, action(Edit::Preset(preset))).role = Role::Radio(active);
}

fn lanes(area: Rect, p: &Plan) -> [Rect; 3] {
    let available = area.w - 16.0;
    let weights = ZONES.map(|z| (zone_items(p, z).len() as f32 * 39.0 + 22.0).max(125.0));
    let sum: f32 = weights.iter().sum();
    let pad = ((available - sum) / 3.0).max(0.0);
    let mut x = area.x;
    weights.map(|weight| {
        let w = (weight + pad) * (available / sum).min(1.0);
        let lane = rect(x, area.y, w, area.h);
        x += w + 8.0;
        lane
    })
}

fn draw_lane(ui: &mut Ui, p: &Plan, selected: Island, a: Rect, z: Zone) {
    let c = ui.c;
    let marker = ui.st.editor.drag.and_then(|(_, target)| target);
    let selected_target = matches!(marker, Some(Target::Before(to, _)) if to == z);
    let items = zone_items(p, z);
    let label = zone(z);
    ui.p.fill(a, 15.0, if selected_target { c.accent.alpha(0.11) } else { c.well });
    if selected_target {
        ui.p.stroke(a, 15.0, 1.5, c.accent);
    }
    let mut inner = a.inset(10.0, 9.0);
    let title = inner.cut_top(22.0);
    ui.text(label, title.inset(3.0, 0.0), 12.5, 600, c.dim);
    ui.spot(a, label, 15.0, action(Edit::Align(z))).detail = island_name(selected).into();
    if items.is_empty() {
        ui.p.icon(g::ADD, inner, 14.0, c.faint);
        return;
    }
    let slot = (inner.w / items.len() as f32).min(40.0);
    let mut x = match z {
        Zone::Left => inner.x,
        Zone::Center => inner.cx() - items.len() as f32 * slot / 2.0,
        Zone::Right => inner.right() - items.len() as f32 * slot,
    };
    for i in items {
        let target = rect(x, inner.cy() - 21.0, slot, 42.0);
        let group = p.group(i);
        if !p.joined(i) && group.len() > 1 {
            let pill = rect(x - 1.0, inner.cy() - 21.0, slot * group.len() as f32 + 2.0, 42.0);
            ui.p.fill(pill, 14.0, c.accent.alpha(0.14));
            ui.p.stroke(pill, 14.0, 1.0, c.accent.alpha(0.65));
        }
        chip(ui, target, i, selected == i, false);
        if marker == Some(Target::Before(z, Some(i))) {
            ui.p.fill(rect(x - 1.5, inner.cy() - 20.0, 3.0, 40.0), 1.5, c.accent);
        }
        x += slot;
    }
    if marker == Some(Target::Before(z, None)) {
        ui.p.fill(rect(x - 1.5, inner.cy() - 20.0, 3.0, 40.0), 1.5, c.accent);
    }
}

fn chip(ui: &mut Ui, target: Rect, i: Island, active: bool, hidden: bool) {
    let c = ui.c;
    let w = (target.w - 4.0).clamp(10.0, 36.0);
    let face = target.center(w, w.min(36.0));
    let dragging = ui.st.editor.drag.is_some_and(|(moving, _)| moving == i);
    let label = island_name(i);
    ui.p.fill(face, 11.0, if active || dragging { c.accent } else { c.track });
    ui.p.icon(glyph(i), face, (w * 0.48).min(16.0), if active || dragging { c.on_accent } else { c.text });
    let spot = ui.spot(target, label, 12.0, action(Edit::Pick(i)));
    spot.tip = Some(label.into());
    if hidden {
        spot.detail = tr("Show on the bar").into();
    } else {
        spot.role = Role::Radio(active);
    }
}

fn selection(ui: &mut Ui, area: Rect, plan: &Plan, selected: Island) {
    let c = ui.c;
    ui.card(area);
    let mut row = area.inset(14.0, 9.0);
    let mut head = row.cut_top(35.0);
    let groupable = plan.can_join(selected);
    let group = tr("Group with previous");
    let hide = tr("Hide from the bar");
    if can_hide(plan, selected) {
        let w = (ui.p.measure(hide, 13.0, 600).ceil() + 44.0).min(head.w * 0.26);
        ui.button(head.cut_right(w).center(w, 32.0), Some(g::HIDE), hide, Kind::Quiet, action(Edit::Hide));
    }
    if groupable {
        let w = (ui.p.measure(group, 12.5, 600).ceil() + 68.0).min(head.w * 0.53);
        let box_ = head.cut_right(w);
        let mut text = box_.inset(6.0, 0.0);
        text.cut_right(48.0);
        ui.text(group, text, 12.5, 400, c.text);
        ui.toggle(box_, 8.0, 12.0, plan.joined(selected), group, action(Edit::Group));
        if let Some([a, b]) = plan.order.windows(2).find(|pair| pair[1] == selected) {
            if let Some(s) = ui.out.spots.last_mut() {
                s.detail = format!("{} + {}", island_name(*a), island_name(*b));
                s.tip = Some(s.detail.clone());
            }
        }
    }
    ui.p.icon(glyph(selected), head.cut_left(22.0), 15.0, c.accent);
    head.cut_left(8.0);
    let name = island_name(selected);
    let items = zone_items(plan, plan.zone(selected));
    let with_arrows = items.len() > 1 && head.w >= 122.0;
    let w = (ui.p.measure(name, 14.0, 600).ceil() + 8.0).min((head.w - if with_arrows { 66.0 } else { 0.0 }).max(1.0));
    ui.text(name, head.cut_left(w), 14.0, 600, c.text);
    if with_arrows {
        for (dir, icon, boundary) in [(false, g::LEFT, items.first()), (true, g::RIGHT, items.last())] {
            let button = head.cut_left(32.0).center(30.0, 30.0);
            if boundary != Some(&selected) {
                let label = if dir { tr("Right") } else { tr("Left") };
                ui.icon_button(button, icon, label, action(Edit::Nudge(dir))).detail = name.into();
            } else {
                ui.p.icon(icon, button, 15.0, c.faint);
            }
        }
    }
    row.cut_top(6.0);
    let mut controls = if area.w < 650.0 { vec![row.cut_top(36.0), row.cut_bottom(36.0)] } else { row.columns(2, 26.0) };
    let mut segments = |mut r: Rect, name: &str, settings: &[(String, bool, Act)]| {
        let w = (ui.p.measure(name, 12.5, 400).ceil() + 16.0).min(r.w * 0.3);
        ui.text(name, r.cut_left(w), 12.5, 400, c.dim);
        let from = ui.out.spots.len();
        ui.segments(r.center(r.w, 34.0), settings);
        for s in &mut ui.out.spots[from..] {
            s.detail = name.into();
        }
    };
    let widths = [(Width::Small, tr("Small")), (Width::Normal, tr("Normal")), (Width::Large, tr("Large"))];
    segments(controls.remove(0), tr("Position"), &ZONES.map(|z| (zone(z).into(), plan.zone(selected) == z, action(Edit::Align(z)))));
    segments(controls.remove(0), tr("Size"), &widths.map(|(w, name)| (name.into(), plan.width(selected) == w, action(Edit::Width(w)))));
}

fn shelf(ui: &mut Ui, area: Rect, plan: &Plan) {
    let c = ui.c;
    let emphasis = matches!(ui.st.editor.drag, Some((_, Some(Target::Hidden))));
    ui.p.fill(area, 14.0, if emphasis { c.accent.alpha(0.11) } else { c.well });
    if ui.st.editor.drag.is_some() {
        ui.spot(area, tr("Hide from the bar"), 14.0, action(Edit::Shelf));
        if emphasis {
            ui.p.stroke(area, 14.0, 1.5, c.accent);
        }
    }
    let hidden = Island::ALL.iter().copied().filter(|i| *i != Island::Github && !plan.order.contains(i)).collect::<Vec<_>>();
    let mut line = area.inset(14.0, 5.0);
    let title = tr("Hidden");
    let w = ui.p.measure(title, 12.5, 600).ceil() + 18.0;
    ui.text(title, line.cut_left(w), 12.5, 600, c.dim);
    if !hidden.is_empty() {
        let step = (line.w / hidden.len() as f32).min(40.0);
        for i in hidden {
            chip(ui, line.cut_left(step), i, false, true);
        }
        if ui.p.measure(tr("Show on the bar"), 12.0, 400) + 28.0 <= line.w {
            ui.right(tr("Show on the bar"), line, 12.0, 400, c.dim);
        }
    }
}

fn options(ui: &mut Ui, mut area: Rect, plan: &Plan) {
    let c = ui.c;
    let mut cards = if area.w < 650.0 {
        let mut cards = vec![area.cut_top(56.0)];
        cards.extend(area.cut_bottom(56.0).columns(2, 10.0));
        cards
    } else {
        area.columns(3, 10.0)
    };
    let first = cards.remove(0);
    ui.card(first);
    let mut a = first.inset(12.0, 0.0);
    let plus = a.cut_right(32.0).center(32.0, 32.0);
    let value = a.cut_right(52.0);
    let minus = a.cut_right(32.0).center(32.0, 32.0);
    let label = tr("Spacing");
    ui.text(label, a, 13.0, 400, c.text);
    ui.center(&format!("{} px", plan.gap), value, 12.5, 600, c.text);
    for (r, icon, n, enabled) in [(minus, '\u{E738}', -1, plan.gap > 0), (plus, g::ADD, 1, plan.gap < 20)] {
        ui.p.fill(r, 11.0, c.track);
        if enabled {
            ui.icon_button(r, icon, &format!("{label} {n:+}"), action(Edit::Gap(n)));
        } else {
            ui.p.icon(icon, r, 14.0, c.faint);
        }
    }
    let toggles =
        [(tr("Auto-collapse"), plan.collapse, Edit::Collapse, tr("Shrink widgets when space runs out.")), (tr("Lock layout"), plan.locked, Edit::Lock, tr("Prevent accidental dragging on the bar."))];
    for (r, (label, on, edit, detail)) in cards.into_iter().zip(toggles) {
        ui.card(r);
        let mut text = r.inset(14.0, 0.0);
        text.cut_right(48.0);
        ui.text(label, text, 13.0, 400, c.text);
        ui.toggle(r, 14.0, 16.0, on, label, action(edit));
        if let Some(s) = ui.out.spots.last_mut() {
            s.tip = Some(detail.into());
            s.detail = detail.into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_bar_core::config::Bar;

    #[test]
    fn a_fully_loaded_lane_and_two_empty_lanes_fit() {
        let mut p = Bar::default().plan("");
        for &i in Island::ALL {
            p.place(i, Zone::Center, usize::MAX);
        }
        for width in [512.0, 600.0, 836.0] {
            let area = rect(0.0, 0.0, width, 92.0);
            let [left, center, right] = lanes(area, &p);
            assert!(left.w > 60.0 && right.w > 60.0);
            assert!(left.right() < center.x && center.right() < right.x);
            assert!((right.right() - area.right()).abs() < 0.01);
            assert!((center.w - 20.0) / p.order.len() as f32 > 16.0);
        }
    }
}
