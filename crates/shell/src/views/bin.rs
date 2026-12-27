//! Recycle Bin button and recent items, using the same file badges as Downloads.
use crate::bin::Action;
use crate::state::{Act, State};
use crate::ui::{bytes, g, Ctx, Kind, Ui};
use desktop_bar_core::date::{minutes, Date};
use desktop_bar_core::i18n::{month, tr};
use desktop_bar_core::{rect, Rect};
use desktop_bar_platform::{downloads::Entry, util::to_local};

const UNDO: char = '\u{E7A7}';
const ROW: f32 = 58.0;

pub fn circle(ui: &mut Ui, r: Rect) {
    let p = &ui.p;
    let (x, y) = r.center_point();
    let c = ui.c;
    let accent = c.accent.mix(c.text, 0.16);
    let full = ui.st.bin.summary.count > 0;
    let dy = if full { -1.0 } else { 0.0 };
    if full {
        p.fill_gradient(rect(x - 5.5, y - 2.0, 11.0, 11.0), 2.0, &[(0.0, accent), (1.0, c.accent)], false);
    }
    p.polyline(&[(x - 7.5, y - 3.0), (x - 6.5, y + 8.0), (x - 6.0, y + 9.5), (x - 4.5, y + 10.0), (x + 4.5, y + 10.0), (x + 6.0, y + 9.5), (x + 6.5, y + 8.0), (x + 7.5, y - 3.0)], 2.0, c.text);
    for offset in [-2.0, 2.0] {
        p.fill(rect(x + offset - 0.8, y, 1.6, 6.5), 0.8, if full { c.on_accent } else { accent });
    }
    p.fill(rect(x - 10.0, y - 7.0 + dy, 20.0, 2.0), 1.0, c.text);
    p.fill(rect(x - 4.0, y - 10.0 + dy, 8.0, 2.0), 1.0, accent);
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
