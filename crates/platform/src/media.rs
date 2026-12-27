//! What is playing, from whichever app plays it.
use crate::image::{self, Pixels};
use crate::Post;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;
use windows::core::*;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Storage::Streams::*;

type Session = GlobalSystemMediaTransportControlsSession;
type Manager = GlobalSystemMediaTransportControlsSessionManager;

#[derive(Clone, Debug)]
pub struct Track {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub cover: Option<Arc<Pixels>>,
    pub playing: bool,
    /// Seconds at the moment `at`.
    pub position: f64,
    pub duration: f64,
    pub at: Instant,
    pub can_next: bool,
    pub can_prev: bool,
    pub can_seek: bool,
    /// How many apps offer something to play.
    pub sources: usize,
}
impl Track {
    pub fn now(&self) -> f64 {
        let p = self.position + if self.playing { self.at.elapsed().as_secs_f64() } else { 0.0 };
        if self.duration > 0.0 {
            p.min(self.duration)
        } else {
            p
        }
    }
}
impl PartialEq for Track {
    fn eq(&self, o: &Self) -> bool {
        let same_cover = match (&self.cover, &o.cover) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        same_cover
            && (&self.app, &self.title, &self.artist, self.playing, self.duration, self.can_next, self.can_prev, self.can_seek, self.sources)
                == (&o.app, &o.title, &o.artist, o.playing, o.duration, o.can_next, o.can_prev, o.can_seek, o.sources)
            && (self.now() - o.now()).abs() < 1.5
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    /// Subscribe to Windows media sessions only while the music controls are enabled.
    Enabled(bool),
    /// Sessions came or went; look again.
    Sessions,
    /// Something about the current one changed.
    Changed,
    /// Title or cover changed.
    Song,
    Toggle,
    Next,
    Prev,
    Seek(f64),
    /// Follow the next app that has something to play.
    Other,
    Players,
    Preview(u64, Button),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Previous,
    Play,
    Pause,
    Next,
}

/// Window previews need only the transport state, even for players that are not current.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub key: u64,
    pub app: String,
    pub playing: bool,
    pub can_play_pause: bool,
    pub can_prev: bool,
    pub can_next: bool,
}

struct Transport {
    key: u64,
    app: String,
    session: Session,
    token: i64,
}
impl Transport {
    fn new(key: u64, session: Session, tx: &Sender<Cmd>) -> Result<Self> {
        let app = session.SourceAppUserModelId()?.to_string();
        let tx = tx.clone();
        let token = session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx.send(Cmd::Players);
            Ok(())
        }))?;
        Ok(Self { key, app, session, token })
    }

    fn state(&self) -> Result<Player> {
        let info = self.session.GetPlaybackInfo()?;
        let c = info.Controls()?;
        let playing = info.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        Ok(Player {
            key: self.key,
            app: self.app.clone(),
            playing,
            can_play_pause: c.IsPlayPauseToggleEnabled()? || if playing { c.IsPauseEnabled()? } else { c.IsPlayEnabled()? },
            can_prev: c.IsPreviousEnabled()?,
            can_next: c.IsNextEnabled()?,
        })
    }

    fn press(&self, button: Button) -> Result<()> {
        let s = &self.session;
        let info = s.GetPlaybackInfo()?;
        let c = info.Controls()?;
        let playing = info.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        match button {
            Button::Previous if c.IsPreviousEnabled()? => {
                s.TrySkipPreviousAsync()?;
            }
            Button::Next if c.IsNextEnabled()? => {
                s.TrySkipNextAsync()?;
            }
            Button::Pause if playing && c.IsPauseEnabled()? => {
                s.TryPauseAsync()?;
            }
            Button::Play if !playing && c.IsPlayEnabled()? => {
                s.TryPlayAsync()?;
            }
            Button::Play | Button::Pause if playing == (button == Button::Pause) && c.IsPlayPauseToggleEnabled()? => {
                s.TryTogglePlayPauseAsync()?;
            }
            _ => {}
        }
        Ok(())
    }
}
impl Drop for Transport {
    fn drop(&mut self) {
        let _ = self.session.RemovePlaybackInfoChanged(self.token);
    }
}

const TICKS: f64 = 1e7;

fn cover(r: &IRandomAccessStreamReference) -> Option<Pixels> {
    let s = r.OpenReadAsync().ok()?.join().ok()?;
    let n = s.Size().ok()?;
    if n == 0 || n > 20_000_000 {
        return None;
    }
    let rd = DataReader::CreateDataReader(&s.GetInputStreamAt(0).ok()?).ok()?;
    rd.LoadAsync(n as u32).ok()?.join().ok()?;
    let mut b = vec![0u8; n as usize];
    rd.ReadBytes(&mut b).ok()?;
    // The largest cover is 104 DIPs in a minimized player's preview.
    // This still gives it over 2x resolution, including on the home panel.
    image::decode(&b, 256).ok()
}

