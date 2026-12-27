//! Temporarily turn off banners for ordinary app senders. Windows still delivers
//! the toast to Notification Center and to the authorized listener. Never change
//! global notifications, focus, sounds, history or an app's Enabled switch.
use crate::util::reg_keys;
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::*;

const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
const BANNER: &str = "ShowBanner";
// Save only the original switch, in its own key, before the first change.
// This also works if the host is killed or the machine loses power.
const SAVED: &str = "DesktopBar.RestoreShowBanner.v1";
const ABSENT: u32 = 2;

fn regular_app(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    !id.is_empty()
        && !lower.starts_with("windows.")
        && !lower.starts_with("microsoft.windows")
        && !lower.starts_with("system.")
        && !lower.starts_with("microsoft.system")
        && ![
            "security",
            "defender",
            "sechealth",
            "antivirus",
            "firewall",
            "protection",
            "antimalware",
            "alarm",
            "emergency",
            "windowsupdate",
            "windowssecurity",
            "healthui",
            "screensketch",
            "snippingtool",
            r"\windows\system32",
            "reminder",
            "incomingcall",
        ]
        .iter()
        .any(|s| lower.contains(s))
}

struct SenderKey(HKEY);
impl Drop for SenderKey {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}
impl SenderKey {
    fn open(path: &str) -> Option<Self> {
        let mut h = HKEY::default();
        // Open existing keys only, never synthesize settings for absent apps.
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, KEY_QUERY_VALUE | KEY_SET_VALUE, &mut h) }.ok().ok()?;
        Some(Self(h))
    }
    /// A missing value means "use the Windows default". Reject unexpected
    /// types, short reads and access errors instead of treating them as defaults.
    fn value(&self, name: &str) -> Option<Option<u32>> {
        let (mut value, mut n) = (0u32, 4);
        match unsafe { RegGetValueW(self.0, PCWSTR::null(), &HSTRING::from(name), RRF_RT_REG_DWORD, None, Some(&mut value as *mut _ as _), Some(&mut n)) } {
            ERROR_SUCCESS if n == 4 => Some(Some(value)),
            ERROR_FILE_NOT_FOUND => Some(None),
            _ => None,
        }
    }
    fn set(&self, name: &str, value: u32) -> bool {
        unsafe { RegSetValueExW(self.0, &HSTRING::from(name), None, REG_DWORD, Some(&value.to_le_bytes())) }.is_ok()
    }
    fn remove(&self, name: &str) -> bool {
        unsafe { RegDeleteValueW(self.0, &HSTRING::from(name)) }.is_ok()
    }
    fn eligible(&self) -> bool {
        ["Enabled", "ShowInActionCenter"].iter().all(|n| matches!(self.value(n), Some(None | Some(1))))
            && ["AllowUrgentNotifications", "AllowNotificationsAboveLock", "Priority", "Rank", "BypassDnd", "AllowDuringDoNotDisturb"].iter().all(|n| matches!(self.value(n), Some(None | Some(0))))
    }
    fn sync(&self, enable: bool) {
        let Some(saved) = self.value(SAVED) else { return };
        if saved.is_none() && !enable {
            return;
        }
        let Some(current) = self.value(BANNER) else { return };
        if enable && self.eligible() {
            if saved.is_none() && matches!(current, None | Some(1)) && self.set(SAVED, current.unwrap_or(ABSENT)) {
                // A user edit made during the transition takes precedence.
                if self.value(BANNER) != Some(current) || !self.set(BANNER, 0) {
                    self.remove(SAVED);
                }
            }
        } else if let Some(previous @ (1 | ABSENT)) = saved {
            // Leave a user's explicit change made while we were running alone.
            if current != Some(0) || if previous == ABSENT { self.remove(BANNER) } else { self.set(BANNER, previous) } {
                self.remove(SAVED);
            }
        }
    }
}

fn sync(enable: bool) {
    for id in reg_keys(HKEY_CURRENT_USER, SETTINGS) {
        if let Some(sender) = SenderKey::open(&format!(r"{SETTINGS}\{id}")) {
            sender.sync(enable && regular_app(&id));
        }
    }
}

pub fn restore() {
    sync(false)
}

#[derive(Default)]
pub struct Banners {
    checked: Option<Instant>,
}
impl Banners {
    pub fn update(&mut self, enable: bool) {
        if enable {
            if self.checked.is_none_or(|t| t.elapsed() >= Duration::from_secs(15)) {
                sync(true);
                self.checked = Some(Instant::now());
            }
        } else if self.checked.take().is_some() {
            restore();
        }
    }
}
impl Drop for Banners {
    fn drop(&mut self) {
        self.update(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leave_system_and_sensitive_senders_to_windows() {
        for id in [
            "Windows.SystemToast.SecurityAndMaintenance",
            "Microsoft.Windows.SecHealthUI_8wekyb3d8bbwe!SecHealthUI",
            "Microsoft.WindowsAlarms!App",
            "Windows.Defender",
            "Vendor.Antivirus",
            "Windows.SystemToast.SystemUpdate",
            "Microsoft.ScreenSketch!App",
            "",
        ] {
            assert!(!regular_app(id), "{id}");
        }
        assert!(regular_app("Example.Mail"));
    }

    #[test]
    fn round_trip_only_in_an_isolated_key() {
        use crate::util;
        let path = format!(r"Software\DesktopBar.Tests\Banner-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
        assert!(SenderKey::open(&path).is_none());
        util::reg_set_u32(HKEY_CURRENT_USER, &path, "Enabled", 1).unwrap();
        let key = SenderKey::open(&path).unwrap();
        key.sync(true);
        assert_eq!(key.value(BANNER), Some(Some(0)));
        key.sync(true);
        assert_eq!(key.value(SAVED), Some(Some(ABSENT)));
        key.sync(false);
        assert_eq!(key.value(BANNER), Some(None));
        assert_eq!(key.value(SAVED), Some(None));
        assert!(key.set(BANNER, 1));
        key.sync(true);
        drop(key);
        let key = SenderKey::open(&path).unwrap();
        key.sync(false);
        assert_eq!(key.value(BANNER), Some(Some(1)));
        assert!(key.set(BANNER, 0));
        key.sync(true);
        key.sync(false);
        assert_eq!(key.value(BANNER), Some(Some(0)));
        assert_eq!(key.value(SAVED), Some(None));
        assert!(key.remove(BANNER));
        key.sync(true);
        assert!(key.set(BANNER, 1));
        key.sync(true);
        key.sync(false);
        assert_eq!(key.value(BANNER), Some(Some(1)));
        for (name, value) in [("ShowInActionCenter", 0), ("Enabled", 0), ("AllowUrgentNotifications", 1), ("Rank", 1)] {
            assert!(key.set(name, value));
            key.sync(true);
            assert_eq!(key.value(BANNER), Some(Some(1)));
            assert_eq!(key.value(SAVED), Some(None));
            assert!(key.remove(name));
        }
        drop(key);
        util::reg_delete_tree(HKEY_CURRENT_USER, &path);
    }
}
