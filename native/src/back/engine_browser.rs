//! Browser for agents: agent-browser ships next to the dispatch program, already on every agent's PATH. Each agent gets its
//! own session; Dispatch's own Chrome (port 9555) or the user's browser through the extension (the relay, port 9556).
use super::{browser_relay, engine::Engine, js};
use anyhow::{Result, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use regex::Regex;
use serde_json::{Value, json};
use crate::back::js::Quiet as _;
use std::{collections::HashMap, fs, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Arc, LazyLock, Mutex, Once}, time::Duration};

const DAEMON_CONFIG: &str = r#"{"action_policy":null,"confirm_actions":null,"debug":false,"default_timeout":null,"idle_timeout":null,"no_auto_dialog":false}"#;
pub const DISPATCH_CHROME_PORT: u16 = 9555;
const NO_WINDOW: u32 = 0x0800_0000; const DETACHED: u32 = 0x0000_0008;
static OVERLAY: &str = include_str!("browser_assets/browser-overlay.js");
// The page overlay shows Bellyflop's own icon, so moving between the desktop and the browser looks the same to the user.
static LOGO_PNG: &[u8] = include_bytes!("../../../tools/bellyflop/assets/icon96.png");
static DAEMONS: LazyLock<Mutex<HashMap<String, std::process::Child>>> = LazyLock::new(Default::default);
static LOGO: LazyLock<String> = LazyLock::new(|| image::load_from_memory(LOGO_PNG).ok().map(|i| { let h = (i.height() as f64 * 32. / i.width().max(1) as f64).round().max(1.) as u32; let r = i.resize_exact(32, h, image::imageops::FilterType::Lanczos3); let mut out = std::io::Cursor::new(vec![]); let _ = r.write_to(&mut out, image::ImageFormat::Png); format!("data:image/png;base64,{}", B64.encode(out.into_inner())) }).unwrap_or_default());

