//! Cross-PC appearance and panel behavior. This is a separate format from
//! a layout and deliberately cannot carry arbitrary configuration fields.
use crate::config::{Bar, Config, Edge, Glass, Hide, MotionSpeed, MotionStyle, Size, Theme};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BarStyle {
    format: u8,
    size: Size,
    /// Left out when normal, so that versions without it can read the file.
    #[serde(default, skip_serializing_if = "is_normal")]
    panel_size: Size,
    #[serde(default, skip_serializing_if = "is_normal")]
    alt_tab_size: Size,
    edge: Edge,
    floating_panels: bool,
    #[serde(default)]
    auto_close_panels: bool,
    hide: Hide,
    reserve_space: bool,
    icon_size: f32,
    magnify: bool,
    labels: bool,
    theme: Theme,
    glass: Glass,
    tint: f32,
    accent: String,
    style: MotionStyle,
    speed: MotionSpeed,
    /// Left out when on, for the same reason.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    animations: bool,
    #[serde(default = "on", skip_serializing_if = "is_on")]
    hover_animations: bool,
    #[serde(default = "on", skip_serializing_if = "is_on")]
    click_animations: bool,
    #[serde(default = "on", skip_serializing_if = "is_on")]
    start_turn: bool,
    marquee: bool,
    album_colour: bool,
}

fn on() -> bool {
    true
}
fn is_on(b: &bool) -> bool {
    *b
}
fn is_normal(s: &Size) -> bool {
    *s == Size::Normal
}

impl BarStyle {
    pub fn capture(c: &Config) -> Self {
        let b = &c.bar;
        let l = &c.look;
        let accent = match l.accent.as_str() {
            "windows" => "windows".into(),
            s => {
                let hex = s.trim().trim_start_matches('#');
                if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    format!("#{hex}")
                } else {
                    String::new()
                }
            }
        };
        Self {
            format: 1,
            size: c.general.size,
            panel_size: c.general.panel_size,
            alt_tab_size: c.general.alt_tab_size,
            edge: b.edge,
            floating_panels: b.floating_panels,
            auto_close_panels: b.auto_close_panels,
            hide: b.hide,
            reserve_space: b.reserve_space,
            icon_size: b.icon_size,
            labels: b.labels,
            magnify: b.magnify,
            theme: l.theme,
            glass: l.glass,
            tint: l.tint,
            accent,
            style: l.style,
            speed: l.speed,
            animations: l.animations,
            hover_animations: l.hover_animations,
            click_animations: l.click_animations,
            start_turn: l.start_turn,
            marquee: l.marquee,
            album_colour: l.album_colour,
        }
    }

    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let p: Self = serde_json::from_slice(bytes).ok()?;
        let colour = matches!(p.accent.as_str(), "" | "windows") || p.accent.strip_prefix('#').is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
        (p.format == 1 && (0.3..=0.95).contains(&p.tint) && colour && (Bar::ICON_SIZE_MIN..=Bar::ICON_SIZE_MAX).contains(&p.icon_size) && p.icon_size.fract() == 0.0).then_some(p)
    }

    pub fn apply(self, c: &mut Config) {
        c.general.size = self.size;
        c.general.panel_size = self.panel_size;
        c.general.alt_tab_size = self.alt_tab_size;
        let b = &mut c.bar;
        b.edge = self.edge;
        b.floating_panels = self.floating_panels;
        b.auto_close_panels = self.auto_close_panels;
        b.hide = self.hide;
        b.reserve_space = self.reserve_space;
        b.icon_size = self.icon_size;
        b.magnify = self.magnify;
        b.labels = self.labels;
        let l = &mut c.look;
        l.theme = self.theme;
        l.glass = self.glass;
        l.tint = self.tint;
        l.accent = self.accent;
        l.style = self.style;
        l.speed = self.speed;
        l.animations = self.animations;
        l.hover_animations = self.hover_animations;
        l.click_animations = self.click_animations;
        l.start_turn = self.start_turn;
        l.marquee = self.marquee;
        l.album_colour = self.album_colour;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arrange::Preset;
    use serde_json::json;

    #[test]
    fn a_shared_style_changes_only_its_own_fields_and_can_be_undone() {
        let mut source = Config::default();
        source.general.name = "private name".into();
        source.look.font = "private font".into();
        source.bar.pins = Some(vec![r"C:\example.exe".into()]);
        source.bar.use_preset("Private display", Preset::Mac);
        source.feeds.screen_time = true;
        source.bar.edge = Edge::Bottom;
        source.bar.auto_close_panels = true;
        source.general.size = Size::Veyqn;
        source.general.panel_size = Size::Large;
        source.general.alt_tab_size = Size::Larger;
        source.look.glass = Glass::Solid;
        source.look.hover_animations = false;
        source.look.start_turn = false;
        source.look.accent = "#ff12ab".into();
        let p = BarStyle::capture(&source);
        let json = serde_json::to_string_pretty(&p).unwrap();
        for private in ["private", "Private", "example", "screen_time", "feeds", "clipboard", "auto_update", "pins", "font", "layouts", "exes"] {
            assert!(!json.contains(private));
        }
        let mut destination = Config::default();
        destination.general.auto_update = false;
        destination.general.replace_taskbar = false;
        destination.bar.all_screens = false;
        destination.look.font = "Other".into();
        destination.bar.use_preset("Different", Preset::Mac);
        let before = destination.clone();
        let undo = BarStyle::capture(&before);
        BarStyle::parse(json.as_bytes()).unwrap().apply(&mut destination);
        assert_eq!(BarStyle::capture(&destination), p);
        assert!(!destination.feeds.screen_time);
        undo.apply(&mut destination);
        assert_eq!(before, destination);
    }

    #[test]
    fn earlier_styles_keep_manual_dismissal() {
        let mut old = serde_json::to_value(BarStyle::capture(&Config::default())).unwrap();
        old.as_object_mut().unwrap().remove("auto_close_panels");
        assert!(!BarStyle::parse(&serde_json::to_vec(&old).unwrap()).unwrap().auto_close_panels);
    }

    #[test]
    fn reject_unsupported_or_unrelated_fields_and_out_of_range_values() {
        let good = serde_json::to_value(BarStyle::capture(&Config::default())).unwrap();
        for (key, value) in [
            ("format", json!(2)),
            ("accent", json!("file:///profile")),
            ("icon_size", json!(1000)),
            ("icon_size", json!(22.4)),
            ("tint", json!(0.1)),
            ("feeds", json!({})),
            ("auto_update", json!(true)),
        ] {
            let mut candidate = good.clone();
            candidate[key] = value;
            assert!(BarStyle::parse(&serde_json::to_vec(&candidate).unwrap()).is_none());
        }
        assert!(BarStyle::parse(br#"{}"#).is_none());
    }
}
