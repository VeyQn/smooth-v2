//! Selected battery levels on the strip and a scrollable device picker.
use crate::batteries::{Device, Kind as DeviceKind, Status};
use crate::state::{Act, State};
use crate::ui::{g, Ctx, Kind, Role, Ui};
use desktop_bar_core::color::{Color, Palette};
use desktop_bar_core::config::BatteryDisplay;
use desktop_bar_core::i18n::tr;
use desktop_bar_core::{rect, Rect};
use std::rc::Rc;

const ROW: f32 = 74.0;
const PICKER: f32 = 44.0;

fn tint(c: Palette, d: &Device) -> Color {
    match (d.status, d.percent) {
        (Status::Charging, _) => c.good,
        (Status::Current, Some(0..=20)) => c.bad,
        (Status::Current, Some(21..=35)) => c.warn,
        (Status::Current, _) => c.accent,
        _ => c.faint,
    }
}

fn glyph(kind: DeviceKind) -> char {
    match kind {
        DeviceKind::Mouse => '\u{E962}',
        DeviceKind::Keyboard => g::KEYBOARD,
        DeviceKind::Headset => g::HEADPHONES,
        DeviceKind::Speaker => g::SPEAKER,
        DeviceKind::Gamepad => '\u{E7FC}',
        DeviceKind::Phone => '\u{E8EA}',
        DeviceKind::Other => g::BLUETOOTH,
    }
}

fn slots(st: &State) -> usize {
    st.batteries.count(&st.cfg.batteries).max(1)
}

fn slot_width(count: usize, compact: bool) -> f32 {
    let n = count as f32;
    if compact {
        12.0 + n * 28.0
    } else {
        14.0 + n * 46.0
    }
}

pub fn width(st: &State, compact: bool) -> f32 {
    slot_width(slots(st), compact)
}

/// A panel keeps its original hit area until dismissal. While its choices
/// change, use a bounded preview in that space instead of overlapping icons.
fn preview(width: f32, count: usize) -> (usize, f32) {
    let room = (width - 10.0).max(0.0);
    let cells = count.min((room / 24.0).floor() as usize).max(1);
    (cells, (room / cells as f32).min(46.0))
}

