//! Mouse and keyboard on the mac (Quartz events). Every event carries TAG, so the watcher can tell yours from ours.
//! Keys are mac key codes; modifiers travel as flags on each event, as the system itself sends them.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton, EventField, ScrollEventUnit};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::CGPoint;

use crate::plat::POINT;

/// Tag on every event Bellyflop sends.
pub const TAG: usize = 0xBE11_F10F;
pub static TOOK_OVER: AtomicBool = AtomicBool::new(false);
pub static LAST_USER_INPUT: AtomicU64 = AtomicU64::new(0);

pub fn now_ms() -> u64 { static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new(); START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1 }

pub struct Stopped;
pub type Step = Result<(), Stopped>;
fn check() -> Step { if TOOK_OVER.load(Ordering::SeqCst) { Err(Stopped) } else { Ok(()) } }

fn source() -> Option<CGEventSource> { CGEventSource::new(CGEventSourceStateID::HIDSystemState).ok() }
fn post(e: CGEvent) {
    e.set_integer_value_field(EventField::EVENT_SOURCE_USER_DATA, TAG as i64);
    let p = e.location(); if let Ok(mut g) = POSTED.lock() { *g = (p.x, p.y, now_ms()); }
    e.post(CGEventTapLocation::Session);
}
/// Where and when Bellyflop last put the pointer: the window server may pass a move on without its tag.
static POSTED: std::sync::Mutex<(f64, f64, u64)> = std::sync::Mutex::new((f64::MIN, f64::MIN, 0));
/// True for a pointer event at the place Bellyflop just sent the pointer to.
pub fn just_ours(x: f64, y: f64) -> bool { POSTED.lock().map(|g| now_ms().saturating_sub(g.2) < 400 && (g.0 - x).abs() <= 3.0 && (g.1 - y).abs() <= 3.0).unwrap_or(false) }

pub fn cursor() -> POINT { source().and_then(|s| CGEvent::new(s).ok()).map(|e| { let p = e.location(); POINT { x: p.x.round() as i32, y: p.y.round() as i32 } }).unwrap_or_default() }

/// Which mouse buttons are down now (left 1, right 2), so a move while one is held is a drag.
fn pressed() -> u32 { unsafe extern "C" { fn CGEventSourceButtonState(s: u32, b: u32) -> bool; } unsafe { u32::from(CGEventSourceButtonState(1, 0)) | u32::from(CGEventSourceButtonState(1, 1)) << 1 } }
fn abs_move(x: f64, y: f64) {
    let Some(s) = source() else { return }; let p = CGPoint::new(x, y);
    let (t, b) = match pressed() { 1 => (CGEventType::LeftMouseDragged, CGMouseButton::Left), 2 => (CGEventType::RightMouseDragged, CGMouseButton::Right), _ => (CGEventType::MouseMoved, CGMouseButton::Left) };
    if let Ok(e) = CGEvent::new_mouse_event(s, t, p, b) { post(e); }
}

struct Rng(u64);
impl Rng { fn new() -> Self { Rng(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7) | 1) } fn f(&mut self) -> f64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 % 10_000) as f64 / 10_000.0 } }

pub fn ghost() -> bool { crate::settings::get().own_pointer }
fn place(x: f64, y: f64) { if ghost() { crate::cursor::move_to(x, y); } else { abs_move(x, y); } }

