//! Mouse and keyboard. The pointer travels on a curved, eased path so you can follow it,
//! and every event we send carries a tag so the hooks can tell our input from yours.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN};

/// Tag on every event Bellyflop sends.
pub const TAG: usize = 0xBE11_F10F;

/// Set by the hooks when you touch the mouse or keyboard while we act.
pub static TOOK_OVER: AtomicBool = AtomicBool::new(false);
/// Milliseconds (since start) of your last own input.
pub static LAST_USER_INPUT: AtomicU64 = AtomicU64::new(0);

pub fn now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

pub struct Stopped;
pub type Step = Result<(), Stopped>;

fn check() -> Step { if TOOK_OVER.load(Ordering::SeqCst) { Err(Stopped) } else { Ok(()) } }

fn send(inputs: &[INPUT]) { unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32); } }

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: TAG } },
    }
}

fn key_input(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: TAG } },
    }
}

pub fn cursor() -> POINT {
    let mut p = POINT::default();
    unsafe { let _ = GetCursorPos(&mut p); }
    p
}

fn abs_move(x: f64, y: f64) {
    let (vx, vy, vw, vh) = unsafe {
        (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN))
    };
    let nx = (((x - vx as f64) * 65535.0) / (vw - 1).max(1) as f64).round() as i32;
    let ny = (((y - vy as f64) * 65535.0) / (vh - 1).max(1) as f64).round() as i32;
    send(&[mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, nx, ny, 0)]);
}

struct Rng(u64);
impl Rng {
    fn new() -> Self { Rng(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7) | 1) }
    fn f(&mut self) -> f64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 % 10_000) as f64 / 10_000.0 }
}

/// Moves the pointer to (x, y) along a gentle curve, slowing down at the end.
/// Bellyflop draws its own pointer unless BELLYFLOP_CURSOR=real asks to move yours.
pub fn ghost() -> bool { crate::settings::get().own_pointer }

fn place(x: f64, y: f64) { if ghost() { crate::cursor::move_to(x, y); } else { abs_move(x, y); } }

pub fn glide(x: i32, y: i32) -> Step {
    // start from where Bellyflop's pointer is, or from your pointer the first time
    let from = if ghost() { crate::cursor::pos().unwrap_or_else(cursor) } else { cursor() };
    let (x0, y0, x1, y1) = (from.x as f64, from.y as f64, x as f64, y as f64);
    let dist = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
    if dist < 2.0 { place(x1, y1); return check(); }
    let mut rng = Rng::new();
    // bend the path a little to one side, like a hand would
    let bend = (dist * (0.08 + rng.f() * 0.10)).min(120.0) * if rng.f() < 0.5 { -1.0 } else { 1.0 };
    let (nx, ny) = (-(y1 - y0) / dist, (x1 - x0) / dist);
    let c1 = (x0 + (x1 - x0) * 0.30 + nx * bend, y0 + (y1 - y0) * 0.30 + ny * bend);
    let c2 = (x0 + (x1 - x0) * 0.75 + nx * bend * 0.5, y0 + (y1 - y0) * 0.75 + ny * bend * 0.5);
    let ms = (220.0 + dist * 0.35).clamp(260.0, 700.0) * crate::settings::get().pace;
    let start = Instant::now();
    let mut shot = false;
    loop {
        check()?;
        let t = (start.elapsed().as_secs_f64() * 1000.0 / ms).min(1.0);
        // ease in and out (smootherstep)
        let u = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
        let v = 1.0 - u;
        let px = v * v * v * x0 + 3.0 * v * v * u * c1.0 + 3.0 * v * u * u * c2.0 + u * u * u * x1;
        let py = v * v * v * y0 + 3.0 * v * v * u * c1.1 + 3.0 * v * u * u * c2.1 + u * u * u * y1;
        place(px, py);
        if !shot && t > 0.5 { shot = true; crate::demo_shot("in-flight"); }
        if t >= 1.0 { break; }
        sleep(Duration::from_millis(7));
    }
    place(x1, y1);
    sleep(Duration::from_millis(40));
    check()
}

#[derive(Clone, Copy)]
pub enum Button { Left, Right, Middle }

pub fn click(b: Button, double: bool) -> Step {
    let (down, up) = match b {
        Button::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        Button::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        Button::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };
    for i in 0..(if double { 2 } else { 1 }) {
        check()?;
        if i > 0 { sleep(Duration::from_millis(70)); }
        send(&[mouse(down, 0, 0, 0)]);
        sleep(Duration::from_millis(55));
        send(&[mouse(up, 0, 0, 0)]);
    }
    check()
}

/// Runs `f` with the real pointer at `p`, then puts it back where you left it.
/// Like visit, but stays longer: apps that read the mouse position when they handle a key (Blender) need the
/// pointer still there by then.
pub fn visit_slow(p: POINT, f: impl FnOnce() -> Step) -> Step {
    if !ghost() { return f(); }
    let home = cursor();
    abs_move(p.x as f64, p.y as f64);
    sleep(Duration::from_millis(60));
    abs_move(p.x as f64 + 1.0, p.y as f64); // a real move event over the panel
    sleep(Duration::from_millis(150));
    let r = f();
    sleep(Duration::from_millis(400));
    if r.is_ok() { abs_move(home.x as f64, home.y as f64); }
    r
}

