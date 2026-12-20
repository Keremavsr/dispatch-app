//! What Windows is playing (Spotify, YouTube in a browser, any player in its media flyout), asked straight from Windows.
//! One thread, only while the music panel is open: it looks four times a second and carries out what is pressed at once.
use std::{sync::{Arc, mpsc}, time::Duration};
#[cfg(windows)] use std::time::Instant;
#[cfg(windows)] use windows::{Media::Control::{GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status}, Storage::Streams::DataReader};

#[derive(Clone, Copy)] pub enum Press { Toggle, Next, Prev }
#[derive(Clone, Default, PartialEq)]
pub struct Track { pub app: String, pub title: String, pub artist: String, pub album: String, pub playing: bool, pub position: f64, pub duration: f64, /** When the position was right, in ms since 1970. */ pub updated: f64, pub next: bool, pub prev: bool }
/// A look at the player: nothing plays, or a track; the cover comes once per track.
pub enum Seen { Nothing, Track(Track), Cover(String, Arc<Vec<u8>>) }
pub struct Player(mpsc::Sender<Press>);
impl Player {
    pub fn new(tell: impl Fn(Seen) -> bool + Send + 'static) -> Self { let (send, inbox) = mpsc::channel(); std::thread::spawn(move || watch(inbox, tell)); Self(send) }
    pub fn press(&self, p: Press) { let _ = self.0.send(p); }
}
impl Track {
    /// How far it is at this moment.
    pub fn at(&self, now_ms: f64) -> f64 { let moved = if self.playing && self.updated > 0. { (now_ms - self.updated) / 1000. } else { 0. }; (self.position + moved.max(0.)).min(self.duration) }
    pub fn key(&self) -> String { format!("{}|{}|{}", self.app, self.title, self.artist) }
}
#[cfg(windows)]
fn look(s: &Session) -> windows::core::Result<Track> {
    let p = s.TryGetMediaPropertiesAsync()?.join()?; let i = s.GetPlaybackInfo()?; let c = i.Controls()?; let t = s.GetTimelineProperties()?; let secs = |d: windows::Foundation::TimeSpan| d.Duration as f64 / 1e7;
    Ok(Track { app: s.SourceAppUserModelId()?.to_string(), title: p.Title()?.to_string(), artist: p.Artist()?.to_string(), album: p.AlbumTitle()?.to_string(), playing: i.PlaybackStatus()? == Status::Playing, position: secs(t.Position()?), duration: secs(t.EndTime()?) - secs(t.StartTime()?),
        updated: t.LastUpdatedTime()?.UniversalTime as f64 / 1e4 - 11_644_473_600_000., next: c.IsNextEnabled()?, prev: c.IsPreviousEnabled()? })
}
#[cfg(windows)]
fn cover(s: &Session) -> windows::core::Result<Vec<u8>> {
    let st = s.TryGetMediaPropertiesAsync()?.join()?.Thumbnail()?.OpenReadAsync()?.join()?; let n = st.Size()?.min(8 << 20) as u32; let r = DataReader::CreateDataReader(&st)?; let n = r.LoadAsync(n)?.join()?; let mut b = vec![0; n as usize]; r.ReadBytes(&mut b)?; Ok(b)
}
#[cfg(windows)]
fn watch(inbox: mpsc::Receiver<Press>, tell: impl Fn(Seen) -> bool) {
    let mut manager = None; let mut last: Option<Option<Track>> = None; let mut pictured = String::new(); let mut since = Instant::now(); let mut asked = Instant::now(); let mut found = false; let mut soon = 0; let only = std::env::var("DISPATCH_NATIVE_PLAYER").ok(); // a test's own player
    loop {
        if manager.is_none() { manager = Manager::RequestAsync().and_then(|r| r.join()).ok(); }
        let session = manager.as_ref().and_then(|m: &Manager| match &only { None => { let runs = |s: &Session| s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|p| p == Status::Playing); let now = m.GetCurrentSession().ok(); if now.as_ref().is_some_and(runs) { now } else { m.GetSessions().ok().and_then(|l| l.into_iter().find(runs)).or(now) } } // what really plays comes before what was used last
            Some(n) => m.GetSessions().ok().and_then(|l| l.into_iter().find(|s| s.SourceAppUserModelId().is_ok_and(|x| x.to_string().to_lowercase().contains(n.as_str())))) }); let now = session.as_ref().and_then(|s| look(s).ok()).filter(|t| !t.title.is_empty());
        if last.as_ref() != Some(&now) { if !tell(match &now { Some(t) => Seen::Track(t.clone()), None => Seen::Nothing }) { return } last = Some(now.clone()); }
        // Players hand the cover over later than the name, and at first often the one of the song before: so for some seconds
        // after a change it is asked for again, and one that never comes takes the old one away.
        if let (Some(t), Some(s)) = (&now, &session) {
            let key = t.key(); let new = key != pictured; if new { pictured = key.clone(); since = Instant::now(); found = false; }
            if new || (since.elapsed() < Duration::from_secs(8) && asked.elapsed() > Duration::from_millis(200)) {
                asked = Instant::now(); let b = cover(s).unwrap_or_default(); if !b.is_empty() { found = true; } if (found && !b.is_empty() || !found && since.elapsed() > Duration::from_millis(1500)) && !tell(Seen::Cover(key, Arc::new(b))) { return }
            }
        } else { pictured.clear(); }
        let wait = if soon > 0 { soon -= 1; 60 } else { 250 };
        match inbox.recv_timeout(Duration::from_millis(wait)) {
            Ok(p) => { if let Some(s) = &session { let _ = match p { Press::Toggle => s.TryTogglePlayPauseAsync(), Press::Next => s.TrySkipNextAsync(), Press::Prev => s.TrySkipPreviousAsync() }.and_then(|r| r.join()); } soon = 12; }
            Err(mpsc::RecvTimeoutError::Timeout) => {} Err(_) => return,
        }
    }
}
/// On the mac: what plays, from the MediaRemote adapter that comes with Dispatch (Resources/mediaremote).
#[cfg(target_os = "macos")]
fn watch(inbox: mpsc::Receiver<Press>, tell: impl Fn(Seen) -> bool) {
    use serde_json::Value;
    let dir = crate::back::js::resources().map(|r| r.join("mediaremote")).filter(|d| d.is_dir()).unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../desktop/resources/mediaremote"));
    let (script, framework) = (dir.join("mediaremote-adapter.pl"), dir.join("MediaRemoteAdapter.framework"));
    let run = |args: &[&str]| std::process::Command::new("/usr/bin/perl").arg(&script).arg(&framework).args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| o.stdout);
    let only = std::env::var("DISPATCH_NATIVE_PLAYER").ok(); let mut last: Option<Option<Track>> = None; let mut pictured = String::new(); let mut soon = 0;
    loop {
        let v: Value = run(&["get"]).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string(); let can = |id: i64| v["supportedCommands"].as_array().is_none_or(|l| l.iter().any(|c| c["id"] == id && c["enabled"] != false));
        let updated = v["timestamp"].as_str().and_then(|t| t.parse::<jiff::Timestamp>().ok()).map_or(0., |t| t.as_millisecond() as f64);
        let now = v.is_object().then(|| Track { app: s("bundleIdentifier"), title: s("title"), artist: s("artist"), album: s("album"), playing: v["playing"] == true, position: v["elapsedTime"].as_f64().unwrap_or(0.), duration: v["duration"].as_f64().unwrap_or(0.), updated, next: can(4), prev: can(5) })
            .filter(|t| !t.title.is_empty() && only.as_ref().is_none_or(|n| t.app.to_lowercase().contains(n.as_str())));
        if last.as_ref() != Some(&now) { if !tell(match &now { Some(t) => Seen::Track(t.clone()), None => Seen::Nothing }) { return } last = Some(now.clone()); }
        if let Some(t) = &now { let key = t.key(); if key != pictured { pictured = key.clone(); use base64::Engine as _; let b = base64::engine::general_purpose::STANDARD.decode(s("artworkData")).unwrap_or_default(); if !tell(Seen::Cover(key, Arc::new(b))) { return } } } else { pictured.clear(); }
        let wait = if soon > 0 { soon -= 1; 60 } else { 250 };
        match inbox.recv_timeout(Duration::from_millis(wait)) {
            Ok(p) => { let id = match p { Press::Toggle => "2", Press::Next => "4", Press::Prev => "5" }; let _ = run(&["send", id]); soon = 12; }
            Err(mpsc::RecvTimeoutError::Timeout) => {} Err(_) => return,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn a_track_runs_on_by_itself_but_not_past_its_end() { let mut t = Track { playing: true, position: 10., duration: 20., updated: 1000., ..Default::default() }; assert_eq!(t.at(4000.), 13.); assert_eq!(t.at(90000.), 20.); t.playing = false; assert_eq!(t.at(4000.), 10.); }
}
