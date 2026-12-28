//! Opt-in wireless battery readings. Never poll a receiver directly, start
//! other software, or persist device names, hardware IDs or levels.
use crate::app::{App, Tick};
use crate::jobs::Msg;
use crate::views::topic;
use desktop_bar_core::{
    config::{BatteryDisplay, Island},
    date::Date,
};
use desktop_bar_platform::{clipboard, net, util};
use serde_json::Value;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use windows::Gaming::Input::RawGameController;
use windows::System::Power::BatteryStatus;
use windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

const MAX_BYTES: u64 = 256 * 1024;
const MAX_DEVICES: usize = 64;
const FRESH_SECONDS: u64 = 180;

pub use desktop_bar_platform::net::Accessory as Kind;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Current,
    Charging,
    LastKnown,
    Disconnected,
    Unknown,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub kind: Kind,
    pub percent: Option<u8>,
    pub status: Status,
    pub level: String,
    pub detail: String,
    pub via: String,
}

impl Device {
    pub fn live(&self) -> bool {
        matches!(self.status, Status::Current | Status::Charging)
    }

    pub fn current(&self) -> Option<u8> {
        self.percent.filter(|p| self.live() && *p <= 100)
    }

    /// Use the same case-insensitive name as the merger. This is a stable
    /// local lookup key, independent of battery level and reporting source.
    pub fn key(&self) -> i64 {
        self.name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b.to_ascii_lowercase())).wrapping_mul(0x100_0000_01b3)) as i64
    }
}

#[derive(Default)]
pub struct Batteries {
    pub items: Vec<Device>,
    enabled: bool,
    generation: u64,
    pending: Option<u64>,
    expires_at: Option<i64>,
}

pub struct Reading {
    generation: u64,
    items: Vec<Device>,
    expires_at: Option<i64>,
}

