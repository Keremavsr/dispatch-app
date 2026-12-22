//! The app behind the window (the old main.cjs, host.cjs and desk.cjs): up to five project tabs, each with an engine of its
//! own, and what they share: the small windows, the tray, the voice shortcut, the Telegram bot, custom tools and updates.
//! What needs the desktop (pickers, the clipboard, notifications, shortcuts) is asked of the window over `desk`, as before.
use super::{bellyflop::{self, Bellyflop, Live, Strip}, custom_tools::{self, Tools}, engine::{self, Handle, Host}, js, local_ai, mobile::Mobile, remote::{Away, Remote}, telegram::{self, Telegram}, updater::Updater, voice_key, whisper::Whisper};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{Arc, Mutex, Weak, mpsc}, time::Duration};

pub const MAX_TABS: usize = 5;
pub type Emit = dyn Fn(&str, Value) + Send + Sync;
fn s(v: &Value) -> String { js::text(v) }
fn arg(a: &Value, i: usize) -> Value { a.get(i).cloned().unwrap_or(Value::Null) }
fn same(a: &str, b: &str) -> bool { !a.is_empty() && !b.is_empty() && js::full(a).to_lowercase() == js::full(b).to_lowercase() }
fn test_home() -> Option<PathBuf> { std::env::var_os("DISPATCH_TEST_HOME").filter(|h| !h.is_empty()).map(PathBuf::from) }
fn env_on(k: &str) -> bool { std::env::var_os(k).is_some_and(|v| !v.is_empty()) }
/// Channels of this computer only: while the window works on another one they stay here.
pub fn local_channel(c: &str) -> bool { ["remote:", "overlay:", "tray:", "tabs:", "window:", "core:", "desk:", "bellyflop-live:", "update:", "mobile:"].iter().any(|p| c.starts_with(p)) }
pub const SHARED: [&str; 9] = ["desk", "tabs", "tab-shown", "voice-toggle", "voice-result", "voice-live", "tray-nav", "pack-open", "update"];

static TRAY: &[u8] = include_bytes!("../../../desktop/public/tray.png");
static TRAY_SPEAKING: &[u8] = include_bytes!("../../../desktop/public/tray-speaking.png");
static TRAY_MUTED: &[u8] = include_bytes!("../../../desktop/public/tray-muted.png");
static TRAY_DEAFENED: &[u8] = include_bytes!("../../../desktop/public/tray-deafened.png");
static ICON: &[u8] = include_bytes!("../../../desktop/public/icon-256.png");
fn b64(b: &[u8]) -> String { use base64::Engine as _; base64::engine::general_purpose::STANDARD.encode(b) }

/// What the app knows of a tab without asking its engine: kept fresh by jobs on the engine's thread, so no engine ever
/// waits for another.
#[derive(Clone, Default)]
pub struct Info { pub workspace: String, pub needs_folder: bool, pub status: Value, pub owner: String }
pub struct Tab { pub id: u64, pub handle: Handle, pub info: Arc<Mutex<Info>>, pub loaded: Mutex<bool> }
impl Tab {
    pub fn info(&self) -> Info { self.info.lock().unwrap().clone() }
    fn name(&self) -> String { let i = self.info(); if i.needs_folder { return "New tab".into() } let b = js::basename(&i.workspace); if b.is_empty() { i.workspace } else { b } }
    fn open(&self) -> bool { !self.info().needs_folder }
}
fn read_info(e: &engine::Engine) -> Info { Info { workspace: e.workspace.clone(), needs_folder: e.needs_folder, status: e.status(), owner: e.owner() } }

#[derive(Default)]
struct St {
    tabs: Vec<Arc<Tab>>, active: Option<u64>, seq: u64, tg_default: Option<u64>, zoom: Option<f64>, theme: Option<String>, material: bool,
    voice_key_ok: bool, voice_capture: bool, voice_era: u64, overlay_on: bool, overlay_ready: bool, overlay_pending: bool, overlay_shown: bool,
    tray_voices: HashMap<String, Option<Value>>, pending_pack: Option<String>, last_tabs: String, quitting: bool, seen: (bool, bool, bool), restored: bool, rest: bool, tray_asked: i64, tray_made: bool,
}

pub struct App {
    me: Weak<App>, st: Mutex<St>, emit: Box<Emit>, opts: engine::Opts, bin_dir: PathBuf,
    pub telegram: Arc<Telegram>, pub tools: Arc<Tools>, pub bellyflop: Arc<Bellyflop>, pub live: Arc<Live>, pub whisper: Arc<Whisper>, pub updater: Arc<Updater>,
    /// Other computers that work here: the project each one looks at, and whether it knows about tabs (0.2.11 and newer).
    guests: Mutex<HashMap<String, (u64, bool)>>, pub remote: Arc<Remote>, pub away: Arc<Away>, pub mobile: Arc<Mobile>,
    /// Held while it is decided which tab an event belongs to and it is passed on, so none lands in the project beside it.
    front: Mutex<()>, asked: Mutex<HashMap<String, mpsc::Sender<Value>>>, keys: Mutex<HashMap<String, Arc<dyn Fn() + Send + Sync>>>, notes: Mutex<Vec<(String, u64)>>,
}

/// Bellyflop's strip: a small window the window draws, by its name.
struct AppStrip(Weak<App>);
impl Strip for AppStrip {
    fn show(&self) { if let Some(a) = self.0.upgrade() { a.panel("bellyflop-live", "show", Value::Null); } }
    fn hide(&self) { if let Some(a) = self.0.upgrade() { a.panel("bellyflop-live", "hide", Value::Null); } }
    fn send(&self, patch: Value) { if let Some(a) = self.0.upgrade() { a.panel("bellyflop-live", "bellyflop-live", patch); } }
}

/// What the window wants to know of a project that is not in front.
const BEHIND: &[&str] = &["message", "activity", "attention", "question", "status-line", "starting", "context", "enlisted", "agent-action", "agent-setting-applied", "operation-reset"];
/// One project tab's link to the app.
struct TabHost { app: Weak<App>, id: u64 }
impl TabHost { fn app(&self) -> Option<Arc<App>> { self.app.upgrade() } }
impl Host for TabHost {
    fn capture(&self) -> Option<Vec<u8>> { crate::shell::capture() }
    fn usage(&self, all: &Value) -> bool { let Some(a) = self.app() else { return false }; for t in a.tabs() { let v = all.clone(); t.handle.post(move |e| e.on_usage(&v)); } true }
    fn send(&self, channel: &str, value: Value) { if let Some(a) = self.app() { a.tab_event(self.id, channel, value); } }
    fn free(&self, folder: &str) -> bool { self.app().is_none_or(|a| a.tabs().iter().all(|t| t.id == self.id || { let i = t.info(); i.needs_folder || !same(&i.workspace, folder) })) }
    fn focus_folder(&self, folder: &str) { if let Some(a) = self.app() && let Some(t) = a.tabs().into_iter().find(|t| { let i = t.info(); !i.needs_folder && same(&i.workspace, folder) }) { match a.remote.caller() { Some(c) => a.guest_goes(&c, t.id), None => a.activate(t.id) } } }
    fn changed(&self) { if let Some(a) = self.app() { a.refresh(self.id, |a| { a.save_tabs(); a.broadcast_tabs(None); }); } }
    fn boss_done(&self, text: &str) { if let Some(a) = self.app() { a.notify_boss_done(self.id, text); } }
    fn custom_tools_prompt(&self, boss: bool) -> String { self.app().map(|a| a.tools.prompt(boss)).unwrap_or_default() }
    fn choose_folder(&self) -> Option<String> { self.app()?.pick(json!({ "mode": "open", "folder": true })) }
    fn material(&self) -> Value { self.app().is_some_and(|a| a.st.lock().unwrap().material).into() }
    fn reveal(&self, file: &str) { if let Some(a) = self.app() { let f = js::full(file); match a.remote.caller() { Some(c) => a.remote.browse(&c, &js::dirname(&f), &js::basename(&f)), None => a.tell_desk("reveal", json!({ "target": f })) } } }
    fn open_path(&self, file: &str) { if let Some(a) = self.app() { a.ask_desk("open", json!({ "target": js::full(file) }), Some(Duration::from_secs(8)), Value::Null); } }
    fn open_url(&self, url: &str) { if let Some(a) = self.app() { a.open_url(url); } }
    fn trash(&self, file: &str) -> bool { self.app().is_some_and(|a| a.ask_desk("trash", json!({ "target": js::full(file) }), None, Value::Null).is_null()) }
    fn choose_file(&self, title: &str, filters: &[(&str, &[&str])], start: Option<&str>) -> Option<String> {
        self.app()?.pick(json!({ "mode": "open", "title": title, "path": start.unwrap_or(""), "filters": filters_json(filters) }))
    }
    fn image_url(&self, file: &str, size: u32) -> Option<String> { image_url(file, size) }
    fn account_changed(&self, provider: &str) -> bool { let Some(a) = self.app() else { return false }; for t in a.tabs() { let p = provider.to_string(); t.handle.post(move |e| e.on_account_change(&p)); } true }
    fn is_active(&self) -> bool { self.app().is_some_and(|a| a.st.lock().unwrap().active == Some(self.id)) }
    fn clipboard(&self, text: &str) { if let Some(a) = self.app() { match a.remote.caller() { Some(c) => a.remote.broadcast("remote:clipboard", &json!({ "client": c, "text": text })), None => a.tell_desk("copy", json!({ "text": text })) } } }
    fn telegram(&self) -> Option<Arc<Telegram>> { Some(self.app()?.telegram.clone()) }
    fn custom_tools(&self) -> Option<Arc<Tools>> { Some(self.app()?.tools.clone()) }
    fn bellyflop(&self) -> Option<Arc<Bellyflop>> { Some(self.app()?.bellyflop.clone()) }
    fn whisper(&self) -> Option<Arc<Whisper>> { Some(self.app()?.whisper.clone()) }
    fn voice_key_ok(&self) -> bool { self.app().is_some_and(|a| a.st.lock().unwrap().voice_key_ok) }
    fn register_voice_key(&self) { if let Some(a) = self.app() { std::thread::spawn(move || a.register_voice_key()); } }
    fn set_theme(&self, id: &str) { if let Some(a) = self.app() { a.set_theme(Some(id)); } }
    fn choose_save(&self, title: &str, default: &str, filters: &[(&str, &[&str])]) -> Option<String> { self.app()?.pick(json!({ "mode": "save", "title": title, "path": default, "filters": filters_json(filters) })) }
    fn take_pending_pack(&self) -> Option<String> { self.app()?.st.lock().unwrap().pending_pack.take() }
    fn documents(&self) -> PathBuf { crate::core::documents().unwrap_or_else(|| js::home().join("Documents")) }
}
fn filters_json(f: &[(&str, &[&str])]) -> Value { f.iter().map(|(n, e)| json!({ "name": n, "extensions": e })).collect::<Vec<_>>().into() }