struct Watch {
    session: Session,
    tokens: [Option<i64>; 3],
}
impl Watch {
    fn new(session: Session, tx: &Sender<Cmd>) -> Result<Watch> {
        let send = |c: Cmd| {
            let tx = tx.clone();
            move || {
                let _ = tx.send(c);
                Ok(())
            }
        };
        let (a, b, c) = (send(Cmd::Song), send(Cmd::Changed), send(Cmd::Changed));
        // Store each registration immediately so a later failure also detaches the earlier handlers.
        let mut watch = Self { session, tokens: [None; 3] };
        watch.tokens[0] = Some(watch.session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| a()))?);
        watch.tokens[1] = Some(watch.session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| b()))?);
        watch.tokens[2] = Some(watch.session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| c()))?);
        Ok(watch)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(id) = self.tokens[0] {
            let _ = self.session.RemoveMediaPropertiesChanged(id);
        }
        if let Some(id) = self.tokens[1] {
            let _ = self.session.RemovePlaybackInfoChanged(id);
        }
        if let Some(id) = self.tokens[2] {
            let _ = self.session.RemoveTimelinePropertiesChanged(id);
        }
    }
}

fn read(s: &Session, song: &(String, String, Option<Arc<Pixels>>), sources: usize) -> Result<Track> {
    let i = s.GetPlaybackInfo()?;
    let c = i.Controls()?;
    let t = s.GetTimelineProperties()?;
    let playing = i.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
    let end = t.EndTime()?.Duration as f64 / TICKS - t.StartTime()?.Duration as f64 / TICKS;
    // The position is as old as its timestamp says.
    let stamp = t.LastUpdatedTime()?.UniversalTime as f64 / TICKS - 11_644_473_600.0;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let age = if playing && stamp > 1e9 { (now - stamp).clamp(0.0, 6.0 * 3600.0) } else { 0.0 };
    Ok(Track {
        app: s.SourceAppUserModelId()?.to_string(),
        title: song.0.clone(),
        artist: song.1.clone(),
        cover: song.2.clone(),
        playing,
        position: (t.Position()?.Duration as f64 / TICKS + age).max(0.0),
        duration: end.max(0.0),
        at: Instant::now(),
        can_next: c.IsNextEnabled()?,
        can_prev: c.IsPreviousEnabled()?,
        can_seek: c.IsPlaybackPositionEnabled()? && end > 0.0,
        sources,
    })
}

pub fn start(enabled: bool, post: Post<Option<Track>>, post_players: Post<Vec<Player>>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    if enabled {
        let _ = tx.send(Cmd::Enabled(true));
    }
    let own = tx.clone();
    crate::util::thread("media", move || {
        let mut sequence = 0;
        while wait_enabled(&rx) {
            monitor(&rx, &own, &post, &post_players, &mut sequence);
            post(None);
            post_players(Vec::new());
        }
    });
    tx
}

/// While disabled, ignore even delayed Windows callbacks and stale controls.
fn wait_enabled(rx: &Receiver<Cmd>) -> bool {
    rx.iter().any(|cmd| cmd == Cmd::Enabled(true))
}

// Windows can keep a paused browser tab as its current session after a
// different player starts. Respect a manual choice until that player exits.
fn preferred_session(picked: Option<usize>, current: Option<usize>, playing: &[bool]) -> Option<usize> {
    let valid = |&i: &usize| i < playing.len();
    let current = current.filter(valid);
    picked.filter(valid).or_else(|| current.filter(|&i| playing[i])).or_else(|| playing.iter().position(|&p| p)).or(current).or_else(|| (!playing.is_empty()).then_some(0))
}

