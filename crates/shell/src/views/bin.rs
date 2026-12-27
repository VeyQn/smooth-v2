//! Recycle Bin button and recent items, using the same file badges as Downloads.
use crate::bin::Action;
use crate::state::{Act, State};
use crate::ui::{bytes, g, Ctx, Kind, Ui};
use desktop_bar_compose::Painter;
use desktop_bar_core::color::{rgb, Color, Palette};
use desktop_bar_core::date::{minutes, Date};
use desktop_bar_core::i18n::{month, tr};
use desktop_bar_core::{rect, Rect};
use desktop_bar_platform::{downloads::Entry, util::to_local};

const UNDO: char = '\u{E7A7}';
const ROW: f32 = 58.0;

pub fn circle(ui: &mut Ui, r: Rect) {
    basket(ui.p, r, ui.c, ui.st.bin.summary.count > 0);
    lid(ui.p, r, ui.c, ui.st.bin.summary.count > 0);
}

// Paint the two parts separately so the lid can pivot independently on a drag.
pub fn basket(p: &Painter, r: Rect, c: Palette, full: bool) {
    let (x, y) = r.center_point();
    let (light, shade) = if c.dark { (rgb(0xf8faff), rgb(0x99a4b6)) } else { (rgb(0x66748b), rgb(0x1d2637)) };
    let tint = if full { c.accent } else { shade };
    let top = light.mix(tint, if full { 0.42 } else { 0.04 });
    let foot = shade.mix(tint, if full { 0.74 } else { 0.0 });
    // Shoulders, gently tapered walls and a rounded foot.
    p.polygon(
        &[
            (x - 8.25, y - 4.0),
            (x + 8.25, y - 4.0),
            (x + 7.1, y + 7.5),
            (x + 6.85, y + 8.55),
            (x + 6.25, y + 9.4),
            (x + 5.35, y + 9.9),
            (x + 4.35, y + 10.1),
            (x - 4.35, y + 10.1),
            (x - 5.35, y + 9.9),
            (x - 6.25, y + 9.4),
            (x - 6.85, y + 8.55),
            (x - 7.1, y + 7.5),
        ],
        top,
        foot,
    );
    for i in [-1.0, 0.0, 1.0] {
        let groove = |dy| [(x + i * 3.9, y - 0.9 + dy), (x + i * 3.35, y + 6.3 + dy)];
        p.polyline(&groove(0.55), 1.8, Color::WHITE.alpha(0.32));
        p.polyline(&groove(0.0), 1.85, c.solid.alpha(0.82));
    }
    if full {
        // Two paper corners peeking out from under the tilted lid.
        p.polygon(&[(x - 7.0, y - 4.0), (x - 6.5, y - 8.5), (x + 0.5, y - 6.6), (x + 1.3, y - 4.0)], rgb(0xffdc8c), rgb(0xff9c50));
        p.polygon(&[(x - 4.7, y - 4.0), (x - 1.0, y - 7.1), (x + 5.0, y - 5.7), (x + 6.0, y - 4.0)], Color::WHITE, rgb(0xcdddfc));
    }
}

pub fn lid(p: &Painter, r: Rect, c: Palette, full: bool) {
    let (x, y) = r.center_point();
    let a = if full { 0.16_f32 } else { 0.0 };
    let (s, cos) = a.sin_cos();
    let point = |dx: f32, dy: f32| (x + dx * cos - dy * s, y - 6.65 + dx * s + dy * cos - if full { 2.15 } else { 0.0 });
    let steel = if c.dark { rgb(0xeff4ff) } else { rgb(0x374359) };
    p.polyline(&[point(-3.8, 0.0), point(-3.25, -2.4), point(-2.6, -2.95), point(2.6, -2.95), point(3.25, -2.4), point(3.8, 0.0)], 1.95, steel);
    p.polyline(&[point(-8.8, 0.0), point(8.8, 0.0)], 2.75, steel);
    p.polyline(&[point(-8.65, -0.65), point(8.65, -0.65)], 0.85, Color::WHITE.alpha(if c.dark { 0.88 } else { 0.28 }));
}

/// A small folded page represents the files without extracting private names or previews.
pub fn paper(p: &Painter, r: Rect) {
    let (x, y) = r.center_point();
    p.polygon(&[(x - 11.0, y - 8.25), (x - 2.0, y - 10.7), (x + 4.5, y + 6.4), (x - 6.3, y + 9.0)], rgb(0x98d8ff), rgb(0x508ae8));
    p.polygon(
        &[
            (x - 5.5, y - 10.0),
            (x + 3.5, y - 10.0),
            (x + 9.0, y - 4.5),
            (x + 9.0, y + 8.5),
            (x + 8.4, y + 9.75),
            (x + 7.5, y + 10.0),
            (x - 5.5, y + 10.0),
            (x - 6.75, y + 9.5),
            (x - 7.0, y + 8.5),
            (x - 7.0, y - 8.5),
            (x - 6.5, y - 9.6),
        ],
        Color::WHITE,
        rgb(0xe0ecff),
    );
    p.polygon(&[(x + 3.5, y - 10.0), (x + 9.0, y - 4.5), (x + 3.5, y - 4.5)], rgb(0xb5d1fb), rgb(0x7fabe7));
    for (dy, w) in [(0.0, 10.0), (3.4, 7.0)] {
        p.fill(rect(x - 4.0, y + dy, w, 1.5), 0.75, rgb(0x6391d2));
    }
}

