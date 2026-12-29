//! Monitor-specific placement. A portable plan never contains files, commands,
//! app identities, monitor names or shell/keyboard preferences.
use crate::config::{Bar, Island};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Zone {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Width {
    Small,
    #[default]
    Normal,
    Large,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Preset {
    Minimal,
    Productivity,
    Mac,
    #[default]
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Plan {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<Island>,
    pub gap: u8,
    pub locked: bool,
    pub collapse: bool,
    pub preset: Preset,
    zones: BTreeMap<Island, Zone>,
    widths: BTreeMap<Island, Width>,
    // Remember both ends. Moving a widget must never silently join a different pair.
    joined: BTreeMap<Island, Island>,
    hidden: BTreeSet<Island>,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            order: vec![],
            gap: 8,
            locked: false,
            collapse: true,
            preset: Preset::Custom,
            zones: Default::default(),
            widths: Default::default(),
            joined: Default::default(),
            hidden: Default::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layouts {
    // bar.order stays authoritative for the default, including older configurations.
    base: Plan,
    displays: BTreeMap<String, Plan>,
    custom: BTreeMap<String, Plan>,
}

impl Plan {
    pub fn zone(&self, i: Island) -> Zone {
        self.zones.get(&i).copied().unwrap_or_else(|| if i == Island::ShowDesktop && self.order.last() == Some(&i) { Zone::Right } else { Zone::Center })
    }

    pub fn width(&self, i: Island) -> Width {
        self.widths.get(&i).copied().unwrap_or_default()
    }
    pub fn set_width(&mut self, i: Island, width: Width) {
        self.widths.insert(i, width);
    }

    fn previous(&self, i: Island) -> Option<Island> {
        self.order.windows(2).find(|p| p[1] == i).map(|p| p[0])
    }
    fn joinable(i: Island) -> bool {
        !i.fixed() && !matches!(i, Island::Tray | Island::Github)
    }
    pub fn can_join(&self, i: Island) -> bool {
        Self::joinable(i) && self.previous(i).is_some_and(|a| Self::joinable(a) && self.zone(a) == self.zone(i))
    }
    pub fn joined(&self, i: Island) -> bool {
        self.joined.get(&i).is_some_and(|&a| self.previous(i) == Some(a) && self.can_join(i))
    }
    pub fn set_joined(&mut self, i: Island, join: bool) {
        if let Some(a) = self.previous(i).filter(|_| join && self.can_join(i)) {
            self.joined.insert(i, a);
        } else {
            self.joined.remove(&i);
        }
    }
    /// The widgets with a reading, each with its neighbour before it, if that has one too.
    fn stat_pairs(&self) -> Vec<Island> {
        let stat = |i| matches!(i, Island::Disk | Island::Memory | Island::Cpu | Island::Gpu);
        self.order.windows(2).filter(|p| stat(p[0]) && stat(p[1]) && self.can_join(p[1])).map(|p| p[1]).collect()
    }
    /// Whether all neighbouring readings lie on one background; `None` without neighbours.
    pub fn stats_joined(&self) -> Option<bool> {
        let pairs = self.stat_pairs();
        (!pairs.is_empty()).then(|| pairs.iter().all(|&i| self.joined(i)))
    }
    pub fn join_stats(&mut self, join: bool) {
        for i in self.stat_pairs() {
            self.set_joined(i, join);
        }
    }
    /// A consecutive group shares one glass surface. Each member remains a separate action.
    pub fn group(&self, lead: Island) -> &[Island] {
        let Some(at) = self.order.iter().position(|i| *i == lead) else { return &[] };
        let count = self.order[at + 1..].iter().take_while(|i| self.joined(**i)).count();
        &self.order[at..at + count + 1]
    }
    pub fn place(&mut self, i: Island, zone: Zone, index: usize) {
        if i == Island::Github {
            return;
        }
        self.keep_corner();
        let mut rest = self.order.clone();
        rest.retain(|&other| other != i);
        let before = rest.iter().filter(|other| self.zone(**other) < zone).count();
        let count = rest.iter().filter(|other| self.zone(**other) == zone).count();
        rest.insert(before + index.min(count), i);
        self.order = rest;
        self.zones.insert(i, zone);
        self.hidden.remove(&i);
        self.normalize();
    }
    pub fn show(&mut self, i: Island, visible: bool) {
        if visible {
            if !self.order.contains(&i) {
                self.place(i, if i == Island::ShowDesktop { Zone::Right } else { self.zone(i) }, usize::MAX);
            }
        } else if self.order.iter().any(|&other| other != i && other != Island::Tray) {
            self.order.retain(|v| *v != i);
            if i.fixed() {
                self.hidden.insert(i);
            }
            self.normalize();
        }
    }
    fn keep_corner(&mut self) {
        if self.order.last() == Some(&Island::ShowDesktop) {
            self.zones.entry(Island::ShowDesktop).or_insert(Zone::Right);
        }
    }
    pub fn move_group(&mut self, lead: Island, before: Option<Island>, zone: Zone) {
        self.keep_corner();
        let group = self.group(lead).to_vec();
        if group.is_empty() || before.is_some_and(|i| group.contains(&i)) {
            return;
        }
        self.order.retain(|i| !group.contains(i));
        let at = before.and_then(|i| self.order.iter().position(|v| *v == i)).unwrap_or(self.order.len());
        for i in &group {
            self.zones.insert(*i, zone);
        }
        self.order.splice(at..at, group);
        self.normalize();
    }
    fn normalize(&mut self) {
        self.gap = self.gap.min(20);
        let mut seen = BTreeSet::new();
        self.order.retain(|&i| i != Island::Github && seen.insert(i));
        self.hidden.retain(|i| i.fixed() && !seen.contains(i));
        self.widths.retain(|&i, w| i != Island::Github && *w != Width::Normal);
        self.zones.retain(|&i, _| i != Island::Github);
        let mut order = self.order.clone();
        order.sort_by_key(|&i| self.zone(i));
        self.order = order;
        let joined = self.joined.iter().filter(|(i, _)| self.joined(**i)).map(|(&a, &b)| (a, b)).collect();
        self.joined = joined;
    }
    fn ensure_visible(&mut self) {
        self.normalize();
        if !self.order.iter().any(|i| *i != Island::Tray) {
            self.show(Island::Apps, true);
        }
    }
    fn themed(preset: Preset) -> Self {
        use Island::*;
        use Zone::*;
        let mut p = Self { preset, ..Self::default() };
        let groups: &[(Zone, &[Island])] = match preset {
            Preset::Minimal => &[(Center, &[Apps, Pill, Status])],
            Preset::Productivity => &[(Left, &[Apps]), (Center, &[Cpu, Memory, Disk, Pill]), (Right, &[Downloads, Bin, Status, ShowDesktop])],
            Preset::Mac => &[(Left, &[Pill]), (Center, &[Apps, Downloads, Bin]), (Right, &[Tray, Status])],
            Preset::Custom => {
                p.order = Bar::default().order;
                return p;
            }
        };
        for &(zone, widgets) in groups {
            for &i in widgets {
                p.order.push(i);
                p.zones.insert(i, zone);
            }
        }
        match preset {
            Preset::Minimal => {
                p.gap = 6;
                p.set_width(Status, Width::Small);
            }
            Preset::Productivity => {
                p.set_joined(Memory, true);
                p.set_joined(Disk, true);
                p.set_width(Cpu, Width::Small);
                p.set_width(Memory, Width::Small);
                p.set_width(Disk, Width::Small);
            }
            Preset::Mac => {
                p.gap = 10;
                p.set_joined(Bin, true);
                p.set_width(Apps, Width::Large);
            }
            Preset::Custom => {}
        }
        p
    }
}

impl Bar {
    pub(crate) fn mark_custom(&mut self) {
        self.layouts.base.preset = Preset::Custom;
        self.layouts.custom.remove("");
    }
    pub fn plan(&self, key: &str) -> Plan {
        if let Some(plan) = self.layouts.displays.get(key) {
            return plan.clone();
        }
        let mut p = self.layouts.base.clone();
        p.order.clone_from(&self.order);
        p
    }
    pub fn group_changed(&self, key: &str, lead: Island, check: impl Fn(Island) -> bool) -> bool {
        let p = self.layouts.displays.get(key).unwrap_or(&self.layouts.base);
        if p.joined.is_empty() {
            return false;
        }
        self.plan(key).group(lead).iter().skip(1).any(|&other| check(other))
    }
    pub fn has_override(&self, key: &str) -> bool {
        self.layouts.displays.contains_key(key)
    }
    /// A saved profile is not proof that its display is connected. Callers
    /// supply a live display key (or "" for the shared layout).
    pub fn order_on(&self, key: &str) -> &[Island] {
        self.layouts.displays.get(key).map_or(&self.order, |p| &p.order)
    }

    /// Edit an existing override, or the shared default for a display which
    /// follows it. A switch must read and write the very same layout.
    pub fn set_island_on(&mut self, key: &str, i: Island, show: bool) {
        if self.order_on(key).contains(&i) == show {
            return;
        }
        if self.has_override(key) {
            let mut plan = self.plan(key);
            plan.show(i, show);
            self.save_plan(key, plan);
        } else {
            self.set_island(i, show);
        }
    }
    pub fn join_stats_on(&mut self, key: &str, join: bool) {
        let key = if self.has_override(key) { key } else { "" };
        let mut plan = self.plan(key);
        plan.join_stats(join);
        self.save_plan(key, plan);
    }
    pub(crate) fn opted_out(&self, i: Island) -> bool {
        self.layouts.base.hidden.contains(&i)
    }
    pub(crate) fn repair_plans(&mut self) {
        let base = &mut self.layouts.base;
        base.order = std::mem::take(&mut self.order);
        base.ensure_visible();
        self.order = std::mem::take(&mut base.order);
        self.layouts.displays.retain(|k, _| !k.is_empty());
        for p in self.layouts.displays.values_mut().chain(self.layouts.custom.values_mut()) {
            p.ensure_visible();
        }
    }
    fn store_plan(&mut self, key: &str, mut p: Plan) {
        p.ensure_visible();
        if key.is_empty() {
            self.order = std::mem::take(&mut p.order);
            self.layouts.base = p;
        } else {
            self.layouts.displays.insert(key.to_owned(), p);
        }
    }
    pub fn save_plan(&mut self, key: &str, mut p: Plan) {
        p.preset = Preset::Custom;
        self.layouts.custom.remove(key);
        self.store_plan(key, p);
    }
    pub fn reset_plan(&mut self, key: &str) {
        self.layouts.custom.remove(key);
        if key.is_empty() {
            self.store_plan(key, Plan::themed(Preset::Custom));
        } else {
            self.layouts.displays.remove(key);
        }
    }
    pub fn use_preset(&mut self, key: &str, preset: Preset) {
        let old = self.plan(key);
        if old.preset == preset {
            return;
        }
        if old.preset == Preset::Custom {
            self.layouts.custom.insert(key.to_owned(), old.clone());
        }
        let mut p =
            if preset == Preset::Custom { self.layouts.custom.remove(key).or_else(|| self.layouts.custom.get("").cloned()).unwrap_or_else(|| Plan::themed(preset)) } else { Plan::themed(preset) };
        p.locked = old.locked;
        self.store_plan(key, p);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Island::*};
    use Zone::*;

    #[test]
    fn display_switches_do_not_clobber_the_default_or_authorize_history() {
        let mut c = Config::default();
        let mut plan = c.bar.plan("");
        plan.show(ScreenTime, true);
        plan.gap = 12;
        c.bar.save_plan("B", plan);
        assert!(!c.screen_time());
        c.bar.set_island_on("B", Downloads, false);
        assert!(!c.bar.order_on("B").contains(&Downloads));
        assert!(c.bar.order_on("A").contains(&Downloads));
        c.bar.toggle_tray_pin_on("B", "pin");
        assert!(c.bar.order_on("B").contains(&Tray));
        assert!(!c.bar.order_on("A").contains(&Tray));
        assert_eq!(c.bar.plan("B").gap, 12);
        c.feeds.screen_time = true;
        assert!(c.screen_time());
        c.feeds.screen_time = false;
        c.bar.all_screens = false;
        let saved = Config::parse(&toml::to_string(&c).unwrap());
        assert!(!saved.screen_time());
        assert!(saved.bar.order_on("B").contains(&ScreenTime));
        assert!(!saved.bar.order_on("").contains(&ScreenTime));
    }

    #[test]
    fn grouping_is_explicit_and_moving_a_member_does_not_retarget_it() {
        let mut p = Bar::default().plan("");
        p.show(ShowDesktop, false);
        assert!(!p.joined(Bin));
        p.set_joined(Bin, true);
        p.set_joined(Apps, true);
        assert_eq!(p.group(Downloads), [Downloads, Bin]);
        assert!(!p.joined(Apps));
        p.move_group(Downloads, None, Right);
        assert_eq!(p.zone(Bin), Right);
        assert!(p.joined(Bin));
        p.place(Bin, Left, 0);
        assert!(!p.joined(Bin));
        p.place(Bin, Right, 1);
        assert!(!p.joined(Bin));
        p.set_joined(Bin, true);
        p.show(Downloads, false);
        assert!(!p.joined(Bin));
        assert!(p.order.contains(&Bin));
    }
    #[test]
    fn readings_join_with_one_switch_and_leave_other_groups_alone() {
        let mut c = Config::default();
        c.bar.order = vec![Disk, Memory, Gpu, Cpu, Apps, Pill, Status, Downloads, Bin];
        let mut p = c.bar.plan("");
        p.set_joined(Bin, true);
        c.bar.save_plan("", p);
        assert_eq!(c.bar.plan("").stats_joined(), Some(false));
        c.bar.join_stats_on("A", true);
        assert!(!c.bar.has_override("A"));
        let saved = Config::parse(&toml::to_string(&c).unwrap());
        let mut p = saved.bar.plan("A");
        assert_eq!((p.stats_joined(), p.group(Disk)), (Some(true), &[Disk, Memory, Gpu, Cpu][..]));
        // Something else between them, and a display of its own.
        p.place(Bin, Center, 2);
        assert_eq!((p.group(Disk), p.group(Gpu)), (&[Disk, Memory][..], &[Gpu, Cpu][..]));
        c.bar.save_plan("B", p);
        c.bar.join_stats_on("B", false);
        assert_eq!(c.bar.plan("B").stats_joined(), Some(false));
        assert_eq!(c.bar.plan("").stats_joined(), Some(true));
        c.bar.join_stats_on("", false);
        assert_eq!(c.bar.plan("").stats_joined(), Some(false));
        assert!(c.bar.plan("").joined(Bin));
        for i in [Disk, Memory, Gpu] {
            c.bar.set_island_on("", i, false);
        }
        assert_eq!(c.bar.plan("").stats_joined(), None);
    }
    #[test]
    fn monitor_overrides_survive_restart_and_presets_restore_custom() {
        let mut cfg = Config::default();
        let key = r"\\.\DISPLAY2";
        let mut p = cfg.bar.plan(key);
        p.place(Apps, Left, 0);
        p.set_width(Cpu, Width::Small);
        p.set_joined(Bin, true);
        p.gap = 14;
        p.collapse = false;
        p.locked = true;
        cfg.bar.save_plan(key, p.clone());
        cfg.bar.use_preset(key, Preset::Minimal);
        cfg.bar.use_preset(key, Preset::Productivity);
        cfg.bar.use_preset(key, Preset::Mac);
        let mut back = Config::parse(&toml::to_string_pretty(&cfg).unwrap());
        assert_eq!(cfg, back);
        assert_eq!(back.bar.plan(key).preset, Preset::Mac);
        assert_eq!(back.bar.plan("").zone(Apps), Center);
        back.bar.use_preset(key, Preset::Custom);
        assert_eq!(back.bar.plan(key), p);
        back.bar.reset_plan(key);
        assert!(!back.bar.has_override(key));
        assert_eq!(back.bar.plan(key), back.bar.plan(""));
    }
    #[test]
    fn any_one_widget_can_remain_and_legacy_layouts_still_repair() {
        let mut cfg = Config::default();
        let mut plan = cfg.bar.plan("");
        for widget in plan.order.clone() {
            if widget != Downloads {
                plan.show(widget, false);
            }
        }
        plan.show(Downloads, false);
        cfg.bar.save_plan("", plan);
        cfg.repair();
        let saved = Config::parse(&toml::to_string_pretty(&cfg).unwrap());
        assert_eq!(saved.bar.order, [Downloads]);
        let old = Config::parse("[bar]\nlayout_version = 1\norder = ['apps','pill','status','show-desktop']");
        assert_eq!(old.bar.order, [Apps, Bin, Pill, Status, ShowDesktop]);
        let mut plan = old.bar.plan("");
        plan.place(Cpu, Right, 1);
        assert_eq!(plan.zone(ShowDesktop), Right);
        assert_eq!(plan.order.last(), Some(&Cpu));
        plan.show(Bin, false);
        let mut bar = old;
        bar.bar.save_plan("", plan);
        assert!(!Config::parse(&toml::to_string_pretty(&bar).unwrap()).bar.order_on("").contains(&Bin));
    }
}