pub fn detail(st: &State) -> String {
    st.batteries
        .row(&st.cfg.batteries)
        .map(|(_, d)| {
            let name = d.map_or(tr("Not connected"), |device| device.name.as_str());
            let level = d.and_then(Device::current).map_or_else(|| "—".into(), |n| format!("{n}%"));
            format!("{level}   {name}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn meter(ui: &Ui, r: Rect, level: Option<u8>, color: Color) {
    ui.p.fill(r, r.h * 0.5, ui.c.track);
    if let Some(p) = level.filter(|&v| v > 0) {
        let w = (r.w * p as f32 / 100.0).clamp(r.h.min(r.w), r.w);
        ui.p.fill(rect(r.x, r.y, w, r.h), r.h * 0.5, color);
    }
}

pub fn badge(ui: &mut Ui, r: Rect) {
    let st = ui.st;
    let c = ui.c;
    let n = st.batteries.count(&st.cfg.batteries);
    if r.w < 34.0 {
        ui.p.icon(g::BLUETOOTH, r, 14.0, c.dim);
        return;
    }
    if n == 0 {
        let mut empty = r.center(r.w.min(34.0), r.h);
        ui.p.icon(g::BLUETOOTH, empty.cut_left(17.0), 15.0, c.dim);
        ui.center("—", empty, 12.0, 600, c.dim);
        return;
    }
    let (cells, cell) = preview(r.w, n);
    let mut line = r.center(cell * cells as f32, r.h);
    let visible = if cells < n && cells > 1 { cells - 1 } else { cells };
    for (_, device) in st.batteries.row(&st.cfg.batteries).take(visible) {
        let item = line.cut_left(cell);
        let icon = glyph(device.map_or(DeviceKind::Other, |d| d.kind));
        let level = device.and_then(Device::current);
        let color = match level {
            None => c.faint,
            Some(_) if device.is_some_and(|d| d.status == Status::Charging) => c.good,
            Some(0..=20) => c.bad,
            Some(21..=35) => c.warn,
            _ => c.good,
        };
        let label = level.map_or_else(|| "—".into(), |p| p.to_string());
        let fg = if level.is_some() { c.text } else { c.dim };
        if cell >= 42.0 {
            let mut unit = item.center(42.0, 22.0);
            ui.p.icon(icon, unit.cut_left(17.0), 14.0, if level.is_some() { color.mix(c.text, 0.24) } else { c.dim });
            unit.cut_left(3.0);
            ui.center(&label, unit.cut_top(16.0), 12.0, 600, fg);
            meter(ui, unit.center(20.0, 3.0), level, color);
        } else {
            // Compact groups keep every selected icon and number.
            let mut column = item.center(cell.min(25.0), (r.h - 6.0).min(32.0));
            let h = column.h;
            ui.p.icon(icon, column.cut_top(h * 0.42), 11.0f32.min(h * 0.40), color);
            let track = column.cut_bottom(2.0);
            ui.center(&label, column, 10.5, 600, fg);
            meter(ui, track.center(17.0, 2.0), level, color);
        }
    }
    if visible < cells {
        ui.center(&format!("+{}", n - visible), line, 11.0, 600, c.dim);
    }
}

fn rows(st: &State) -> usize {
    st.batteries.items.len() + st.batteries.row(&st.cfg.batteries).filter(|(_, d)| d.is_none()).count()
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let height = 118.0 + PICKER + rows(st).clamp(2, BatteryDisplay::MAX) as f32 * ROW;
    (382.0f32.min(ctx.w - 24.0), height.min(ctx.h - 90.0))
}

pub fn draw(ui: &mut Ui) {
    let (devices, c) = (&ui.st.batteries, ui.c);
    let mut a = ui.p.area().inset(16.0, 16.0);
    let mut head = a.cut_top(32.0);
    if devices.busy() {
        ui.p.icon(g::REFRESH, head.cut_right(32.0), 15.0, c.faint);
    } else {
        ui.icon_button(head.cut_right(32.0), g::REFRESH, tr("Refresh"), Act::RefreshBatteries).tip = Some(tr("Refresh").into());
    }
    let settings = Act::Url("ms-settings:bluetooth".into());
    let label = tr("Bluetooth and devices");
    if a.h < PICKER + ROW + 54.0 {
        ui.icon_button(head.cut_right(32.0), g::BLUETOOTH, label, settings).tip = Some(label.into());
    } else {
        ui.button(a.cut_bottom(36.0), Some(g::BLUETOOTH), label, Kind::Normal, settings);
        a.cut_bottom(10.0);
    }
    head.cut_left(3.0);
    ui.text(tr("Device batteries"), head, 17.0, 600, c.text);
    a.cut_top(8.0);
    // Keep the count and Automatic button within reach while scrolling.
    picker(ui, a.cut_top(PICKER).inset(2.0, 6.0));
    let n = rows(ui.st);
    if n == 0 {
        let (icon, title, sub) = if devices.busy() { (g::BATTERY[5], tr("Working…"), "") } else { (g::BLUETOOTH, tr("No wireless devices"), tr("Connect a device or open BatteryHub.")) };
        if a.h >= 78.0 {
            ui.empty(a, icon, title, sub);
        } else {
            ui.center(title, a, 13.0, 600, c.dim);
        }
    } else {
        ui.out.body = Some((a, n as f32 * ROW));
    }
}

fn picker(ui: &mut Ui, mut r: Rect) {
    let prefs = &ui.st.cfg.batteries;
    let c = ui.c;
    let max = BatteryDisplay::MAX;
    if let Some(pins) = &prefs.pins {
        let auto = tr("Automatic");
        let width = (ui.p.measure(auto, 13.0, 600) + 26.0).min(r.w * 0.52);
        ui.button(r.cut_right(width), None, auto, Kind::Normal, Act::Set(Rc::new(|cfg| cfg.batteries.pins = None)));
        r.cut_right(6.0);
        ui.text(&format!("{}  ·  {} / {max}", tr("On the bar"), pins.len()), r, 12.5, 600, c.dim);
    } else {
        let w = (r.w * 0.58 / max as f32).clamp(22.0, 35.0);
        let mut options = r.cut_right(w * max as f32);
        ui.p.fill(options, 13.0, c.card);
        for n in 1..=max as u8 {
            let q = options.cut_left(w).inset(2.0, 2.0);
            let chosen = prefs.count == n;
            if chosen {
                ui.p.fill(q, 10.0, c.accent);
            }
            ui.center(&n.to_string(), q, 12.5, 600, if chosen { c.on_accent } else { c.dim });
            let label = format!("{} · {n}", tr("Show lowest"));
            ui.spot(q, &label, 10.0, Act::Set(Rc::new(move |cfg| cfg.batteries.count = n))).role = Role::Radio(chosen);
        }
        r.cut_right(6.0);
        ui.text(tr("Show lowest"), r, 12.5, 600, c.dim);
    }
}

fn subline(d: &Device) -> String {
    let state = match d.status {
        Status::LastKnown => tr("Last known"),
        Status::Disconnected => tr("Not connected"),
        Status::Unknown => tr("Not available"),
        Status::Charging => tr("Charging"),
        Status::Current => "",
    };
    let info = if !d.detail.is_empty() { d.detail.as_str() } else { d.via.as_str() };
    match (state, info) {
        ("", "") => tr("Connected").into(),
        ("", s) | (s, "") => s.into(),
        _ => format!("{state}  ·  {info}"),
    }
}

pub fn body(ui: &mut Ui) {
    let mut a = ui.p.area();
    let st = ui.st;
    let c = ui.c;
    let selected: Vec<_> = st.batteries.row(&st.cfg.batteries).collect();
    // The device may be switched off or out of range after pinning.
    // Keep a remove action even when its name is no longer in memory.
    for (slot, &(id, d)) in selected.iter().enumerate() {
        if d.is_none() {
            let card = a.cut_top(ROW).inset(0.0, 3.0);
            if ui.p.sees(card) {
                let name = format!("{}  ·  {}", tr("Not connected"), slot + 1);
                ui.card(card);
                let mut r = card.inset(13.0, 9.0);
                ui.p.icon(g::BLUETOOTH, r.cut_left(36.0), 18.0, c.dim);
                r.cut_left(12.0);
                ui.p.icon(g::CLOSE, r.cut_right(30.0), 14.0, c.dim);
                ui.text(&name, r, 13.5, 600, c.dim);
                choose(ui, card, id, &name, true);
            }
        }
    }
    for d in &st.batteries.items {
        let card = a.cut_top(ROW).inset(0.0, 3.0);
        if !ui.p.sees(card) {
            continue;
        }
        let id = d.key();
        let picked = selected.iter().any(|&(key, _)| key == id);
        let available = picked || selected.len() < BatteryDisplay::MAX;
        let color = tint(c, d);
        let label = d.percent.map_or_else(|| if d.level.is_empty() { "—".into() } else { d.level.clone() }, |p| format!("{p}%"));
        ui.card(card);
        let mut r = card.inset(13.0, 9.0);
        let icon = r.cut_left(36.0).center(36.0, 36.0);
        ui.p.fill(icon, 13.0, color.alpha(0.14));
        ui.p.icon(glyph(d.kind), icon, 18.0, color.mix(c.text, 0.20));
        let mark = r.cut_right(28.0).center(26.0, 26.0);
        ui.p.fill(mark, 13.0, if picked { c.accent.alpha(0.18) } else { c.track });
        ui.p.icon(
            if picked { g::CHECK } else { g::ADD },
            mark,
            13.0,
            if picked {
                c.accent
            } else if available {
                c.dim
            } else {
                c.faint
            },
        );
        r.cut_right(12.0);
        r.cut_left(12.0);
        let mut title = r.cut_top(20.0);
        let w = (ui.p.measure(&label, 13.0, 600).ceil() + 5.0).min(title.w * 0.38);
        let mark = title.cut_right(w);
        ui.right(&label, mark, 13.0, 600, if d.live() { color.mix(c.text, 0.28) } else { c.dim });
        if d.status == Status::Charging {
            ui.p.icon(g::BOLT, title.cut_right(18.0), 12.0, color);
        }
        title.cut_right(5.0);
        ui.text(&d.name, title, 13.5, 600, if d.live() { c.text } else { c.dim });
        ui.text(&subline(d), r.cut_top(18.0), 12.0, 400, c.dim);
        meter(ui, r.cut_bottom(5.0), d.percent, color);
        if available {
            choose(ui, card, id, &d.name, picked);
        }
    }
}

fn choose(ui: &mut Ui, r: Rect, key: i64, name: &str, selected: bool) {
    let target = ui.spot(r, name, 16.0, Act::ChooseBattery(key));
    target.role = Role::Toggle(selected);
    target.tip = Some(if selected { tr("Unpin from the bar") } else { tr("Pin to the bar") }.into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_button_never_overlaps_or_clips_new_levels() {
        for compact in [false, true] {
            for opened in 1..=BatteryDisplay::MAX {
                for now in 1..=BatteryDisplay::MAX {
                    for delta in [-1.0, 0.0, 1.0] {
                        let width = slot_width(opened, compact) + delta;
                        let (cells, cell) = preview(width, now);
                        assert!((1..=now).contains(&cells));
                        assert!(cell >= 24.0 && cell * cells as f32 <= width);
                        if now <= opened {
                            assert_eq!(cells, now);
                        }
                    }
                }
            }
        }
    }
}