/// A picture as a data: URL, scaled to fit `size` (icons and previews). SVG and ICO stay as they are.
pub fn image_url(file: &str, size: u32) -> Option<String> {
    let bytes = std::fs::read(file).ok()?; let lower = file.to_lowercase();
    if lower.ends_with(".svg") { return Some(format!("data:image/svg+xml;base64,{}", b64(&bytes))) }
    let img = image::load_from_memory(&bytes).ok()?; let img = if img.width() > size || img.height() > size { img.thumbnail(size, size) } else { img };
    let mut out = std::io::Cursor::new(vec![]); img.write_to(&mut out, image::ImageFormat::Png).ok()?; Some(format!("data:image/png;base64,{}", b64(out.get_ref())))
}
/// A picture scaled to `width`, as PNG.
fn png_width(bytes: &[u8], width: u32) -> Vec<u8> { image::load_from_memory(bytes).ok().map(|i| { let h = (i.height() * width / i.width().max(1)).max(1); let i = i.resize_exact(width, h, image::imageops::FilterType::Triangle); let mut o = std::io::Cursor::new(vec![]); let _ = i.write_to(&mut o, image::ImageFormat::Png); o.into_inner() }).unwrap_or_default() }

impl App {
    /// Starts the app: `emit` takes every event for the window.
    pub fn start(emit: Box<Emit>, opts: engine::Opts, bin_dir: PathBuf) -> Arc<App> {
        let app = Arc::new_cyclic(|me: &Weak<App>| {
            let dir = js::dispatch_home();
            let m = me.clone(); let (m2, m3) = (me.clone(), me.clone());
            let telegram = Telegram::new(&dir, telegram::Hooks {
                message: Box::new(move |text, files, reply_to| m.upgrade().ok_or_else(|| anyhow!("Dispatch is closing"))?.tg_message(text, files, reply_to)),
                command: Box::new(move |cmd, a| Ok(m2.upgrade().and_then(|x| x.tg_command(cmd, a)))),
                button: Box::new(move |data, _| Ok(m3.upgrade().map(|x| x.tg_button(data)))),
                commands: [("projects", "Open projects: tap one to talk to it"), ("status", "What every agent is doing"), ("use", "Talk to a project: /use <number or name>"), ("help", "How to use this chat")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
                log: Box::new(|t| println!("{t}")),
            });
            let m = me.clone(); let tools = Tools::new(&dir, custom_tools::Waits::default(), Box::new(move |c, v| { if let Some(a) = m.upgrade() { a.broadcast(c, v); } }));
            let exe = super::bellyflop_update::pick(&bin_dir, super::bellyflop_update::EXE).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "bellyflop".into());
            let bf = Bellyflop::new(local_ai::LocalAi::new(local_ai::Vault::default()), &exe);
            let live = Live::new(bf.clone(), Arc::new(AppStrip(me.clone())));
            let m = me.clone(); let updater = Updater::new(Box::new(move |c, v| { if let Some(a) = m.upgrade() { a.broadcast(c, v); } }), opts.packaged);
            let (m, m2, m3) = (me.clone(), me.clone(), me.clone()); let remote = Remote::new(&dir, Box::new(move |c, a, client| m.upgrade().map(|x| x.serve(c, a, client)).unwrap_or_else(|| Err(anyhow!("Dispatch is closing")))), Box::new(move |c, a, client| if let Some(t) = m3.upgrade().and_then(|x| x.guest_tab(client)) { t.handle.send(c, a); }), Box::new(move |on| if let Some(a) = m2.upgrade() { a.tell_desk("awake", json!({ "on": on })); }));
            let (m, m2) = (me.clone(), me.clone()); let away = Away::new(Box::new(move |c, v| { if let Some(a) = m.upgrade() { (a.emit)(c, v); } }), Box::new(move |c, a| m2.upgrade().ok_or_else(|| anyhow!("Dispatch is closing"))?.own(c, &a, None).unwrap_or_else(|| Err(anyhow!("No handler for {c}")))));
            let m = me.clone(); let mobile = Mobile::new(&dir, Box::new(move |c, a| m.upgrade().ok_or_else(|| anyhow!("Dispatch is closing"))?.mobile_call(c, a)));
            App { me: me.clone(), st: Mutex::new(St { seen: (false, true, false), ..Default::default() }), emit, opts, bin_dir, telegram, tools, bellyflop: bf, live, whisper: Arc::new(Whisper::new(Duration::from_secs(600))), updater, guests: Default::default(), remote, away, mobile, front: Default::default(), asked: Default::default(), keys: Default::default(), notes: Default::default() }
        });
        let a = app.clone(); app.telegram.on_change(move |s| { a.broadcast("telegram", s); for t in a.tabs() { t.handle.post(|e| e.on_telegram_change()); } });
        let a = app.clone(); app.mobile.on_status(move |s| a.broadcast("mobile:status", s));
        let a = app.clone(); app.bellyflop.on_failure(move |text| a.broadcast("bellyflop:failed", json!(text)));
        app.begin(); app
    }
    fn arc(&self) -> Arc<App> { self.me.upgrade().expect("app") }
    pub fn tabs(&self) -> Vec<Arc<Tab>> { self.st.lock().unwrap().tabs.clone() }
    fn tab(&self, id: u64) -> Option<Arc<Tab>> { self.tabs().into_iter().find(|t| t.id == id) }
    pub fn active(&self) -> Option<Arc<Tab>> { let st = self.st.lock().unwrap(); st.active.and_then(|id| st.tabs.iter().find(|t| t.id == id).cloned()) }
    fn open_tabs(&self) -> Vec<Arc<Tab>> { self.tabs().into_iter().filter(|t| t.open()).collect() }

