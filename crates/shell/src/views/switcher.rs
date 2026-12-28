//! Alt+Tab: live pictures of every window, numbered, filtered by typing.
use crate::state::*;
use crate::ui::*;
use desktop_bar_core::i18n::tr;
use desktop_bar_core::{rect, Rect};

const PAD: f32 = 16.0;
const HEAD: f32 = 32.0;
pub(super) const PAGER: f32 = 36.0;

/// DWM previews have fixed desktop coordinates. Page very large groups
/// rather than scrolling live thumbnails under independently moving labels.
pub(super) fn page(ui: &mut Ui, area: &mut Rect, n: usize, capacity: usize, selected: usize) -> std::ops::Range<usize> {
    if n <= capacity {
        return 0..n;
    }
    let pages = n.div_ceil(capacity);
    let index = (selected / capacity).min(pages - 1);
    let first = index * capacity;
    let mut foot = area.cut_bottom(PAGER).center(158.0, 32.0);
    ui.icon_button(foot.cut_left(32.0), g::LEFT, tr("Previous"), Act::PreviewPage((index + pages - 1) % pages * capacity));
    ui.icon_button(foot.cut_right(32.0), g::RIGHT, tr("Next"), Act::PreviewPage((index + 1) % pages * capacity));
    ui.center(&format!("{} / {pages}", index + 1), foot, 12.5, 600, ui.c.dim);
    first..(first + capacity).min(n)
}

fn page_grid(n: usize, ctx: Ctx) -> (usize, f32, f32, usize) {
    let (cols, w, h) = grid(n, ctx);
    if w >= 84.0 {
        return (cols, w, h, n);
    }
    let room = (ctx.w * 0.86 - 2.0 * PAD, ctx.h * 0.74 - 2.0 * PAD - PAGER);
    let cols = ((room.0 / 112.0) as usize).clamp(1, 9);
    let rows = ((room.1 / 94.0) as usize).max(1);
    (cols, room.0 / cols as f32, room.1 / rows as f32, cols * rows)
}

/// Columns and tile size for `n` windows on this screen.
fn grid(n: usize, ctx: Ctx) -> (usize, f32, f32) {
    let n = n.max(1);
    let room = (ctx.w * 0.86 - 2.0 * PAD, ctx.h * 0.74 - 2.0 * PAD);
    let tile = |cols: usize| (room.0 / cols as f32).min(330.0).min((room.1 / n.div_ceil(cols) as f32 - HEAD) * 1.6);
    // As big as possible while everything fits. Several ways to do that: rather wide than tall, and full rows.
    let most = (1..=n.min(9)).map(tile).fold(0.0, f32::max);
    let shape = |cols: usize| {
        let rows = n.div_ceil(cols);
        let wide = cols as f32 * most / (rows as f32 * (most / 1.6 + HEAD));
        (wide / 2.2).ln().abs() + 0.3 * (cols * rows - n) as f32
    };
    let cols = (1..=n.min(9)).filter(|c| tile(*c) > most - 0.5).min_by(|a, b| shape(*a).total_cmp(&shape(*b))).unwrap_or(1);
    (cols, most, most / 1.6 + HEAD)
}

/// Column and row of the `i`th of `n` windows. A last row that is not full stands in the middle.
fn cell(i: usize, n: usize, cols: usize) -> (f32, f32) {
    let row = i / cols;
    let free = cols - (n - row * cols).min(cols);
    ((i % cols) as f32 + free as f32 / 2.0, row as f32)
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let n = st.switch.len();
    let filter = if st.draft(Field::Filter).is_empty() { 0.0 } else { 40.0 };
    if n == 0 {
        return (380.0, 130.0 + filter);
    }
    let (cols, w, h, capacity) = page_grid(n, ctx);
    let pager = if n > capacity { PAGER } else { 0.0 };
    ((cols as f32 * w + 2.0 * PAD).max(260.0), n.min(capacity).div_ceil(cols) as f32 * h + 2.0 * PAD + filter + pager)
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    // The switcher sits over the foreground window, often directly over its title or text.
    // Keep that content out of the picker even at the lowest glass opacity.
    ui.p.fill(ui.p.area(), super::radius(&What::Switcher, ui.p.area().h), c.solid);
    let mut a = ui.p.area().inset(PAD, PAD);
    if !st.draft(Field::Filter).is_empty() {
        let mut f = a.cut_top(34.0);
        a.cut_top(6.0);
        ui.p.icon(g::SEARCH, f.cut_left(28.0), 14.0, c.dim);
        ui.edit(f, Field::Filter, "", 14.0);
    }
    if st.switch.is_empty() {
        return ui.empty(a, g::WINDOW, tr("No windows"), if st.draft(Field::Filter).is_empty() { "" } else { tr("Nothing matches") });
    }
    let (cols, w, h, capacity) = page_grid(st.switch.len(), ui.ctx);
    let range = page(ui, &mut a, st.switch.len(), capacity, st.selected);
    let left = a.cx() - cols as f32 * w / 2.0;
    for i in range.clone() {
        let hwnd = &st.switch[i];
        let Some(win) = st.wins.iter().find(|x| x.hwnd == *hwnd) else { continue };
        let (x, y) = cell(i - range.start, range.len(), cols);
        let r = rect(left + x * w, a.y + y * h, w, h).inset(4.0, 4.0);
        let on = i == st.selected;
        ui.p.fill(r, 16.0, if on { c.accent.alpha(0.14) } else { c.card });
        if on {
            ui.out.ring = Some((r, 16.0));
        }
        let s = ui.spot(r, &win.title, 16.0, Act::Window(*hwnd));
        s.role = Role::Radio(on);
        s.glow = None;
        let mut t = rect(r.x + 10.0, r.y + 5.0, r.w - 14.0, 22.0);
        ui.picture(&st.window_icon(*hwnd), t.cut_left(18.0).center(17.0, 17.0));
        t.cut_left(7.0);
        if i < 9 {
            ui.center(&(i + 1).to_string(), t.cut_right(18.0), 11.0, 600, c.faint);
        }
        ui.text(&win.title, t, 12.0, if on { 600 } else { 400 }, if on { c.text } else { c.dim });
        preview(ui, *hwnd, rect(r.x + 7.0, r.y + 30.0, r.w - 14.0, r.h - 37.0));
    }
}

