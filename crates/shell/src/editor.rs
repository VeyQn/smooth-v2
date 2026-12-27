//! Commands for the layout page. Drag feedback never writes configuration.
//! Only a drop on a valid target (or an explicit button press) commits an edit.
use crate::app::App;
use crate::overlay::Slot;
use crate::state::{Act, Page, State, What};
use crate::views::topic;
use desktop_bar_core::arrange::{Plan, Preset, Width, Zone};
use desktop_bar_core::config::Island;

#[derive(Default)]
pub struct Editor {
    pub selected: Option<Island>,
    pub display: String,
    pub drag: Option<(Island, Option<Target>)>,
    pub confirm: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Target {
    Before(Zone, Option<Island>),
    Hidden,
}

#[derive(Clone)]
pub enum Edit {
    Display(String),
    Preset(Preset),
    Pick(Island),
    Align(Zone),
    Nudge(bool),
    Width(Width),
    Group,
    Hide,
    Gap(i8),
    Collapse,
    Lock,
    Reset,
    Share(bool),
    Shelf,
}

impl Editor {
    /// Ignore stale monitor identities after a display change.
    pub fn key<'a>(&'a self, st: &State) -> &'a str {
        if st.cfg.bar.all_screens && st.displays.iter().any(|(_, k)| *k == self.display) {
            &self.display
        } else {
            ""
        }
    }

    pub fn choice(&self, p: &Plan) -> Island {
        self.selected.filter(|i| p.order.contains(i)).or_else(|| p.order.iter().find(|i| **i == Island::Apps).copied()).or_else(|| p.order.first().copied()).unwrap_or(Island::Apps)
    }
}

pub fn can_hide(p: &Plan, i: Island) -> bool {
    p.order.iter().any(|j| *j != i && !matches!(j, Island::Tray | Island::Github))
}

pub fn zone_items(p: &Plan, z: Zone) -> Vec<Island> {
    p.order.iter().copied().filter(|i| p.zone(*i) == z).collect()
}

fn after(p: &Plan, i: Island, moving: Island) -> Target {
    let z = p.zone(i);
    let next = zone_items(p, z).into_iter().skip_while(|item| *item != i).skip(1).find(|item| *item != moving);
    Target::Before(z, next)
}

fn place(p: &mut Plan, i: Island, target: Target) {
    match target {
        Target::Hidden if can_hide(p, i) => p.show(i, false),
        Target::Hidden => {}
        Target::Before(_, Some(j)) if j == i => {}
        Target::Before(z, next) => {
            let at = zone_items(p, z).into_iter().filter(|j| *j != i).take_while(|j| Some(*j) != next).count();
            if !p.order.contains(&i) {
                p.show(i, true);
            }
            p.place(i, z, at);
        }
    }
}

fn nudge(p: &mut Plan, i: Island, right: bool) {
    let zone = p.zone(i);
    let lane = zone_items(p, zone);
    if let Some(index) = lane.iter().position(|j| *j == i) {
        let at = if right { (index + 1).min(lane.len() - 1) } else { index.saturating_sub(1) };
        if index != at {
            p.place(i, zone, at);
        }
    }
}

impl App {
    pub fn edit_layout(&mut self, edit: Edit) {
        if self.panel() != Some(&What::Settings(Page::Layout)) {
            return;
        }
        self.dirty |= topic::VIEW;
        let key = self.st.editor.key(&self.st).to_owned();
        let mut p = self.st.cfg.bar.plan(&key);
        let chosen = self.st.editor.choice(&p);
        let confirmed = std::mem::take(&mut self.st.editor.confirm);
        match edit {
            Edit::Display(k) => self.st.editor.display = k,
            Edit::Preset(kind) => self.set(|c| c.bar.use_preset(&key, kind)),
            Edit::Share(export) => self.share_plan(key, export),
            Edit::Reset if !confirmed => self.st.editor.confirm = true,
            Edit::Reset => self.set(|c| c.bar.reset_plan(&key)),
            Edit::Shelf => {}
            Edit::Pick(i) if p.order.contains(&i) => self.st.editor.selected = Some(i),
            other => {
                match other {
                    Edit::Pick(i) => {
                        let insertion = after(&p, chosen, i);
                        place(&mut p, i, insertion);
                        self.st.editor.selected = Some(i);
                    }
                    Edit::Hide => place(&mut p, chosen, Target::Hidden),
                    Edit::Align(z) if z != p.zone(chosen) => place(&mut p, chosen, Target::Before(z, None)),
                    Edit::Nudge(right) => nudge(&mut p, chosen, right),
                    Edit::Group if p.can_join(chosen) => p.set_joined(chosen, !p.joined(chosen)),
                    Edit::Width(w) => p.set_width(chosen, w),
                    Edit::Gap(by) => p.gap = p.gap.saturating_add_signed(by).min(20),
                    Edit::Collapse => p.collapse ^= true,
                    Edit::Lock => p.locked ^= true,
                    _ => return,
                }
                if self.st.cfg.bar.plan(&key) != p {
                    self.set(|c| c.bar.save_plan(&key, p));
                }
            }
        }
    }

