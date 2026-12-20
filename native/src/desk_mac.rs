//! What the core needs from the desktop, on the mac: file pickers, the clipboard, the menu bar icon, shortcuts that work in
//! every app, notifications, the Trash. Same requests and answers as desk.rs on Windows (`desk` in, `desk:answer` out).
use crate::core::Core;
use serde_json::{Value, json};
use std::{path::Path, process::{Command, Stdio}, sync::Mutex};

fn text<'a>(v: &'a Value, k: &str) -> &'a str { v[k].as_str().unwrap_or("") }
fn bytes(v: &Value, k: &str) -> Vec<u8> { use base64::Engine as _; base64::engine::general_purpose::STANDARD.decode(text(v, k)).unwrap_or_default() }

/// One request of the core. Nothing here may hold up the window, so everything runs on a thread of its own.
pub fn on(v: Value, core: Core) {
    let op = text(&v, "op").to_string();
    match op.as_str() { "key" | "keys-off" | "tray" => { bar::ask(v, core); return } _ => {} }
    std::thread::spawn(move || {
        let result = match op.as_str() {
            "pick" => pick(&v).map_or(Value::Null, |l| json!(l)), "question" => json!(question(text(&v, "text"), text(&v, "yes"))), "open" => open(text(&v, "target")).map_or(Value::Null, Value::from),
            "reveal" => { reveal(Path::new(text(&v, "target"))); Value::Null } "trash" => trash(Path::new(text(&v, "target"))).err().map_or(Value::Null, |e| json!(e)),
            "copy" => { let _ = copy(text(&v, "text")); Value::Null } "paste" => json!(paste().unwrap_or_default()), "awake" => { awake(v["on"] == json!(true)); Value::Null }
            "note" => { if let Err(e) = note(&v, &core) { eprintln!("notification: {e}"); } Value::Null } _ => Value::Null,
        };
        if let Some(id) = v["id"].as_str() && op != "note" { let _ = core.invoke("desk:answer", json!([id, result])); }
    });
}
fn tell(core: &Core, name: &str, value: Value) { let (core, name) = (core.clone(), name.to_string()); std::thread::spawn(move || { let _ = core.invoke("desk:event", json!([name, value])); }); }

