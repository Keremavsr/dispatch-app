//! Settings from Dispatch's Bellyflop screen (~/.dispatch/bellyflop.json), reread whenever the
//! file changes so a new choice applies to the very next step. Also the client for Dispatch's
//! image-model bridge, whose address Dispatch writes next to the settings.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

/// Where goggles (the model that finds controls in windows that draw themselves) runs. Auto: the graphics card when it
/// can, else the processor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Goggles { Off, Auto, Gpu, Cpu }

fn goggles(v: &str) -> Goggles {
    match v { "auto" => Goggles::Auto, "gpu" => Goggles::Gpu, "cpu" => Goggles::Cpu, _ => Goggles::Off }
}

#[derive(Clone, Copy)]
pub struct Settings {
    /// Draw Bellyflop's own pointer (true) or move yours.
    pub own_pointer: bool,
    /// Multiplies how long a pointer move takes.
    pub pace: f64,
    /// Pause after each typed character.
    pub typing_ms: u64,
    /// An image model is chosen in Dispatch.
    pub vision: bool,
    /// Send pictures to the agent even when an image model is chosen.
    pub pictures_to_agent: bool,
    /// Computer work goes to Dispatch's helper agent (a cheaper model) through the task tool.
    pub helper: bool,
    /// When the user touches the mouse or keyboard during a job: 0 pause until they let go, 1 keep going, 2 stop.
    pub touch: u8,
    /// the key held to talk in live mode (a virtual-key code): holding it is not taking the controls back
    pub talk_key: u32,
    /// The image model is one of the user's own providers (an API that may shrink big pictures): send it a small one.
    pub vision_small: bool,
    pub goggles: Goggles,
}

impl Default for Settings {
    fn default() -> Self { Settings { own_pointer: true, pace: 1.0, typing_ms: 14, vision: false, pictures_to_agent: false, helper: false, touch: 0, vision_small: true, talk_key: 0xA3, goggles: Goggles::Off } }
}

fn file() -> PathBuf {
    if let Ok(p) = std::env::var("DISPATCH_BELLYFLOP_SETTINGS") { return PathBuf::from(p); }
    let home = std::env::var("DISPATCH_HOME").or_else(|_| std::env::var("USERPROFILE")).or_else(|_| std::env::var("HOME")).unwrap_or_default();
    PathBuf::from(home).join(".dispatch").join("bellyflop.json")
}

static CACHE: Mutex<Option<(SystemTime, Settings)>> = Mutex::new(None);

pub fn get() -> Settings {
    let path = file();
    let Ok(modified) = std::fs::metadata(&path).and_then(|m| m.modified()) else { return env_overrides(Settings::default()) };
    let mut c = CACHE.lock().unwrap();
    if let Some((t, s)) = *c { if t == modified { return env_overrides(s); } }
    let v: Value = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let s = Settings {
        own_pointer: v["pointer"].as_str() != Some("real"),
        pace: match v["speed"].as_str() { Some("slow") => 1.6, Some("fast") => 0.55, _ => 1.0 },
        typing_ms: match v["typing"].as_str() { Some("careful") => 24, Some("fast") => 9, _ => 14 },
        vision: v["vision"].as_str().map(|m| !m.is_empty()).unwrap_or(false),
        pictures_to_agent: v["pictures"].as_str() == Some("agent"),
        helper: v["driver"].as_str() == Some("helper"),
        touch: match v["touch"].as_str() { Some("keep") => 1, Some("stop") => 2, _ => 0 },
        talk_key: v["talkKey"].as_str().and_then(|k| u32::from_str_radix(k.trim_start_matches("0x"), 16).ok()).unwrap_or(0xA3),
        vision_small: !matches!(v["visionProvider"].as_str(), Some("claude") | Some("codex")),
        goggles: goggles(v["goggles"].as_str().unwrap_or("")),
    };
    *c = Some((modified, s));
    env_overrides(s)
}

fn env_overrides(mut s: Settings) -> Settings {
    if let Ok(v) = std::env::var("BELLYFLOP_CURSOR") { s.own_pointer = v != "real"; }
    if let Ok(v) = std::env::var("BELLYFLOP_GOGGLES") { s.goggles = goggles(&v); }
    if inner() { s.helper = false; }
    s
}

/// This Bellyflop is the helper agent's own (Dispatch started it for a task), so it never hands work on.
pub fn inner() -> bool { std::env::var("BELLYFLOP_INNER").is_ok() }