    fn widget_target(&self, n: usize, moving: Island, x: f32, y: f32) -> Option<Target> {
        if self.panel() != Some(&What::Settings(Page::Layout)) {
            return None;
        }
        let s = self.screens.get(n)?;
        let (Slot::Sheet, Some(at)) = s.hit(&self.st, x, y)? else { return None };
        let (spot, bounds) = s.spot(Slot::Sheet, at)?;
        let p = self.st.cfg.bar.plan(self.st.editor.key(&self.st));
        match spot.act {
            Act::Arrange(Edit::Pick(i)) if p.order.contains(&i) => {
                if i == moving {
                    return None;
                }
                Some(if x < bounds.cx() { Target::Before(p.zone(i), Some(i)) } else { after(&p, i, moving) })
            }
            Act::Arrange(Edit::Align(z)) => Some(Target::Before(z, None)),
            Act::Arrange(Edit::Shelf | Edit::Pick(_) | Edit::Hide) if p.order.contains(&moving) && can_hide(&p, moving) => Some(Target::Hidden),
            _ => None,
        }
    }

    pub fn drag_widget(&mut self, n: usize, moving: Island, x: f32, y: f32) {
        let mark = Some((moving, self.widget_target(n, moving, x, y)));
        if self.st.editor.drag != mark {
            self.st.editor.drag = mark;
            self.dirty |= topic::VIEW;
        }
    }

    pub fn drop_widget(&mut self, accept: bool) {
        self.dirty |= topic::VIEW;
        let Some((moving, Some(target))) = self.st.editor.drag.take() else { return };
        if !accept || self.panel() != Some(&What::Settings(Page::Layout)) {
            return;
        }
        let key = self.st.editor.key(&self.st).to_owned();
        let mut plan = self.st.cfg.bar.plan(&key);
        place(&mut plan, moving, target);
        self.st.editor.confirm = false;
        self.st.editor.selected = Some(moving);
        if plan != self.st.cfg.bar.plan(&key) {
            self.set(|c| c.bar.save_plan(&key, plan));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_bar_core::config::{Bar, Island::*};

    #[test]
    fn dock_can_snap_left_and_reorder_without_duplicates() {
        let mut p = Bar::default().plan("");
        place(&mut p, Apps, Target::Before(Zone::Left, None));
        place(&mut p, Downloads, Target::Before(Zone::Left, Some(Apps)));
        assert_eq!(zone_items(&p, Zone::Left), [Downloads, Apps]);
        nudge(&mut p, Apps, false);
        assert_eq!(zone_items(&p, Zone::Left), [Apps, Downloads]);
        let target = after(&p, Downloads, Apps);
        place(&mut p, Apps, target);
        assert_eq!(zone_items(&p, Zone::Left), [Downloads, Apps]);
        place(&mut p, Apps, Target::Hidden);
        assert!(!p.order.contains(&Apps));
        place(&mut p, Apps, Target::Before(Zone::Right, None));
        assert_eq!(zone_items(&p, Zone::Right).last(), Some(&Apps));
        assert_eq!(p.order.iter().filter(|i| **i == Apps).count(), 1);
    }

    #[test]
    fn one_visible_widget_always_remains() {
        let mut p = Bar::default().plan("");
        p.show(Tray, true);
        for i in Island::ALL.iter().filter(|i| **i != Tray && **i != Pill) {
            place(&mut p, *i, Target::Hidden);
        }
        assert!(!can_hide(&p, Pill));
        place(&mut p, Pill, Target::Hidden);
        assert!(p.order.contains(&Pill));
    }
}