/// AppleScript string literal.
fn q(s: &str) -> String { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")) }
/// Runs AppleScript; the answer is what it printed, None when it failed or was cancelled.
fn script(src: &str) -> Option<String> {
    let o = Command::new("/usr/bin/osascript").args(["-e", src]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim_end_matches('\n').to_string())
}

// ── Files ──
fn pick(v: &Value) -> Option<Vec<String>> {
    if let Some(f) = std::env::var_os("DISPATCH_NATIVE_PICK") { return Some(vec![f.to_string_lossy().into_owned()]) } // tests: the answer, without a window
    let (save, folder, many) = (text(v, "mode") == "save", v["folder"] == json!(true), v["many"] == json!(true));
    let title = text(v, "title"); let mut args = String::new(); if !title.is_empty() { args += &format!(" with prompt {}", q(title)); }
    let at = Path::new(text(v, "path")); let (dir, name) = if at.as_os_str().is_empty() { (None, None) } else if at.is_dir() { (Some(at), None) } else { (at.parent().filter(|p| p.is_dir()), at.file_name()) };
    if let Some(d) = dir { args += &format!(" default location (POSIX file {})", q(&d.to_string_lossy())); }
    let src = if save {
        if let Some(n) = name { args += &format!(" default name {}", q(&n.to_string_lossy())); } else if let Some(e) = v["filters"][0]["extensions"][0].as_str().filter(|e| *e != "*") { args += &format!(" default name {}", q(&format!("untitled.{e}"))); }
        format!("POSIX path of (choose file name{args})")
    } else {
        let types: Vec<String> = v["filters"].as_array().into_iter().flatten().flat_map(|f| f["extensions"].as_array().into_iter().flatten().filter_map(|e| e.as_str()).map(String::from).collect::<Vec<_>>()).collect();
        if !folder && !types.is_empty() && !types.iter().any(|t| t == "*") { args += &format!(" of type {{{}}}", types.iter().map(|t| q(t)).collect::<Vec<_>>().join(", ")); }
        if many { args += " with multiple selections allowed"; }
        let what = if folder { "folder" } else { "file" };
        format!("set l to (choose {what}{args})\nif class of l is not list then set l to {{l}}\nset out to \"\"\nrepeat with i in l\nset out to out & POSIX path of i & linefeed\nend repeat\nout")
    };
    let out = script(&format!("tell application \"System Events\" to activate\n{src}")).or_else(|| script(&src))?;
    let l: Vec<String> = out.lines().filter(|l| !l.is_empty()).map(|l| if l.len() > 1 { l.trim_end_matches('/').to_string() } else { l.to_string() }).collect();
    (!l.is_empty()).then_some(l)
}
fn question(text: &str, yes: &str) -> bool {
    let yes = if yes.is_empty() { "OK" } else { yes };
    script(&format!("display dialog {} with title \"Dispatch\" buttons {{\"Cancel\", {}}} default button 2 cancel button 1", q(text), q(yes))).is_some()
}
/// Opens a file, folder or link with what the mac uses for it. The answer is what went wrong.
fn open(target: &str) -> Option<String> {
    let o = Command::new("/usr/bin/open").arg(target).stdin(Stdio::null()).output();
    match o { Ok(o) if o.status.success() => None, Ok(o) => Some(format!("The mac could not open it: {}", String::from_utf8_lossy(&o.stderr).trim())), Err(e) => Some(format!("The mac could not open it: {e}")) }
}
fn reveal(f: &Path) { if f.exists() { let _ = Command::new("/usr/bin/open").arg("-R").arg(f).status(); } else if let Some(d) = f.parent() { open(&d.to_string_lossy()); } }
fn trash(f: &Path) -> Result<(), String> {
    if !f.exists() { return Err("It is not there".into()) }
    let full = std::fs::canonicalize(f).map_err(|e| e.to_string())?;
    let o = Command::new("/usr/bin/osascript").args(["-e", &format!("tell application \"Finder\" to delete (POSIX file {} as alias)", q(&full.to_string_lossy()))]).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if o.status.success() { Ok(()) } else { Err("It could not be moved to the Trash".into()) }
}

// ── Clipboard ──
pub fn copy(text: &str) -> std::io::Result<()> { use std::io::Write as _; let mut c = Command::new("/usr/bin/pbcopy").env("LANG", "en_US.UTF-8").stdin(Stdio::piped()).spawn()?; c.stdin.take().unwrap().write_all(text.as_bytes())?; c.wait()?; Ok(()) }
pub fn paste() -> std::io::Result<String> { let o = Command::new("/usr/bin/pbpaste").env("LANG", "en_US.UTF-8").output()?; Ok(String::from_utf8_lossy(&o.stdout).into_owned()) }

/// Keeps the computer from sleeping while it is shared with another one: caffeinate, for as long as Dispatch runs.
fn awake(on: bool) {
    static HELD: Mutex<Option<std::process::Child>> = Mutex::new(None); let mut held = HELD.lock().unwrap();
    if on && held.is_none() { *held = Command::new("/usr/bin/caffeinate").args(["-i", "-w", &std::process::id().to_string()]).stdin(Stdio::null()).spawn().ok(); }
    else if !on && let Some(mut c) = held.take() { let _ = c.kill(); let _ = c.wait(); }
}

/// A notification of the mac. A click on it brings Dispatch forward; it cannot say which one was clicked.
fn note(v: &Value, core: &Core) -> anyhow::Result<()> {
    if std::env::var_os("DISPATCH_NATIVE_QUIET").is_some() { return Ok(()) } let _ = core;
    let safe = |s: &str| s.chars().filter(|c| !c.is_control()).collect::<String>();
    script(&format!("display notification {} with title {}", q(&safe(text(v, "body"))), q(&safe(if text(v, "title").is_empty() { "Dispatch" } else { text(v, "title") })))).map(|_| ()).ok_or_else(|| anyhow::anyhow!("osascript failed"))
}

// ── Menu bar icon and shortcuts that work in every app ──
mod bar {
    use super::*;
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::{Code, HotKey, Modifiers}};
    use std::{cell::RefCell, collections::HashMap, sync::OnceLock};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    struct Held { keys: GlobalHotKeyManager, taken: HashMap<u32, (HotKey, String)>, icon: Option<TrayIcon> }
    thread_local! { static HELD: RefCell<Option<Held>> = const { RefCell::new(None) }; }
    static CORE: OnceLock<Mutex<Option<Core>>> = OnceLock::new();
    fn core() -> Option<Core> { CORE.get_or_init(|| Mutex::new(None)).lock().unwrap().clone() }

    /// AppKit wants the menu bar icon and the shortcuts on the main thread: the request goes there.
    pub fn ask(v: Value, c: Core) {
        *CORE.get_or_init(|| Mutex::new(None)).lock().unwrap() = Some(c);
        listen();
        main_thread(move || work(&v));
    }
    fn listen() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            std::thread::spawn(|| for e in GlobalHotKeyEvent::receiver() { if e.state == HotKeyState::Pressed { let name = HELD_NAMES.lock().unwrap().get(&e.id).cloned(); if let (Some(k), Some(c)) = (name, core()) { tell(&c, "key", json!(k)); } } });
            std::thread::spawn(|| for e in TrayIconEvent::receiver() {
                let what = match e { TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => "click", TrayIconEvent::Click { button: MouseButton::Right, button_state: MouseButtonState::Up, .. } => "right-click", TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => "double-click", _ => "" };
                if !what.is_empty() && let Some(c) = core() { tell(&c, "tray", json!(what)); }
            });
        });
    }
    static HELD_NAMES: Mutex<std::collections::BTreeMap<u32, String>> = Mutex::new(std::collections::BTreeMap::new());
    fn work(v: &Value) {
        HELD.with(|h| {
            let mut h = h.borrow_mut();
            if h.is_none() { let Ok(keys) = GlobalHotKeyManager::new() else { return }; *h = Some(Held { keys, taken: HashMap::new(), icon: None }); }
            let h = h.as_mut().unwrap(); let quiet = std::env::var_os("DISPATCH_NATIVE_QUIET").is_some();
            match text(v, "op") {
                "key" => { let ok = !quiet && chord(text(v, "key")).is_some_and(|k| h.keys.register(k).is_ok() && { h.taken.insert(k.id(), (k, text(v, "key").into())); HELD_NAMES.lock().unwrap().insert(k.id(), text(v, "key").into()); true }); if let (Some(id), Some(c)) = (v["id"].as_str(), core()) { let id = id.to_string(); std::thread::spawn(move || { let _ = c.invoke("desk:answer", json!([id, ok])); }); } }
                "keys-off" => { for (_, (k, _)) in h.taken.drain() { let _ = h.keys.unregister(k); } HELD_NAMES.lock().unwrap().clear(); }
                _ => {
                    let png = bytes(v, "png"); let tip = text(v, "tip");
                    if quiet || png.is_empty() { h.icon = None; return }
                    let Some(icon) = image::load_from_memory(&png).ok().map(|i| i.resize(44, 44, image::imageops::FilterType::Lanczos3).to_rgba8()).and_then(|i| { let (w, ht) = i.dimensions(); tray_icon::Icon::from_rgba(i.into_raw(), w, ht).ok() }) else { return };
                    if let Some(t) = &h.icon { let _ = t.set_icon(Some(icon)); let _ = t.set_tooltip(Some(tip)); } else { h.icon = TrayIconBuilder::new().with_icon(icon).with_tooltip(tip).with_menu_on_left_click(false).build().ok(); }
                }
            }
        });
    }
    pub fn close() { main_thread(|| HELD.with(|h| if let Some(h) = h.borrow_mut().as_mut() { h.icon = None; })); }

    use crate::shell::main_thread;

    /// "Control+Alt+B", as Settings writes a shortcut. CommandOrControl is Cmd on the mac.
    pub fn chord(s: &str) -> Option<HotKey> {
        let mut m = Modifiers::empty(); let mut key = None; let s = s.replace("++", "+Plus");
        for p in s.split('+') { match p.trim().to_ascii_lowercase().as_str() {
            "control" | "ctrl" => m |= Modifiers::CONTROL, "commandorcontrol" | "cmdorctrl" | "super" | "meta" | "command" | "cmd" => m |= Modifiers::SUPER, "alt" | "option" => m |= Modifiers::ALT, "shift" => m |= Modifiers::SHIFT,
            k => { if key.is_some() { return None } key = Some(code(k)?); }
        } } key.map(|k| HotKey::new((!m.is_empty()).then_some(m), k))
    }
    fn code(k: &str) -> Option<Code> {
        let mut c = k.chars(); if let (Some(x), None) = (c.next(), c.next()) { let x = x.to_ascii_uppercase(); return match x { 'A'..='Z' => format!("Key{x}").parse().ok(), '0'..='9' => format!("Digit{x}").parse().ok(), _ => Some(match x { '-' => Code::Minus, '=' => Code::Equal, ',' => Code::Comma, '.' => Code::Period, '/' => Code::Slash, ';' => Code::Semicolon, '\'' => Code::Quote, '[' => Code::BracketLeft, ']' => Code::BracketRight, '\\' => Code::Backslash, '`' => Code::Backquote, _ => return None }) } }
        if let Some(n) = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) { return format!("F{n}").parse().ok() }
        if let Some(n) = k.strip_prefix("num").and_then(|n| n.parse::<u32>().ok()).filter(|n| *n <= 9) { return format!("Numpad{n}").parse().ok() }
        Some(match k { "space" => Code::Space, "tab" => Code::Tab, "enter" | "return" => Code::Enter, "escape" | "esc" => Code::Escape, "backspace" => Code::Backspace, "delete" => Code::Delete, "insert" => Code::Insert, "home" => Code::Home, "end" => Code::End, "pageup" => Code::PageUp, "pagedown" => Code::PageDown,
            "up" => Code::ArrowUp, "down" => Code::ArrowDown, "left" => Code::ArrowLeft, "right" => Code::ArrowRight, "plus" => Code::Equal, _ => return None })
    }
}
/// Takes the menu bar icon away.
pub fn close() { bar::close() }

