//! Explicit totals published in a messaging app's cached title or tray tip.
//! An attention symbol or a number in a conversation name isn't a count.

// Exact executable stems and display names. The text must never identify
// the app on its own: a browser tab can have exactly the same title.
const APPS: &[&[&str]] = &[
    &["Discord", "DiscordPTB", "Discord PTB", "DiscordCanary", "Discord Canary"],
    &["Telegram", "Telegram Desktop"],
    &["WhatsApp", "WhatsApp Beta", "WhatsAppBeta", "WhatsApp.Root"],
    &["Signal", "Signal Beta"],
    &["Slack"],
    &["Teams", "ms-teams", "Microsoft Teams", "Microsoft Teams (work or school)"],
    &["Messenger", "Facebook Messenger"],
    &["Skype"],
    &["Viber"],
    &["WeChat"],
];
const SEPARATORS: [char; 7] = ['|', ':', '-', '–', '—', '•', '\n'];

fn count(token: &str) -> Option<u32> {
    if token.starts_with('0') || !token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    token.parse().ok()
}

// Match the entire status, never search for digits inside a longer sentence.
fn status(text: &str) -> Option<u32> {
    let text = text.trim();
    let mut words = text.strip_suffix('.').unwrap_or(text).split_whitespace();
    let mut number = words.next()?;
    if number.eq_ignore_ascii_case("you") && words.next()?.eq_ignore_ascii_case("have") {
        number = words.next()?;
    }
    if !words.next()?.eq_ignore_ascii_case("unread") {
        return None;
    }
    if let Some(noun) = words.next() {
        let valid = ["message", "messages", "chat", "chats", "mention", "mentions", "notification", "notifications"];
        if !valid.iter().any(|n| noun.eq_ignore_ascii_case(n)) || words.next().is_some() {
            return None;
        }
    }
    count(number)
}

pub(crate) fn explicit(exe: &str, text: &str) -> Option<u32> {
    let file = exe.trim().rsplit(['\\', '/']).next()?;
    let name = match file.rsplit_once('.') {
        Some((stem, ext)) if ext.eq_ignore_ascii_case("exe") => stem,
        _ => file,
    };
    let app = APPS.iter().find(|aliases| aliases.iter().any(|alias| name.eq_ignore_ascii_case(alias)))?;
    let branded = |s: &str| app.iter().any(|alias| s.trim().eq_ignore_ascii_case(alias));
    let text = text.trim();

    // "(3) WhatsApp" or "(3) #general | Team - Discord".
    if let Some((number, title)) = text.strip_prefix('(').and_then(|s| s.split_once(')')) {
        let mut parts = title.split(SEPARATORS);
        if branded(parts.next()?) || parts.next_back().is_some_and(branded) {
            return count(number);
        }
        return None;
    }

    // Only the app's name may precede a trailing count.
    if let Some((label, number)) = text.strip_suffix(')').and_then(|s| s.rsplit_once('(')) {
        if branded(label) {
            return count(number);
        }
    }
    match text.split_once(SEPARATORS) {
        // Don't treat a minus sign as a title separator.
        Some((label, tip)) if text[label.len()..].starts_with('-') && tip.starts_with(|c: char| c.is_ascii_digit()) => None,
        Some((label, tip)) if branded(label) => status(tip),
        Some((tip, label)) if branded(label) => status(tip),
        Some(_) => None,
        None => status(text),
    }
}

#[cfg(test)]
mod tests {
    use super::explicit;

    #[test]
    fn matches_the_app_and_the_count_position() {
        for (exe, title, count) in [
            (r"C:\Program Files\WhatsApp\WhatsApp.Root.EXE", "(12) WhatsApp", 12),
            ("DiscordCanary.exe", "(3) #general | Team - Discord", 3),
            ("telegram desktop", " Telegram (42) ", 42),
            ("C:/Apps/Signal.exe", "Signal (1)", 1),
            ("ms-teams.exe", "(7) Chat | Microsoft Teams", 7),
        ] {
            assert_eq!(explicit(exe, title), Some(count), "{title}");
        }
    }

    #[test]
    fn accepts_only_complete_unread_statuses() {
        for (exe, tip, count) in [
            ("Discord", "9 unread", 9),
            ("Telegram.exe", "Telegram Desktop\r\nYou have 107 unread messages.", 107),
            ("Slack", "Slack: 1 unread mention", 1),
            ("WhatsApp", "2 UNREAD CHATS — WhatsApp", 2),
            ("Signal", "Signal • 6 unread notifications", 6),
        ] {
            assert_eq!(explicit(exe, tip), Some(count), "{tip}");
        }
    }

    #[test]
    fn ignores_other_apps_and_unrelated_numbers() {
        for exe in ["", "chrome.exe", "msedge", "DiscordHelper.exe", r"C:\Discord\Update.exe", "Discord.exe.bak"] {
            assert_eq!(explicit(exe, "(7) Discord"), None);
            assert_eq!(explicit(exe, "5 unread messages"), None);
        }
        for tip in ["(3) Telegram", "(4) planning", "Team (4) - Discord", "Discord | Bob (3)", "Build 5 unread messages", "3 unread articles", "1 unread message from Jo", "Discord: 4 new messages"] {
            assert_eq!(explicit("Discord", tip), None, "{tip}");
        }
        for tip in ["• general - Team - Slack", "* Slack", "#release-2026 - Slack", "Slack (0)", "(-1) Slack", "(+1) Slack", "(09) Slack", "(99+) Slack", "Slack -3 unread", "4294967296 unread"] {
            assert_eq!(explicit("Slack", tip), None, "{tip}");
        }
    }
}