    // ── The window ──
    /// An event for the window, as the tab in front would have passed it on.
    /// While it works on another computer, the tabs in the window are those of that computer.
    fn tell_window(&self, channel: &str, value: Value) { if matches!(channel, "tabs" | "tab-shown") && self.away.on() { return } if !self.away.on() || local_channel(channel) || SHARED.contains(&channel) { (self.emit)(channel, value); } }
    /// To every tab: the one in front shows it, another computer that works here hears it too.
    pub fn broadcast(&self, channel: &str, value: Value) { if channel == "tabs" { self.tell_guests_tabs(); } else { self.remote.broadcast(channel, &value); } self.tell_window(channel, value); }
    fn tab_event(&self, id: u64, channel: &str, value: Value) {
        self.tell_others(id, channel, &value); let _one = self.front.lock().unwrap();
        if self.st.lock().unwrap().active == Some(id) { self.tell_window(channel, value); }
        // The window keeps the projects behind the one in front up to date, so they are complete the moment they are shown.
        else if BEHIND.contains(&channel) && !self.away.on() { (self.emit)("behind", json!({ "id": id, "channel": channel, "value": value })); }
    }
    /// Another computer that works here, and the phone.
    fn tell_others(&self, id: u64, channel: &str, value: &Value) {
        if channel != "tab-shown" && self.remote.anyone() {
            let first = self.st.lock().unwrap().tabs.first().map(|t| t.id); let guests = self.guests.lock().unwrap();
            self.remote.tell_each(|c| match guests.get(c) {
                Some((t, _)) if *t == id => Some((channel.into(), value.clone())), Some((_, true)) if BEHIND.contains(&channel) => Some(("behind".into(), json!({ "id": id, "channel": channel, "value": value }))),
                None if first == Some(id) => Some((channel.into(), value.clone())), _ => None });
        }
        if let Some(t) = self.tab(id) { self.mobile.tab_event(&t.info().workspace, t.open(), channel, value); }
    }
    // ── Another computer looks at one project at a time, whatever is in front here ──
    fn guest_tab(&self, client: &str) -> Option<Arc<Tab>> { let id = self.guests.lock().unwrap().get(client).map(|g| g.0); id.and_then(|i| self.tab(i)).or_else(|| self.tabs().into_iter().next()) }
    fn shown(&self, id: u64) -> Value { let info = self.tab(id).map(|t| t.info()).unwrap_or_default(); json!({ "id": id, "path": info.workspace, "needsFolder": info.needs_folder }) }
    fn guest_state(&self, id: u64) -> Value { let mut v = self.tabs_state(None); for t in v["tabs"].as_array_mut().into_iter().flatten() { t["active"] = json!(t["id"] == id); } v }
    fn tell_guests_tabs(&self) { if !self.remote.anyone() { return } let g = self.guests.lock().unwrap(); for (c, (id, _)) in g.iter().filter(|x| x.1.1) { self.remote.tell(c, "tabs", &self.guest_state(*id)); } }
    fn guest_goes(&self, client: &str, id: u64) {
        let Some(t) = self.tab(id) else { return }; *t.loaded.lock().unwrap() = true; let shown = self.shown(id);
        { let mut g = self.guests.lock().unwrap(); let e = g.entry(client.into()).or_insert((id, false)); e.0 = id; if e.1 { self.remote.tell(client, "tab-shown", &shown); } } self.tell_guests_tabs();
    }
    /// The tab calls of another computer. `tabs:enter` is its first one, with the folder it looked at before; without one it starts with what is in front here.
    fn guest_tabs(&self, channel: &str, a: &Value, client: &str) -> Option<Result<Value>> {
        let now = self.guest_tab(client).map(|t| t.id); let id = || arg(a, 0).as_u64();
        let open = |folder: &str| -> Result<Value> {
            let Some((id, blank)) = self.opened(folder, now)? else { return Ok(Value::Null) }; self.save_tabs(); self.broadcast_tabs(None); self.guest_goes(client, id);
            if let Some(b) = blank && self.st.lock().unwrap().active != Some(b) && !self.guests.lock().unwrap().values().any(|g| g.0 == b) { self.close_tab(b)?; } Ok(id.into())
        };
        Some(match channel {
            "tabs:enter" => {
                let was = s(&arg(a, 0)); let t = self.open_tabs().into_iter().find(|t| !was.is_empty() && same(&t.info().workspace, &was)).or_else(|| self.active()).or_else(|| self.tabs().into_iter().next())?;
                self.guests.lock().unwrap().insert(client.into(), (t.id, true)); Ok(json!({ "shown": self.shown(t.id), "tabs": self.guest_state(t.id) }))
            }
            "tabs:list" => Ok(self.guest_state(now.unwrap_or(0))),
            "tabs:switch" => { if let Some(i) = id() { self.guest_goes(client, i); } Ok(json!(true)) }
            "tabs:step" => { let tabs = self.tabs(); let n = tabs.len(); if let Some(i) = tabs.iter().position(|t| Some(t.id) == now) { self.guest_goes(client, tabs[if super::vault_tools::number(&arg(a, 0)) < 0.0 { i + n - 1 } else { i + 1 } % n].id); } Ok(json!(true)) }
            "tabs:open" => open(&s(&arg(a, 0))),
            "tabs:open-blank" => self.chat_folder().and_then(|f| open(&f)),
            _ => return None,
        })
    }
    fn send_to(&self, id: Option<u64>, channel: &str, value: Value) { if let Some(id) = id { self.tab_event(id, channel, value) } }
    fn send_active(&self, channel: &str, value: Value) { let id = self.st.lock().unwrap().active; self.send_to(id, channel, value) }
    pub fn tell_desk(&self, op: &str, mut v: Value) { v["op"] = op.into(); (self.emit)("desk", v); }
    /// Asks the window and waits for its answer. `wait`: how long, then `otherwise`.
    pub fn ask_desk(&self, op: &str, mut v: Value, wait: Option<Duration>, otherwise: Value) -> Value {
        let id = js::uuid(); let (tx, rx) = mpsc::channel(); self.asked.lock().unwrap().insert(id.clone(), tx); v["id"] = id.clone().into(); self.tell_desk(op, v);
        let got = match wait { Some(w) => rx.recv_timeout(w).ok(), None => rx.recv().ok() }; self.asked.lock().unwrap().remove(&id); got.unwrap_or(otherwise)
    }
    fn panel(&self, name: &str, channel: &str, value: Value) { self.tell_desk("panel", json!({ "name": name, "channel": channel, "value": value })); }
    /// A file or folder the user picks. `o`: mode, title, path, filters, folder.
    pub fn pick(&self, o: Value) -> Option<String> {
        if let Some(client) = self.remote.caller() {
            let r = self.remote.dialog(&client, &s(&o["mode"]), json!({ "title": s(&o["title"]), "properties": if o["folder"] == json!(true) { json!(["openDirectory"]) } else { json!(["openFile"]) }, "defaultPath": s(&o["path"]), "filters": o["filters"] }));
            if r["canceled"] == json!(true) { return None } return r["filePaths"][0].as_str().or(r["filePath"].as_str()).filter(|x| !x.is_empty()).map(String::from)
        }
        let v = json!({ "mode": o["mode"], "title": s(&o["title"]), "button": "", "path": s(&o["path"]), "filters": if o["filters"].is_array() { o["filters"].clone() } else { json!([]) }, "folder": o["folder"] == json!(true), "many": false });
        self.ask_desk("pick", v, None, Value::Null).as_array().and_then(|l| l.first()).and_then(Value::as_str).filter(|x| !x.is_empty()).map(String::from)
    }
    pub fn open_url(&self, url: &str) { if regex::Regex::new(r"(?i)^(https?|mailto|ms-settings|vscode|obsidian):").unwrap().is_match(url) { self.ask_desk("open", json!({ "target": url }), Some(Duration::from_secs(8)), Value::Null); } }
    fn reveal_window(&self) { (self.emit)("window:show", json!(true)); }
    fn read_ui(&self) -> Value { js::read_json(&js::dispatch_home().join("ui.json")).filter(Value::is_object).unwrap_or_else(|| json!({})) }