// ── Pictures ──
fn scaled(input: &[u8], w: u32, h: u32, to: &str, quality: u8) -> anyhow::Result<Vec<u8>> {
    let mut i = image::load_from_memory(input)?; if w > 0 && h > 0 { i = i.resize_exact(w, h, image::imageops::FilterType::Lanczos3); } let mut out = std::io::Cursor::new(vec![]);
    if to == "jpeg" { i.to_rgb8().write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100)))?; } else { i.write_to(&mut out, image::ImageFormat::Png)?; } Ok(out.into_inner())
}
/// `Dispatch --picture <w> <h> <png|jpeg> <quality>`: scales the picture on its input. The core has no other way to.
pub fn picture() -> Option<i32> {
    let a: Vec<String> = std::env::args().collect(); if a.get(1).map(String::as_str) != Some("--picture") { return None } use std::io::{Read as _, Write as _};
    let n = |i: usize| a.get(i).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0); let mut b = vec![]; if std::io::stdin().read_to_end(&mut b).is_err() { return Some(1) }
    Some(match scaled(&b, n(2), n(3), a.get(4).map_or("png", |s| s), n(5) as u8) { Ok(o) => i32::from(std::io::stdout().write_all(&o).is_err()), Err(_) => 1 })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn shortcuts_are_read_as_settings_writes_them() {
        assert!(bar::chord("Control+Alt+B").is_some()); assert!(bar::chord("CommandOrControl+Shift+Space").is_some()); assert!(bar::chord("F9").is_some()); assert!(bar::chord("Control+Nothing").is_none()); assert!(bar::chord("Control+Alt").is_none());
    }
    #[test] fn the_clipboard_keeps_text() { let s = format!("dispatch şğ {}", std::process::id()); copy(&s).unwrap(); assert_eq!(paste().unwrap(), s); }
}
