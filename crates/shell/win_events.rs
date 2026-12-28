/// A launch advertises its nonce on the host window only until the helper
/// connects. No parameters, command line or file path come from the task.
pub const WITH_BAR: &str = "--with-desktop-bar";
pub const NONCE: [&str; 2] = ["DesktopBar.WinKey.v1.High", "DesktopBar.WinKey.v1.Low"];

/// Four one-bit events and a lifetime mutex, all session-local.
pub const EVENTS: [&str; 4] = ["stop", "ready", "tap", "claim"];

pub fn lifetime(id: &str) -> String {
    format!("Local\\DesktopBar.WinKey.{id}.alive")
}

pub fn event_name(id: &str, index: usize) -> String {
    format!("Local\\DesktopBar.WinKey.{id}.{}", EVENTS[index])
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())
}
