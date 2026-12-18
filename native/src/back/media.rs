//! Now playing, for every Music panel at once: one Windows player (`crate::media::Player`) serves all who listen and stops when the last one
//! leaves. The last track, with its cover, is replayed to whoever joins later. Updates have the shape the Node core sent:
//! `{app,title,artist,album,status,position,duration,updated,canNext,canPrev}` plus `track` when the track changed and `cover` (a data URI)
//! when there is one, or `{none:true}`. Only Windows is ported, so there is no AppleScript or mediaremote path here.
use super::js;
use crate::media::{Player, Press, Seen, Track};
use base64::Engine as _;
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};

pub type Listener = Arc<dyn Fn(&Value) + Send + Sync>;
/// What starts a player: it is given where to tell what it sees (false = nobody listens any more) and returns how to press its buttons.
type Start = Box<dyn Fn(Box<dyn Fn(Seen) -> bool + Send>) -> Arc<dyn Fn(Press) + Send + Sync> + Send + Sync>;
#[derive(Default)] struct State { subs: Vec<(u64, Listener)>, next: u64, last: Option<Value>, round: u64, press: Option<Arc<dyn Fn(Press) + Send + Sync>>, key: String }
pub struct Media { state: Arc<Mutex<State>>, start: Start }

/// `data:<mime>;base64,...`, the mime told from the first bytes (Windows does not say).
fn data_uri(bytes: &[u8]) -> String {
    let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) { "image/png" } else if bytes.starts_with(&[0xFF, 0xD8]) { "image/jpeg" } else if bytes.starts_with(b"GIF8") { "image/gif" } else if bytes.starts_with(b"BM") { "image/bmp" } else if bytes.len() > 11 && &bytes[8..12] == b"WEBP" { "image/webp" } else { "image/png" };
    format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
}
fn track_json(t: &Track) -> Map<String, Value> {
    let mut o = Map::new(); for (k, v) in [("app", t.app.clone().into()), ("title", t.title.clone().into()), ("artist", t.artist.clone().into()), ("album", t.album.clone().into()), ("status", if t.playing { "Playing" } else { "Paused" }.into()), ("position", json!(t.position)), ("duration", json!(t.duration)), ("updated", json!(t.updated)), ("canNext", t.next.into()), ("canPrev", t.prev.into())] { o.insert(k.into(), v); } o
}
impl Media {
    /// The real one, over the Windows media session.
    pub fn new() -> Self { Self::with(Box::new(|tell| { let p = Player::new(tell); Arc::new(move |k| p.press(k)) })) }
    fn with(start: Start) -> Self { Self { state: Default::default(), start } }
    fn publish(state: &Mutex<State>, round: u64, u: Value) -> bool {
        let to: Vec<Listener> = { let mut s = state.lock().unwrap(); if s.round != round { return false } let key = |v: &Value| format!("{}|{}|{}", js::text(&v["app"]), js::text(&v["title"]), js::text(&v["artist"]));
            if u["track"] == json!(true) { s.last = Some(u.clone()); } else if u["none"] == json!(true) { s.last = None; } else if let Some(l) = s.last.as_mut().filter(|l| key(l) == key(&u) && u["error"].is_null() && u["none"].is_null()) { let mut m = l.as_object().cloned().unwrap_or_default(); m.extend(u.as_object().cloned().unwrap_or_default()); m.insert("track".into(), true.into()); *l = m.into(); }
            s.subs.iter().map(|x| x.1.clone()).collect() };
        for f in to { f(&u); } true
    }
    /// Listens to the player; returns what to call to stop. The newest track is told at once.
    pub fn watch(&self, on: Listener) -> impl FnOnce() + use<> {
        let (replay, id) = { let mut s = self.state.lock().unwrap(); s.next += 1; let id = s.next; s.subs.push((id, on.clone())); (s.last.clone(), id) };
        if let Some(l) = replay { on(&l); }
        let starting = { let mut s = self.state.lock().unwrap(); if s.press.is_none() { s.round += 1; Some(s.round) } else { None } };
        if let Some(round) = starting {
            let state = self.state.clone(); let press = (self.start)(Box::new(move |seen| {
                let u = match seen { Seen::Nothing => { state.lock().unwrap().key.clear(); json!({ "none": true }) }
                    Seen::Track(t) => { let mut o = track_json(&t); let mut s = state.lock().unwrap(); if s.key != t.key() { s.key = t.key(); o.insert("track".into(), true.into()); } Value::from(o) }
                    Seen::Cover(key, bytes) => { let s = state.lock().unwrap(); let Some(l) = s.last.clone().filter(|l| format!("{}|{}|{}", js::text(&l["app"]), js::text(&l["title"]), js::text(&l["artist"])) == key) else { return s.round == round }; drop(s); let mut o = l.as_object().cloned().unwrap_or_default(); o.insert("cover".into(), data_uri(&bytes).into()); o.insert("track".into(), true.into()); Value::from(o) } };
                Self::publish(&state, round, u) }));
            let mut s = self.state.lock().unwrap(); if s.round == round { s.press = Some(press); }
        }
        let state = self.state.clone();
        move || { let mut s = state.lock().unwrap(); s.subs.retain(|x| x.0 != id); if s.subs.is_empty() { s.last = None; s.press = None; s.key.clear(); s.round += 1; } }
    }
    /// Presses a button of the player that is running: toggle, next or prev. False for another word or when nobody listens.
    pub fn send(&self, cmd: &str) -> bool {
        let Some(k) = (match cmd { "toggle" => Some(Press::Toggle), "next" => Some(Press::Next), "prev" => Some(Press::Prev), _ => None }) else { return false };
        let p = self.state.lock().unwrap().press.clone(); p.is_some_and(|p| { p(k); true })
    }
}