impl Batteries {
    /// Resolve the row in pin order, retaining slots for disconnected devices.
    /// In automatic mode the source is already sorted by current battery level.
    pub fn row<'a>(&'a self, display: &BatteryDisplay) -> impl Iterator<Item = (i64, Option<&'a Device>)> + 'a {
        let mut slots = [None; BatteryDisplay::MAX];
        if let Some(pins) = &display.pins {
            for (slot, &key) in slots.iter_mut().zip(pins) {
                *slot = Some((key, self.items.iter().find(|d| d.key() == key)));
            }
        } else {
            let limit = (display.count as usize).clamp(1, BatteryDisplay::MAX);
            for (slot, device) in slots[..limit].iter_mut().zip(self.items.iter().filter(|d| d.current().is_some())) {
                *slot = Some((device.key(), Some(device)));
            }
        }
        slots.into_iter().flatten()
    }

    pub fn count(&self, display: &BatteryDisplay) -> usize {
        display.pins.as_ref().map_or_else(|| self.items.iter().filter(|d| d.current().is_some()).take(display.count as usize).count(), Vec::len).min(BatteryDisplay::MAX)
    }

    pub fn selection(&self, display: &BatteryDisplay, key: i64) -> Option<Vec<i64>> {
        let mut order: Vec<_> = self.row(display).map(|(k, _)| k).collect();
        if order.contains(&key) {
            order.retain(|k| *k != key);
        } else if order.len() < BatteryDisplay::MAX && self.items.iter().any(|d| d.key() == key) {
            order.push(key);
        } else {
            return None;
        }
        Some(order)
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    fn enable(&mut self, enabled: bool) -> bool {
        if self.enabled == enabled {
            return false;
        }
        self.enabled = enabled;
        self.generation = self.generation.wrapping_add(1);
        self.items.clear();
        self.expires_at = None;
        true
    }

    fn begin(&mut self, now: i64) -> Option<u64> {
        if !self.enabled || self.busy() {
            return None;
        }
        // Drop an expired snapshot even if Windows is slow to return.
        if self.expires_at.is_some_and(|at| at <= now) {
            self.items.clear();
            self.expires_at = None;
        }
        self.pending = Some(self.generation);
        self.pending
    }

    fn finish(&mut self, reading: Reading) -> bool {
        if self.pending != Some(reading.generation) {
            return false;
        }
        self.pending = None;
        if !self.enabled || self.generation != reading.generation {
            return false;
        }
        self.items = reading.items;
        self.expires_at = reading.expires_at;
        true
    }

    fn next_ms(&self, now: i64) -> u64 {
        self.expires_at.map_or(60_000, |at| at.saturating_sub(now).clamp(0, 60) as u64 * 1000)
    }
}

impl App {
    pub fn sync_batteries(&mut self) {
        let enabled = !self.run.hands_off && self.st.uses(Island::Batteries);
        if self.st.batteries.enable(enabled) {
            self.cancel(Tick::Batteries);
            self.dirty |= topic::BATTERIES;
            if enabled {
                self.after(Tick::Batteries, 500);
            }
        }
    }

    pub fn refresh_batteries(&mut self) {
        let Some(generation) = self.st.batteries.begin(util::now()) else { return };
        self.cancel(Tick::Batteries);
        self.dirty |= topic::BATTERIES;
        let link = self.link.clone();
        util::thread("batteries", move || {
            link.send(Msg::Batteries(read(generation)));
        });
    }

    pub fn choose_battery(&mut self, key: i64) {
        if let Some(pins) = self.st.batteries.selection(&self.st.cfg.batteries, key) {
            self.set(|c| c.batteries.pins = Some(pins));
        }
    }

    pub fn batteries_ready(&mut self, reading: Reading) {
        let current = self.st.batteries.finish(reading);
        if self.st.batteries.enabled {
            self.dirty |= topic::BATTERIES;
            self.later(Tick::Batteries, if current { self.st.batteries.next_ms(util::now()) } else { 0 });
        }
    }
}

fn clean(s: &str) -> String {
    s.trim().chars().filter(|c| !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).take(96).collect::<String>().trim().into()
}

fn updated(s: &str) -> Option<i64> {
    let (date, time) = s.split_once('T')?;
    let d = Date::parse(date)?;
    let utc = time.strip_suffix('Z').or_else(|| time.strip_suffix("+00:00"))?;
    let mut parts = utc.split('.').next()?.split(':');
    let h: u8 = parts.next()?.parse().ok()?;
    let m: u8 = parts.next()?.parse().ok()?;
    let s: u8 = parts.next()?.parse().ok()?;
    (date.len() == 10 && h < 24 && m < 60 && s < 60 && parts.next().is_none()).then(|| d.at(h as i64 * 60 + m as i64) + s as i64)
}

// BatteryHub's documented status.json schema (docs/yasb.md). Never use
// names as paths or commands, or retain the source document or device IDs.
pub fn snapshot(bytes: &[u8], now: i64) -> Option<Vec<Device>> {
    parse_snapshot(bytes, now, now).map(|(items, _)| items)
}

fn parse_snapshot(bytes: &[u8], now: i64, modified: i64) -> Option<(Vec<Device>, i64)> {
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let mut expires_at = modified.checked_add(FRESH_SECONDS as i64)?;
    if modified > now || expires_at <= now {
        return None;
    }
    let root: Value = serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes)).ok()?;
    let rows = if let Some(a) = root.as_array() {
        a
    } else {
        if root.get("version").is_some_and(|v| v.as_u64() != Some(1)) {
            return None;
        }
        if let Some(stamp) = root.get("updated") {
            let age = now.checked_sub(updated(stamp.as_str()?)?)?;
            if !(0..FRESH_SECONDS as i64).contains(&age) {
                return None;
            }
            expires_at = expires_at.min(now.checked_add(FRESH_SECONDS as i64 - age)?);
        }
        root.get("devices")?.as_array()?
    };
    Some((
        rows.iter()
            .filter_map(|v| {
                let field = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
                let flag = |k: &str| v.get(k).and_then(Value::as_bool);
                let name = clean(field("name"));
                if name.is_empty() {
                    return None;
                }
                let kind = match field("kind") {
                    "mouse" => Kind::Mouse,
                    "keyboard" => Kind::Keyboard,
                    "headset" | "headphones" | "earbuds" => Kind::Headset,
                    "speaker" => Kind::Speaker,
                    "gamepad" | "controller" => Kind::Gamepad,
                    "phone" => Kind::Phone,
                    _ => Kind::infer(&name),
                };
                let mut percent = v.get("percent").and_then(Value::as_u64).filter(|p| *p <= 100).map(|p| p as u8);
                let level = clean(field("levelText"));
                let mut level = if level.is_empty() { clean(field("level")) } else { level };
                let state = field("state");
                let status = if state == "disconnected" || (flag("connected") == Some(false) && state != "last_known") {
                    Status::Disconnected
                } else if state == "unknown" {
                    percent = None;
                    level.clear();
                    Status::Unknown
                } else if state == "last_known" || flag("asleep") == Some(true) || flag("live") == Some(false) {
                    Status::LastKnown
                } else if flag("charging") == Some(true) || field("chargeState") == "charging" {
                    Status::Charging
                } else if percent.is_some() || !level.is_empty() {
                    Status::Current
                } else {
                    Status::Unknown
                };
                Some(Device { name, kind, percent, status, level, detail: clean(field("detail")), via: clean(field("via")) })
            })
            .take(MAX_DEVICES)
            .collect(),
        expires_at,
    ))
}

