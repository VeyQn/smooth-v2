//! Notifications that other apps show.
use crate::sqlite::Db;
use crate::Post;
use desktop_bar_core::looks::Looks;
use desktop_bar_core::toast::{face, lines, link, Face};
use std::collections::HashSet;
use std::ffi::CStr;
use std::fs::File;
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime};
use windows::core::*;
use windows::UI::Notifications::Management::*;
use windows::UI::Notifications::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub aumid: String,
    pub title: String,
    pub body: String,
    /// Seconds since 1970, UTC.
    pub at: i64,
    pub face: Option<Face>,
    /// Where a click leads, when the notification says so itself.
    pub link: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Windows does not let us read them.
    Denied,
    /// A transient platform failure. Restore native banners until a fresh list arrives.
    Unavailable,
    /// The authorized listener is still running and its snapshot is current.
    Ready,
    /// Everything there is, and which of it is new.
    All(Vec<Note>, Vec<u32>),
}
#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Look,
    Remove(u32),
    Clear,
}

/// The list that Windows itself keeps.
fn database() -> Option<PathBuf> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    local.is_absolute().then(|| local.join(r"Microsoft\Windows\Notifications\wpndatabase.db"))
}
type Stamp = (u64, SystemTime);
/// Changes whenever a notification comes or goes, and costs next to nothing to ask for. The time in the
/// folder lags behind, only an open file tells the real one.
fn stamp() -> Option<(Stamp, Option<Stamp>)> {
    let of = |p: PathBuf| {
        let m = File::open(p).ok()?.metadata().ok()?;
        Some((m.len(), m.modified().ok()?))
    };
    let db = database()?;
    // New entries go to a second file first, which is not always there.
    Some((of(db.clone())?, of(db.with_extension("db-wal"))))
}

/// Read them from the list that Windows itself keeps. The official way to the words of a notification brings
/// some builds of Windows 11 down, along with whoever asked, as soon as there are three of them. It also leaves
/// out the pictures. `None` when the list cannot be read or looks different than expected. `known` are those
/// from the last time.
fn read(ids: &[u32], known: &[Note]) -> Option<Vec<Note>> {
    const ONE: &CStr = c"SELECT n.Payload, h.PrimaryId, n.ArrivalTime FROM Notification n JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Id = ?1 ORDER BY n.ArrivalTime DESC LIMIT 1";
    let db = Db::open(&database()?)?;
    let mut out = vec![];
    for id in ids {
        let Some([xml, sender, at]) = db.rows(ONE, *id as i64)?.pop().and_then(|r| <[String; 3]>::try_from(r).ok()) else { continue };
        let mut lines = lines(&xml);
        let title = if lines.is_empty() { String::new() } else { lines.remove(0) };
        out.push(Note {
            id: *id,
            app: known.iter().find(|n| n.aumid == sender).map_or_else(|| crate::apps::sender_name(&sender), |n| n.app.clone()),
            aumid: sender,
            title,
            body: lines.join("\n"),
            at: at.parse::<i64>().unwrap_or(0) / 10_000_000 - 11_644_473_600,
            face: face(&xml),
            link: link(&xml),
        });
    }
    Some(out)
}
/// The official way, in case the other one stops working.
fn ask(n: &UserNotification) -> Result<Note> {
    // Windows does not say who sent it when the program was not installed as a package.
    let info = n.AppInfo().ok();
    let mut lines = vec![];
    for b in n.Notification()?.Visual()?.Bindings()? {
        for t in b.GetTextElements()? {
            let t = t.Text()?.to_string();
            if !t.trim().is_empty() {
                lines.push(t.trim().to_string());
            }
        }
    }
    let title = if lines.is_empty() { String::new() } else { lines.remove(0) };
    Ok(Note {
        id: n.Id()?,
        app: info.as_ref().and_then(|i| i.DisplayInfo().ok()?.DisplayName().ok()).map(|s| s.to_string()).unwrap_or_default(),
        aumid: info.and_then(|i| i.AppUserModelId().ok()).map(|s| s.to_string()).unwrap_or_default(),
        title,
        body: lines.join("\n"),
        at: n.CreationTime()?.UniversalTime / 10_000_000 - 11_644_473_600,
        face: None,
        link: None,
    })
}

