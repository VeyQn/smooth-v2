/// The only cross-process interface is four one-bit events, scoped to this
/// session. The names contain no user name, application name or file path.
pub const EVENTS: [&str; 4] = ["stop", "ready", "tap", "claim"];

pub fn event_name(id: &str, index: usize) -> String {
    format!("Local\\DesktopBar.WinKey.{id}.{}", EVENTS[index])
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())
}