    // ── Tabs ──
    fn tabs_file(&self) -> PathBuf { js::dispatch_home().join("tabs.json") }
    fn save_tabs(&self) {
        if test_home().is_some() && !env_on("DISPATCH_TEST_TABS") { return }
        let (tabs, active) = { let st = self.st.lock().unwrap(); (st.tabs.clone(), st.active) };
        let list: Vec<String> = tabs.iter().filter(|t| t.open()).map(|t| t.info().workspace).collect();
        let act = tabs.iter().find(|t| Some(t.id) == active).filter(|t| t.open()).map(|t| t.info().workspace);
        let _ = std::fs::create_dir_all(js::dispatch_home()); let _ = std::fs::write(self.tabs_file(), serde_json::to_string_pretty(&json!({ "tabs": list, "active": act })).unwrap_or_default());
    }
    pub fn tabs_state(&self, from: Option<usize>) -> Value {
        let st = self.st.lock().unwrap();
        json!({ "max": MAX_TABS, "from": from, "telegram": st.tg_default, "tabs": st.tabs.iter().map(|t| { let i = t.info(); let mut o = json!({ "id": t.id, "name": t.name(), "path": if i.needs_folder { String::new() } else { i.workspace.clone() }, "active": st.active == Some(t.id) }); if let Some(m) = i.status.as_object() { for (k, v) in m { o[k] = v.clone(); } } o }).collect::<Vec<_>>() })
    }
    fn broadcast_tabs(&self, from: Option<usize>) {
        let state = self.tabs_state(from); let mut quiet = state.clone(); quiet["from"] = Value::Null; self.st.lock().unwrap().last_tabs = quiet.to_string();
        self.broadcast("tabs", state); self.mobile.event_api("tabs:changed", "tabs:changed", "tabs:list", json!([]));
    }
    /// Reads what each tab's engine knows again, then runs `then`.
    fn refresh(&self, id: u64, then: impl FnOnce(&App) + Send + 'static) {
        let Some(t) = self.tab(id) else { return then(self) }; let info = t.info.clone(); let me = self.arc();
        t.handle.post(move |e| { *info.lock().unwrap() = read_info(e); std::thread::spawn(move || then(&me)); });
    }
    fn refresh_all(&self) { for t in self.tabs() { let info = t.info.clone(); t.handle.post(move |e| *info.lock().unwrap() = read_info(e)); } }
    fn engine_opts(&self) -> engine::Opts { self.opts.clone() }
    fn create_tab(&self, folder: Option<&str>) -> Arc<Tab> {
        let id = { let mut st = self.st.lock().unwrap(); st.seq += 1; st.seq };
        let host = Arc::new(TabHost { app: self.me.clone(), id });
        let handle = engine::start(host, self.engine_opts(), folder.map(String::from));
        let info = Arc::new(Mutex::new(handle.ask(|e| read_info(e)).unwrap_or_default()));
        let tab = Arc::new(Tab { id, handle, info, loaded: Mutex::new(false) });
        self.st.lock().unwrap().tabs.push(tab.clone()); tab
    }
    pub fn activate(&self, id: u64) {
        let shown = self.shown(id);
        let from = { let _one = self.front.lock().unwrap(); let from = { let mut st = self.st.lock().unwrap(); if st.active == Some(id) || !st.tabs.iter().any(|t| t.id == id) { return } let from = st.active.and_then(|a| st.tabs.iter().position(|t| t.id == a)); st.active = Some(id); from }; self.tell_window("tab-shown", shown); from };
        if let Some(t) = self.tab(id) { *t.loaded.lock().unwrap() = true; }
        self.save_tabs(); self.broadcast_tabs(from); self.tell_others(id, "tab-shown", &Value::Null);
    }
    pub fn close_tab(&self, id: u64) -> Result<()> {
        let (tab, i, n) = { let st = self.st.lock().unwrap(); let Some(i) = st.tabs.iter().position(|t| t.id == id) else { return Ok(()) }; (st.tabs[i].clone(), i, st.tabs.len()) };
        if n == 1 { bail!("This is the last tab.") }
        tab.handle.quit();
        let next = { let mut st = self.st.lock().unwrap(); st.tabs.remove(i); if st.tg_default == Some(id) { st.tg_default = None; } if st.active == Some(id) { st.active = None; Some(st.tabs[i.min(st.tabs.len() - 1)].id) } else { None } };
        let near = { let st = self.st.lock().unwrap(); st.tabs[i.min(st.tabs.len() - 1)].id }; let moved: Vec<String> = self.guests.lock().unwrap().iter().filter(|g| g.1.0 == id).map(|g| g.0.clone()).collect(); for c in moved { self.guest_goes(&c, near); }
        match next { Some(n) => self.activate(n), None => { self.save_tabs(); self.broadcast_tabs(None); } }
        Ok(())
    }
    pub fn open_tab(&self, folder: &str, caller: Option<u64>) -> Result<Value> {
        let Some((id, blank)) = self.opened(folder, caller)? else { return Ok(Value::Null) }; self.activate(id); if let Some(b) = blank { let _ = self.close_tab(b); } Ok(id.into())
    }
    /// The tab of a folder, a new one when it is not open yet, and the empty tab it takes the place of. Nothing when no folder was chosen.
    fn opened(&self, folder: &str, caller: Option<u64>) -> Result<Option<(u64, Option<u64>)>> {
        let folder = if folder.is_empty() { match self.pick(json!({ "mode": "open", "title": "Open a project in a new tab", "folder": true })) { Some(f) => f, None => return Ok(None) } } else { folder.to_string() };
        match std::fs::metadata(&folder) { Ok(m) if m.is_dir() => {} Ok(_) => bail!("Not a folder."), Err(_) => bail!("ENOENT: no such file or directory, stat '{folder}'") }
        if let Some(t) = self.open_tabs().into_iter().find(|t| same(&t.info().workspace, &folder)) { return Ok(Some((t.id, None))) }
        let blank = caller.and_then(|c| self.tab(c)).filter(|t| t.info().needs_folder);
        if blank.is_none() && self.tabs().len() >= MAX_TABS { bail!("Up to {MAX_TABS} projects can be open. Close a tab first.") }
        Ok(Some((self.create_tab(Some(&folder)).id, blank.map(|b| b.id))))
    }
    /// A tab without a project gets a folder of its own, "Dispatch Chats/Chat 1"; one opened and never used is taken again.
    fn chat_folder(&self) -> Result<String> {
        let base = test_home().unwrap_or_else(js::home).join("Dispatch Chats");
        for n in 1.. {
            let dir = base.join(format!("Chat {n}")); let d = dir.to_string_lossy().into_owned();
            if self.open_tabs().iter().any(|t| same(&t.info().workspace, &d)) { continue }
            if dir.exists() {
                let used = match std::fs::read_dir(&dir) { Ok(r) => r.flatten().any(|f| ![".dispatch", ".claude"].contains(&f.file_name().to_string_lossy().as_ref())) || std::fs::read_dir(dir.join(".dispatch").join("operations")).map(|r| r.count() > 0).unwrap_or_else(|e| e.kind() != std::io::ErrorKind::NotFound), Err(e) => e.kind() != std::io::ErrorKind::NotFound };
                if used { continue }
            }
            std::fs::create_dir_all(&dir)?; return Ok(d)
        }
        unreachable!()
    }

    // ── Telegram: one bot for every tab ──
    fn find_tab(&self, name: &str) -> Option<Arc<Tab>> {
        let n = js::trim(name).to_lowercase(); if n.is_empty() { return None } let list = self.open_tabs();
        if let Some(t) = list.iter().find(|t| t.name().to_lowercase() == n) { return Some(t.clone()) }
        let starts: Vec<_> = list.iter().filter(|t| t.name().to_lowercase().starts_with(&n)).collect(); (starts.len() == 1).then(|| starts[0].clone())
    }
    fn tg_target(&self) -> Option<Arc<Tab>> {
        let (def, active) = { let st = self.st.lock().unwrap(); (st.tg_default, st.active) }; let list = self.open_tabs();
        list.iter().find(|t| Some(t.id) == def).cloned().or_else(|| list.iter().find(|t| Some(t.id) == active).cloned()).or_else(|| list.first().cloned())
    }
    fn set_tg_default(&self, id: u64) { self.st.lock().unwrap().tg_default = Some(id); self.broadcast_tabs(None); }
    fn tg_message(&self, text: &str, files: Vec<Value>, reply_to: &str) -> Result<()> {
        let mut target = None; let mut body = text.to_string();
        if let Some(c) = regex::Regex::new(r"^@([^\s:]+)[:,]?\s*([\s\S]*)$").unwrap().captures(text) {
            let t = self.find_tab(&c[1]).ok_or_else(|| anyhow!("no open project \"{}\". Open: {}.", &c[1], { let l: Vec<String> = self.open_tabs().iter().map(|t| t.name()).collect(); if l.is_empty() { "none".into() } else { l.join(", ") } }))?;
            body = c[2].to_string(); self.set_tg_default(t.id); target = Some(t);
        } else if !reply_to.is_empty() && let Some(r) = regex::Regex::new(r"^\[([^\]·]+?)(?:\s·\s[^\]]*)?\]").unwrap().captures(reply_to) { target = self.find_tab(&r[1]); }
        let target = target.or_else(|| self.tg_target()).ok_or_else(|| anyhow!("no project is open in Dispatch."))?;
        if js::trim(&body).is_empty() && files.is_empty() { self.set_tg_default(target.id); self.telegram.send(&format!("Now talking to {}.", target.name()), &Value::Null)?; return Ok(()) }
        let (tx, rx) = mpsc::channel(); target.handle.post(move |e| e.telegram_in(&body, files, move |_, r| { let _ = tx.send(r); }));
        rx.recv().map_err(|_| anyhow!("The project tab closed"))?
    }
    fn pick_buttons(&self, list: &[Arc<Tab>], def: Option<u64>) -> Value { list.iter().map(|t| json!([{ "text": format!("{}{}", if Some(t.id) == def { "● " } else { "" }, t.name()), "data": format!("use:{}", t.id) }])).collect::<Vec<_>>().into() }
    fn owner_of(&self, t: &Tab) -> String { t.handle.ask(|e| e.owner()).unwrap_or_else(|| t.info().owner) }
    fn tg_command(&self, cmd: &str, a: &str) -> Option<Value> {
        let list = self.open_tabs(); let def = self.tg_target(); let def_id = def.as_ref().map(|t| t.id); let none = || Some(json!("No project is open in Dispatch."));
        match cmd {
            "projects" | "where" => if list.is_empty() { none() } else { Some(json!({ "text": format!("Open projects. Tap one to talk to it; {}.\nA reply to a message goes back to that message's project.", def.as_ref().map_or("none chosen".to_string(), |d| format!("now: {}", d.name()))), "buttons": self.pick_buttons(&list, def_id) })) },
            "use" => {
                if a.is_empty() { return if list.is_empty() { none() } else { Some(json!({ "text": "Which project?", "buttons": self.pick_buttons(&list, def_id) })) } }
                let t = match a.parse::<usize>() { Ok(n) if n >= 1 => list.get(n - 1).cloned(), _ => self.find_tab(a) };
                let Some(t) = t else { return Some(json!(format!("No open project \"{a}\". Send /projects to see them."))) };
                self.set_tg_default(t.id); Some(json!(format!("Messages now go to {} ({} answers).", t.name(), self.owner_of(&t))))
            }
            "status" => if list.is_empty() { none() } else { Some(json!(list.iter().map(|t| { let team = t.handle.ask(|e| e.team_status()).unwrap_or_default(); format!("{}{}\n{}", t.name(), if Some(t.id) == def_id { " (now)" } else { "" }, if team.is_empty() { "  no team".to_string() } else { team.iter().map(|a| format!("  {}: {}", s(&a["name"]), s(&a["state"]))).collect::<Vec<_>>().join("\n") }) }).collect::<Vec<_>>().join("\n\n"))) },
            "help" => Some(json!({ "text": format!("Write anything and {} answers.\nTap / for commands. /projects switches project; @name message also works.\nReply to a message: the answer goes to that project.\nWhen an agent waits 20 s for a command approval, it comes here with Approve / Deny buttons.", def.as_ref().map_or("the open project".to_string(), |d| d.name())), "buttons": if list.len() > 1 { self.pick_buttons(&list, def_id) } else { json!([]) } })),
            _ => None,
        }
    }
    fn tg_button(&self, data: &str) -> Value {
        if let Some(id) = data.strip_prefix("use:") {
            let Some(t) = self.open_tabs().into_iter().find(|x| x.id.to_string() == id) else { return json!({ "toast": "That project is no longer open." }) };
            self.set_tg_default(t.id); return json!({ "toast": format!("Now: {}", t.name()), "text": format!("Messages now go to {} ({} answers).", t.name(), self.owner_of(&t)) })
        }
        for t in self.open_tabs() { let d = data.to_string(); if let Some(r) = t.handle.ask(move |e| e.telegram_button(&d)).flatten() { return r } }
        json!({ "toast": "This is no longer open." })
    }