pub fn glide(x: i32, y: i32) -> Step {
    let from = if ghost() { crate::cursor::pos().unwrap_or_else(cursor) } else { cursor() };
    let (x0, y0, x1, y1) = (from.x as f64, from.y as f64, x as f64, y as f64);
    let dist = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
    if dist < 2.0 { place(x1, y1); return check(); }
    let mut rng = Rng::new();
    let bend = (dist * (0.08 + rng.f() * 0.10)).min(120.0) * if rng.f() < 0.5 { -1.0 } else { 1.0 };
    let (nx, ny) = (-(y1 - y0) / dist, (x1 - x0) / dist);
    let c1 = (x0 + (x1 - x0) * 0.30 + nx * bend, y0 + (y1 - y0) * 0.30 + ny * bend);
    let c2 = (x0 + (x1 - x0) * 0.75 + nx * bend * 0.5, y0 + (y1 - y0) * 0.75 + ny * bend * 0.5);
    let ms = (220.0 + dist * 0.35).clamp(260.0, 700.0) * crate::settings::get().pace;
    let start = Instant::now(); let mut shot = false;
    loop {
        check()?;
        let t = (start.elapsed().as_secs_f64() * 1000.0 / ms).min(1.0); let u = t * t * t * (t * (t * 6.0 - 15.0) + 10.0); let v = 1.0 - u;
        let px = v * v * v * x0 + 3.0 * v * v * u * c1.0 + 3.0 * v * u * u * c2.0 + u * u * u * x1;
        let py = v * v * v * y0 + 3.0 * v * v * u * c1.1 + 3.0 * v * u * u * c2.1 + u * u * u * y1;
        place(px, py);
        if !shot && t > 0.5 { shot = true; crate::demo_shot("in-flight"); }
        if t >= 1.0 { break; }
        sleep(Duration::from_millis(7));
    }
    place(x1, y1); sleep(Duration::from_millis(40)); check()
}

#[derive(Clone, Copy)]
pub enum Button { Left, Right, Middle }

fn button(b: Button, at: CGPoint, down: bool, count: i64) {
    let Some(s) = source() else { return };
    let (t, mb) = match (b, down) { (Button::Left, true) => (CGEventType::LeftMouseDown, CGMouseButton::Left), (Button::Left, false) => (CGEventType::LeftMouseUp, CGMouseButton::Left), (Button::Right, true) => (CGEventType::RightMouseDown, CGMouseButton::Right), (Button::Right, false) => (CGEventType::RightMouseUp, CGMouseButton::Right), (Button::Middle, true) => (CGEventType::OtherMouseDown, CGMouseButton::Center), (Button::Middle, false) => (CGEventType::OtherMouseUp, CGMouseButton::Center) };
    if let Ok(e) = CGEvent::new_mouse_event(s, t, at, mb) { e.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, count); post(e); }
}
fn here() -> CGPoint { let p = cursor(); CGPoint::new(p.x as f64, p.y as f64) }

pub fn click(b: Button, double: bool) -> Step {
    let at = here();
    for i in 0..(if double { 2 } else { 1 }) {
        check()?;
        if i > 0 { sleep(Duration::from_millis(70)); }
        button(b, at, true, i + 1); sleep(Duration::from_millis(55)); button(b, at, false, i + 1);
    }
    check()
}

pub fn visit_slow(p: POINT, f: impl FnOnce() -> Step) -> Step {
    if !ghost() { return f(); }
    let home = cursor(); abs_move(p.x as f64, p.y as f64); sleep(Duration::from_millis(60)); abs_move(p.x as f64 + 1.0, p.y as f64); sleep(Duration::from_millis(150));
    let r = f(); sleep(Duration::from_millis(400)); if r.is_ok() { abs_move(home.x as f64, home.y as f64); } r
}
pub fn visit(p: POINT, f: impl FnOnce() -> Step) -> Step {
    if !ghost() { return f(); }
    let home = cursor(); abs_move(p.x as f64, p.y as f64); sleep(Duration::from_millis(45));
    let r = f(); sleep(Duration::from_millis(35)); if r.is_ok() { abs_move(home.x as f64, home.y as f64); } r
}
pub fn click_at(p: POINT, b: Button, double: bool) -> Step { visit(p, || click(b, double)) }
pub fn wheel_at(p: POINT, notches: i32, horizontal: bool) -> Step { visit(p, || wheel(notches, horizontal)) }