fn monitor(rx: &Receiver<Cmd>, own: &Sender<Cmd>, post: &Post<Option<Track>>, post_players: &Post<Vec<Player>>, sequence: &mut u64) {
    let Ok(m) = Manager::RequestAsync().and_then(|a| a.join()) else { return };
    let send = own.clone();
    let current = m.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
        let _ = send.send(Cmd::Sessions);
        Ok(())
    }));
    let send = own.clone();
    let sessions = m.SessionsChanged(&TypedEventHandler::new(move |_, _| {
        let _ = send.send(Cmd::Sessions);
        Ok(())
    }));
    let mut watch: Option<Watch> = None;
    let mut picked: Option<String> = None;
    let mut song = (String::new(), String::new(), None);
    let mut last: Option<Track> = None;
    let mut cmd = Cmd::Sessions;
    let mut transports = Vec::new();
    let mut players = Vec::new();
    let mut all: Vec<Session> = vec![];
    while cmd != Cmd::Enabled(false) {
        if cmd == Cmd::Sessions {
            all = m.GetSessions().map(|v| v.into_iter().collect()).unwrap_or_default();
            // A stale preview click must never control a replacement session.
            transports = all
                .iter()
                .filter_map(|s| {
                    *sequence += 1;
                    Transport::new(*sequence, s.clone(), own).ok()
                })
                .collect();
        }
        if let Cmd::Preview(key, button) = cmd {
            if let Some(p) = transports.iter().find(|p| p.key == key) {
                let _ = p.press(button);
            }
        }
        if matches!(cmd, Cmd::Sessions | Cmd::Players) {
            let next: Vec<_> = transports.iter().filter_map(|p| p.state().ok()).collect();
            if players != next {
                players = next;
                post_players(players.clone());
            }
        }
        let name = |s: &Session| s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default();
        if cmd == Cmd::Other && all.len() > 1 {
            let at = watch.as_ref().and_then(|w| all.iter().position(|s| name(s) == name(&w.session))).unwrap_or(0);
            picked = Some(name(&all[(at + 1) % all.len()]));
        }
        if matches!(cmd, Cmd::Sessions | Cmd::Other | Cmd::Players) || watch.is_none() {
            let current = m.GetCurrentSession().ok();
            let index = current.as_ref().and_then(|c| all.iter().position(|s| s == c));
            let manual = picked.as_ref().and_then(|p| all.iter().position(|s| name(s) == *p));
            if manual.is_none() {
                picked = None;
            }
            let playing: Vec<_> = all.iter().map(|s| s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).ok() == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)).collect();
            let chosen = preferred_session(manual, index, &playing).map(|i| all[i].clone()).or(current);
            let same = matches!((&watch, &chosen), (Some(w), Some(c)) if w.session == *c);
            if !same {
                // Never reuse the previous player’s title or art if the new one is unavailable.
                song = Default::default();
                watch = chosen.and_then(|c| Watch::new(c, own).ok());
                cmd = Cmd::Song;
            }
        }
        if let Some(w) = &watch {
            let s = &w.session;
            let _ = match cmd {
                Cmd::Toggle => s.TryTogglePlayPauseAsync().map(|_| ()),
                Cmd::Next => s.TrySkipNextAsync().map(|_| ()),
                Cmd::Prev => s.TrySkipPreviousAsync().map(|_| ()),
                Cmd::Seek(t) => s.TryChangePlaybackPositionAsync((t * TICKS) as i64).map(|_| ()),
                _ => Ok(()),
            };
            if cmd == Cmd::Song {
                if let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|a| a.join()) {
                    let title = p.Title().map(|t| t.to_string()).unwrap_or_default();
                    let artist = p.Artist().map(|t| t.to_string()).unwrap_or_default();
                    let new = p.Thumbnail().ok().and_then(|t| cover(&t));
                    // Keep the same picture object when nothing changed, so nothing is redrawn.
                    let keep = song.0 == title && song.1 == artist && song.2.as_deref() == new.as_ref();
                    if !keep {
                        song = (title, artist, new.map(Arc::new));
                    }
                }
            }
        } else {
            song = Default::default();
        }
        let now = watch.as_ref().and_then(|w| read(&w.session, &song, all.len()).ok()).filter(|t| !t.title.is_empty());
        if now != last {
            last = now.clone();
            post(now);
        }
        cmd = match rx.recv() {
            Ok(c) => c,
            Err(_) => break,
        };
        // Players announce every change several times over.
        while cmd == Cmd::Changed {
            match rx.try_recv() {
                Ok(c) => cmd = c,
                Err(_) => break,
            }
        }
    }
    if let Ok(id) = current {
        let _ = m.RemoveCurrentSessionChanged(id);
    }
    if let Ok(id) = sessions {
        let _ = m.RemoveSessionsChanged(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_music_wins_over_a_paused_current_tab_unless_explicitly_selected() {
        assert_eq!(preferred_session(None, Some(0), &[false, true]), Some(1));
        assert_eq!(preferred_session(Some(0), Some(1), &[false, true]), Some(0));
        assert_eq!(preferred_session(None, Some(1), &[true, true]), Some(1));
        assert_eq!(preferred_session(None, None, &[false, true]), Some(1));
        assert_eq!(preferred_session(Some(3), Some(0), &[false]), Some(0));
        assert_eq!(preferred_session(None, None, &[]), None);
    }

    #[test]
    fn disabled_media_ignores_late_callbacks_and_player_commands() {
        let (tx, rx) = channel();
        for cmd in [Cmd::Song, Cmd::Sessions, Cmd::Players, Cmd::Changed, Cmd::Toggle, Cmd::Enabled(false)] {
            tx.send(cmd).unwrap();
        }
        drop(tx);
        assert!(!wait_enabled(&rx));
        let (tx, rx) = channel();
        tx.send(Cmd::Sessions).unwrap();
        tx.send(Cmd::Enabled(true)).unwrap();
        tx.send(Cmd::Enabled(false)).unwrap();
        drop(tx);
        assert!(wait_enabled(&rx));
        assert_eq!(rx.recv().unwrap(), Cmd::Enabled(false));
    }
}