pub fn visit(p: POINT, f: impl FnOnce() -> Step) -> Step {
    if !ghost() { return f(); }
    let home = cursor();
    abs_move(p.x as f64, p.y as f64);
    sleep(Duration::from_millis(45)); // let hover states settle
    let r = f();
    sleep(Duration::from_millis(35));
    if r.is_ok() { abs_move(home.x as f64, home.y as f64); }
    r
}

pub fn click_at(p: POINT, b: Button, double: bool) -> Step { visit(p, || click(b, double)) }

pub fn wheel_at(p: POINT, notches: i32, horizontal: bool) -> Step { visit(p, || wheel(notches, horizontal)) }

/// Presses at `a`, travels to `b` with both pointers, releases.
pub fn drag(a: POINT, b: POINT) -> Step {
    let home = cursor();
    abs_move(a.x as f64, a.y as f64);
    sleep(Duration::from_millis(45));
    send(&[mouse(MOUSEEVENTF_LEFTDOWN, 0, 0, 0)]);
    sleep(Duration::from_millis(120));
    let steps = 40;
    for i in 1..=steps {
        if check().is_err() { send(&[mouse(MOUSEEVENTF_LEFTUP, 0, 0, 0)]); return Err(Stopped); }
        let t = i as f64 / steps as f64;
        let u = t * t * (3.0 - 2.0 * t);
        let (x, y) = (a.x as f64 + (b.x - a.x) as f64 * u, a.y as f64 + (b.y - a.y) as f64 * u);
        abs_move(x, y);
        if ghost() { crate::cursor::move_to(x, y); }
        sleep(Duration::from_millis(12));
    }
    sleep(Duration::from_millis(80));
    send(&[mouse(MOUSEEVENTF_LEFTUP, 0, 0, 0)]);
    sleep(Duration::from_millis(40));
    if ghost() { abs_move(home.x as f64, home.y as f64); }
    check()
}

#[allow(dead_code)]
pub fn drag_to(x: i32, y: i32) -> Step {
    send(&[mouse(MOUSEEVENTF_LEFTDOWN, 0, 0, 0)]);
    sleep(Duration::from_millis(120));
    let r = glide(x, y);
    sleep(Duration::from_millis(80));
    send(&[mouse(MOUSEEVENTF_LEFTUP, 0, 0, 0)]);
    r
}

pub fn wheel(notches: i32, horizontal: bool) -> Step {
    let step = if notches < 0 { -1 } else { 1 };
    for _ in 0..notches.abs() {
        check()?;
        let flag = if horizontal { MOUSEEVENTF_HWHEEL } else { MOUSEEVENTF_WHEEL };
        send(&[mouse(flag, 0, 0, step * 120)]);
        sleep(Duration::from_millis(45));
    }
    check()
}

/// Types text as Unicode characters, so any language works.
/// The key (and Shift 1 / Ctrl 2 / Alt 4) that types ch in the given keyboard layout, if the keyboard has it.
fn real_key(ch: char, layout: windows::Win32::UI::Input::KeyboardAndMouse::HKL) -> Option<(u16, u8)> {
    if (ch as u32) > 0xFFFF || ch.is_control() { return None; }
    let r = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::VkKeyScanExW(ch as u16, layout) };
    if r == -1 { return None; }
    let (vk, mods) = ((r & 0xFF) as u16, ((r >> 8) & 0xFF) as u8);
    if mods & !7 != 0 { return None; }
    Some((vk, mods))
}

pub fn type_text(text: &str) -> Step {
    let pause = crate::settings::get().typing_ms;
    // the layout of the window being typed into (each app can have its own)
    let layout = unsafe {
        let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
        let tid = windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(fg, None);
        windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout(tid)
    };
    for ch in text.chars() {
        check()?;
        match ch {
            '\n' => tap(VK_RETURN.0, false),
            '\r' => continue,
            '\t' => tap(VK_TAB.0, false),
            // A character on the keyboard goes as real key presses (some apps, Blender and many games, ignore the
            // Unicode packets Windows otherwise uses); anything else as Unicode.
            _ if real_key(ch, layout).is_some() => {
                let (vk, mut mods) = real_key(ch, layout).unwrap();
                // with Caps Lock on, Shift gives the small letter: flip it for letters so the text comes out as written
                if ch.is_alphabetic() && unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x14) } & 1 != 0 { mods ^= 1; }
                let mut keys: Vec<u16> = Vec::new();
                if mods & 1 != 0 { keys.push(VK_SHIFT.0); }
                if mods & 2 != 0 { keys.push(VK_CONTROL.0); }
                if mods & 4 != 0 { keys.push(VK_MENU.0); }
                keys.push(vk);
                combo(&keys)?;
            }
            _ => {
                let mut buf = [0u16; 2];
                for u in ch.encode_utf16(&mut buf).iter() {
                    send(&[key_input(0, *u, KEYEVENTF_UNICODE), key_input(0, *u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]);
                }
            }
        }
        // steady pace: faster injection drops characters in some apps (WinUI Notepad lost 14 of 243)
        sleep(Duration::from_millis(pause));
    }
    check()
}