pub fn drag(a: POINT, b: POINT) -> Step {
    let home = cursor(); let pa = CGPoint::new(a.x as f64, a.y as f64);
    abs_move(pa.x, pa.y); sleep(Duration::from_millis(45)); button(Button::Left, pa, true, 1); sleep(Duration::from_millis(120));
    let Some(s) = source() else { return check() };
    let steps = 40; let mut last = pa;
    for i in 1..=steps {
        if check().is_err() { button(Button::Left, last, false, 1); return Err(Stopped); }
        let t = i as f64 / steps as f64; let u = t * t * (3.0 - 2.0 * t);
        last = CGPoint::new(a.x as f64 + (b.x - a.x) as f64 * u, a.y as f64 + (b.y - a.y) as f64 * u);
        if let Ok(e) = CGEvent::new_mouse_event(s.clone(), CGEventType::LeftMouseDragged, last, CGMouseButton::Left) { post(e); }
        if ghost() { crate::cursor::move_to(last.x, last.y); }
        sleep(Duration::from_millis(12));
    }
    sleep(Duration::from_millis(80)); button(Button::Left, last, false, 1); sleep(Duration::from_millis(40));
    if ghost() { abs_move(home.x as f64, home.y as f64); }
    check()
}
#[allow(dead_code)]
pub fn drag_to(x: i32, y: i32) -> Step { let at = here(); button(Button::Left, at, true, 1); sleep(Duration::from_millis(120)); let r = glide(x, y); sleep(Duration::from_millis(80)); button(Button::Left, here(), false, 1); r }

pub fn wheel(notches: i32, horizontal: bool) -> Step {
    let step = if notches < 0 { -1 } else { 1 };
    for _ in 0..notches.abs() {
        check()?;
        if let Some(s) = source() && let Ok(e) = CGEvent::new_scroll_event(s, ScrollEventUnit::LINE, 2, if horizontal { 0 } else { step * 3 }, if horizontal { step * 3 } else { 0 }, 0) { post(e); }
        sleep(Duration::from_millis(45));
    }
    check()
}

// ── keys ──
const CMD: u16 = 0x37; const SHIFT: u16 = 0x38; const OPTION: u16 = 0x3A; const CONTROL: u16 = 0x3B; const FN: u16 = 0x3F;
fn flag_of(k: u16) -> Option<CGEventFlags> { Some(match k { CMD | 0x36 => CGEventFlags::CGEventFlagCommand, SHIFT | 0x3C => CGEventFlags::CGEventFlagShift, OPTION | 0x3D => CGEventFlags::CGEventFlagAlternate, CONTROL | 0x3E => CGEventFlags::CGEventFlagControl, FN => CGEventFlags::CGEventFlagSecondaryFn, _ => return None }) }
fn key(code: u16, down: bool, flags: CGEventFlags) { let Some(s) = source() else { return }; if let Ok(e) = CGEvent::new_keyboard_event(s, code, down) { e.set_flags(flags); post(e); } }

pub fn type_text(text: &str) -> Step {
    let pause = crate::settings::get().typing_ms;
    for ch in text.chars() {
        check()?;
        match ch {
            '\n' => tap(0x24, false), '\r' => continue, '\t' => tap(0x30, false),
            _ => {
                let Some(s) = source() else { continue }; let mut buf = [0u16; 2]; let u = ch.encode_utf16(&mut buf);
                for down in [true, false] { if let Ok(e) = CGEvent::new_keyboard_event(s.clone(), 0, down) { e.set_string_from_utf16_unchecked(u); e.set_flags(CGEventFlags::CGEventFlagNull); post(e); } }
            }
        }
        sleep(Duration::from_millis(pause));
    }
    check()
}

/// The mac key for a Windows key code the settings use for the talk key (Right Ctrl, Right Alt, Right Win, F-keys).
pub fn mac_key(vk: i32) -> u16 {
    match vk { 0xA3 => 0x3E, 0xA2 => 0x3B, 0xA5 => 0x3D, 0xA4 => 0x3A, 0x5C => 0x36, 0x5B => CMD, 0x91 => 0x6B, 0x13 => 0x71, 0x14 => 0x39,
        0x70..=0x87 => code_of(&format!("f{}", vk - 0x6F)).unwrap_or(0xFFFF), _ => 0xFFFF }
}
/// True while the key is held. Takes the Windows codes the settings use for the talk key (Right Ctrl and so on).
pub fn held(vk: i32) -> bool {
    unsafe extern "C" { fn CGEventSourceKeyState(s: u32, k: u16) -> bool; }
    let code = mac_key(vk); code != 0xFFFF && unsafe { CGEventSourceKeyState(1, code) }
}
pub fn tap(code: u16, _hold: bool) { key(code, true, CGEventFlags::CGEventFlagNull); sleep(Duration::from_millis(30)); key(code, false, CGEventFlags::CGEventFlagNull); }