#[cfg(test)] mod tests {
    use super::*;
    type Tell = Arc<Mutex<Option<Box<dyn Fn(Seen) -> bool + Send>>>>;
    fn rig() -> (Media, Tell, Arc<Mutex<u32>>, Arc<Mutex<Vec<u8>>>) {
        let tell: Tell = Default::default(); let starts = Arc::new(Mutex::new(0)); let pressed = Arc::new(Mutex::new(vec![])); let (t, s, p) = (tell.clone(), starts.clone(), pressed.clone());
        (Media::with(Box::new(move |f| { *t.lock().unwrap() = Some(f); *s.lock().unwrap() += 1; let p = p.clone(); Arc::new(move |k| p.lock().unwrap().push(k as u8)) })), tell, starts, pressed)
    }
    fn song(title: &str) -> Track { Track { app: "Spotify.exe".into(), title: title.into(), artist: "Sanatçı".into(), album: "A".into(), playing: true, position: 1.5, duration: 200., updated: 5., next: true, prev: false } }
    fn collect() -> (Listener, Arc<Mutex<Vec<Value>>>) { let got: Arc<Mutex<Vec<Value>>> = Default::default(); let g = got.clone(); (Arc::new(move |v| g.lock().unwrap().push(v.clone())), got) }
    #[test] fn one_player_for_all_and_late_listeners_get_the_last_track() {
        let (m, tell, starts, _) = rig(); let (a, ga) = collect(); let stop_a = m.watch(a);
        let say = |s: Seen| tell.lock().unwrap().as_ref().unwrap()(s);
        assert!(say(Seen::Track(song("Gül")))); assert!(say(Seen::Track(song("Gül")))); assert!(say(Seen::Cover("Spotify.exe|Gül|Sanatçı".into(), Arc::new(vec![0x89, b'P', b'N', b'G', 1]))));
        let (b, gb) = collect(); let stop_b = m.watch(b); assert_eq!(*starts.lock().unwrap(), 1);
        let first = ga.lock().unwrap()[0].clone(); assert_eq!(first["track"], true); assert_eq!(first["status"], "Playing"); assert_eq!(first["canNext"], true); assert!(first["cover"].is_null());
        assert!(ga.lock().unwrap()[1]["track"].is_null()); let seen = gb.lock().unwrap().clone(); assert_eq!(seen.len(), 1); assert!(seen[0]["cover"].as_str().unwrap().starts_with("data:image/png;base64,")); assert_eq!(seen[0]["title"], "Gül");
        stop_a(); assert!(say(Seen::Nothing)); assert_eq!(gb.lock().unwrap().last().unwrap(), &json!({ "none": true })); stop_b(); assert!(!say(Seen::Nothing), "the player is told to stop");
    }
    #[test] fn a_new_player_after_everyone_left_and_the_buttons() {
        let (m, _, starts, pressed) = rig(); assert!(!m.send("toggle")); let (a, _) = collect(); let stop = m.watch(a); assert!(m.send("toggle") && m.send("next") && m.send("prev") && !m.send("volume")); assert_eq!(pressed.lock().unwrap().len(), 3);
        stop(); assert!(!m.send("next")); let (b, gb) = collect(); let _ = m.watch(b); assert_eq!(*starts.lock().unwrap(), 2); assert!(gb.lock().unwrap().is_empty());
    }
    #[test] fn covers_are_told_by_their_first_bytes() {
        assert!(data_uri(&[0xFF, 0xD8, 1]).starts_with("data:image/jpeg;")); assert!(data_uri(b"GIF89a").starts_with("data:image/gif;")); assert!(data_uri(b"RIFF1234WEBPx").starts_with("data:image/webp;")); assert!(data_uri(&[]).starts_with("data:image/png;base64,"));
    }
}