    // ── Theme and zoom ──
    fn initial_theme(&self) -> String { let u = self.read_ui(); let t = s(&u["theme"]); if !js::truthy(&u["themeMigrated"]) && (t.is_empty() || t == "dark") { "courier".into() } else if t.is_empty() { "courier".into() } else { t } }
    pub fn set_theme(&self, id: Option<&str>) { let id = id.filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| self.initial_theme()); let ok = id == "frosted"; { let mut st = self.st.lock().unwrap(); st.theme = Some(id); st.material = ok; } self.broadcast("material", json!(ok)); }
    const ZOOMS: [f64; 10] = [0.7, 0.8, 0.9, 1.0, 1.1, 1.2, 1.3, 1.5, 1.75, 2.0];
    fn zoom_now(&self) -> f64 { if let Some(z) = self.st.lock().unwrap().zoom { return z } let z = self.read_ui()["zoom"].as_f64().filter(|z| Self::ZOOMS.contains(z)).unwrap_or(1.0); self.st.lock().unwrap().zoom = Some(z); z }
    fn set_zoom(&self, next: f64) -> f64 {
        if next == self.zoom_now() { return next } self.st.lock().unwrap().zoom = Some(next);
        let mut u = self.read_ui(); u["zoom"] = json!(next); let _ = std::fs::create_dir_all(js::dispatch_home()); let _ = std::fs::write(js::dispatch_home().join("ui.json"), serde_json::to_string_pretty(&u).unwrap_or_default());
        self.broadcast("zoom", json!(next)); next
    }
    fn step_zoom(&self, dir: f64) -> f64 { if dir == 0.0 { return self.set_zoom(1.0) } let i = Self::ZOOMS.iter().position(|z| *z == self.zoom_now()).map_or(-1, |i| i as i64); self.set_zoom(Self::ZOOMS[(i + if dir < 0.0 { -1 } else { 1 }).clamp(0, Self::ZOOMS.len() as i64 - 1) as usize]) }

    // ── The voice shortcut and its small window ──
    fn notify_boss_done(&self, id: u64, text: &str) {
        let (focus, active) = { let st = self.st.lock().unwrap(); (st.seen.0, st.active) }; if focus && active == Some(id) { return }
        let clean = regex::Regex::new(r"[*_`#>]").unwrap().replace_all(text, ""); let line = clean.split('\n').map(str::trim).find(|l| !l.is_empty()).unwrap_or("Finished.").to_string();
        let body = if js::len(&line) > 140 { format!("{}…", js::cut(&line, 139)) } else { line };
        let name = self.tab(id).map(|t| t.name()).unwrap_or_default(); let note = js::uuid();
        { let mut n = self.notes.lock().unwrap(); n.push((note.clone(), id)); if n.len() > 20 { n.remove(0); } }
        self.tell_desk("note", json!({ "id": note, "title": format!("Boss finished · {name}"), "body": body }));
    }
    fn voice_key(&self) -> String { voice_key::of(&self.read_ui()) }
    fn on_voice_key(&self, force: bool) {
        let (visible, focus) = { let st = self.st.lock().unwrap(); (st.seen.1, st.seen.0) };
        if !force && visible && focus { return self.send_active("voice-toggle", Value::Null) }
        let stop = { let st = self.st.lock().unwrap(); st.overlay_on && st.overlay_shown && st.overlay_ready }; if stop { return self.panel("overlay", "overlay-stop", Value::Null) }
        self.show_overlay();
    }
    fn show_overlay(&self) {
        let ready = { let mut st = self.st.lock().unwrap(); st.overlay_on = true; st.overlay_shown = true; if !st.overlay_ready { st.overlay_pending = true; } st.overlay_ready };
        self.panel("overlay", "show", Value::Null); if ready { self.panel("overlay", "overlay-start", Value::Null); }
    }
    fn hide_overlay(&self) { { let mut st = self.st.lock().unwrap(); st.overlay_on = false; st.overlay_shown = false; } self.panel("overlay", "hide", Value::Null); }
    /// The shortcuts that work in every app: the voice key, and Bellyflop's live key when that is on.
    pub fn register_voice_key(&self) {
        let era = { let mut st = self.st.lock().unwrap(); st.voice_era += 1; st.voice_era };
        self.keys.lock().unwrap().clear(); self.tell_desk("keys-off", json!({}));
        if self.live.settings_changed() { let l = self.live.clone(); self.register_key("Control+Alt+B", Arc::new(move || l.toggle())); }
        if self.st.lock().unwrap().voice_capture { return }
        if test_home().is_some() && !env_on("DISPATCH_TEST_VOICE_KEY") { self.st.lock().unwrap().voice_key_ok = true; return }
        let me = self.me.clone(); let ok = self.register_key(&self.voice_key(), Arc::new(move || if let Some(a) = me.upgrade() { a.on_voice_key(false) }));
        self.st.lock().unwrap().voice_key_ok = ok;
        if !ok { let me = self.me.clone(); std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(30)); if let Some(a) = me.upgrade() && a.st.lock().unwrap().voice_era == era { a.register_voice_key(); } }); }
    }
    fn register_key(&self, key: &str, f: Arc<dyn Fn() + Send + Sync>) -> bool {
        self.keys.lock().unwrap().insert(key.into(), f.clone());
        let ok = self.ask_desk("key", json!({ "key": key }), Some(Duration::from_secs(5)), json!(false)) == json!(true);
        if !ok { let mut k = self.keys.lock().unwrap(); if k.get(key).is_some_and(|x| Arc::ptr_eq(x, &f)) { k.remove(key); } } ok
    }

    // ── Tray ──
    fn show_tray_voice(&self) {
        let st = self.st.lock().unwrap().tray_voices.values().find_map(|v| v.clone());
        let name = st.as_ref().map(|v| if v["deafened"] == json!(true) { "deafened" } else if v["muted"] == json!(true) { "muted" } else if v["speaking"] == json!(true) { "speaking" } else { "call" });
        let tip = match name { Some("deafened") => "Dispatch · in a call, mic and sound off", Some("muted") => "Dispatch · in a call, mic off", Some("speaking") => "Dispatch · talking", Some("call") => "Dispatch · in a call", _ => "Dispatch" };
        let img = match name { Some("deafened") => TRAY_DEAFENED, Some("muted") => TRAY_MUTED, Some("speaking") => TRAY_SPEAKING, _ => TRAY };
        if self.st.lock().unwrap().tray_made { self.tell_desk("tray", json!({ "png": b64(img), "tip": tip })); }
        let badge = matches!(name, Some(n) if n != "call"); (self.emit)("window:badge", json!({ "png": if badge { b64(&png_width(img, 16)) } else { String::new() }, "text": if badge { tip } else { "" } }));
    }
    fn create_tray(&self) { self.st.lock().unwrap().tray_made = true; self.tell_desk("tray", json!({ "png": b64(TRAY), "tip": "Dispatch" })); }
    fn show_tray_menu(&self) {
        { let mut st = self.st.lock().unwrap(); if js::now() - st.tray_asked < 250 { return } st.tray_asked = js::now(); }
        let open = self.open_tabs(); let (mut running, mut needs) = (0, 0); for t in &open { let i = t.info(); running += i.status["running"].as_i64().unwrap_or(0); needs += i.status["needs"].as_i64().unwrap_or(0); }
        let recent: Vec<String> = js::read_json(&js::dispatch_home().join("workspaces.json")).and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().map(s).collect();
        let tmp = js::full(&std::env::temp_dir().to_string_lossy()).to_lowercase();
        let recent: Vec<Value> = recent.into_iter().filter(|w| !open.iter().any(|t| same(&t.info().workspace, w)) && !js::full(w).to_lowercase().starts_with(&tmp) && Path::new(w).exists()).take(5).map(|w| json!({ "name": ({ let b = js::basename(&w); if b.is_empty() { w.clone() } else { b } }), "path": w })).collect();
        let folder = open.iter().map(|t| t.name()).collect::<Vec<_>>().join(", ");
        self.panel("tray-menu.html", "tray:state", json!({ "icon": format!("data:image/png;base64,{}", b64(&png_width(ICON, 44))), "folder": if folder.is_empty() { "No project".into() } else { folder }, "running": running, "attention": needs, "recent": recent }));
    }
    fn tray_action(&self, action: &str, a: &Value) {
        self.panel("tray-menu.html", "hide", Value::Null);
        if action == "quit" { self.st.lock().unwrap().quitting = true; return (self.emit)("core:quit", Value::Null) }
        if action == "hide" { return } self.reveal_window();
        if action == "view" { self.send_active("tray-nav", json!({ "view": s(a) })); }
        else if action == "workspace" { let active = self.st.lock().unwrap().active; if let Err(e) = self.open_tab(&s(a), active) { self.send_active("send-error", json!(e.to_string())); } }
    }

    // ── Calls from the window ──
    fn desk_event(&self, name: &str, v: &Value) {
        match name {
            "key" => { let f = self.keys.lock().unwrap().get(&s(v)).cloned(); if let Some(f) = f { std::thread::spawn(move || f()); } }
            "tray" => match s(v).as_str() { "right-click" => self.show_tray_menu(), "click" | "double-click" => self.reveal_window(), _ => {} },
            "note" => { let id = s(v); let tab = { let mut n = self.notes.lock().unwrap(); n.iter().position(|(x, _)| *x == id).map(|i| n.remove(i).1) }; if let Some(t) = tab { self.reveal_window(); self.activate(t); } }
            "resume" => self.woke(),
            _ => {}
        }
    }
    /// The computer woke up: shortcuts and connector sign-ins again.
    fn woke(&self) { let me = self.arc(); std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(1500)); me.register_voice_key(); std::thread::sleep(Duration::from_millis(4500)); super::connectors::wake(); }); }
    /// One call of the window. App channels are answered here, the rest by the tab in front (or another computer).
    pub fn invoke(&self, channel: &str, a: Value) -> Result<Value> {
        if let Some(h) = test_hook() { match channel { "voice:status" => return Ok(json!({ "installed": true, "mic": "" })), "voice:warm" => return Ok(json!(true)), "voice:transcribe" => { let n = h.words.fetch_add(1, std::sync::atomic::Ordering::Relaxed); return Ok(json!(["Merhaba", "Merhaba dünya", "Merhaba dünya nasılsın"][n.min(2)])) } _ => {} } }
        if self.away.on() && channel.starts_with("tabs:") {
            if self.away.tabs() { return self.away.invoke(channel, a) } // a Dispatch before 0.2.11 shows one project only
            if channel == "tabs:list" { let i = self.away.invoke("info", json!([]))?; let p = s(&i["workspace"]); return Ok(json!({ "max": MAX_TABS, "single": true, "tabs": [{ "id": 0, "name": js::basename(&p), "path": p, "active": true }] })) }
            bail!("Update Dispatch on the other computer to switch between its projects.")
        }
        if self.away.on() && !local_channel(channel) { return self.away.invoke(channel, a) }
        if let Some(r) = self.own(channel, &a, None) { return r }
        let t = self.active().ok_or_else(|| anyhow!("This project tab is closed."))?; t.handle.invoke(channel, a)
    }
    /// Fire and forget (keystrokes, sizes, the small windows).
    pub fn send(&self, channel: &str, a: Value) {
        if let Some(h) = test_hook() && ["overlay:done", "overlay:live", "overlay:close", "tray:action", "bellyflop-live:said", "bellyflop-live:close"].contains(&channel) {
            let mut line = vec![json!(channel)]; line.extend(a.as_array().cloned().unwrap_or_default()); use std::io::Write as _;
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(h.dir.join("heard.txt")) { let _ = writeln!(f, "{}", Value::Array(line)); }
        }
        if self.away.on() && !local_channel(channel) { return self.away.send(channel, a) }
        if self.own_send(channel, &a) { return }
        if let Some(t) = self.active() { t.handle.send(channel, a); }
    }
    fn own_send(&self, channel: &str, a: &Value) -> bool {
        match channel {
            "overlay:ready" => { let start = { let mut st = self.st.lock().unwrap(); st.overlay_ready = true; std::mem::take(&mut st.overlay_pending) }; if start { self.panel("overlay", "overlay-start", Value::Null); } }
            "overlay:done" => { self.hide_overlay(); let t = js::trim(&s(&arg(a, 0))).to_string(); if !t.is_empty() { self.send_active("voice-result", json!(t)); } }
            "overlay:live" => self.send_active("voice-live", json!(s(&arg(a, 0)))),
            "overlay:close" => self.hide_overlay(),
            "tray:voice" => { let v = arg(a, 0); self.st.lock().unwrap().tray_voices.insert("window".into(), v.is_object().then(|| json!({ "speaking": v["speaking"] == json!(true), "muted": v["muted"] == json!(true), "deafened": v["deafened"] == json!(true) }))); self.show_tray_voice(); }
            "tray:ready" => {}
            "tray:action" => self.tray_action(&s(&arg(a, 0)), &arg(a, 1)),
            "bellyflop-live:ready" => self.live.ready(),
            "bellyflop-live:said" => { let (l, t) = (self.live.clone(), s(&arg(a, 0))); std::thread::spawn(move || l.said(&t)); }
            "bellyflop-live:close" => self.live.hide(),
            "bellyflop-live:mouse" => {}
            _ => return false,
        }
        true
    }
    /// `client`: the other computer that asks, when it is one.
    fn own(&self, channel: &str, a: &Value, client: Option<&str>) -> Option<Result<Value>> {
        let caller = self.st.lock().unwrap().active;
        Some(Ok(match channel {
            "tabs:list" => self.tabs_state(None),
            "tabs:open" => return Some(self.open_tab(&s(&arg(a, 0)), caller)),
            "tabs:open-blank" => { let blank = caller.and_then(|c| self.tab(c)).is_some_and(|t| t.info().needs_folder); if !blank && self.tabs().len() >= MAX_TABS { return Some(Err(anyhow!("Up to {MAX_TABS} projects can be open. Close a tab first."))) } return Some(self.chat_folder().and_then(|f| self.open_tab(&f, caller))) }
            "tabs:switch" => { if let Some(id) = arg(a, 0).as_u64() { self.activate(id); } json!(true) }
            "tabs:step" => { let tabs = self.tabs(); let n = tabs.len() as i64; if n > 0 { let i = tabs.iter().position(|t| Some(t.id) == caller).map_or(-1, |i| i as i64); let d = if super::vault_tools::number(&arg(a, 0)) < 0.0 { -1 } else { 1 }; self.activate(tabs[((i + d + n) % n) as usize].id); } json!(true) }
            "tabs:close" => { if let Some(id) = arg(a, 0).as_u64() && let Err(e) = self.close_tab(id) { return Some(Err(e)) } json!(true) }
            "tabs:move" => { let id = arg(a, 0).as_u64(); let mut st = self.st.lock().unwrap(); let Some(i) = st.tabs.iter().position(|t| Some(t.id) == id) else { return Some(Ok(json!(false))) }; let t = st.tabs.remove(i); let to = (super::vault_tools::number(&arg(a, 1)) as i64).clamp(0, st.tabs.len() as i64) as usize; st.tabs.insert(to, t); drop(st); self.save_tabs(); self.broadcast_tabs(None); json!(true) }
            "zoom:get" => json!(self.zoom_now()),
            "zoom:step" => json!(self.step_zoom({ let n = super::vault_tools::number(&arg(a, 0)); if n.is_nan() { 0.0 } else { n } })),
            "telegram:status" => self.telegram.status(),
            "telegram:set-token" => return Some(self.telegram.set_token(&s(&arg(a, 0)))),
            "telegram:link" => { let url = match self.telegram.link_url() { Ok(u) => u, Err(e) => return Some(Err(e)) }; let me = self.arc(); let u = url.clone(); std::thread::spawn(move || me.open_url(&u)); json!(url) }
            "telegram:unlink" => self.telegram.unlink(),
            "telegram:disconnect" => self.telegram.disconnect(),
            "telegram:test" => return Some(self.telegram.send("Test from Dispatch. Your boss can reach you here.", &Value::Null)),
            "telegram:botfather" => { self.open_url("https://t.me/BotFather?start"); Value::Null }
            "telegram:clipboard-token" => { let t = js::trim(&s(&self.ask_desk("paste", json!({}), Some(Duration::from_secs(4)), json!("")))).to_string(); if telegram::looks_like_token(&t) { json!(t) } else { Value::Null } }
            "custom-tools:list" => json!(self.tools.list()),
            "custom-tools:save" => return Some(self.tools.save(&arg(a, 0))),
            "custom-tools:remove" => return Some(self.tools.remove(&s(&arg(a, 0))).map(|_| Value::Null)),
            "custom-tools:icon-loaded" => json!(self.tools.remember_icon(&s(&arg(a, 0)), &s(&arg(a, 1)))),
            "custom-tools:start" => return Some(self.tools.start(&s(&arg(a, 0)), false).map(Value::from)),
            "custom-tools:stop" => json!(self.tools.stop(&s(&arg(a, 0)))),
            "custom-tools:choose-file" => {
                let Some(f) = self.pick(json!({ "mode": "open", "title": "Program or script to run", "filters": [{ "name": "Programs and scripts", "extensions": ["bat", "cmd", "exe", "ps1", "js", "mjs", "py"] }, { "name": "All files", "extensions": ["*"] }] })) else { return Some(Ok(Value::Null)) };
                let ext = js::ext(&f).to_lowercase(); let q = if f.chars().any(char::is_whitespace) { format!("\"{f}\"") } else { f.clone() };
                let command = match ext.as_str() { ".js" | ".mjs" => format!("node {q}"), ".py" => format!("python {q}"), ".ps1" => format!("powershell -NoProfile -ExecutionPolicy Bypass -File {q}"), _ => q };
                let base = js::basename(&f); let stem = &base[..base.len() - ext.len()];
                json!({ "command": command, "cwd": js::dirname(&f), "name": regex::Regex::new("[-_]+").unwrap().replace_all(stem, " ") })
            }
            "custom-tools:choose-folder" => self.pick(json!({ "mode": "open", "title": "Folder to run it in", "folder": true })).map_or(Value::Null, Value::from),
            "update:status" => self.updater.status(),
            "update:check" => self.updater.check(),
            "update:install" => { let ok = self.updater.install(); if !ok && let Some(e) = self.updater.status()["error"].as_str().filter(|e| !e.is_empty()) { return Some(Err(anyhow!("{e}"))) } if ok { self.st.lock().unwrap().quitting = true; let me = self.arc(); std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(50)); (me.emit)("core:quit", Value::Null); }); } json!(ok) }
            "voice:capture" => { self.st.lock().unwrap().voice_capture = js::truthy(&arg(a, 0)); let me = self.arc(); std::thread::spawn(move || me.register_voice_key()); json!(true) }
            "desk:answer" => { if let Some(t) = self.asked.lock().unwrap().remove(&s(&arg(a, 0))) { let _ = t.send(arg(a, 1)); } json!(true) }
            "desk:event" => { let me = self.arc(); let (n, v) = (s(&arg(a, 0)), arg(a, 1)); std::thread::spawn(move || me.desk_event(&n, &v)); json!(true) }
            "window:state" => { let v = arg(a, 0); let mut st = self.st.lock().unwrap(); let was = st.seen.0; if let Some(f) = v["focus"].as_bool() { st.seen.0 = f; } if let Some(x) = v["visible"].as_bool() { st.seen.1 = x; } if let Some(m) = v["minimized"].as_bool() { st.seen.2 = m; } let focused = st.seen.0 && !was; drop(st); if focused { self.updater.focus(); } json!(true) }
            "core:quit" => { self.quit(); json!(true) }
            "core:restore-tabs" => json!(self.restore_rest()),
            "mobile:status" => self.mobile.status(),
            "mobile:setup" => return Some(self.mobile.setup(&s(&arg(a, 0)), &s(&arg(a, 1)))),
            "mobile:connect" => self.mobile.connect(),
            "mobile:pair" => return Some(self.mobile.pair()),
            "mobile:cancel-pair" => self.mobile.cancel_pairing(),
            "mobile:revoke" => self.mobile.revoke(&s(&arg(a, 0))),
            "mobile:forget" => self.mobile.forget(),
            "mobile:setup-sql" => json!(super::mobile::SETUP_SQL),
            c if c.starts_with("remote:") || c.starts_with("core:") => return self.remote_call(c, a, client),
            _ => return None,
        }))
    }
    fn remote_call(&self, channel: &str, a: &Value, client: Option<&str>) -> Option<Result<Value>> {
        Some(match channel {
            "remote:state" => Ok(self.away.state()),
            "remote:retry" => Ok(self.away.reach_out(&self.remote)),
            "remote:join" => self.remote.connect(&s(&arg(a, 0))).map(|_| self.away.reach_out(&self.remote)),
            "remote:leave" => { self.remote.disconnect(); self.away.leave(); let id = self.st.lock().unwrap().active; if let Some(id) = id { self.tell_window("tab-shown", self.shown(id)); self.tell_window("tabs", self.tabs_state(None)); } Ok(json!(true)) }
            "remote:answer" => self.away.answer(&s(&arg(a, 0)), arg(a, 1)),
            "remote:list" => self.away.list(&arg(a, 0)),
            "remote:status" => Ok(self.remote.status()),
            "remote:clipboard" => { self.tell_desk("copy", json!({ "text": s(&arg(a, 0)) })); Ok(json!(true)) }
            "remote:share" => self.remote.share(js::truthy(&arg(a, 0))),
            "remote:new-link" => Ok(self.remote.new_link()),
            "remote:login-item" => { login_item(js::truthy(&arg(a, 0))); Ok(self.remote.status()) }
            "remote:connect" => self.remote.connect(&s(&arg(a, 0))),
            "remote:reach" => Ok(self.remote.reach()),
            "remote:disconnect" => { self.remote.disconnect(); Ok(json!(true)) }
            "core:fetch" => self.away.fetch(&s(&arg(a, 0)), &s(&arg(a, 1))),
            "core:attach" => self.away.attach(&arg(a, 0)),
            "core:drop" => self.away.drop_files(&s(&arg(a, 0)), &arg(a, 1)),
            "core:pick" => Ok(self.away.pick(&arg(a, 0))),
            "core:later" => Ok(self.away.later()),
            "core:update" => Ok(self.away.update(&s(&arg(a, 0)))),
            _ => { let _ = client; return None }
        })
    }
    /// A call of another computer that works on this one (Settings > Other computers): it speaks to the project it looks at.
    fn serve(&self, channel: &str, a: Value, client: &str) -> Result<Value> {
        if let Some(r) = self.guest_tabs(channel, &a, client).or_else(|| self.own(channel, &a, Some(client))) { return r }
        let t = self.guest_tab(client).ok_or_else(|| anyhow!("This project tab is closed."))?; t.handle.invoke(channel, a)
    }
    /// A call of a paired phone, by the desktop's own channel name. `tab:<id>|channel` speaks to that tab.
    fn mobile_call(&self, channel: &str, a: Value) -> Result<Value> {
        let (tab, channel) = match channel.split_once('|') { Some((t, c)) if t.starts_with("tab:") => (t[4..].parse::<u64>().ok(), c), _ => (None, channel) };
        match channel {
            "tabs:list" => return Ok(self.tabs_state(None)),
            "tabs:activate" => { if let Some(id) = arg(&a, 0).as_u64() { self.activate(id); } return Ok(json!(true)) }
            "tabs:open" => { let active = self.st.lock().unwrap().active; return self.open_tab(&s(&arg(&a, 0)), active) }
            "tabs:close" => { if let Some(id) = arg(&a, 0).as_u64() { self.close_tab(id)?; } return Ok(json!(true)) }
            _ => {}
        }
        if let Some(r) = self.own(channel, &a, None) { return r }
        let t = tab.and_then(|id| self.tab(id)).or_else(|| self.active()).ok_or_else(|| anyhow!("Not available: {channel}"))?; t.handle.invoke(channel, a)
    }

    // ── Start and end ──
    /// A test of the windows (DISPATCH_TEST_HOOK): lines written to hook.txt are played; what the panels answer goes to heard.txt.
    fn play_test_hook(&self) {
        let Some(h) = test_hook() else { return }; let _ = std::fs::write(h.dir.join("hook.txt"), ""); let _ = std::fs::write(h.dir.join("heard.txt"), ""); let me = self.arc();
        std::thread::spawn(move || { let mut done = 0; loop {
            std::thread::sleep(Duration::from_millis(100));
            let t = std::fs::read_to_string(h.dir.join("hook.txt")).unwrap_or_default(); let l: Vec<&str> = t.split('\n').filter(|x| !x.is_empty()).collect();
            while done < l.len() { let v: Value = serde_json::from_str(l[done]).unwrap_or_default(); done += 1; let op = s(&v[0]);
                match op.as_str() { "tell" => (me.emit)("desk", v[1].clone()),
                    // News of a project, as its agents would bring it.
                    "tab" => if let Some(t) = me.tabs().into_iter().find(|t| same(&t.info().workspace, &s(&v[1]["path"]))) { me.tab_event(t.id, &s(&v[1]["channel"]), v[1]["value"].clone()) },
                    "voice-key" => me.on_voice_key(true), _ => me.desk_event(&op, &v[1]) } }
        } });
    }
    fn begin(&self) {
        self.play_test_hook();
        let _ = migrate(&js::dispatch_home().parent().map(Path::to_path_buf).unwrap_or_else(js::home));
        self.set_theme(None);
        let mut saved = json!({ "tabs": [], "active": null });
        if test_home().is_none() || env_on("DISPATCH_TEST_TABS") { if let Some(v) = js::read_json(&self.tabs_file()) { saved = v; } }
        let folders: Vec<String> = saved["tabs"].as_array().into_iter().flatten().map(s).filter(|f| Path::new(f).is_dir()).take(MAX_TABS).collect();
        if folders.is_empty() { self.create_tab(None); } else { for f in &folders { self.create_tab(Some(f)); } }
        let act = self.tabs().into_iter().find(|t| same(&t.info().workspace, &s(&saved["active"]))).or_else(|| self.tabs().into_iter().next());
        if let Some(t) = act { self.activate(t.id); }
        { let mut st = self.st.lock().unwrap(); st.pending_pack = pack_from_args(&std::env::args().collect::<Vec<_>>()); }
        self.away.settle(&self.remote);
        if js::dispatch_home().join("mobile.json").exists() { let m = self.mobile.clone(); std::thread::spawn(move || { m.connect(); }); }
        let me = self.me.clone(); std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(1500)); if let Some(a) = me.upgrade() { a.start_rest(); } });
        // Running / working / needs-you dots on background tabs.
        let me = self.me.clone(); std::thread::spawn(move || loop { std::thread::sleep(Duration::from_millis(1500)); let Some(a) = me.upgrade() else { return }; if a.st.lock().unwrap().quitting { return } a.refresh_all(); std::thread::sleep(Duration::from_millis(100)); let state = a.tabs_state(None); let t = state.to_string(); let changed = { let mut st = a.st.lock().unwrap(); if st.tabs.is_empty() || st.last_tabs == t { false } else { st.last_tabs = t; true } }; if changed { a.broadcast("tabs", state); } });
        // Coming back from sleep shows as a jump of the clock.
        let me = self.me.clone(); std::thread::spawn(move || { let mut last = std::time::Instant::now(); loop { std::thread::sleep(Duration::from_secs(10)); let Some(a) = me.upgrade() else { return }; if last.elapsed() > Duration::from_secs(45) { a.woke(); } last = std::time::Instant::now(); } });
    }
    /// The tray, the shortcuts and the bot come after the first tab: the window is up sooner.
    fn start_rest(&self) {
        { let mut st = self.st.lock().unwrap(); if st.rest { return } st.rest = true; }
        self.create_tray(); self.register_voice_key(); self.telegram.start();
        if test_home().is_none() || env_on("DISPATCH_TEST_TOOLS") { self.start_tools(); }
        self.updater.begin();
        if self.opts.packaged && test_home().is_none() {
            let bin = self.bin_dir.clone(); std::thread::spawn(move || loop { std::thread::sleep(Duration::from_secs(20)); if let Err(e) = super::bellyflop_update::check(&bin, super::bellyflop_update::RELEASES) { eprintln!("[bellyflop] {e}"); } std::thread::sleep(Duration::from_secs(6 * 3600 - 20)); });
        }
        if bellyflop::get()["goggles"] != "off" { std::thread::spawn(|| { if let Err(e) = super::goggles::ensure(&super::goggles::sources()) { eprintln!("[goggles] {e}"); } }); }
        if crate::core::live() { let me = self.me.clone(); std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(4)); if let Some(a) = me.upgrade() { a.move_in(); } }); }
    }
    /// Tools from the Market get their newest version before they start, so nothing restarts while it is used. Tools in the user's own folders are
    /// left alone. Off with the switch in the Market (ui.json toolUpdates).
    fn start_tools(&self) {
        let m = super::market::Market::new(&js::dispatch_home()); let ours: Vec<Value> = if self.read_ui()["toolUpdates"] == json!(false) { vec![] } else { self.tools.list().into_iter().filter(|t| m.managed(&s(&t["cwd"]))).collect() };
        self.tools.autostart(&ours.iter().map(|t| s(&t["id"])).collect()); if ours.is_empty() { return }
        let me = self.me.clone(); std::thread::spawn(move || { let known = m.catalog(); std::thread::scope(|all| for t in &ours { let (m, known, me) = (&m, &known, &me); all.spawn(move || {
            let id = s(&t["id"]); let quitting = || me.upgrade().is_none_or(|a| a.st.lock().unwrap().quitting);
            if let Some(new) = known.iter().find(|x| x["id"] == t["id"]) && m.behind(new) && !quitting() {
                match m.update(new, &js::dispatch_home().join("tools").join(format!("{id}-update.log"))) {
                    Ok(true) => if let Some(a) = me.upgrade() { let mut x = m.entry(new); for k in ["name", "autostart", "agents", "hidden"] { x[k] = t[k].clone(); } if let Err(e) = a.tools.save(&x) { eprintln!("Tool {id}: {e}"); } },
                    r => eprintln!("Tool {id} was not updated: {r:?}"),
                }
            }
            if !quitting() && let Some(a) = me.upgrade() { a.tools.start_held(&id); }
        }); }); });
    }
    /// The other tabs continue their operations too, as their pages did when they loaded.
    fn restore_rest(&self) -> bool {
        { let mut st = self.st.lock().unwrap(); if st.restored { return false } st.restored = true; }
        let active = self.st.lock().unwrap().active;
        for t in self.tabs().into_iter().filter(|t| Some(t.id) != active) {
            if let Ok(info) = t.handle.invoke("info", json!([])) { let id = s(&info["operations"][0]["id"]); if !id.is_empty() && info["needsFolder"] != json!(true) { match t.handle.invoke("operations:resume", json!([id])) { Ok(r) => self.tab_loaded(t.id, r), Err(e) => eprintln!("restore {e}") } } }
            std::thread::sleep(Duration::from_millis(800));
        }
        true
    }
    /// The window gets the conversation of a project behind the one in front too: the first look at it finds everything there.
    fn tab_loaded(&self, id: u64, r: Value) {
        let _one = self.front.lock().unwrap(); if self.away.on() || self.st.lock().unwrap().active == Some(id) { return }
        (self.emit)("tab-loaded", json!({ "id": id, "operation": r["operation"], "messages": r["messages"] }));
    }
    /// Once, on the first start after the old app: what its pages kept for themselves.
    fn move_in(&self) {
        let file = js::dispatch_home().join("interface.json"); let mine = js::read_json(&file).filter(Value::is_object).unwrap_or_else(|| json!({})); if js::truthy(&mine["from"]) { return }
        let data = if cfg!(target_os = "macos") { js::home().join("Library").join("Application Support") } else { std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default() }.join("Dispatch").join("Local Storage").join("leveldb");
        let kept = super::kept::read(&data); let mut next = mine.clone(); next["from"] = json!("electron");
        for (to, k) in [("lang", "dispatch.lang"), ("skills-view", "skills-view"), ("side-panes", "dispatch.sidePanes")] { if let Some(v) = kept.get(k) && !v.is_empty() && next.get(to).is_none() { next[to] = json!(v); } }
        let ui_file = js::dispatch_home().join("ui.json"); let ui = self.read_ui();
        if !js::truthy(&ui["railFolders"]) && let Some(r) = kept.get("dispatch.railFolders") && let Ok(v) = serde_json::from_str::<Value>(r) { let mut u = ui.clone(); u["railFolders"] = v; let _ = js::write_json(&ui_file, &u); }
        let _ = js::write_json(&file, &next); (self.emit)("moved-in", next);
    }
    /// A second start hands over the file it was opened with; the first comes to the front.
    pub fn second(&self, argv: &[String]) { match pack_from_args(argv) { Some(f) => { self.st.lock().unwrap().pending_pack = Some(f.clone()); self.reveal_window(); self.send_active("pack-open", json!(f)); } None => self.reveal_window() } }
    /// On quit every project's agents go down with everything they started.
    pub fn quit(&self) {
        { let mut st = self.st.lock().unwrap(); if st.quitting && st.tabs.is_empty() { return } st.quitting = true; }
        self.updater.quitting(); // first: opened again while the agents still stop, Dispatch knows that an update is under way
        let tabs = std::mem::take(&mut self.st.lock().unwrap().tabs);
        let done: Vec<_> = tabs.iter().map(|t| { let (tx, rx) = mpsc::channel(); t.handle.post(move |e| { e.dispose(); let _ = tx.send(()); }); rx }).collect();
        for d in done { let _ = d.recv_timeout(Duration::from_secs(10)); } for t in &tabs { t.handle.quit(); }
        self.tools.stop_all(); super::vpns::stop_all(); self.telegram.stop(); self.remote.stop(); self.mobile.stop(); self.live.quit(); self.whisper.stop();
        self.keys.lock().unwrap().clear(); self.tell_desk("keys-off", json!({}));
    }
}