fn read_snapshot(path: &Path) -> Option<(Vec<Device>, i64)> {
    if !clipboard::local_path(path.to_str()?) {
        return None;
    }
    let file = OpenOptions::new().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path).ok()?;
    let meta = file.metadata().ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    if !meta.is_file() || meta.len() > MAX_BYTES || util::now().saturating_sub(modified) >= FRESH_SECONDS as i64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    parse_snapshot(&bytes, util::now(), modified)
}

fn ratio(remaining: i32, capacity: i32) -> Option<u8> {
    if capacity <= 0 || !(0..=capacity).contains(&remaining) {
        return None;
    }
    Some(((remaining as i64 * 100 + capacity as i64 / 2) / capacity as i64) as u8)
}

fn controllers() -> Vec<Device> {
    let Ok(all) = RawGameController::RawGameControllers() else { return Vec::new() };
    all.into_iter()
        .filter_map(|pad| {
            let report = pad.TryGetBatteryReport().ok()?;
            let status = report.Status().ok()?;
            if status == BatteryStatus::NotPresent {
                return None;
            }
            let name = clean(&pad.DisplayName().ok()?.to_string());
            if name.is_empty() {
                return None;
            }
            let percent = ratio(report.RemainingCapacityInMilliwattHours().ok()?.Value().ok()?, report.FullChargeCapacityInMilliwattHours().ok()?.Value().ok()?)?;
            let status = if status == BatteryStatus::Charging { Status::Charging } else { Status::Current };
            Some(Device { name, kind: Kind::Gamepad, percent: Some(percent), status, via: "Windows".into(), level: String::new(), detail: String::new() })
        })
        .take(MAX_DEVICES)
        .collect()
}

fn merge(items: &mut Vec<Device>, next: Device) {
    if let Some(found) = items.iter_mut().find(|d| d.name.eq_ignore_ascii_case(&next.name)) {
        let kind = if found.kind == Kind::Other { next.kind } else { found.kind };
        if next.live() && (!found.live() || found.percent.is_none() && next.percent.is_some()) {
            *found = next;
        }
        found.kind = kind;
    } else if items.len() < MAX_DEVICES {
        items.push(next);
    }
}