pub fn session_of(name: &str) -> String { Regex::new(r"[^\p{L}\p{N}_-]").unwrap().replace_all(name, "-").into_owned() }
fn clean_svg(t: &str) -> String { let t = Regex::new(r"<title>[\s\S]*?</title>").unwrap().replace(t, ""); Regex::new(r#"\s(width|height|style)="[^"]*""#).unwrap().replace_all(&t, "").into_owned() }
pub fn provider_svg(provider: &str) -> String {
    if !Regex::new(r"^[a-z0-9-]+$").unwrap().is_match(provider) { return String::new() }
    let exe = std::env::current_exe().ok(); let dirs: Vec<PathBuf> = exe.iter().filter_map(|e| e.parent()).flat_map(|d| [d.join("assets").join("providers"), d.join("..").join("..").join("..").join("assets").join("providers")]).collect();
    dirs.into_iter().map(|d| d.join(format!("{provider}.svg"))).find(|f| f.exists()).and_then(|f| fs::read_to_string(f).ok()).map(|t| clean_svg(&t)).unwrap_or_default()
}
fn provider_color_svg(provider: &str) -> String {
    let t = match provider { "claude" => include_str!("browser_assets/claudecode-color.svg"), "codex" => include_str!("browser_assets/codex-color.svg"), "antigravity" => include_str!("browser_assets/antigravity-color.svg"), "gemini" => include_str!("browser_assets/geminicli-color.svg"), "qoder" => include_str!("browser_assets/qoder-color.svg"), _ => return String::new() };
    clean_svg(t)
}
pub fn chrome_exe() -> String {
    if cfg!(target_os = "macos") { let h = js::home(); return [PathBuf::from("/Applications"), h.join("Applications")].iter().map(|d| d.join("Google Chrome.app/Contents/MacOS/Google Chrome")).find(|f| f.exists()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_default() }
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(|k| std::env::var(k).ok()).map(|d| Path::new(&d).join("Google").join("Chrome").join("Application").join("chrome.exe")).find(|f| f.exists()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
}
fn chrome_up() -> bool { super::net::get(&format!("http://127.0.0.1:{DISPATCH_CHROME_PORT}/json/version"), &[], Duration::from_millis(800)).is_ok_and(|a| a.status == 200) }
/// Dispatch's own Chrome: the user's Chrome started normally with a profile of its own that keeps the sign-ins.
pub fn ensure_dispatch_chrome(global: &Path) -> Result<String> {
    if chrome_up() { return Ok("Dispatch Chrome is running.".into()) }
    let exe = chrome_exe(); if exe.is_empty() { bail!("Google Chrome is not installed; agent-browser will use its own browser.") }
    let profile = global.join("browser").join("chrome-profile"); fs::create_dir_all(&profile)?;
    Command::new(&exe).args([format!("--user-data-dir={}", profile.display()), format!("--remote-debugging-port={DISPATCH_CHROME_PORT}"), "--no-first-run".into(), "--no-default-browser-check".into(), "about:blank".into()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(DETACHED).spawn()?;
    for _ in 0..40 { std::thread::sleep(Duration::from_millis(250)); if chrome_up() { return Ok("Dispatch Chrome started. Sites the user signed in to there stay signed in.".into()) } }
    bail!("Dispatch Chrome did not start.")
}
/// The relay starts once for the app; when it switches between Dispatch Chrome and the user's browser the agents' pinned tabs are forgotten.
pub fn start_relay(global: PathBuf) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let g = global.clone(); browser_relay::start(Some(Arc::new(move || ensure_dispatch_chrome(&g))), DISPATCH_CHROME_PORT);
        let mode = Mutex::new(js::text(&browser_relay::status()["mode"]));
        browser_relay::on_change(Arc::new(move |st: &Value| { let m = js::text(&st["mode"]); let mut was = mode.lock().unwrap(); if *was == m { return } *was = m; let dir = js::home().join(".agent-browser"); if let Ok(r) = fs::read_dir(&dir) { for e in r.flatten() { if e.file_name().to_string_lossy().ends_with(".target") { let _ = fs::remove_file(e.path()); } } } }));
    });
}
pub fn stop_daemons() { for (_, mut c) in DAEMONS.lock().unwrap().drain() { let _ = c.kill(); } }

/// What `dispatch browser start` answers: the extension's browser, or Dispatch Chrome started.
pub fn start_text(global: &Path) -> Result<String> {
    let s = browser_relay::status();
    if s["mode"] == "extension" { return Ok(format!("The user's {} is connected through the Dispatch extension (with their sign-ins). Your tabs open in a separate Dispatch window there.{}", js::text(&s["browser"]), if js::truthy(&s["paused"]) { " The user has paused agents in the browser: commands wait until they resume." } else { "" })) }
    ensure_dispatch_chrome(global)
}

impl Engine {
    /// Antigravity ends every command by killing what it started: for its agents Dispatch starts the browser daemon itself.
    pub fn ensure_browser_daemon(&self, name: &str) {
        let ab = self.agent_browser(); if !ab.exists() { return } let session = session_of(name); let dir = js::home().join(".agent-browser"); let file = |ext: &str| dir.join(format!("{session}.{ext}"));
        if let Some(pid) = fs::read_to_string(file("pid")).ok().and_then(|t| js::trim(&t).parse::<u32>().ok()).filter(|p| *p != 0) { if super::memory_graph::alive(pid) { return } }
        let _ = fs::create_dir_all(&dir); for ext in ["pid", "port", "stream", "target", "engine", "version", "config"] { let _ = fs::remove_file(file(ext)); }
        if let Ok(c) = Command::new(&ab).env("AGENT_BROWSER_DAEMON", "1").env("AGENT_BROWSER_SESSION", &session).env("AGENT_BROWSER_IDLE_TIMEOUT_MS", "0").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(NO_WINDOW | DETACHED).spawn() { DAEMONS.lock().unwrap().insert(session.clone(), c); let _ = fs::write(file("config"), DAEMON_CONFIG); }
    }
    pub fn browser_start(&self) -> Result<String> {
        let s = browser_relay::status();
        if s["mode"] == "extension" { return Ok(format!("The user's {} is connected through the Dispatch extension (with their sign-ins). Your tabs open in a separate Dispatch window there.{}", js::text(&s["browser"]), if js::truthy(&s["paused"]) { " The user has paused agents in the browser: commands wait until they resume." } else { "" })) }
        ensure_dispatch_chrome(&self.global_dir())
    }
    /// The agent's browser settings: its own session, the Dispatch overlay as an init script, and the relay endpoint.
    pub fn browser_env(&self, name: &str, provider: &str) -> Vec<(String, String)> {
        if !self.agent_browser().exists() { return vec![] } let session = session_of(name);
        let r = (|| -> Result<Vec<(String, String)>> {
            let dir = self.global_dir().join("agent-browser"); fs::create_dir_all(&dir)?;
            let script = OVERLAY.replace("__AGENT__", &json!(session).to_string()).replace("__LOGO__", &json!(*LOGO).to_string()).replace("__ICON__", &json!(provider_svg(provider)).to_string());
            let jsf = dir.join(format!("{session}.js")); let cfg = dir.join(format!("{session}.json")); fs::write(&jsf, script)?; fs::write(&cfg, json!({ "initScripts": [jsf] }).to_string())?;
            let color = provider_color_svg(provider); browser_relay::set_agent(&session, provider, &if color.is_empty() { provider_svg(provider) } else { color });
            let relayed = !chrome_exe().is_empty() || browser_relay::status()["mode"] == "extension";
            let mut v = vec![("AGENT_BROWSER_SESSION".to_string(), session.clone()), ("AGENT_BROWSER_CONFIG".into(), cfg.to_string_lossy().into_owned())];
            if relayed { v.push(("AGENT_BROWSER_CDP".into(), browser_relay::endpoint(&session))); v.push(("AGENT_BROWSER_PIN_TAB".into(), "1".into())); } Ok(v)
        })();
        r.unwrap_or_else(|_| vec![("AGENT_BROWSER_SESSION".into(), session)])
    }
}