/// Hands a whole job to Dispatch's helper agent and waits for its one-line report.
pub fn task(job: &str) -> Result<String, String> {
    let v = post("task", &json!({ "task": job }).to_string(), 20 * 60)?;
    if let Some(e) = v["error"].as_str() { return Err(e.to_string()); }
    let who = v["model"].as_str().unwrap_or("the helper agent");
    let cost = v["cost"].as_f64().map(|c| format!(", ${c:.4}")).unwrap_or_default();
    Ok(format!("{}\n(Done by {who}{cost}.)", v["text"].as_str().unwrap_or("").trim()))
}

/// Asks Dispatch's image model about a PNG. Returns its text answer.
pub fn see(png_b64: &str, question: &str, w: u32, h: u32) -> Result<String, String> {
    let body = json!({ "image": png_b64, "question": question, "width": w, "height": h }).to_string();
    let v = post("see", &body, 100)?;
    if let Some(e) = v["error"].as_str() { return Err(e.to_string()); }
    let name = v["name"].as_str().or(v["model"].as_str()).unwrap_or("image model");
    Ok(format!("{}\n(Answer from {name}.)", v["text"].as_str().unwrap_or("").trim()))
}

/// POSTs JSON to Dispatch's bridge and returns its JSON answer.
fn post(route: &str, body: &str, timeout_s: u64) -> Result<Value, String> {
    let bridge = file().with_file_name("bellyflop-bridge.json");
    let info: Value = std::fs::read_to_string(&bridge).ok().and_then(|t| serde_json::from_str(&t).ok())
        .ok_or("Dispatch is not running, so the image model cannot be reached.")?;
    let url = info["url"].as_str().ok_or("bad bridge file")?;
    let rest = url.strip_prefix("http://").ok_or("bad bridge address")?;
    let (host, path) = rest.split_once('/').ok_or("bad bridge address")?;
    let mut s = TcpStream::connect(host).map_err(|_| "Dispatch is not running, so the image model cannot be reached.".to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(timeout_s))).ok();
    // HTTP/1.0: the answer comes whole and the connection closes, no chunking to undo
    let req = format!("POST /{path}/{route} HTTP/1.0\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len());
    s.write_all(req.as_bytes()).and_then(|_| s.write_all(body.as_bytes())).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).map_err(|e| format!("Dispatch took too long to answer ({e})"))?;
    let text = String::from_utf8_lossy(&raw);
    let json_part = text.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    serde_json::from_str(json_part).map_err(|_| "Dispatch's answer could not be read.".to_string())
}

// Live mode: Dispatch drops what the user says into an inbox next to the settings; every step reads it, so the agent
// hears a new wish without stopping. Bellyflop also leaves what it is doing beside it for Dispatch's top strip.
pub fn beside(name: &str) -> PathBuf { file().with_file_name(name) }

/// What the user said since the last step, taken out of the inbox. "[stop]" on a line of its own means stop.
pub fn inbox() -> Option<String> {
    let path = beside("bellyflop-inbox.txt");
    let text = std::fs::read_to_string(&path).ok()?;
    if text.trim().is_empty() { return None; }
    let _ = std::fs::write(&path, "");
    Some(text.trim().to_string())
}

pub fn report(status: &str) {
    let _ = std::fs::write(beside("bellyflop-status.txt"), status);
}

/// Dispatch's live strip is on screen (it touches this file every few seconds while open): Bellyflop then leaves the
/// top of the screen to it instead of drawing its own pill in the same place.
pub fn live_strip_on() -> bool {
    static SEEN: Mutex<Option<(std::time::Instant, bool)>> = Mutex::new(None);
    let mut g = SEEN.lock().unwrap();
    if let Some((at, on)) = *g { if at.elapsed() < std::time::Duration::from_millis(500) { return on; } }
    let on = std::fs::metadata(beside("bellyflop-live.flag")).and_then(|m| m.modified()).ok()
        .and_then(|t| t.elapsed().ok()).map(|age| age < std::time::Duration::from_secs(15)).unwrap_or(false);
    *g = Some((std::time::Instant::now(), on));
    on
}

// One screen, one driver. Every agent runs its own Bellyflop, so two jobs at once would fight over the mouse and
// each would draw its own pill, frame and pointer on top of the other's. A system-wide lock lets one step run at a
// time, and the process that acted last owns the on-screen layer: the others keep quiet until they act again.