/// "cmd+shift+s", "enter", "cmd+q", "ctrl+c", "down". On the mac cmd is the app modifier; ctrl is Control, alt is Option.
pub fn parse_combo(s: &str) -> Result<Vec<u16>, String> { s.split('+').map(|k| k.trim()).filter(|k| !k.is_empty()).map(|k| code_of(k).ok_or_else(|| format!("unknown key '{k}'"))).collect() }

fn code_of(k: &str) -> Option<u16> {
    let mut l: String = k.to_lowercase().chars().filter(|c| !matches!(c, '_' | '-' | ' ')).collect();
    if l.len() > 5 && let Some(r) = l.strip_prefix("arrow") { l = r.to_string(); }
    Some(match l.as_str() {
        "cmd" | "command" | "win" | "windows" | "meta" | "super" | "⌘" => CMD, "ctrl" | "control" | "⌃" => CONTROL, "shift" | "⇧" => SHIFT, "alt" | "option" | "opt" | "⌥" => OPTION, "fn" => FN,
        "enter" | "return" => 0x24, "esc" | "escape" => 0x35, "tab" => 0x30, "space" => 0x31, "backspace" | "back" => 0x33, "delete" | "del" | "forwarddelete" => 0x75, "insert" | "ins" | "help" => 0x72,
        "home" => 0x73, "end" => 0x77, "pageup" | "pgup" => 0x74, "pagedown" | "pgdn" => 0x79, "up" => 0x7E, "down" => 0x7D, "left" => 0x7B, "right" => 0x7C, "capslock" => 0x39,
        "plus" | "=" | "equal" => 0x18, "minus" | "-" => 0x1B, "comma" | "," => 0x2B, "period" | "dot" | "." => 0x2F, "/" | "slash" => 0x2C, ";" => 0x29, "'" => 0x27, "[" => 0x21, "]" => 0x1E, "\\" => 0x2A, "`" => 0x32,
        "volumeup" => 0x48, "volumedown" => 0x49, "mute" => 0x4A,
        "f1" => 0x7A, "f2" => 0x78, "f3" => 0x63, "f4" => 0x76, "f5" => 0x60, "f6" => 0x61, "f7" => 0x62, "f8" => 0x64, "f9" => 0x65, "f10" => 0x6D, "f11" => 0x67, "f12" => 0x6F,
        "f13" => 0x69, "f14" => 0x6B, "f15" => 0x71, "f16" => 0x6A, "f17" => 0x40, "f18" => 0x4F, "f19" => 0x50, "f20" => 0x5A,
        _ => {
            let mut cs = l.chars(); let (Some(c), None) = (cs.next(), cs.next()) else { return None };
            const LETTERS: [u16; 26] = [0x00, 0x0B, 0x08, 0x02, 0x0E, 0x03, 0x05, 0x04, 0x22, 0x26, 0x28, 0x25, 0x2E, 0x2D, 0x1F, 0x23, 0x0C, 0x0F, 0x01, 0x11, 0x20, 0x09, 0x0D, 0x07, 0x10, 0x06];
            const DIGITS: [u16; 10] = [0x1D, 0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1A, 0x1C, 0x19];
            match c { 'a'..='z' => LETTERS[(c as u8 - b'a') as usize], '0'..='9' => DIGITS[(c as u8 - b'0') as usize], _ => return None }
        }
    })
}

/// Keys the tools press themselves: select all, delete, enter, and Spotlight, which finds an app.
pub const SELECT_ALL: &[u16] = &[CMD, 0x00]; pub const DELETE: &[u16] = &[0x33]; pub const ENTER: &[u16] = &[0x24]; pub const SEARCH: &[u16] = &[CMD, 0x31];

pub fn combo(keys: &[u16]) -> Step {
    check()?;
    let mut flags = CGEventFlags::CGEventFlagNull;
    for k in keys { if let Some(f) = flag_of(*k) { flags |= f; } key(*k, true, flags); sleep(Duration::from_millis(25)); }
    sleep(Duration::from_millis(30));
    for k in keys.iter().rev() { if let Some(f) = flag_of(*k) { flags.remove(f); } key(*k, false, flags); sleep(Duration::from_millis(20)); }
    check()
}
/// Windows needs a tap of Alt before another program may take the front; the mac does not.
#[allow(dead_code)]
pub fn nudge_alt() {}