fn extended(vk: u16) -> bool {
    matches!(VIRTUAL_KEY(vk), VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_INSERT | VK_DELETE | VK_LWIN | VK_RWIN | VK_APPS | VK_RCONTROL | VK_RMENU | VK_DIVIDE | VK_NUMLOCK)
}

fn press(vk: u16, up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
    let mut f = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if extended(vk) { f |= KEYEVENTF_EXTENDEDKEY; }
    key_input(vk, scan, f)
}

/// Keys the tools press themselves: select all, delete, enter, and the search that finds an app (Start).
pub const SELECT_ALL: &[u16] = &[0x11, 0x41]; pub const DELETE: &[u16] = &[0x2E]; pub const ENTER: &[u16] = &[0x0D]; pub const SEARCH: &[u16] = &[0x5B];

/// True while the key (a virtual-key code) is held down.
pub fn held(vk: i32) -> bool { (unsafe { GetAsyncKeyState(vk) } as u16) & 0x8000 != 0 }

pub fn tap(vk: u16, _hold: bool) { send(&[press(vk, false)]); sleep(Duration::from_millis(30)); send(&[press(vk, true)]); }

/// "ctrl+shift+s", "enter", "alt+f4", "win+r", "down"
pub fn parse_combo(s: &str) -> Result<Vec<u16>, String> {
    s.split('+').map(|k| k.trim()).filter(|k| !k.is_empty()).map(|k| vk_of(k).ok_or_else(|| format!("unknown key '{k}'"))).collect()
}

fn vk_of(k: &str) -> Option<u16> {
    // "page_down", "Page Down", "arrow-left" and "pagedown" all name the same key
    let mut l: String = k.to_lowercase().chars().filter(|c| !matches!(c, '_' | '-' | ' ')).collect();
    if l.len() > 5 { if let Some(r) = l.strip_prefix("arrow") { l = r.to_string(); } }
    let v = match l.as_str() {
        "ctrl" | "control" => VK_CONTROL, "shift" => VK_SHIFT, "alt" => VK_MENU, "win" | "windows" | "meta" | "cmd" | "super" => VK_LWIN,
        "enter" | "return" => VK_RETURN, "esc" | "escape" => VK_ESCAPE, "tab" => VK_TAB, "space" => VK_SPACE,
        "backspace" | "back" => VK_BACK, "delete" | "del" => VK_DELETE, "insert" | "ins" => VK_INSERT,
        "home" => VK_HOME, "end" => VK_END, "pageup" | "pgup" => VK_PRIOR, "pagedown" | "pgdn" => VK_NEXT,
        "up" => VK_UP, "down" => VK_DOWN, "left" => VK_LEFT, "right" => VK_RIGHT,
        "capslock" => VK_CAPITAL, "printscreen" | "prtsc" => VK_SNAPSHOT, "menu" | "apps" => VK_APPS,
        "plus" => VK_OEM_PLUS, "minus" => VK_OEM_MINUS, "comma" => VK_OEM_COMMA, "period" | "dot" => VK_OEM_PERIOD,
        "volumeup" => VK_VOLUME_UP, "volumedown" => VK_VOLUME_DOWN, "mute" => VK_VOLUME_MUTE,
        "playpause" => VK_MEDIA_PLAY_PAUSE, "nexttrack" => VK_MEDIA_NEXT_TRACK, "prevtrack" => VK_MEDIA_PREV_TRACK,
        _ => {
            if let Some(n) = l.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()).filter(|n| (1..=24).contains(n)) {
                return Some(VK_F1.0 + n - 1);
            }
            let mut cs = l.chars();
            let (Some(c), None) = (cs.next(), cs.next()) else { return None };
            if c.is_ascii_alphanumeric() { return Some(c.to_ascii_uppercase() as u16); }
            // punctuation: ask the keyboard layout
            let r = unsafe { VkKeyScanW(c as u16) };
            if r == -1 { return None; }
            return Some((r as u16) & 0xff);
        }
    };
    Some(v.0)
}

pub fn combo(keys: &[u16]) -> Step {
    check()?;
    for k in keys { send(&[press(*k, false)]); sleep(Duration::from_millis(25)); }
    sleep(Duration::from_millis(30));
    for k in keys.iter().rev() { send(&[press(*k, true)]); sleep(Duration::from_millis(20)); }
    check()
}

/// A quick alt tap lets SetForegroundWindow work from the background.
pub fn nudge_alt() { send(&[press(VK_MENU.0, false), press(VK_MENU.0, true)]); }
