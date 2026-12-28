//! Calendar and notification history are attached to the clock. Their
//! selected tab and scroll position never change Home's Stash or to-dos.
use crate::state::*;
use crate::ui::*;
use desktop_bar_compose::Align;
use desktop_bar_core::date::{clock, minutes};
use desktop_bar_core::i18n::{capital, long_date, tr, weekday_short};
use desktop_bar_core::{rect, Rect};

const WIDTH: f32 = 420.0;
const PAD: f32 = 18.0;
const HEADER: f32 = 62.0;
const TABS: f32 = 46.0;
const ROW: f32 = 62.0;

fn weeks(st: &State) -> usize {
    if !st.month {
        return 1;
    }
    let first = desktop_bar_core::date::Date::new(st.day.y, st.day.m, 1);
    let start = first.week_start(st.cfg.general.week_starts_monday);
    ((first.days() - start.days()) as usize + first.month_len() as usize).div_ceil(7)
}

fn content_height(st: &State, max_rows: usize) -> f32 {
    match st.active_agenda() {
        Some(AgendaTab::Calendar) => {
            let events = st.day_events(st.day).take(max_rows).count().max(1);
            34.0 + 22.0 + weeks(st) as f32 * 40.0 + 8.0 + 40.0 + 8.0 + events as f32 * 40.0
        }
        Some(AgendaTab::Notes) if !st.notes.is_empty() => st.notes.len().min(max_rows) as f32 * ROW + 34.0,
        Some(AgendaTab::Notes) if st.notes_denied => 148.0,
        Some(AgendaTab::Notes) => 108.0,
        None => 40.0,
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let tab_height = if st.cfg.home.notifications && st.cfg.home.calendar { TABS } else { 0.0 };
    let rows = if st.active_agenda() == Some(AgendaTab::Notes) { 6 } else { 4 };
    (WIDTH, (2.0 * PAD + HEADER + tab_height + content_height(st, rows)).min(ctx.h - 24.0))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    let mut head = a.cut_top(HEADER - 10.0);
    a.cut_top(10.0);
    let page = if st.active_agenda() == Some(AgendaTab::Notes) { Page::Alerts } else { Page::Home };
    ui.icon_button(head.cut_right(34.0).center(34.0, 34.0), g::SETTINGS, tr("Settings"), Act::Open(What::Settings(page)));
    if st.cfg.home.calendar && !st.cfg.home.notifications {
        // History is opt-in. A shortcut to its settings must not activate it.
        ui.icon_button(head.cut_right(36.0).center(34.0, 34.0), g::BELL, tr("Notifications"), Act::Open(What::Settings(Page::Alerts))).tip = Some(tr("Notifications").into());
    }
    head.cut_left(4.0);
    ui.text(&st.clock(minutes(st.now)), head.cut_top(31.0), 25.0, 600, c.text);
    ui.text(&capital(&long_date(st.today())), head, 13.0, 400, c.dim);
    if st.cfg.home.calendar && st.cfg.home.notifications {
        let label = tr("Notifications");
        let count = st.unread();
        let notes = if count == 0 { label.to_owned() } else { format!("{label}  {count}") };
        let items = [(tr("Calendar").to_owned(), AgendaTab::Calendar), (notes, AgendaTab::Notes)].map(|(label, t)| (label, st.agenda_tab == t, Act::AgendaTab(t)));
        ui.segments(a.cut_top(TABS - 10.0), &items);
        a.cut_top(10.0);
    }
    ui.out.body = Some((a, content_height(st, usize::MAX)));
}

pub fn body(ui: &mut Ui) {
    let a = ui.p.area();
    match ui.st.active_agenda() {
        Some(AgendaTab::Calendar) => calendar(ui, a),
        Some(AgendaTab::Notes) => notifications(ui, a),
        None => {
            let buttons = a.columns(2, 8.0);
            ui.button(buttons[0], Some(g::CALENDAR), tr("Calendar"), Kind::Normal, Act::Open(What::Settings(Page::Home)));
            ui.button(buttons[1], Some(g::BELL), tr("Notifications"), Kind::Normal, Act::Open(What::Settings(Page::Alerts)));
        }
    }
}

fn notifications(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    if st.notes.is_empty() {
        if st.notes_denied {
            ui.empty(rect(a.x, a.y, a.w, a.h - 40.0), g::BELL, tr("Windows is not sharing notifications"), tr("Allow access in Windows settings"));
            let b = rect(a.cx() - 80.0, a.bottom() - 44.0, 160.0, 32.0);
            ui.button(b, None, tr("Open settings"), Kind::Normal, Act::Url("ms-settings:privacy-notifications".into()));
        } else if !st.notes_ready {
            ui.empty(a, g::BELL, tr("Notifications"), tr("Connecting…"));
        } else {
            ui.empty(a, g::BELL, tr("No notifications"), tr("Enjoy the quiet"));
        }
        return;
    }
    for n in &st.notes {
        let mut r = a.cut_top(ROW);
        let hit = rect(r.x, r.y + 1.0, r.w, ROW - 2.0);
        ui.spot(hit, &format!("{}: {}. {}", n.app, n.title, n.body), 12.0, Act::NoteOpen(n.id));
        r.cut_left(8.0);
        ui.sender(n, r.cut_left(34.0).center(32.0, 32.0));
        r.cut_left(10.0);
        ui.icon_button(r.cut_right(30.0).center(28.0, 28.0), g::CLOSE, tr("Dismiss"), Act::NoteDismiss(n.id));
        ui.right(&super::home::ago(st, n.at), rect(r.right() - 60.0, r.y + 8.0, 56.0, 16.0), 11.5, 400, c.faint);
        ui.text(&n.title, rect(r.x, r.y + 6.0, r.w - 64.0, 20.0), 13.0, 600, c.text);
        let body = if n.body.is_empty() { n.app.clone() } else { n.body.replace('\n', " ") };
        ui.p.text(&body, rect(r.x, r.y + 25.0, r.w, 32.0), desktop_bar_compose::TextStyle { size: 12.0, weight: 400, align: Align::Left, color: c.dim, wrap: true });
    }
    ui.button(a.center(170.0, 28.0), None, tr("Clear everything"), Kind::Quiet, Act::NotesClear);
}

fn calendar(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let monday = st.cfg.general.week_starts_monday;
    let today = st.today();
    let mut head = a.cut_top(34.0);
    let step = |n: i64| Act::Day(if st.month { st.day.add_months(n as i32) } else { st.day.add(n * 7) });
    ui.icon_button(head.cut_right(30.0).center(28.0, 28.0), g::RIGHT, tr("Later"), step(1));
    ui.icon_button(head.cut_right(30.0).center(28.0, 28.0), g::LEFT, tr("Earlier"), step(-1));
    if st.day != today {
        ui.button(head.cut_right(68.0).inset(2.0, 3.0), None, tr("Today"), Kind::Normal, Act::Day(today));
    }
    let title = desktop_bar_core::i18n::month_year(st.day);
    let w = ui.p.measure(&title, 14.0, 600) + 34.0;
    let mut t = head.cut_left(w);
    ui.spot(t.inset(-4.0, 3.0), tr("Whole month"), 9.0, Act::Month).role = Role::Toggle(st.month);
    ui.p.icon(if st.month { g::UP } else { g::DOWN }, t.cut_right(20.0), 10.0, c.dim);
    ui.text(&title, t, 14.0, 600, c.text);

    let first = if st.month { desktop_bar_core::date::Date::new(st.day.y, st.day.m, 1) } else { st.day }.week_start(monday);
    let names = a.cut_top(22.0).columns(7, 4.0);
    for (i, r) in names.into_iter().enumerate() {
        ui.center(weekday_short(first.add(i as i64).weekday()).trim_end_matches('.'), r, 11.5, 400, c.faint);
    }
    for week in 0..weeks(st) {
        for (i, r) in a.cut_top(40.0).inset(0.0, 1.0).columns(7, 4.0).into_iter().enumerate() {
            let d = first.add((week * 7 + i) as i64);
            let on = d == st.day;
            let q = r.center(36.0, 36.0);
            if on {
                ui.p.fill(q, 12.0, c.accent);
            } else if d == today {
                ui.p.stroke(q, 12.0, 1.5, c.accent);
            }
            let col = if on {
                c.on_accent
            } else if st.month && d.m != st.day.m {
                c.faint
            } else {
                c.text
            };
            ui.center(&d.d.to_string(), rect(q.x, q.y - 1.0, q.w, q.h - 4.0), 13.5, 600, col);
            let n = st.day_events(d).take(3).count();
            for k in 0..n {
                ui.p.circle(q.cx() + (k as f32 - (n as f32 - 1.0) / 2.0) * 5.0, q.bottom() - 6.5, 1.7, if on { c.on_accent } else { c.accent });
            }
            ui.spot(q, &long_date(d), 12.0, Act::Day(d)).role = Role::Radio(on);
        }
    }
    a.cut_top(8.0);
    let hint = if st.day == today { tr("Add to today: lunch 13:00") } else { tr("Add to this day: lunch 13:00") };
    ui.field(a.cut_top(40.0), Field::Agenda, hint, Some(g::ADD), 13.0);
    a.cut_top(8.0);
    let list = st.agenda(st.day);
    if list.is_empty() {
        ui.text(tr("Nothing planned"), a.cut_top(40.0).inset(4.0, 0.0), 13.0, 400, c.dim);
    }
    for (start, end, title, place, own) in &list {
        let mut r = a.cut_top(40.0).inset(0.0, 2.0);
        ui.p.fill(r, 11.0, c.card);
        let all_day = end - start >= 86400 || minutes(*start) == 0 && (own.is_some() || end > start && minutes(*end) == 0);
        let past = if all_day { st.day < today } else { *end.max(start) < st.now };
        ui.p.fill(rect(r.x + 7.0, r.y + 8.0, 3.0, r.h - 16.0), 1.5, if past { c.faint } else { c.accent });
        r.cut_left(18.0);
        let when = if all_day { tr("All day").to_string() } else { clock(minutes(*start), st.h24()) };
        ui.text(&when, r.cut_left(62.0), 12.5, 600, c.dim);
        if let Some(k) = own {
            ui.icon_button(r.cut_right(32.0).center(26.0, 26.0), g::CLOSE, tr("Delete"), Act::EventDelete(*k));
        }
        let w = ui.p.measure(title, 13.0, 400).min(r.w);
        ui.text(title, r, 13.0, 400, if past { c.dim } else { c.text });
        if !place.is_empty() && r.w - w > 60.0 {
            ui.text(place, rect(r.x + w + 10.0, r.y, r.w - w - 18.0, r.h), 12.0, 400, c.faint);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_bar_core::store::OwnEvent;

    fn state() -> State {
        let look = desktop_bar_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        State::new(Default::default(), look)
    }

    #[test]
    fn history_requires_its_own_permission_and_never_selects_a_home_tab() {
        let mut st = state();
        st.cfg.alerts.codes = true;
        st.cfg.alerts.in_pill = true;
        st.cfg.home.calendar = true;
        st.cfg.home.notifications = false;
        st.agenda_tab = AgendaTab::Notes;
        st.tab = Tab::Todo;
        assert!(st.cfg.reads_notifications());
        assert_eq!(st.active_agenda(), Some(AgendaTab::Calendar));
        st.cfg.home.calendar = false;
        assert_eq!(st.active_agenda(), None);
        assert_eq!(content_height(&st, 4), 40.0);
        st.cfg.home.notifications = true;
        st.agenda_tab = AgendaTab::Calendar;
        assert_eq!(st.active_agenda(), Some(AgendaTab::Notes));
        st.notes_denied = true;
        assert_eq!(content_height(&st, 4), 148.0);
        st.cfg.home.calendar = true;
        assert_eq!(st.active_agenda(), Some(AgendaTab::Calendar));
        assert_eq!(st.tab, Tab::Todo);
    }

    #[test]
    fn every_local_event_has_room_even_on_a_short_display() {
        let mut st = state();
        st.cfg.home.calendar = true;
        st.cfg.home.notifications = true;
        for i in 1..=6 {
            st.own.push(OwnEvent { title: i.to_string(), start: st.day.at(i * 60) });
        }
        let ctx = Ctx { w: 800.0, h: 480.0, monitor: 1, apps: 2 };
        assert_eq!(size(&st, ctx).1, 456.0);
        assert_eq!(content_height(&st, usize::MAX) - content_height(&st, 4), 80.0);
        st.month = false;
        assert_eq!(weeks(&st), 1);
    }
}
