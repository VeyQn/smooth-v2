//! Recent local downloads. File badges are drawn from names alone, so
//! showing the menu never runs a shell thumbnail or shortcut handler.
use crate::downloads::opens_directly;
use crate::state::{Act, Field, State};
use crate::ui::{bytes, g, Ctx, Kind, Ui};
use desktop_bar_core::color::{rgb, Color};
use desktop_bar_core::date::{minutes, Date};
use desktop_bar_core::i18n::{month, tr};
use desktop_bar_core::{rect, Rect};
use desktop_bar_platform::{downloads::Entry, util::to_local};

const DOWNLOAD: char = '\u{E896}';
const ROW: f32 = 56.0;
const GROUP: f32 = 28.0;

pub fn circle(ui: &mut Ui, r: Rect) {
    let (x, y) = r.center_point();
    let p = &ui.p;
    let ink = ui.c.text;
    let hue = ui.c.accent.mix(ink, 0.16);
    p.polyline(&[(x, y - 10.0), (x, y + 2.75)], 2.6, ink);
    p.polyline(&[(x - 5.0, y - 1.75), (x, y + 3.25), (x + 5.0, y - 1.75)], 2.6, ink);
    p.polyline(&[(x - 9.0, y + 3.0), (x - 9.0, y + 7.0), (x - 8.5, y + 8.5), (x - 7.0, y + 9.0), (x + 7.0, y + 9.0), (x + 8.5, y + 8.5), (x + 9.0, y + 7.0), (x + 9.0, y + 3.0)], 2.3, hue);
}

pub fn size(ctx: Ctx) -> (f32, f32) {
    (396.0f32.min(ctx.w - 24.0), 554.0f32.min(ctx.h - 90.0))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Today,
    Yesterday,
    Earlier,
}

fn group(today: Date, time: i64) -> Group {
    match today.days() - Date::of(time).days() {
        ..=0 => Group::Today,
        1 => Group::Yesterday,
        _ => Group::Earlier,
    }
}

fn rows(st: &State, mut draw: impl FnMut(&Entry, i64, Group, bool)) -> f32 {
    let mut previous = None;
    let mut height = 0.0;
    let today = st.today();
    for file in st.downloads.files() {
        let local = to_local(file.modified);
        let day = group(today, local);
        let heading = previous != Some(day);
        draw(file, local, day, heading);
        height += ROW + if heading { GROUP } else { 0.0 };
        previous = Some(day);
    }
    height
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(16.0, 16.0);
    let mut head = a.cut_top(30.0);
    ui.icon_button(head.cut_right(30.0), g::REFRESH, tr("Refresh"), Act::RefreshDownloads).tip = Some(tr("Refresh").into());
    head.cut_left(4.0);
    let title = tr("Downloads");
    let w = ui.p.measure(title, 17.0, 600).ceil() + 4.0;
    ui.text(title, head.cut_left(w.min(head.w)), 17.0, 600, c.text);
    if let Some(list) = &st.downloads.listing {
        let count = if list.total > list.files.len() { format!("{} / {}", list.files.len(), list.total) } else { list.total.to_string() };
        let width = ui.p.measure(&count, 11.5, 600).ceil() + 15.0;
        if head.w > width + 10.0 {
            head.cut_left(6.0);
            let badge = head.cut_left(width).center(width, 21.0);
            ui.p.fill(badge, 10.5, c.accent.alpha(0.15));
            ui.center(&count, badge, 11.5, 600, c.accent.mix(c.text, 0.32));
        }
    }
    a.cut_top(10.0);
    ui.field(a.cut_top(36.0), Field::Downloads, tr("Search downloads"), Some(g::SEARCH), 13.0);
    a.cut_top(8.0);
    let open = a.cut_bottom(36.0);
    a.cut_bottom(10.0);
    let query = st.draft(Field::Downloads).trim();
    if st.downloads.listing.is_some() {
        ui.button(open, Some(g::FOLDER), tr("Open Downloads folder"), Kind::Normal, Act::OpenDownloads);
    }
    if st.downloads.failed {
        ui.empty(a, g::FOLDER, tr("Downloads folder unavailable"), "");
    } else if st.downloads.listing.is_none() {
        ui.empty(a, DOWNLOAD, tr("Loading downloads…"), "");
    } else if st.downloads.files().is_empty() {
        if query.is_empty() {
            ui.empty(a, DOWNLOAD, tr("Nothing here yet"), "");
        } else {
            ui.empty(a, g::SEARCH, tr("Nothing found"), query);
        }
    } else {
        ui.out.body = Some((a, rows(st, |_, _, _, _| {})));
    }
}

fn badge(file: &Entry) -> (Color, String) {
    let ext = file.name.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
    let color = match ext.as_str() {
        "pdf" => 0xe85460,
        "png" | "jpg" | "jpeg" | "webp" | "avif" | "bmp" | "heic" | "gif" | "svg" | "tiff" => 0x318bdc,
        "xls" | "xlsx" | "csv" | "ods" => 0x18a47f,
        "zip" | "gz" | "rar" | "7z" | "tar" => 0xde8b24,
        "wav" | "flac" | "m4a" | "mp3" | "ogg" | "aac" => 0xd45099,
        "mp4" | "mkv" | "mov" | "avi" | "webm" => 0x8c66db,
        "doc" | "docx" | "odt" | "rtf" => 0x4869df,
        "ppt" | "pptx" => 0xe9693c,
        _ => 0x71829a,
    };
    let short = if ext.len() <= 4 && ext.bytes().all(|b| b.is_ascii_alphanumeric()) { ext.to_ascii_uppercase() } else { String::new() };
    (rgb(color), short)
}