pub fn hint(p: &Painter, r: Rect, c: Palette, active: bool) {
    use desktop_bar_compose::{Align, TextStyle};
    let base = c.solid.alpha(1.0);
    let tone = base.mix(c.accent, if active { 0.25 } else { 0.05 });
    p.fill_gradient(r, 18.0, &[(0.0, tone), (1.0, base.mix(c.accent, if active { 0.14 } else { 0.015 }))], false);
    p.stroke(r, 18.0, if active { 1.8 } else { 1.0 }, if active { c.accent } else { c.accent.mix(c.solid, 0.53) });
    let mut inner = r.inset(10.0, 0.0);
    inner.cut_left(33.0);
    let mark = inner.cut_right(19.0);
    if active {
        p.circle(mark.cx(), mark.cy(), 9.0, c.accent);
        p.icon(g::CHECK, mark, 10.5, c.on_accent);
    } else {
        p.circle(mark.cx(), mark.cy(), 3.0, c.accent);
    }
    let label = if active { tr("Drop to recycle") } else { tr("Recycle Bin") };
    p.text(label, inner, TextStyle { size: 12.5, weight: 600, align: Align::Left, color: c.text, wrap: false });
}

pub fn size(ctx: Ctx) -> (f32, f32) {
    (396.0f32.min(ctx.w - 24.0), 500.0f32.min(ctx.h - 90.0))
}

pub fn draw(ui: &mut Ui) {
    let (bin, c) = (&ui.st.bin, ui.c);
    let mut a = ui.p.area().inset(16.0, 16.0);
    let mut head = a.cut_top(30.0);
    head.cut_left(4.0);
    if !bin.busy {
        ui.icon_button(head.cut_right(30.0), g::REFRESH, tr("Refresh"), Act::Bin(Action::Refresh)).tip = Some(tr("Refresh").into());
    }
    let title = tr("Recycle Bin");
    let width = ui.p.measure(title, 17.0, 600).ceil() + 4.0;
    ui.text(title, head.cut_left(width.min(head.w)), 17.0, 600, c.text);
    if bin.summary.count > 0 {
        let s = bin.summary.count.to_string();
        let w = ui.p.measure(&s, 11.5, 600).ceil() + 15.0;
        if head.w >= w + 10.0 {
            head.cut_left(6.0);
            let chip = head.cut_left(w).center(w, 21.0);
            ui.p.fill(chip, 10.5, c.accent.alpha(0.15));
            ui.center(&s, chip, 11.5, 600, c.accent.mix(c.text, 0.32));
        }
    }
    a.cut_top(8.0);
    let mut buttons = a.cut_bottom(36.0);
    a.cut_bottom(10.0);
    if bin.busy {
        ui.empty(a, g::DELETE, tr("Working…"), "");
        return;
    }
    if bin.summary.count > 0 && bin.items.is_some() {
        let empty = buttons.cut_right((buttons.w - 8.0) / 2.0);
        buttons.cut_right(8.0);
        ui.p.fill(empty, 14.0, c.bad.alpha(0.12));
        let label = tr("Empty bin…");
        ui.center(label, empty.inset(5.0, 0.0), 13.0, 600, c.bad.mix(c.text, 0.18));
        ui.spot(empty, label, 14.0, Act::Bin(Action::Empty));
    }
    ui.button(buttons, Some(g::FOLDER), tr("Open"), Kind::Normal, Act::Bin(Action::Open));
    if bin.failed {
        ui.empty(a, g::DELETE, tr("That did not work"), "");
    } else if let Some(items) = &bin.items {
        if items.is_empty() {
            ui.empty(a, g::DELETE, if bin.summary.count == 0 { tr("Nothing here yet") } else { tr("That did not work") }, "");
        } else {
            let mut heading = a.cut_top(32.0).inset(5.0, 0.0);
            ui.right(&bytes(bin.summary.bytes), heading.cut_right(100.0), 12.0, 500, c.dim);
            ui.text(tr("Recently deleted"), heading, 12.0, 600, c.dim);
            ui.out.body = Some((a, items.len() as f32 * ROW));
        }
    } else {
        ui.empty(a, g::DELETE, tr("Working…"), "");
    }
}

fn stamp(st: &State, at: i64) -> String {
    let t = to_local(at);
    let d = Date::of(t);
    let day = match st.today().days() - d.days() {
        0 => tr("Today").into(),
        1 => tr("Yesterday").into(),
        _ => format!("{} {} {}", d.d, month(d.m), d.y),
    };
    format!("{day}  ·  {}", st.clock(minutes(t)))
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let Some(items) = st.bin.items.as_ref() else { return };
    let mut a = ui.p.area();
    for (index, file) in items.iter().enumerate() {
        let mut row = a.cut_top(ROW).inset(0.0, 1.5);
        let icon = row.cut_left(52.0);
        let restore = row.cut_right(42.0).center(32.0, 32.0);
        let time = stamp(st, file.deleted());
        if ui.p.sees(row) {
            let entry = Entry { name: file.name.clone(), path: String::new(), size: 0, modified: 0, folder: file.folder };
            super::downloads::tile(ui, &entry, icon);
            let name = super::downloads::fit_name(ui, &file.name, row.w);
            ui.text(&name, rect(row.x, row.cy() - 19.0, row.w, 20.0), 13.5, 600, c.text);
            ui.text(&time, rect(row.x, row.cy() + 2.0, row.w, 17.0), 12.0, 400, c.dim);
            ui.p.icon(UNDO, restore, 16.0, c.accent.mix(c.text, 0.25));
        }
        let s = ui.spot(restore, tr("Restore"), 16.0, Act::Bin(Action::Restore(st.bin.generation, index)));
        s.detail = format!("{}  ·  {}  ·  {time}", file.name, file.from);
        s.tip = Some(format!("{}  ·  {}", tr("Restore"), file.from));
    }
}
