//! One open project (a tab in the window): its workspace, operation, agents and calls. One engine per tab, so every project's agents keep
//! running while another tab is in front. Everything an engine owns lives on one thread of its own, like the old core's event loop: calls,
//! terminal output, file changes and timers all arrive there as jobs, one after the other, so no state is ever shared between threads.
use super::{js, small::parse_message, tasks};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};
use std::{cmp::Reverse, collections::{BinaryHeap, HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::{Arc, mpsc}, time::{Duration, Instant}};

pub use super::engine_agent::Agent;

pub type Job = Box<dyn FnOnce(&mut Engine) + Send>;
pub type Reply = Box<dyn FnOnce(Result<Value>) + Send>;
enum Msg { Job(Job), Quit }

/// What the engine needs from the window around it.
pub trait Host: Send + Sync {
    /// An event for the window (the old `host.send`).
    fn send(&self, channel: &str, value: Value);
    /// No other tab has this folder open.
    fn free(&self, _folder: &str) -> bool { true }
    fn focus_folder(&self, _folder: &str) {}
    fn changed(&self) {}
    fn boss_done(&self, _text: &str) {}
    /// The custom tools' part of an agent's prompt.
    fn custom_tools_prompt(&self, _boss: bool) -> String { String::new() }
    /// Asks the user for a folder; None when they cancel.
    fn choose_folder(&self) -> Option<String> { None }
    fn material(&self) -> Value { false.into() }
    /// Shows a file in Explorer, opens a folder or file, moves one to the Recycle Bin.
    fn reveal(&self, _file: &str) {}
    fn open_path(&self, _file: &str) {}
    /// Opens a web address in the system browser.
    fn open_url(&self, _url: &str) {}
    fn trash(&self, _file: &str) -> bool { false }
    /// Asks for a file; filters are (name, extensions).
    fn choose_file(&self, _title: &str, _filters: &[(&str, &[&str])], _start: Option<&str>) -> Option<String> { None }
    /// An image made square-ish to at most `size` px, as a data: URL (icons).
    fn image_url(&self, _file: &str, _size: u32) -> Option<String> { None }
    /// Another tab should hear of an account change (the old host.accountChanged); false when there is no such host.
    fn account_changed(&self, _provider: &str) -> bool { false }
    /// Usage numbers for every tab; false when the engine is alone (it shows them itself).
    fn usage(&self, _all: &serde_json::Value) -> bool { false }
    fn is_active(&self) -> bool { true }
    fn clipboard(&self, _text: &str) {}
    /// The app's one Telegram bot (all project tabs share it).
    fn telegram(&self) -> Option<std::sync::Arc<super::telegram::Telegram>> { None }
    /// The window's picture as PNG bytes (Bellyflop's test).
    fn capture(&self) -> Option<Vec<u8>> { None }
    /// The app's custom tools (one process per tool for the whole app).
    fn custom_tools(&self) -> Option<std::sync::Arc<super::custom_tools::Tools>> { None }
    fn bellyflop(&self) -> Option<std::sync::Arc<super::bellyflop::Bellyflop>> { None }
    /// The app's one speech engine.
    fn whisper(&self) -> Option<std::sync::Arc<super::whisper::Whisper>> { None }
    fn voice_key_ok(&self) -> bool { true }
    /// The shortcuts changed (voice key, Bellyflop live): register them again.
    fn register_voice_key(&self) {}
    fn set_theme(&self, _id: &str) {}
    /// Asks where to save a file; None when they cancel.
    fn choose_save(&self, _title: &str, _default: &str, _filters: &[(&str, &[&str])]) -> Option<String> { None }
    /// A .dispatch file Dispatch was opened with, once.
    fn take_pending_pack(&self) -> Option<String> { None }
    /// The user's Documents folder.
    fn documents(&self) -> std::path::PathBuf { js::home().join("Documents") }
}

/// How the engine was started: `demo` agents are stand-ins (the old --demo), `bin` the dispatch command line tool.
#[derive(Clone, Default)]
pub struct Opts { pub demo: bool, pub bin: Option<PathBuf>, pub packaged: bool, pub test_home: Option<PathBuf>, pub demo_script: Option<PathBuf> }

/// A handle any thread may hold: it hands jobs and calls to the engine's thread.
#[derive(Clone)]
pub struct Handle { tx: mpsc::Sender<Msg> }
impl Handle {
    pub fn post(&self, f: impl FnOnce(&mut Engine) + Send + 'static) { let _ = self.tx.send(Msg::Job(Box::new(f))); }
    /// A call by its old channel name, answered on the engine's thread. Blocking.
    pub fn invoke(&self, channel: &str, args: Value) -> Result<Value> {
        let (tx, rx) = mpsc::channel(); let channel = channel.to_string();
        self.post(move |e| e.invoke(&channel, args, Box::new(move |r| { let _ = tx.send(r); })));
        rx.recv().map_err(|_| anyhow!("The engine stopped"))?
    }
    /// Fire and forget (keystrokes, sizes).
    pub fn send(&self, channel: &str, args: Value) { let channel = channel.to_string(); self.post(move |e| e.on(&channel, &args)); }
    pub fn quit(&self) { let _ = self.tx.send(Msg::Quit); }
    /// Runs `f` on the engine's thread and waits for what it returns. Never from another engine's thread.
    pub fn ask<T: Send + 'static>(&self, f: impl FnOnce(&mut Engine) -> T + Send + 'static) -> Option<T> { let (tx, rx) = mpsc::channel(); self.post(move |e| { let _ = tx.send(f(e)); }); rx.recv_timeout(Duration::from_secs(60)).ok() }
}

pub type TimerId = u64;
#[derive(Default)]
struct Timers { heap: BinaryHeap<Reverse<(Instant, TimerId)>>, jobs: HashMap<TimerId, Job>, next: TimerId }

#[cfg(test)]
pub(super) fn isolated_test_engine(folder:&Path,bin:PathBuf)->(Engine,impl FnMut(&mut Engine)){
    struct Silent;
    impl Host for Silent {fn send(&self,_:&str,_:Value){}}
    let (tx,rx)=mpsc::channel();
    let mut e=Engine::new(Arc::new(Silent),Opts{test_home:Some(folder.into()),bin:Some(bin),..Default::default()},Handle{tx});
    e.workspace=folder.to_string_lossy().into_owned();
    let pump=move |e:&mut Engine| {
        while let Ok(Msg::Job(job))=rx.try_recv(){job(e)}
    };
    (e,pump)
}

/// Starts an engine on a thread of its own.
pub fn start(host: Arc<dyn Host>, opts: Opts, init: Option<String>) -> Handle {
    let (tx, rx) = mpsc::channel::<Msg>(); let handle = Handle { tx };
    let h = handle.clone();
    std::thread::Builder::new().name("engine".into()).spawn(move || {
        let mut e = Engine::new(host, opts, h);
        e.init(init.as_deref());
        loop {
            let wait = e.timers.heap.peek().map(|Reverse((at, _))| at.saturating_duration_since(Instant::now())).unwrap_or(Duration::from_secs(3600));
            match rx.recv_timeout(wait) {
                Ok(Msg::Job(j)) => j(&mut e),
                Ok(Msg::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => { e.dispose(); break }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            while let Some(Reverse((at, id))) = e.timers.heap.peek().copied() { if at > Instant::now() { break } e.timers.heap.pop(); if let Some(j) = e.timers.jobs.remove(&id) { j(&mut e); } }
        }
    }).expect("engine thread");
    handle
}

/// A message on its way into an agent's prompt.
#[derive(Clone, Debug)]
pub struct Item { pub msg: Value, pub file: String, pub previous: bool, pub retried: bool, pub setup: Option<String> }

pub struct Engine {
    pub host: Arc<dyn Host>, pub opts: Opts, pub me: Handle, timers: Timers,
    pub workspace: String, pub needs_folder: bool, pub demo: bool,
    pub operation: Option<Value>,
    pub processes: indexmap_lite::Map<Agent>,
    pub exited: Vec<String>, pub routing_path: PathBuf, pub routing_config: Value, pub recent_spawns: Vec<(i64,String)>, pub pending_asks: HashSet<String>, pub notified: HashSet<String>, pub quiet_notes: HashMap<String, String>,
    pub roster_hint: Vec<String>, pub sent_files: HashSet<String>, pub tg_waiting: i64, /// Whole answers of which the phone got a short form: (button, text).
    pub tg_whole: Vec<(String, String)>, pub tg_told_boss: bool,
    pub board: tasks::Board, term_batch: Vec<(String, String)>, term_timer: Option<TimerId>,
    installed: HashMap<String, (bool, i64)>, watcher: Option<notify::RecommendedWatcher>, pub era_no: u64, added: HashSet<String>,
    pub intervals: Vec<TimerId>, pub serial: u64, pub servers_bridge: super::engine_servers::Bridge, pub connector_hub: Option<(Arc<super::connectors::Hub>, u64)>, pub local: Arc<super::local_ai::LocalAi>, pub shells: indexmap_lite::Map<super::engine_ipc2::Shell>, pub shell_seq: u64, pub side: Option<Arc<super::side_chat::SideChat>>, pub lsp: Option<Arc<super::lsp::Lsp>>, pub media_stop: Option<Box<dyn FnOnce() + Send>>, pub outputs_offset: usize, pub code_index: Option<super::code_index::CodeIndex>, pub gallery: super::engine_ipc4::Gallery, pub index_timer: Option<TimerId>, pub account_moves: HashMap<String, TimerId>, pub mock_previous: Option<String>,
}

/// An ordered map by name (the old Map kept the order agents started in).
pub mod indexmap_lite {
    pub struct Map<V> { items: Vec<(String, V)> }
    impl<V> Default for Map<V> { fn default() -> Self { Self { items: vec![] } } }
    impl<V> Map<V> {
        pub fn get(&self, k: &str) -> Option<&V> { self.items.iter().find(|(n, _)| n == k).map(|(_, v)| v) }
        pub fn get_mut(&mut self, k: &str) -> Option<&mut V> { self.items.iter_mut().find(|(n, _)| n == k).map(|(_, v)| v) }
        pub fn has(&self, k: &str) -> bool { self.get(k).is_some() }
        pub fn insert(&mut self, k: &str, v: V) { if let Some(x) = self.get_mut(k) { *x = v } else { self.items.push((k.into(), v)) } }
        pub fn remove(&mut self, k: &str) -> Option<V> { let i = self.items.iter().position(|(n, _)| n == k)?; Some(self.items.remove(i).1) }
        pub fn keys(&self) -> Vec<String> { self.items.iter().map(|(n, _)| n.clone()).collect() }
        pub fn iter(&self) -> impl Iterator<Item = (&String, &V)> { self.items.iter().map(|(n, v)| (n, v)) }
        pub fn iter_mut(&mut self) -> impl Iterator<Item = (&String, &mut V)> { self.items.iter_mut().map(|(n, v)| (&*n, v)) }
        pub fn clear(&mut self) -> Vec<(String, V)> { std::mem::take(&mut self.items) }
        pub fn len(&self) -> usize { self.items.len() }
        pub fn is_empty(&self) -> bool { self.items.is_empty() }
    }
}

fn s(v: &Value) -> String { js::text(v) }
pub fn now() -> i64 { js::now() }
fn write_pretty(f: &Path, v: &Value) { if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(f, serde_json::to_string_pretty(v).unwrap_or_default()); }

impl Engine {
    fn new(host: Arc<dyn Host>, opts: Opts, me: Handle) -> Self {
        let cwd = std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        Self { host, demo: opts.demo, opts, me, timers: Timers::default(), workspace: cwd, needs_folder: false, operation: None, processes: Default::default(), exited: vec![], routing_path:PathBuf::new(), routing_config:Value::Null, recent_spawns: vec![], pending_asks: HashSet::new(), notified: HashSet::new(), quiet_notes: HashMap::new(),
            roster_hint: vec![], servers_bridge: Default::default(), connector_hub: None, sent_files: HashSet::new(), tg_waiting: 0, tg_whole: vec![], tg_told_boss: false, board: tasks::Board::default(), term_batch: vec![], term_timer: None, installed: HashMap::new(), watcher: None, era_no: 0, added: HashSet::new(), intervals: vec![], serial: 0, local: super::local_ai::LocalAi::new(super::local_ai::Vault::default()), shells: Default::default(), shell_seq: 0, side: None, lsp: None, media_stop: None, outputs_offset: 0, code_index: None, gallery: Default::default(), index_timer: None, account_moves: HashMap::new(), mock_previous: None }
    }

    // ── Timers: setTimeout / setInterval on this thread ──
    pub fn later(&mut self, ms: i64, f: impl FnOnce(&mut Engine) + Send + 'static) -> TimerId {
        self.timers.next += 1; let id = self.timers.next; self.timers.heap.push(Reverse((Instant::now() + Duration::from_millis(ms.max(0) as u64), id))); self.timers.jobs.insert(id, Box::new(f)); id
    }
    pub fn clear(&mut self, id: Option<TimerId>) { if let Some(id) = id { self.timers.jobs.remove(&id); } }
    /// A job every `ms`, until cleared with the id it returns (the id stays the same).
    pub fn every(&mut self, ms: i64, f: impl Fn(&mut Engine) + Send + Sync + 'static) -> TimerId {
        self.timers.next += 1; let id = self.timers.next; self.arm(id, ms, Arc::new(f)); id
    }
    fn arm(&mut self, id: TimerId, ms: i64, f: Arc<dyn Fn(&mut Engine) + Send + Sync>) {
        self.timers.heap.push(Reverse((Instant::now() + Duration::from_millis(ms.max(1) as u64), id)));
        self.timers.jobs.insert(id, Box::new(move |e: &mut Engine| { e.arm(id, ms, f.clone()); f(e); }));
    }

    // ── Places ──
    pub fn global_dir(&self) -> PathBuf {
        #[cfg(test)]
        if let Some(home)=&self.opts.test_home { return home.join(".dispatch") }
        js::dispatch_home()
    }
    pub fn dot(&self) -> PathBuf { Path::new(&self.workspace).join(".dispatch") }
    pub fn operations_dir(&self) -> PathBuf { self.dot().join("operations") }
    pub fn log_path(&self) -> PathBuf { self.dot().join("log.jsonl") }
    pub fn log_size(&self) -> u64 { fs::metadata(self.log_path()).map(|m| m.len()).unwrap_or(0) }
    pub fn user_home(&self) -> PathBuf { self.opts.test_home.clone().or_else(|| std::env::var_os("DISPATCH_TEST_HOME").filter(|v| !v.is_empty()).map(PathBuf::from)).unwrap_or_else(js::home) }
    pub fn bin(&self) -> PathBuf {
        if let Some(b) = &self.opts.bin { return b.clone() }
        let local = super::js::resources().map(|r| r.join("bin").join(super::js::exe("dispatch")));
        local.filter(|p| p.exists()).unwrap_or_else(|| "dispatch".into())
    }

    // ── The operation: who is on the team, and which part of the log is its conversation ──
    pub fn save_operation(&self) { if let Some(op) = &self.operation { write_pretty(&self.operations_dir().join(format!("{}.json", s(&op["id"]))), op); } }
    pub fn finish_operation(&mut self) {
        for name in std::mem::take(&mut self.exited) { self.notify("attention", json!({ "name": name, "reason": null })); }
        let size = self.log_size();
        let Some(op) = self.operation.as_mut() else { return };
        if let Some(seg) = op["segments"].as_array_mut().and_then(|a| a.last_mut()) && seg["end"].is_null() { seg["end"] = size.into(); }
        self.save_operation(); self.operation = None;
    }
    pub fn new_operation(&mut self) {
        self.finish_operation(); let t = now();
        self.operation = Some(json!({ "id": js::uuid(), "name": format!("Operation {}", js::local_string(t)), "created": js::iso(t), "agents": [], "segments": [{ "start": self.log_size(), "end": null }] }));
        self.save_operation();
    }
    pub fn list_operations(&self) -> Vec<Value> {
        let dir = self.operations_dir(); let Ok(rd) = fs::read_dir(&dir) else { return vec![] };
        let re = regex::Regex::new(r"^[\w-]+\.json$").unwrap();
        let mut all: Vec<Value> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| re.is_match(f) && f.is_ascii()).filter_map(|f| js::read_json(&dir.join(f))).filter(|v| !v.is_null()).collect();
        all.sort_by(|a, b| s(&b["created"]).cmp(&s(&a["created"]))); all
    }
    pub fn op_id(&self) -> Option<String> { self.operation.as_ref().map(|o| s(&o["id"])) }
    /// The saved entry of an agent on the open operation.
    pub fn saved(&self, name: &str) -> Option<&Value> { self.operation.as_ref()?["agents"].as_array()?.iter().find(|a| a["name"] == name) }
    pub fn saved_mut(&mut self, name: &str) -> Option<&mut Value> { self.operation.as_mut()?["agents"].as_array_mut()?.iter_mut().find(|a| a["name"] == name) }
    pub fn roster(&self) -> Vec<Value> { self.operation.as_ref().and_then(|o| o["agents"].as_array().cloned()).unwrap_or_default() }

    // ── Recent folders ──
    pub fn is_mock(w: &str) -> bool {
        if w.is_empty() { return false } let tmp = std::env::temp_dir(); let p = Path::new(w);
        js::full(&p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default()).to_lowercase() == js::full(&tmp.to_string_lossy()).to_lowercase()
            && regex::Regex::new(r"(?i)^dispatch-mock(-[0-9a-f]+)?$").unwrap().is_match(&p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
    }
    pub fn recent_workspaces(&self) -> Vec<String> {
        let mine = Self::is_mock(&self.workspace);
        match js::read_json(&self.global_dir().join("workspaces.json")) { Some(Value::Array(a)) => a.iter().map(js::text).filter(|w| !Self::is_mock(w) || mine).collect(), _ => vec![] }
    }
    pub fn remember_workspace(&mut self) {
        let mut list = vec![self.workspace.clone()]; list.extend(self.recent_workspaces().into_iter().filter(|w| *w != self.workspace)); list.truncate(20);
        write_pretty(&self.global_dir().join("workspaces.json"), &json!(list));
        let (g, ws, me) = (self.global_dir(), self.workspace.clone(), self.me.clone());
        std::thread::spawn(move || if let Ok(Some(r)) = super::settings_move::apply_pending(&g, Path::new(&ws), "") { let f = r["folder"].clone(); me.post(move |e| if e.workspace == ws { e.notify("settings-imported", f) }); });
    }

    // ── Chats: every agent's conversations of this operation ──
    pub fn chat_path(&self, name: &str, id: &str) -> PathBuf { self.operations_dir().join(self.op_id().unwrap_or_default()).join("chats").join(name).join(format!("{id}.json")) }
    pub fn read_chat(&self, name: &str, id: &str) -> Option<Value> { js::read_json(&self.chat_path(name, id)).filter(|v| !v.is_null()) }
    pub fn write_chat(&self, name: &str, chat: &Value) { write_pretty(&self.chat_path(name, &s(&chat["id"])), chat); }
    pub fn chats(&self, name: &str) -> Vec<Value> {
        let dir = self.chat_path(name, "_"); let dir = dir.parent().unwrap();
        let mut all: Vec<Value> = js::names(dir, ".json").unwrap_or_default().iter().filter_map(|f| self.read_chat(name, &f[..f.len() - 5])).collect();
        all.sort_by(|a, b| s(&b["created"]).cmp(&s(&a["created"]))); all
    }
    pub fn create_chat(&mut self, name: &str) -> Value {
        let provider = self.saved(name).map(|a| s(&a["provider"])).unwrap_or_default();
        let session = if self.demo || provider == "claude" || provider == "copilot" { Value::from(js::uuid()) } else { Value::Null };
        let chat = json!({ "id": js::uuid(), "title": "New chat", "sessionId": session, "created": js::iso(now()), "messages": [] });
        self.write_chat(name, &chat);
        if let Some(sv) = self.saved_mut(name) { sv["chatId"] = chat["id"].clone(); sv["sessionId"] = chat["sessionId"].clone(); }
        self.save_operation(); chat
    }
    /// A message that reached somebody: kept in the chats of both sides.
    pub fn record_message(&mut self, msg: &Value) -> Value {
        self.note_sent(msg);
        let from = s(&msg["from"]);
        if msg["to"] != "orchestrator" && let Some(a) = self.processes.get_mut(&from) { a.owes = None; }
        if self.operation.is_none() { return msg.clone() }
        let mut refs = Map::new(); let mut names = vec![from.clone()]; let to = s(&msg["to"]); if to != from { names.push(to); }
        for name in names {
            let Some(chat_id) = self.saved(&name).map(|a| s(&a["chatId"])).filter(|c| !c.is_empty()) else { continue };
            let Some(mut chat) = self.read_chat(&name, &chat_id) else { continue };
            refs.insert(name.clone(), chat["id"].clone());
            let have = chat["messages"].as_array().is_some_and(|m| m.iter().any(|x| x["id"] == msg["id"]));
            if !have { if let Some(m) = chat["messages"].as_array_mut() { m.push(msg.clone()); } if chat["title"] == "New chat" { chat["title"] = js::cut(&s(&msg["text"]), 80).into(); } self.write_chat(&name, &chat); }
        }
        let mut out = msg.as_object().cloned().unwrap_or_default(); out.insert("chats".into(), refs.into()); out.into()
    }
    /// A message Dispatch itself adds to the conversation (an agent's own reply, a notice): it goes into the log too.
    pub fn emit_message(&mut self, from: &str, to: &str, text: &str, kind: &str) {
        let (long, text) = super::telegram::asked_long(text); let mut msg = json!({ "id": js::uuid(), "from": from, "to": to, "text": text, "kind": kind, "time": js::iso(now()) }); if long { msg["long"] = true.into(); }
        if to == "you" && kind == "send" && self.tg_will_forward(from) { self.mark_telegram(&mut msg); }
        let log = self.log_path(); if let Some(d) = log.parent() { let _ = fs::create_dir_all(d); }
        { use std::io::Write as _; if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&log) { let _ = writeln!(f, "{msg}"); } }
        let rec = self.record_message(&msg); self.notify("message", rec);
        if to == "you" && kind == "send" { self.tg_forward(&msg); }
    }
    pub fn history(&self, op: &Value) -> Vec<Value> {
        let Ok(log) = fs::read(self.log_path()) else { return vec![] };
        let tg: HashSet<String> = op["viaTelegram"].as_array().into_iter().flatten().map(s).collect();
        op["segments"].as_array().into_iter().flatten().flat_map(|seg| {
            let start = (seg["start"].as_u64().unwrap_or(0) as usize).min(log.len()); let end = seg["end"].as_u64().map_or(log.len(), |e| e as usize).clamp(start, log.len());
            String::from_utf8_lossy(&log[start..end]).split('\n').filter_map(parse_message).collect::<Vec<_>>()
        }).map(|mut m| { if tg.contains(&s(&m["id"])) && !js::truthy(&m["via"]) { m["via"] = "telegram".into(); } m }).collect()
    }
    /// A reply also sent to Telegram: marked on the message and remembered by id.
    pub fn mark_telegram(&mut self, msg: &mut Value) {
        msg["via"] = "telegram".into();
        let Some(op) = self.operation.as_mut() else { return };
        let mut ids: Vec<Value> = op["viaTelegram"].as_array().cloned().unwrap_or_default(); ids.push(msg["id"].clone()); let n = ids.len(); if n > 500 { ids.drain(..n - 500); }
        op["viaTelegram"] = ids.into(); self.save_operation();
    }

    // ── Events to the window, and the task board that hears the same ──
    pub fn notify(&mut self, channel: &str, value: Value) { self.host.send(channel, value.clone()); self.task_event(channel, &value); }
    pub fn board_file(&self) -> Option<PathBuf> { self.op_id().map(|id| self.operations_dir().join(id).join("tasks.json")) }
    pub fn board_open(&mut self) -> bool { let (f, m) = (self.board_file(), self.dot().join("tasks.json")); self.board.open(f.as_deref(), Some(&m)) }
    pub fn board_changed(&mut self) { let l = self.board.list(); self.host.send("tasks", l.into()); }
    pub fn lead_of(&self, name: &str) -> Option<String> {
        if name == "boss" { return None } let saved = self.saved(name)?;
        let by = Some(s(&saved["enlistedBy"])).filter(|b| !b.is_empty()).or_else(|| self.processes.get(name).and_then(|a| a.enlisted_by.clone())).unwrap_or_default();
        if self.routing_config["coordination"]==true && saved["template"]["extra"]["dispatch_routine"]=="once" && matches!(by.as_str(),"you"|"user") {return Some(by)}
        Some(if !by.is_empty() && by != "you" && by != "user" && self.saved(&by).is_some() { by } else { "boss".into() })
    }
    fn task_event(&mut self, channel: &str, v: &Value) {
        self.board_open(); let t = now();
        let changed = match channel {
            "message" => { let leads: HashMap<String, Option<String>> = self.roster().iter().map(|a| { let n = s(&a["name"]); (n.clone(), self.lead_of(&n)) }).collect(); self.board.message(v, |n| leads.get(n).cloned().flatten(), t) }
            "attention" if js::truthy(&v["name"]) => self.board.attention(&s(&v["name"]), &s(&v["reason"]), t),
            "exit" => self.board.stopped(&s(v), "Exited", t),
            "agent-action" if matches!(v["action"].as_str(), Some("stop" | "dismiss" | "restart")) => self.board.stopped(&s(&v["name"]), if v["action"] == "restart" { "Restarted" } else { "Stopped" }, t),
            _ => false,
        };
        if changed {
            if self.routing_config["coordination"]==true {self.cleanup_workspaces(t)}
            self.board_changed();
        }
    }
    /// Terminal text goes to the window in batches (every 30 ms), not one event per chunk.
    pub fn terminal_out(&mut self, name: &str, data: &str) {
        match self.term_batch.iter_mut().find(|(n, _)| n == name) { Some((_, d)) => d.push_str(data), None => self.term_batch.push((name.into(), data.into())) }
        if self.term_timer.is_none() { self.term_timer = Some(self.later(30, |e| { e.term_timer = None; for (n, d) in std::mem::take(&mut e.term_batch) { e.notify("terminal", json!({ "name": n, "data": d })); } })); }
    }

    // ── Settings of the project the boss is told about ──
    pub fn boss_providers(&self) -> Map<String, Value> { match js::read_json(&self.dot().join("boss-providers.json")) { Some(Value::Object(o)) => o, _ => Map::new() } }
    pub fn provider_enabled(&self, id: &str) -> bool { self.boss_providers().get(id).is_none_or(|v| v["enabled"] != json!(false)) }
    fn visibility_file(&self) -> PathBuf { self.dot().join("boss-visible-templates.json") }
    pub fn ui(&self) -> Map<String, Value> { match js::read_json(&self.global_dir().join("ui.json")) { Some(Value::Object(o)) => o, _ => Map::new() } }
    /// The boss is only offered templates whose CLI is on this computer; cached for a minute so an install is picked up.
    pub fn provider_installed(&mut self, provider: &str) -> bool {
        if self.demo { return true }
        let local = provider == "local" || provider.starts_with("local:");
        let command = match provider { "antigravity" => "agy".to_string(), "qoder" => "qodercli".into(), _ if local => { let cfg = self.local_ai().read(&super::engine_agent::local_model_of(provider, "")); match cfg { Some(c) if super::local_ai::LocalAi::via_codex(&c) => "codex".into(), _ => "opencode".into() } } p => p.into() };
        if let Some((ok, at)) = self.installed.get(&command) && now() - at < 60000 { return *ok }
        let ok = super::providers::resolve_command(&command).is_ok(); self.installed.insert(command, (ok, now())); ok
    }
    pub fn boss_visible_templates(&mut self) -> Vec<Value> {
        let selected: Option<HashSet<String>> = match js::read_json(&self.visibility_file()) { Some(Value::Array(a)) => Some(a.iter().map(s).collect()), _ => None };
        let all = super::templates::list(Path::new(&self.workspace));
        all.into_iter().filter(|t| t["extra"]["role"] != "boss").filter(|t| { let p = s(&t["provider"]); self.provider_enabled(&p) && self.provider_installed(&p) && selected.as_ref().is_none_or(|sel| sel.contains(&s(&t["file"]))) }).collect()
    }
    pub fn local_ai(&self) -> Arc<super::local_ai::LocalAi> { self.local.clone() }

    // ── Opening a project ──
    pub fn init(&mut self, target: Option<&str>) {
        if let Some(t) = target { self.workspace = js::full(t); }
        else {
            let last = self.recent_workspaces().into_iter().find(|w| Path::new(w).is_dir() && self.host.free(w));
            match last { Some(w) => self.workspace = w, None if self.opts.packaged && std::env::var_os("DISPATCH_TEST_HOME").is_none() => self.needs_folder = true, None => {} }
        }
        if !self.needs_folder { self.remember_workspace(); self.watch(); }
        self.start_intervals();
    }
    pub fn switch_workspace(&mut self, target: &str) {
        if self.needs_folder || js::full(target) != js::full(&self.workspace) {
            self.needs_folder = false; self.finish_operation(); self.stop_agents();
            if Self::is_mock(&self.workspace) && !Self::is_mock(target) { self.demo = self.opts.demo; self.mock_previous = None; }
            self.workspace = js::full(target); self.remember_workspace(); self.watch();
        }
    }
    pub fn stop_agents(&mut self) {
        for (name, mut a) in self.processes.clear() { self.clear(a.timer.take()); self.set_attention_of(&name, &mut a, None); a.kill(); }
        super::engine_browser::stop_daemons();
    }
    pub fn dispose(&mut self) {
        if let Some((h, l)) = self.connector_hub.take() { h.close(l); }
        super::vpns::stop_all();
        self.code_index = None; self.gallery = Default::default(); if let Some(l) = &self.lsp { l.stop_all(); } if let Some(m) = self.media_stop.take() { m(); }
        self.finish_operation(); self.watcher = None; self.stop_agents();
        for i in std::mem::take(&mut self.intervals) { self.clear(Some(i)); }
    }

    // ── The inbox: messages agents and the CLI drop as files, and the template folders ──
    pub(crate) fn routing_enabled(&self) -> bool {
        self.routing_config["auto"] == true || self.routing_config["hints"] == true
    }
    pub fn watch(&mut self) {
        self.routing_path = self.routing_file();
        self.routing_config = self.load_routing();
        self.recent_spawns.clear();
        self.watcher = None; self.era_no += 1; self.added.clear();
        if !Self::is_mock(&self.workspace) { super::git::exclude_dispatch(Path::new(&self.workspace)); }
        let _ = super::small::migrate(&self.workspace);
        if let Some(t) = self.index_timer.take() { self.clear(Some(t)); } self.code_index = None;
        // The whole project is indexed after the first paint, so starting stays quick.
        let target = self.workspace.clone(); self.index_timer = Some(self.later(1500, move |e| { e.index_timer = None; if e.workspace == target { e.start_code_index(); } }));
        let inbox = self.dot().join("inbox"); let _ = fs::create_dir_all(&inbox);
        self.watch_tools(); self.start_servers_bridge(); self.start_vault_ext(); super::engine_browser::start_relay(self.global_dir());
        let scopes = super::templates::folders(Path::new(&self.workspace));
        for (_, d, ro) in &scopes { if !ro { let _ = fs::create_dir_all(d); } }
        let roots: Vec<PathBuf> = std::iter::once(inbox.clone()).chain(scopes.iter().map(|(_, d, _)| d.clone())).collect();
        // Every file there now counts as added (the old watcher reported them at start too).
        let mut first = vec![];
        for r in &roots { walk(r, &mut first); }
        let era = self.era_no; let me = self.me.clone();
        let mut w = match notify::recommended_watcher(move |ev: notify::Result<notify::Event>| { if let Ok(ev) = ev { for p in ev.paths { let p = p.to_string_lossy().into_owned(); me.post(move |e| e.file_event(era, p)); } } }) { Ok(w) => w, Err(_) => return };
        use notify::Watcher as _; for r in &roots { let _ = w.watch(r, notify::RecursiveMode::Recursive); }
        self.watcher = Some(w);
        for f in first { self.settle_file(era, f, None); }
    }
    /// A change on disk: .md files are templates; a .json file in the inbox is a message once it stopped growing (100 ms).
    fn file_event(&mut self, era: u64, file: String) {
        if era != self.era_no { return }
        if file.ends_with(".md") { self.notify("templates-changed", Value::Null); return }
        if !file.ends_with(".json") { return }
        if !Path::new(&file).is_file() { self.added.remove(&file.to_lowercase()); return }
        let size = fs::metadata(&file).map(|m| m.len()).ok(); self.later(100, move |e| e.settle_file(era, file, size));
    }
    fn settle_file(&mut self, era: u64, file: String, size: Option<u64>) {
        if era != self.era_no { return }
        if file.ends_with(".md") { self.notify("templates-changed", Value::Null); return }
        let Ok(m) = fs::metadata(&file) else { return };
        if let Some(sz) = size && sz != m.len() { let now = Some(m.len()); self.later(100, move |e| e.settle_file(era, file, now)); return }
        if !file.ends_with(".json") || !self.added.insert(file.to_lowercase()) { return }
        self.inbox_file(&file);
    }
    pub fn file_gone(&mut self, file: &str) { let _ = fs::remove_file(file); }

    // ── Odds and ends the old engine kept in small helpers ──
    /// Files the user sent: named in a message of theirs.
    pub fn note_sent(&mut self, msg: &Value) {
        if msg["from"] != "you" { return } let t = s(&msg["text"]); let Some(i) = t.rfind("Attachments (open these files):\n") else { return };
        for line in t[i..].split('\n').skip(1) { if let Some(p) = line.strip_prefix("- ") { self.sent_files.insert(js::full(js::trim(p)).to_lowercase()); } }
    }
    pub fn trusted(&self) -> bool { js::read_json(&self.dot().join("trust.json")).is_some_and(|v| v["trusted"] == json!(true)) }
}

fn walk(dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() { let p = e.path(); if p.is_dir() { walk(&p, out) } else { out.push(p.to_string_lossy().into_owned()) } }
}
