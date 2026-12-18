//! The voice typing shortcut: any key or combination Windows can register for every app.
use serde_json::Value;
pub const DEFAULT: &str = "Control+Alt+Space";
const NAMED: [&str; 38] = ["Space", "Tab", "Capslock", "Numlock", "Scrolllock", "Backspace", "Delete", "Insert", "Return", "Up", "Down", "Left", "Right", "Home", "End", "PageUp", "PageDown", "PrintScreen", "numdec", "numadd", "numsub", "nummult", "numdiv", "MediaNextTrack", "MediaPreviousTrack", "MediaStop", "MediaPlayPause", "VolumeUp", "VolumeDown", "VolumeMute", "Plus", "-", "=", "[", "]", ";", "'", ","];
fn key(k: &str) -> bool {
    if NAMED.contains(&k) || [".", "/", "\\", "`"].contains(&k) { return true } let b = k.as_bytes(); if b.len() == 1 { return b[0].is_ascii_uppercase() || b[0].is_ascii_digit() }
    if let Some(n) = k.strip_prefix('F') { return !n.starts_with('0') && n.bytes().all(|c| c.is_ascii_digit()) && n.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) } k.strip_prefix("num").is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
}
pub fn valid(v: &Value) -> bool {
    let Some(s) = v.as_str().filter(|s| s.encode_utf16().count() <= 60) else { return false }; let mut p: Vec<&str> = s.split('+').collect(); let k = p.pop().unwrap_or("");
    key(k) && p.iter().all(|m| ["Control", "Alt", "Shift", "Super"].contains(m)) && p.iter().enumerate().all(|(i, m)| !p[..i].contains(m))
}
pub fn of(ui: &Value) -> String { let v = &ui["voiceShortcut"]; if valid(v) { v.as_str().unwrap_or(DEFAULT).into() } else { DEFAULT.into() } }