/// Removing or clearing a notification through the listener does not always take: Windows keeps handing
/// the same ones back, so they would reappear. We remember the ids the user got rid of and leave them out
/// until Windows drops them for good. `present` are the ids it lists now; `cleared` means the user just
/// cleared everything.
fn still_gone(gone: &mut HashSet<u32>, present: &[u32], cleared: bool) {
    if cleared {
        gone.extend(present.iter().copied());
    }
    // Once Windows forgets one, so do we, so a later notification may reuse its id.
    gone.retain(|id| present.contains(id));
}

// The WinRT object is apartment-bound on Windows 11, even though its
// generated Rust bindings permit Send. Obtain it on the thread that will
// actually call GetAccessStatus, GetNotificationsAsync and RemoveNotification.
fn local_listener() -> Result<UserNotificationListener> {
    UserNotificationListener::Current()
}

fn access_failure(status: Result<UserNotificationListenerAccessStatus>) -> Event {
    match status {
        Ok(UserNotificationListenerAccessStatus::Denied | UserNotificationListenerAccessStatus::Unspecified) => Event::Denied,
        _ => Event::Unavailable,
    }
}

pub fn start(post: Post<Event>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let Ok(l) = local_listener() else {
        post(Event::Unavailable);
        return tx;
    };
    // Start the permission prompt on the UI thread, then wait off-thread. Never re-prompt a denial.
    let prompt = match l.GetAccessStatus() {
        Ok(UserNotificationListenerAccessStatus::Unspecified) => l.RequestAccessAsync().ok(),
        _ => None,
    };
    drop(l);
    crate::util::thread("notifications", move || {
        if let Some(prompt) = prompt {
            let _ = prompt.join();
        }
        let allowed = |s: &Result<UserNotificationListenerAccessStatus>| matches!(s, Ok(UserNotificationListenerAccessStatus::Allowed));
        let Ok(l) = local_listener() else {
            post(Event::Unavailable);
            return;
        };
        let status = l.GetAccessStatus();
        let mut granted = allowed(&status);
        if !granted {
            post(access_failure(status));
        }
        let mut last: Vec<Note> = vec![];
        // What there was at the last look, words or not.
        let (mut looked, mut late): (Vec<u32>, u32) = (vec![], 0);
        let mut seen: Option<HashSet<u32>> = None;
        // The ones the user removed or cleared, kept out until Windows stops listing them.
        let mut gone: HashSet<u32> = HashSet::new();
        // Still to be done, if the look right after it fails.
        let (mut cleared, mut forced) = (false, false);
        let mut looks = Looks::default();
        let mut online = false;
        let mut reported = std::time::Instant::now();

        loop {
            // The change event only works for packaged apps, so look every now and then. Every notification
            // there is costs several calls into another process, so ask first whether anything was written.
            let request = rx.recv_timeout(Duration::from_millis(1500));
            if matches!(request, Err(RecvTimeoutError::Disconnected)) {
                break;
            }
            // Windows permission can be revoked while the shell is running.
            // Check it before reading even file timestamps, and discard the previous list on denial.
            let status = l.GetAccessStatus();
            if !allowed(&status) {
                if granted {
                    granted = false;
                    last.clear();
                    looked.clear();
                    gone.clear();
                    seen = None;
                    (cleared, forced, late) = (false, false, 0);
                    online = false;
                    post(access_failure(status));
                } else if matches!(request, Ok(Cmd::Look)) {
                    post(access_failure(status));
                }
                continue;
            }
            if !granted {
                granted = true;
                looks.again();
            }
            match request {
                Ok(Cmd::Remove(id)) => {
                    let _ = l.RemoveNotification(id);
                    gone.insert(id);
                    forced = true;
                    looks.again();
                }
                Ok(Cmd::Clear) => {
                    let _ = l.ClearNotifications();
                    (cleared, forced) = (true, true);
                    looks.again();
                }
                Ok(Cmd::Look) => looks.again(),
                Err(RecvTimeoutError::Timeout) => {}
                Err(_) => break,
            }
            // Before the look: what is written during it counts for the next one.
            if !looks.due(stamp()) {
                if online && reported.elapsed() >= Duration::from_secs(5) {
                    post(Event::Ready);
                    reported = std::time::Instant::now();
                }
                continue;
            }
            let Ok(list) = l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join()) else {
                if online || seen.is_none() {
                    post(Event::Unavailable);
                }
                online = false;
                looks.again();
                continue;
            };
            if !allowed(&l.GetAccessStatus()) {
                continue;
            }
            let ids: Vec<u32> = (&list).into_iter().filter_map(|n| n.Id().ok()).collect();
            still_gone(&mut gone, &ids, cleared);
            cleared = false;
            if !forced && seen.is_some() && ids.len() == looked.len() && ids.iter().all(|i| looked.contains(i)) {
                if !online || reported.elapsed() >= Duration::from_secs(5) || matches!(request, Ok(Cmd::Look)) {
                    post(Event::Ready);
                    reported = std::time::Instant::now();
                }
                online = true;
                continue;
            }
            let mut now = match read(&ids, &last) {
                Some(v) => v,
                None if late < 5 => {
                    late += 1;
                    looks.again();
                    continue;
                }
                None => list.into_iter().filter_map(|n| ask(&n).ok()).collect(),
            };
            if !allowed(&l.GetAccessStatus()) {
                continue;
            }
            // One that is not written down yet is there the next time. If it never is, that is that.
            late = if now.len() < ids.len() && late < 5 { late + 1 } else { 0 };
            looked = if late == 0 {
                ids
            } else {
                looks.again();
                vec![]
            };
            forced = false;
            now.retain(|n| !n.title.is_empty() || !n.body.is_empty());
            // Leave out the ones the user got rid of, so a closed panel stays cleared.
            now.retain(|n| !gone.contains(&n.id));
            now.sort_by_key(|n| std::cmp::Reverse(n.at));
            let ids: HashSet<u32> = now.iter().map(|n| n.id).collect();
            // What was there before we started is not news.
            let new = seen.as_ref().map_or(vec![], |s| ids.difference(s).copied().collect());
            seen = Some(ids);
            if !online || now != last {
                last = now.clone();
                post(Event::All(now, new));
                reported = std::time::Instant::now();
            } else if reported.elapsed() >= Duration::from_secs(5) {
                post(Event::Ready);
                reported = std::time::Instant::now();
            }
            online = true;
        }
    });
    let _ = tx.send(Cmd::Look);
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_errors_are_not_reported_as_privacy_denials() {
        assert_eq!(access_failure(Err(Error::from_hresult(windows::Win32::Foundation::RPC_E_WRONG_THREAD))), Event::Unavailable);
        assert_eq!(access_failure(Ok(UserNotificationListenerAccessStatus::Denied)), Event::Denied);
    }

    #[test]
    fn cleared_notifications_stay_gone_until_windows_drops_them() {
        let mut gone = HashSet::new();
        // The user clears while 1, 2 and 3 are listed: all are remembered.
        still_gone(&mut gone, &[1, 2, 3], true);
        assert_eq!(gone, HashSet::from([1, 2, 3]));
        // Windows keeps handing the same ones back: still left out, so the reopened panel is empty.
        still_gone(&mut gone, &[3, 2, 1], false);
        assert_eq!(gone, HashSet::from([1, 2, 3]));
        // Windows finally drops 2: forgotten, the other two stay out.
        still_gone(&mut gone, &[1, 3], false);
        assert_eq!(gone, HashSet::from([1, 3]));
        // A genuinely new notification is not held back.
        still_gone(&mut gone, &[1, 3, 4], false);
        assert!(!gone.contains(&4));
        // Once they all leave, nothing is remembered and an id may be reused.
        still_gone(&mut gone, &[], false);
        assert!(gone.is_empty());
    }

    #[test]
    fn one_removed_notification_does_not_come_back() {
        // The user dismissed 7 while 7 and 8 were listed.
        let mut gone = HashSet::from([7]);
        still_gone(&mut gone, &[7, 8], false);
        assert!(gone.contains(&7), "held back while Windows still lists it");
        still_gone(&mut gone, &[8], false);
        assert!(gone.is_empty(), "forgotten once Windows drops it");
    }
}