/// Held while a step runs; dropped when it ends.
#[cfg(windows)]
pub struct ScreenLock(windows::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Drop for ScreenLock {
    fn drop(&mut self) {
        unsafe { let _ = windows::Win32::System::Threading::ReleaseMutex(self.0); let _ = windows::Win32::Foundation::CloseHandle(self.0); }
    }
}
/// Waits up to `wait` for the other Bellyflops to finish their step.
#[cfg(windows)]
pub fn lock_screen(wait: std::time::Duration) -> Option<ScreenLock> {
    use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
    use windows::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0};
    unsafe {
        let h = CreateMutexW(None, false, windows::core::w!("Local\\BellyflopScreen")).ok()?;
        let r = WaitForSingleObject(h, wait.as_millis() as u32);
        if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED { Some(ScreenLock(h)) } else { let _ = windows::Win32::Foundation::CloseHandle(h); None }
    }
}
/// On the mac: an advisory lock on a file next to the settings (flock). Like the Windows mutex, the thread that
/// holds it may take it again (a step inside a do); other threads and processes wait; the last drop lets it go.
#[cfg(target_os = "macos")]
pub struct ScreenLock(());
#[cfg(target_os = "macos")]
static HELD_LOCK: std::sync::Mutex<(usize, Option<std::fs::File>, Option<std::thread::ThreadId>)> = std::sync::Mutex::new((0, None, None));
#[cfg(target_os = "macos")]
impl Drop for ScreenLock { fn drop(&mut self) { if let Ok(mut g) = HELD_LOCK.lock() { g.0 = g.0.saturating_sub(1); if g.0 == 0 { *g = (0, None, None); } } } }
#[cfg(target_os = "macos")]
pub fn lock_screen(wait: std::time::Duration) -> Option<ScreenLock> {
    use std::os::fd::AsRawFd as _;
    let me = std::thread::current().id();
    let t = std::time::Instant::now();
    let path = beside("bellyflop-screen.lock");
    if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
    loop {
        {
            let mut g = HELD_LOCK.lock().ok()?;
            if g.0 > 0 && g.2 == Some(me) { g.0 += 1; return Some(ScreenLock(())) }
            if g.0 == 0 {
                let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).ok()?;
                if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 { *g = (1, Some(f), Some(me)); return Some(ScreenLock(())) }
            }
        }
        if t.elapsed() >= wait { return None }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
/// This process acted last: its layer is the one on screen.
pub fn claim_screen() {
    let _ = std::fs::write(beside("bellyflop-owner.txt"), std::process::id().to_string());
    if let Ok(mut g) = OWNER.lock() { *g = None; }
}
static OWNER: Mutex<Option<(std::time::Instant, bool)>> = Mutex::new(None);
pub fn screen_is_mine() -> bool {
    let mut g = OWNER.lock().unwrap();
    if let Some((at, mine)) = *g { if at.elapsed() < std::time::Duration::from_millis(300) { return mine; } }
    let mine = std::fs::read_to_string(beside("bellyflop-owner.txt")).ok()
        .and_then(|t| t.trim().parse::<u32>().ok())
        .map(|pid| pid == std::process::id())
        .unwrap_or(true);
    *g = Some((std::time::Instant::now(), mine));
    mine
}

#[cfg(test)]
mod screen_tests {
    use super::*;
    #[test]
    fn one_step_at_a_time() {
        let held = lock_screen(std::time::Duration::from_millis(100)).expect("first lock");
        let other = std::thread::spawn(|| lock_screen(std::time::Duration::from_millis(150)).is_some()).join().unwrap();
        assert!(!other, "a second driver must wait while a step runs");
        drop(held);
        let after = std::thread::spawn(|| lock_screen(std::time::Duration::from_millis(150)).is_some()).join().unwrap();
        assert!(after, "the next driver gets the screen once the step ends");
    }
}

/// A short log next to the settings (bellyflop.log, kept under 64 KB) of why steps stopped, to find false stops.
pub fn log(line: &str) {
    use std::io::Write;
    let path = beside("bellyflop.log");
    if std::fs::metadata(&path).map(|m| m.len() > 64 * 1024).unwrap_or(false) { let _ = std::fs::remove_file(&path); }
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{secs} pid {} {line}", std::process::id());
    }
}