fn read(generation: u64) -> Reading {
    let pads = controllers();
    let paired = net::paired();
    let (snapshot, expires_at) = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .and_then(|base| read_snapshot(&base.join(r"WirelessBattery\status.json")))
        .map(|(items, at)| (items, Some(at)))
        .unwrap_or_default();
    let mut items = Vec::with_capacity(snapshot.len());
    for pad in snapshot.into_iter().chain(pads) {
        merge(&mut items, pad);
    }
    for d in paired.into_iter().filter(|d| d.connected) {
        let name = clean(&d.name);
        if name.is_empty() {
            continue;
        }
        let status = if d.battery.is_some() { Status::Current } else { Status::Unknown };
        let kind = if d.kind == Kind::Other { Kind::infer(&name) } else { d.kind };
        merge(&mut items, Device { kind, name, percent: d.battery, status, via: "Bluetooth".into(), level: String::new(), detail: String::new() });
    }
    items.sort_by_key(|d| (!d.live(), d.percent.unwrap_or(101), d.status == Status::Charging));
    Reading { generation, items, expires_at }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn sample() -> Vec<Device> {
        snapshot(
            br#"[
            {"name":"Old","kind":"keyboard","state":"last_known","percent":2,"live":false,"charging":true},
            {"name":"Dock","connected":false,"percent":3},
            {"name":"Pads","level":"Full","percent":-1},
            {"name":"Mouse","percent":0,"live":true},
            {"name":"Buds","percent":74,"charging":true,"detail":"L 90%, R 74%, case 17%"}
        ]"#,
            0,
        )
        .unwrap()
    }

    #[test]
    fn a_real_zero_is_live_and_stale_or_coarse_levels_are_never_invented() {
        let mut b = Batteries { items: sample(), ..Default::default() };
        assert_eq!(b.items[0].status, Status::LastKnown);
        assert_eq!(b.items[1].status, Status::Disconnected);
        assert_eq!((&*b.items[2].level, b.items[2].percent), ("Full", None));
        assert_eq!((b.items[3].kind, b.items[3].percent), (Kind::Mouse, Some(0)));
        assert_eq!(b.items[4].status, Status::Charging);
        assert_eq!(b.items[4].detail, "L 90%, R 74%, case 17%");
        let levels = |b: &Batteries| b.row(&BatteryDisplay::default()).filter_map(|(_, d)| d?.current()).collect::<Vec<_>>();
        assert_eq!(levels(&b), vec![0, 74]);
        b.items.remove(3);
        assert_eq!(levels(&b), vec![74]);
        b.items.pop();
        assert!(levels(&b).is_empty());
    }

    #[test]
    fn one_to_five_automatic_or_named_choices_survive_refreshes() {
        let mut b = Batteries {
            items: snapshot(br#"[{"name":"A","percent":0},{"name":"B","percent":10},{"name":"C","percent":25},{"name":"D","percent":35},{"name":"E","percent":50},{"name":"F","percent":100}]"#, 0)
                .unwrap(),
            ..Default::default()
        };
        let mut display = BatteryDisplay::default();
        let levels = |b: &Batteries, display: &BatteryDisplay| b.row(display).map(|(_, d)| d.and_then(Device::current)).collect::<Vec<_>>();
        for count in 1..=5 {
            display.count = count;
            assert_eq!(b.count(&display), count as usize);
            assert_eq!(levels(&b, &display), [Some(0), Some(10), Some(25), Some(35), Some(50)][..count as usize]);
        }
        let ids: Vec<_> = b.items.iter().map(Device::key).collect();
        assert_eq!(b.selection(&display, ids[5]), None);
        assert_eq!(b.selection(&display, -1), None);
        for &id in &ids[..5] {
            display.pins = b.selection(&display, id);
        }
        assert_eq!(display.pins, Some(vec![]));
        assert_eq!(b.count(&display), 0);
        for &id in &[ids[5], ids[1], ids[3]] {
            display.pins = b.selection(&display, id);
        }
        assert_eq!(levels(&b, &display), [Some(100), Some(10), Some(35)]);
        b.items[1].status = Status::LastKnown;
        b.items[5].percent = Some(1);
        b.items[5].name = "f".into();
        let missing = b.items.remove(3);
        b.items.reverse();
        assert_eq!(levels(&b, &display), [Some(1), None, None]);
        b.items.push(missing);
        assert_eq!(levels(&b, &display), [Some(1), None, Some(35)]);
        b.items.clear();
        assert_eq!(b.count(&display), 3);
        assert_eq!(b.selection(&display, ids[1]), Some(vec![ids[5], ids[3]]));
        assert_eq!(b.selection(&display, ids[2]), None);
    }

    #[test]
    fn only_fresh_documents_of_known_versions_are_accepted() {
        let now = Date::new(2026, 11, 17).at(21 * 60 + 24) + 50;
        let data =
            br#"{"version":1,"updated":"2026-11-17T21:24:50Z","source":"snapshot","devices":[{"name":"Mouse","kind":"mouse","via":"2.4 GHz receiver","percent":75,"live":true,"state":"current"}]}"#;
        assert_eq!(snapshot(data, now + 179).unwrap()[0].percent, Some(75));
        assert!(snapshot(data, now + 180).is_none());
        assert!(snapshot(data, now - 5).is_none());
        assert_eq!(updated("2026-11-17T21:24:50.001+00:00"), Some(now));
        for wrong in ["2026-02-29T00:00:00Z", "2026-11-17T21:80:99Z", "bad", "2000-01-01T00:00:00"] {
            assert!(updated(wrong).is_none());
        }
        for invalid in [r#"{"version":2,"devices":[]}"#, r#"{"updated":"invalid","devices":[]}"#, "{}", "[", ""] {
            assert!(snapshot(invalid.as_bytes(), now).is_none());
        }
    }

    #[test]
    fn bad_rows_and_invalid_battery_levels_do_not_mask_valid_devices() {
        let b = snapshot(
            br#"[{},null,{"name":5},{"name":"  \t "},{"name":"\u202eOK\n","percent":101},{"name":"B","percent":"90"},{"name":"C","state":"unknown","percent":10},{"name":"D","percent":90}]"#,
            0,
        )
        .unwrap();
        assert_eq!(b.len(), 4);
        assert_eq!(b[0].name, "OK");
        assert!(b[..3].iter().all(|d| d.percent.is_none()));
        assert_eq!(b[3].percent, Some(90));
        assert!(snapshot(&vec![b' '; MAX_BYTES as usize + 1], 0).is_none());
        let data = format!("[{}]", vec![r#"{"name":"B"}"#; MAX_DEVICES + 1].join(","));
        assert_eq!(snapshot(data.as_bytes(), 0).unwrap().len(), MAX_DEVICES);
    }

    #[test]
    fn merges_preserve_endpoint_details_and_allow_live_native_fallback() {
        let mut rows = sample();
        let mut native = sample().remove(3);
        native.name = "buds".into();
        merge(&mut rows, native);
        assert_eq!(rows.len(), 5);
        assert!(!rows[4].detail.is_empty());
        let mut native = sample().remove(3);
        native.name = "OLD".into();
        merge(&mut rows, native);
        assert_eq!(rows.len(), 5);
        assert!(rows[0].live());
        assert_eq!(rows[0].kind, Kind::Keyboard);
        let mut rows = snapshot(br#"[{"name":"Model 7","percent":84}]"#, 0).unwrap();
        let mut native = sample().remove(3);
        native.name = "model 7".into();
        merge(&mut rows, native);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].kind, rows[0].current()), (Kind::Mouse, Some(84)));
    }

    #[test]
    fn controller_percentages_require_real_capacities() {
        for (left, cap, result) in [(0, 100, Some(0)), (2, 3, Some(67)), (i32::MAX, i32::MAX, Some(100)), (-1, 100, None), (200, 100, None), (0, 0, None), (0, -1, None)] {
            assert_eq!(ratio(left, cap), result);
        }
    }

    #[test]
    fn stopping_the_last_panel_clears_devices_and_ignores_pending_work() {
        let mut b = Batteries::default();
        assert_eq!(b.begin(0), None);
        assert!(b.enable(true));
        let generation = b.begin(0).unwrap();
        assert!(!b.enable(true));
        assert!(b.begin(0).is_none());
        assert!(b.enable(false));
        assert!(b.enable(true));
        assert!(!b.finish(Reading { generation, items: sample(), expires_at: None }));
        assert!(b.items.is_empty());
        let generation = b.begin(0).unwrap();
        assert!(b.finish(Reading { generation, items: sample(), expires_at: None }));
        assert_eq!(b.items.len(), 5);
        b.enable(false);
        assert!(b.items.is_empty() && b.begin(0).is_none());
    }

    #[test]
    fn an_open_panel_expires_early_without_waiting_for_the_next_minute() {
        let now = Date::new(2026, 11, 17).at(21 * 60 + 24) + 50;
        let data = br#"{"updated":"2026-11-17T21:21:55Z","devices":[{"name":"Test mouse","percent":5}]}"#;
        let mut b = Batteries::default();
        b.enable(true);
        let generation = b.begin(now).unwrap();
        let (items, expires) = parse_snapshot(data, now, now).unwrap();
        assert_eq!(expires, now + 5);
        assert!(b.finish(Reading { generation, items, expires_at: Some(expires) }));
        assert_eq!(b.row(&BatteryDisplay::default()).next().unwrap().1.unwrap().current(), Some(5));
        assert_eq!(b.next_ms(now), 5000);
        assert_eq!(b.next_ms(now + 5), 0);
        assert!(b.begin(now + 5).is_some());
        assert_eq!(b.count(&BatteryDisplay::default()), 0);
        assert_eq!(parse_snapshot(data, now, now - 179).unwrap().1, now + 1);
        assert!(parse_snapshot(data, now, now - 180).is_none());
    }

    #[test]
    fn snapshot_file_is_bounded_read_only_and_expires() -> std::io::Result<()> {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("desktop-bar-batteries-{}-{}.json", std::process::id(), util::now()));
        let mut f = std::fs::File::create_new(&path)?;
        let input = br#"{"version":1,"devices":[{"name":"Test","percent":48}]}"#;
        f.write_all(input)?;
        f.sync_all()?;
        assert_eq!(read_snapshot(&path).unwrap().0[0].percent, Some(48));
        f.set_modified(SystemTime::now() - Duration::from_secs(FRESH_SECONDS + 2))?;
        assert!(read_snapshot(&path).is_none());
        assert_eq!(std::fs::read(&path)?, input);
        drop(f);
        std::fs::remove_file(&path)?;
        assert!(read_snapshot(&path).is_none());
        Ok(())
    }
}