pub fn tile(ui: &Ui, file: &Entry, r: Rect) {
    let p = &ui.p;
    if file.folder {
        let folder = r.center(32.0, 24.0);
        p.fill(rect(folder.x, folder.y - 1.0, 14.0, 9.0), 3.0, rgb(0xe29930));
        p.fill(folder, 4.0, rgb(0xeda539));
        p.fill_gradient(rect(folder.x, folder.y + 4.0, folder.w, folder.h - 3.0), 4.0, &[(0.0, rgb(0xffdd82)), (1.0, rgb(0xf0ab35))], false);
        return;
    }
    let (color, ext) = badge(file);
    let card = r.center(26.0, 32.0);
    let paper = color.mix(Color::WHITE, 0.82);
    p.fill_gradient(card, 5.0, &[(0.0, paper), (1.0, paper.mix(color, 0.18))], false);
    for (line, w) in [(0.0, 15.0), (1.0, 10.0)] {
        p.fill(rect(card.x + 5.0, card.y + 6.0 + 4.0 * line, w, 1.8), 0.9, color.alpha(0.56));
    }
    let ribbon = rect(card.x - 2.0, card.y + 15.0, 30.0, 14.0);
    p.fill_gradient(ribbon, 4.0, &[(0.0, color), (1.0, color.mix(Color::BLACK, 0.16))], false);
    if ext.is_empty() {
        p.icon(g::FILE, ribbon, 10.0, Color::WHITE);
    } else {
        ui.center(&ext, ribbon, if ext.len() == 4 { 8.0 } else { 9.0 }, 700, Color::WHITE);
    }
}

fn stamp(st: &State, t: i64, day: Group) -> String {
    if day != Group::Earlier {
        return st.clock(minutes(t));
    }
    let d = Date::of(t);
    let mut s = format!("{} {}", d.d, month(d.m));
    if d.y != st.today().y {
        s.push_str(&format!(" {}", d.y));
    }
    s
}

/// Preserve the extension when clipping a long filename.
pub(super) fn fit_name(ui: &Ui, name: &str, width: f32) -> String {
    let fits = |s: &str| ui.p.measure(s, 13.5, 600) + 2.0 <= width;
    if fits(name) {
        return name.into();
    }
    let (stem, suffix) = name.rfind('.').filter(|&i| name.len() - i <= 10).map_or((name, ""), |i| name.split_at(i));
    let ends: Vec<_> = stem.char_indices().map(|(i, _)| i).collect();
    let n = ends.partition_point(|&i| fits(&format!("{}…{suffix}", &stem[..i])));
    let end = ends.get(n.saturating_sub(1)).copied().unwrap_or(0);
    format!("{}…{suffix}", &stem[..end])
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    rows(st, |file, local, day, heading| {
        if heading {
            let label = match day {
                Group::Today => tr("Today"),
                Group::Yesterday => tr("Yesterday"),
                Group::Earlier => tr("Earlier"),
            };
            ui.text(label, a.cut_top(GROUP).inset(5.0, 0.0), 12.0, 600, c.dim);
        }
        let row = a.cut_top(ROW).inset(0.0, 1.5);
        let mut content = row;
        let reveal = content.cut_right(42.0).center(32.0, 32.0);
        let mut text = content;
        let icon = text.cut_left(52.0);
        text.cut_right(4.0);
        let size = if file.folder {
            tr("Folder").to_owned()
        } else if file.size < 1024 {
            format!("{} B", file.size)
        } else {
            bytes(file.size)
        };
        let detail = format!("{}  ·  {}", size, stamp(st, local, day));
        // The scroller paints small strips. Keep every hit target for keyboard
        // navigation but only measure and paint the visible rows.
        if ui.p.sees(row) {
            tile(ui, file, icon);
            let name = fit_name(ui, &file.name, text.w);
            ui.text(&name, rect(text.x, text.cy() - 19.0, text.w, 20.0), 13.5, 600, c.text);
            ui.text(&detail, rect(text.x, text.cy() + 2.0, text.w, 17.0), 12.0, 400, c.dim);
            ui.p.icon(g::FOLDER, reveal, 15.0, c.dim);
        }
        let s = ui.spot(content, &file.name, 12.0, Act::Download(file.path.clone()));
        s.drag = Some(file.path.clone());
        s.alt = Act::RevealDownload(file.path.clone());
        s.detail = detail;
        let hint = if opens_directly(file) { tr("Drag it anywhere") } else { tr("Show in folder") };
        s.tip = Some(format!("{} · {hint}", file.name));
        let s = ui.spot(reveal, tr("Show in folder"), 16.0, Act::RevealDownload(file.path.clone()));
        s.detail = file.name.clone();
        s.tip = Some(tr("Show in folder").into());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_cross_month_and_year_boundaries() {
        let today = Date::new(2027, 1, 1);
        assert!(group(today, today.at(0)) == Group::Today);
        assert!(group(today, today.add(-1).at(1439)) == Group::Yesterday);
        assert!(group(today, today.add(-2).at(1439)) == Group::Earlier);
    }
}
