//! A fixed-width summary and a scrollable card for wireless peripherals.
use crate::batteries::{Device, Kind as DeviceKind, Status};
use crate::state::Act;
use crate::ui::{g, Ctx, Kind, Ui};
use desktop_bar_core::color::{Color, Palette};
use desktop_bar_core::i18n::tr;
use desktop_bar_core::{rect, Rect};

const ROW: f32 = 74.0;

fn tint(c: Palette, d: &Device) -> Color {
    match (d.status, d.percent) {
        (Status::Charging, _) => c.good,
        (Status::Current, Some(0..=20)) => c.bad,
        (Status::Current, Some(21..=35)) => c.warn,
        (Status::Current, _) => c.accent,
        _ => c.faint,
    }
}

pub fn badge(ui: &mut Ui, r: Rect) {
    let c = ui.c;
    let lowest = ui.st.batteries.lowest();
    let (label, glyph, color) = if let Some((d, p)) = lowest {
        let i = (p as usize + 5) / 10;
        let glyph = if d.status == Status::Charging { g::CHARGING[i] } else { g::BATTERY[i] };
        (format!("{p}%"), glyph, tint(c, d))
    } else {
        ("—".into(), g::BLUETOOTH, c.dim)
    };
    let width = ui.p.measure(&label, 13.0, 600).ceil() + 3.0;
    if r.w < 68.0 {
        ui.p.icon(glyph, r, 19.0, color);
        return;
    }
    let mut line = r.center(width + 29.0, r.h);
    ui.p.icon(glyph, line.cut_left(23.0), 20.0, color);
    line.cut_left(6.0);
    ui.text(&label, line, 13.0, 600, if lowest.is_some() { c.text } else { c.dim });
}

pub fn size(ctx: Ctx) -> (f32, f32) {
    (382.0f32.min(ctx.w - 24.0), 414.0f32.min(ctx.h - 90.0))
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
    head.cut_left(3.0);
    ui.text(tr("Device batteries"), head, 17.0, 600, c.text);
    a.cut_top(8.0);
    ui.button(a.cut_bottom(36.0), Some(g::BLUETOOTH), tr("Bluetooth and devices"), Kind::Normal, Act::Url("ms-settings:bluetooth".into()));
    a.cut_bottom(10.0);
    if devices.items.is_empty() {
        if devices.busy() {
            ui.empty(a, g::BATTERY[5], tr("Working…"), "");
        } else {
            ui.empty(a, g::BLUETOOTH, tr("No wireless devices"), tr("Connect a device or open BatteryHub."));
        }
    } else {
        ui.out.body = Some((a, devices.items.len() as f32 * ROW));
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
    let c = ui.c;
    for d in &ui.st.batteries.items {
        let card = a.cut_top(ROW).inset(0.0, 3.0);
        if !ui.p.sees(card) {
            continue;
        }
        let color = tint(c, d);
        let glyph = match d.kind {
            DeviceKind::Mouse => '\u{E962}',
            DeviceKind::Keyboard => g::KEYBOARD,
            DeviceKind::Headset => g::HEADPHONES,
            DeviceKind::Gamepad => '\u{E7FC}',
            DeviceKind::Phone => '\u{E8EA}',
            DeviceKind::Other => g::BLUETOOTH,
        };
        let label = d.percent.map_or_else(|| if d.level.is_empty() { "—".into() } else { d.level.clone() }, |p| format!("{p}%"));
        let sub = subline(d);
        ui.card(card);
        let mut r = card.inset(13.0, 9.0);
        let icon = r.cut_left(36.0).center(36.0, 36.0);
        ui.p.fill(icon, 13.0, color.alpha(0.14));
        ui.p.icon(glyph, icon, 18.0, color.mix(c.text, 0.20));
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
        ui.text(&sub, r.cut_top(18.0), 12.0, 400, c.dim);
        let bar = r.cut_bottom(5.0);
        ui.p.fill(bar, 2.5, c.track);
        if let Some(p) = d.percent.filter(|p| *p > 0) {
            ui.p.fill(rect(bar.x, bar.y, (bar.w * p as f32 / 100.0).max(5.0), bar.h), 2.5, color);
        }
    }
}