/// .myarmy became .dispatch.
pub fn migrate(base: &Path) -> Result<PathBuf> {
    let (old, new) = (base.join(".myarmy"), base.join(".dispatch"));
    if old.exists() && new.exists() { bail!("Both {} and {} exist; resolve them before starting Dispatch.", old.display(), new.display()) }
    if old.exists() { std::fs::rename(&old, &new)?; } Ok(new)
}
fn pack_from_args(argv: &[String]) -> Option<String> { argv.iter().skip(1).find(|a| a.to_lowercase().ends_with(&format!(".{}", super::pack::EXT)) && Path::new(a).exists()).cloned() }
const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const LOGIN: &str = "com.dispatch.desktop";
/// The mac starts the agents in ~/Library/LaunchAgents at sign-in: one for Dispatch, under the name the old app used.
#[cfg(not(windows))]
fn login_plist() -> PathBuf { js::home().join("Library").join("LaunchAgents").join(format!("{LOGIN}.plist")) }
#[cfg(not(windows))]
pub fn login_item_on() -> bool { login_plist().exists() }
#[cfg(not(windows))]
pub fn login_item(on: bool) {
    let f = login_plist(); if !on { let _ = std::fs::remove_file(&f); return }
    // the app itself, so an update that swaps the bundle keeps the item working
    let me = std::env::current_exe().unwrap_or_default(); let app = me.ancestors().find(|a| a.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf);
    let args = match &app { Some(a) => format!("<string>/usr/bin/open</string><string>-a</string><string>{}</string>", a.display()), None => format!("<string>{}</string>", me.display()) };
    let plist = format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Label</key><string>{LOGIN}</string><key>ProgramArguments</key><array>{args}</array><key>RunAtLoad</key><true/></dict></plist>
"#);
    if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); } let _ = std::fs::write(&f, plist);
}
/// Windows starts what is listed here at sign-in. The name is the one the old app used, so its entry is found and replaced.
#[cfg(windows)]
pub fn login_item_on() -> bool { use crate::back::js::Quiet as _; std::process::Command::new("reg.exe").args(["query", RUN]).creation_flags(0x0800_0000).output().ok().is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!(" {LOGIN} "))) }
#[cfg(windows)]
pub fn login_item(on: bool) {
    use crate::back::js::Quiet as _; let me = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let args: Vec<String> = if on { vec!["add".into(), RUN.into(), "/v".into(), LOGIN.into(), "/t".into(), "REG_SZ".into(), "/d".into(), format!("\"{me}\""), "/f".into()] } else { vec!["delete".into(), RUN.into(), "/v".into(), LOGIN.into(), "/f".into()] };
    let _ = std::process::Command::new("reg.exe").args(&args).creation_flags(0x0800_0000).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
}

pub struct TestHook { dir: PathBuf, words: std::sync::atomic::AtomicUsize }
fn test_hook() -> Option<&'static TestHook> {
    static H: std::sync::OnceLock<Option<TestHook>> = std::sync::OnceLock::new();
    H.get_or_init(|| { let d = std::env::var_os("DISPATCH_TEST_HOME").filter(|v| !v.is_empty())?; std::env::var_os("DISPATCH_TEST_HOOK")?; Some(TestHook { dir: d.into(), words: Default::default() }) }).as_ref()
}