/// DWM fits the source inside this rectangle. Make any letterboxing and transparent pixels
/// opaque. The surface adds an icon only if DWM cannot supply the picture.
pub(super) fn preview(ui: &mut Ui, hwnd: isize, shot: Rect) {
    if shot.w >= 1.0 && shot.h >= 1.0 {
        ui.p.fill(shot, 9.0, ui.c.solid.mix(ui.c.text, 0.08));
        ui.out.thumbs.push((hwnd, shot));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minimized_windows_have_a_picture_too() {
        use windows::Win32::System::WinRT::*;
        // Match the real host. Keep a WinRT apartment alive on this thread
        // even when another parallel test releases its last COM reference.
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { RoUninitialize() };
            }
        }
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.unwrap();
        let _apartment = Apartment;
        // The compositor wants one on its thread.
        let queue = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let look = desktop_bar_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        for (hwnd, minimized) in [(1, false), (2, true)] {
            st.wins.push(desktop_bar_platform::wins::Win { hwnd, title: "Files".into(), aumid: String::new(), exe: String::new(), pid: 1, minimized, monitor: 0 });
            st.switch.push(hwnd);
        }
        let ctx = Ctx { apps: 0, monitor: 0, w: 1920.0, h: 1080.0 };
        let (w, h) = size(&st, ctx);
        let mut shown = vec![];
        let gfx = desktop_bar_compose::Gfx::new().unwrap();
        let pixels = gfx
            .offscreen(w.ceil() as u32, h.ceil() as u32, 1.0, |p| {
                p.inner(rect(0.0, 0.0, w, h), |p| {
                    let mut ui = Ui::new(p, &st, ctx);
                    draw(&mut ui);
                    shown = ui.out.thumbs;
                })
            })
            .unwrap();
        assert_eq!(shown.iter().map(|t| t.0).collect::<Vec<_>>(), [1, 2]);
        let pixel = |x: f32, y: f32| {
            let offset = 4 * (y as usize * w.ceil() as usize + x as usize);
            &pixels[offset..offset + 4]
        };
        for (_, shot) in shown {
            let center = pixel(shot.cx(), shot.cy());
            assert_eq!(center[3], 255, "a transparent source must not reveal the desktop");
            assert_eq!(center, pixel(shot.x + 15.0, shot.cy()), "icon must stay out of a pending thumbnail");
        }
    }

    #[test]
    fn any_number_of_windows_fits_the_screen() {
        for (w, h) in [(1920.0, 1080.0), (1366.0, 768.0), (1080.0, 1920.0), (2560.0, 1440.0)] {
            let ctx = Ctx { apps: 0, monitor: 0, w, h };
            for n in 1..60 {
                let (cols, tw, th) = grid(n, ctx);
                assert!(cols as f32 * tw + 2.0 * PAD <= w && n.div_ceil(cols) as f32 * th + 2.0 * PAD <= h * 0.8, "{n} on {w}x{h}");
                assert!(tw > 40.0, "{n} on {w}x{h}: {tw}");
            }
        }
    }

    #[test]
    fn a_short_last_row_stands_in_the_middle() {
        let cells = |n, cols| (0..n).map(|i| cell(i, n, cols)).collect::<Vec<_>>();
        assert_eq!(cells(5, 3), [(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (0.5, 1.0), (1.5, 1.0)]);
        assert_eq!(cells(4, 2), [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]);
        assert_eq!(cells(1, 1), [(0.0, 0.0)]);
    }

    #[test]
    fn crowded_switcher_pages_keep_live_preview_space_and_valid_selection() {
        for (w, h) in [(492., 277.), (415., 738.), (1920., 1080.), (960., 540.)] {
            let ctx = Ctx { w, h, apps: 0, monitor: 1 };
            for n in [1, 12, 16, 32, 64, 128, 256] {
                let (cols, width, height, count) = page_grid(n, ctx);
                assert!(count >= 1 && cols >= 1 && width >= 84.0 && height >= 70.0);
                assert!(cols as f32 * width + 2.0 * PAD <= w);
                let pager = if count < n { PAGER } else { 0.0 };
                assert!(n.min(count).div_ceil(cols) as f32 * height + 2.0 * PAD + pager + 40.0 <= h - 16.0);
            }
        }
    }

    #[test]
    fn wide_rather_than_tall() {
        let ctx = Ctx { apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
        let cols = |n| grid(n, ctx).0;
        assert_eq!((cols(1), cols(2), cols(3), cols(4)), (1, 2, 3, 2));
        assert_eq!((cols(5), cols(6), cols(7), cols(8), cols(9)), (3, 3, 4, 4, 3));
    }
}
