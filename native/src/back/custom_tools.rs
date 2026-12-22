//! Custom tools: anything the user wants their agents to know about, added by hand in Tools. A name, a command Dispatch keeps running in a
//! terminal of its own (or none), and a note for the agents. Whatever the program asks is answered by the user in that terminal.
//! One process per tool for the whole app. Saved in ~/.dispatch/custom-tools.json; its text is kept in ~/.dispatch/tools/<id>.log.
use super::{js::{self, put, text, trim, truthy}, net, pty::{self, Said, Start, Term}};
use anyhow::{Result, anyhow, bail};
use base64::Engine as _;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex, Weak}, time::{Duration, Instant}};

const LOG_MAX: usize = 200_000; const ICON_MAX: u64 = 256 * 1024;
macro_rules! re { ($p:expr) => {{ static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).unwrap()); &*R }}; }
/// Terminal text as a log keeps it.
pub fn strip(s: &str) -> String {
    let t = re!(r"\x1b\][^\x07]*(?:\x07|\x1b\\)").replace_all(s, ""); let t = re!(r"\x1b\[[0-9]*C").replace_all(&t, " "); let t = re!(r"\x1b\[[0-9;?]*[ -/]*[@-~]").replace_all(&t, ""); let t = re!(r"\x1b[()][A-Z0-9]").replace_all(&t, "");
    let mut o = String::with_capacity(t.len()); let mut c = t.chars().peekable(); while let Some(x) = c.next() { o.push(if x == '\r' && c.peek() != Some(&'\n') { '\n' } else { x }); } o
}
pub fn clean_id(s: &str) -> String { let t = s.to_lowercase(); let t = re!("[^a-z0-9]+").replace_all(&t, "-"); t.trim_matches('-').chars().take(40).collect() }
fn term_name(id: &str) -> String { format!("ctool-{id}") }
/// The local ports a tool speaks of: its page, its command, its note.
pub fn ports_of(t: &Value) -> Vec<String> {
    let (url, cmd) = (re!(r"(?i)https?://(?:127\.0\.0\.1|localhost|\[::1\]):([0-9]+)"), re!(r"(?i)(?:--port[=\s]+|-p\s+|PORT=)([0-9]+)")); let mut out: Vec<String> = vec![];
    for (k, r) in [("page", url), ("command", url), ("command", cmd), ("note", url)] { for m in r.captures_iter(&text(&t[k])) { if let Some(n) = m[1].parse::<u64>().ok().filter(|n| (1..=65535).contains(n)).map(|n| n.to_string()) && !out.contains(&n) { out.push(n); } } } out
}
/// A path or a local address on the same port as the tool's; anything else is dropped.
fn resolve_local(value: &str, origin: &str) -> String {
    let (Ok(base), Ok(u)) = (url::Url::parse(origin), url::Url::parse(&format!("{origin}/")).and_then(|b| b.join(value))) else { return String::new() };
    if u.scheme() == base.scheme() && matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")) && u.port_or_known_default() == base.port_or_known_default() { u.into() } else { String::new() }
}
fn page_of(t: &Value) -> String { if truthy(&t["hidden"]) { String::new() } else { text(js::or(&t["page"], &t["detectedPage"])) } }

/// What a tool is for: a short note whole, a long one only up to the end of its first sentence, and whether something was left out.
fn gist(note: &str) -> (String, bool) {
    let note = note.trim(); if note.chars().count() <= 130 { return (note.into(), false) }
    let end = note.char_indices().skip(20).find(|(i, c)| matches!(c, '.' | ';') && note[i + 1..].starts_with(' ')).map_or(note.len(), |(i, _)| i);
    let mut s: String = note[..end].chars().take(170).collect(); if s.len() < end && let Some(i) = s.rfind(' ') { s.truncate(i); } (format!("{} …", s.trim_end_matches([',', ' '])), true)
}
#[test]
fn a_long_note_is_cut_and_says_where_the_rest_is() {
    assert_eq!(gist("Read only."), ("Read only.".into(), false));
    let long = format!("The clusters of the user: apps, logs and jobs. {} Never unlock one.", "More words. ".repeat(12)); assert_eq!(gist(&long), ("The clusters of the user: apps, logs and jobs …".into(), true));
    let (s, cut) = gist(&"şarkı ".repeat(60)); assert!(cut && s.chars().count() <= 172 && s.ends_with("şarkı …"), "{s}");
    let dir = std::env::temp_dir().join(js::uuid()); fs::create_dir(&dir).unwrap();
    js::write_json(&dir.join("custom-tools.json"), &json!([{ "name": "Yard", "id": "yard", "agents": true, "command": "x", "note": long }])).unwrap();
    let p = Tools::new(&dir, Waits::default(), Box::new(|_, _| {})).prompt(true); assert!(p.contains("dispatch capabilities tool") && !p.contains("Never unlock"));
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn tool_notes_keep_rules_and_share_log_instructions() {
    let dir = std::env::temp_dir().join(js::uuid());
    fs::create_dir(&dir).unwrap();
    let file = dir.join("custom-tools.json");
    js::write_json(&file, &json!([
        {"name":"First","id":"first","agents":true,"command":"private-command","note":"Read only."},
        {"name":"Second","id":"second","agents":true,"command":"private-command","note":"Ask before publishing."},
        {"name":"Hidden","id":"hidden","agents":false,"note":"private-note"}
    ])).unwrap();
    let tools = Tools::new(&dir, Waits::default(), Box::new(|_,_| {}));
    let prompt = tools.prompt(false);
    assert_eq!(prompt.matches("<id>.log").count(), 1);
    assert!(prompt.contains("[id first]: Read only.") && prompt.contains("[id second]: Ask before publishing."));
    assert!(!prompt.contains("private") && prompt.contains("tell your lead"));
    fs::remove_file(file).unwrap();
    fs::remove_dir(dir).unwrap();
}

struct Live { term: Arc<Term>, output: String, log: String, started: String, exit: Option<i64>, pending: String, save: bool }
pub type Tell = dyn Fn(&str, Value) + Send + Sync;
pub struct Waits { pub retry: Vec<u64>, pub slow: u64, pub most: u64 }
impl Default for Waits { fn default() -> Self { Self { retry: vec![1000, 2000, 3000, 5000, 8000, 12000, 20000], slow: 30_000, most: 600_000 } } }
pub struct Tools { dir: PathBuf, tell: Box<Tell>, waits: Waits, running: Mutex<HashMap<String, Arc<Mutex<Live>>>>, looking: Mutex<HashMap<String, u64>>, icons: Mutex<HashMap<String, (Instant, String)>>, file: Mutex<()>, me: Weak<Tools> }
impl Tools {
    pub fn new(dir: &Path, waits: Waits, tell: Box<Tell>) -> Arc<Self> { Arc::new_cyclic(|me| Self { dir: dir.into(), tell, waits, running: Default::default(), looking: Default::default(), icons: Default::default(), file: Mutex::new(()), me: me.clone() }) }
    fn log_file(&self, id: &str) -> PathBuf { self.dir.join("tools").join(format!("{id}.log")) }
    fn read(&self) -> Vec<Value> { match js::read_json(&self.dir.join("custom-tools.json")) { Some(Value::Array(a)) => a.into_iter().filter(|t| truthy(&t["id"]) && truthy(&t["name"])).collect(), _ => vec![] } }
    /// One change at a time; nothing is written when the list stays as it is.
    fn change(&self, f: impl FnOnce(&mut Vec<Value>) -> bool) -> Result<()> { { let _one = self.file.lock().unwrap(); let mut l = self.read(); if !f(&mut l) { return Ok(()) } js::write_json(&self.dir.join("custom-tools.json"), &json!(l))?; } (self.tell)("custom-tools-changed", Value::Null); Ok(()) }
    fn set(&self, id: &str, f: impl FnOnce(&mut Map<String, Value>) -> bool) -> Result<()> { self.change(|l| l.iter_mut().find(|t| t["id"] == id).and_then(Value::as_object_mut).is_some_and(f)) }
    fn live(&self, id: &str) -> Option<Arc<Mutex<Live>>> { self.running.lock().unwrap().get(id).cloned() }
    fn runs(&self, id: &str) -> bool { self.live(id).is_some_and(|l| l.lock().unwrap().exit.is_none()) }
    /// The icon in the rail must not need the tool to run: a favicon in its folder stands in.
    fn disk_icon(&self, cwd: &str) -> String {
        if cwd.is_empty() { return String::new() } if let Some((t, d)) = self.icons.lock().unwrap().get(cwd) && t.elapsed() < Duration::from_secs(60) { return d.clone() } let mut data = String::new();
        'found: for sub in ["public", ""] { for (ext, kind) in [("svg", "image/svg+xml"), ("png", "image/png"), ("ico", "image/x-icon")] { let f = Path::new(cwd).join(sub).join(format!("favicon.{ext}")); if fs::metadata(&f).is_ok_and(|m| m.is_file() && m.len() <= ICON_MAX) && let Ok(b) = fs::read(&f) { data = format!("data:{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(b)); break 'found } } }
        self.icons.lock().unwrap().insert(cwd.into(), (Instant::now(), data.clone())); data
    }
    /// Keeps a copy of an icon the rail loaded from the running tool.
    pub fn remember_icon(&self, id: &str, url: &str) -> bool {
        let Some(t) = self.read().into_iter().find(|t| t["id"] == id) else { return false }; let Ok(p) = url::Url::parse(&page_of(&t)) else { return false }; let target = resolve_local(url, &p.origin().ascii_serialization()); if target.is_empty() { return false }
        let Ok(r) = net::local(&target, "*/*", Duration::from_secs(3), ICON_MAX) else { return false }; let kind = trim(r.kind.split(';').next().unwrap_or("")).to_lowercase(); if !r.ok() || !kind.starts_with("image/") || r.body.is_empty() { return false }
        let data = format!("data:{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(&r.body)); self.set(id, |t| { let new = t.get("iconData").and_then(Value::as_str) != Some(&data); t.insert("iconData".into(), data.into()); new }).is_ok()
    }
    pub fn list(&self) -> Vec<Value> {
        self.read().into_iter().map(|mut t| {
            let id = text(&t["id"]); let l = self.live(&id); let l = l.as_ref().map(|l| l.lock().unwrap()); let page = page_of(&t); let icon = if !page.is_empty() && !truthy(&t["page"]) { text(&t["detectedIcon"]) } else { String::new() }; let data = if truthy(&t["iconData"]) { text(&t["iconData"]) } else { self.disk_icon(&text(&t["cwd"])) };
            t["pageUrl"] = page.into(); t["pageIcon"] = icon.into(); t["iconData"] = data.into(); t["terminal"] = term_name(&id).into(); t["log"] = json!(self.log_file(&id)); t["running"] = l.as_ref().is_some_and(|l| l.exit.is_none()).into(); t["exitCode"] = l.as_ref().and_then(|l| l.exit).into(); t["startedAt"] = l.as_ref().map(|l| l.started.clone()).into(); t
        }).collect()
    }
    pub fn save(&self, x: &Value) -> Result<Value> {
        let word = |k: &str| trim(&text(&x[k])).to_string(); let name = js::cut(&word("name"), 60); if name.is_empty() { bail!("Give the tool a name.") } let (command, cwd, note, page) = (word("command"), word("cwd"), js::cut(&word("note"), 4000), word("page"));
        if command.is_empty() && note.is_empty() { bail!("Add a command to run, a note for the agents, or both.") } if !cwd.is_empty() && !Path::new(&cwd).exists() { bail!("Folder not found: {cwd}") } let items = self.read(); let old = items.iter().find(|t| truthy(&x["id"]) && t["id"] == x["id"]).cloned();
        let id = match &old { Some(o) => text(&o["id"]), None => { let base = Some(clean_id(&name)).filter(|i| !i.is_empty()).unwrap_or_else(|| "tool".into()); let mut id = base.clone(); let mut i = 2; while items.iter().any(|t| t["id"] == id.as_str()) { id = format!("{base}-{i}"); i += 1; } id } };
        if !page.is_empty() && !re!(r"(?i)^https?://(127\.0\.0\.1|localhost)(:[0-9]+)?(/|$)").is_match(&page) { bail!("The page must be a local address, like http://127.0.0.1:3220") }
        let same = old.as_ref().is_some_and(|o| ports_of(o) == ports_of(&json!({ "page": page, "command": command, "note": note }))); let o = old.clone().unwrap_or_default(); let mut t = Map::new(); let mut set = |k: &str, v: Value| { t.insert(k.into(), v); };
        set("id", id.as_str().into()); set("name", name.into()); set("command", command.as_str().into()); set("cwd", cwd.into()); set("note", note.into()); if !page.is_empty() { set("page", page.as_str().into()); }
        if same && page.is_empty() && truthy(&o["detectedPage"]) { set("detectedPage", o["detectedPage"].clone()); if truthy(&o["detectedIcon"]) { set("detectedIcon", o["detectedIcon"].clone()); } } if truthy(&x["hidden"]) { set("hidden", true.into()); } if same && truthy(&o["iconData"]) { set("iconData", o["iconData"].clone()); }
        set("autostart", (truthy(&x["autostart"]) && !command.is_empty()).into()); set("agents", (x["agents"] != false).into()); if truthy(&o["stopped"]) { set("stopped", true.into()); } if truthy(if x["keepAlive"].is_null() { &o["keepAlive"] } else { &x["keepAlive"] }) { set("keepAlive", true.into()); }
        let t = Value::Object(t); self.change(|l| { match l.iter_mut().find(|y| old.is_some() && y["id"] == id.as_str()) { Some(y) => *y = t.clone(), None => l.push(t.clone()) } true })?; self.look(&id, self.runs(&id)); Ok(t)
    }

    /// The tool's own screen: what /dispatch.json says, else "/" when it is a web page. And whether anybody answered.
    fn probe_origin(origin: &str) -> (Option<(String, String)>, bool) {
        let get = |p: &str| net::local(&format!("{origin}{p}"), "application/json, text/html", Duration::from_secs(2), 1 << 20); let mut heard = false;
        if let Ok(r) = get("/dispatch.json") { heard = true; if r.ok() && r.kind.to_lowercase().contains("json") && let Ok(m) = serde_json::from_str::<Value>(&js::cut(&String::from_utf8_lossy(&r.body), 20_000)) {
            let page = resolve_local(&text(js::or(&m["page"], &"/".into())), origin); if !page.is_empty() { let raw = text(&m["icon"]); let raw = trim(&raw); return (Some((page, if raw.is_empty() { String::new() } else if re!(r"(?i)^[a-z][a-z0-9-]{0,23}$").is_match(raw) { raw.into() } else { resolve_local(raw, origin) })), true) }
        } }
        if let Ok(r) = get("/") { heard = true; if r.ok() && r.kind.to_lowercase().contains("text/html") { return (Some((format!("{origin}/"), String::new())), true) } } (None, heard)
    }
    fn probe(t: &Value) -> Option<(String, String)> { for port in ports_of(t) { for host in ["127.0.0.1", "localhost", "[::1]"] { let (found, heard) = Self::probe_origin(&format!("http://{host}:{port}")); if found.is_some() { return found } if heard { break } } } None }
    /// A newer search for the same tool ends an older one.
    fn next_look(&self, id: &str) -> u64 { let mut l = self.looking.lock().unwrap(); let n = l.entry(id.into()).or_default(); *n += 1; *n }
    fn look(&self, id: &str, retry: bool) { let run = self.next_look(id); if let Some(me) = self.me.upgrade() { let id = id.to_string(); std::thread::spawn(move || me.search(&id, retry, run)); } }
    pub fn detect(&self, id: &str, retry: bool) -> Option<(String, String)> { let run = self.next_look(id); self.search(id, retry, run) }
    fn search(&self, id: &str, retry: bool, run: u64) -> Option<(String, String)> {
        let begun = Instant::now(); let mine = || self.looking.lock().unwrap().get(id) == Some(&run);
        for i in 0.. {
            let t = self.read().into_iter().find(|t| t["id"] == id)?; if !mine() { return None } if truthy(&t["page"]) || ports_of(&t).is_empty() { let _ = self.set(id, |t| { let had = t.get("detectedPage").is_some_and(truthy) || t.get("detectedIcon").is_some_and(truthy); if had { put(t, "detectedPage", None); put(t, "detectedIcon", None); } had }); return None }
            let found = Self::probe(&t); if !mine() { return None }
            if let Some((page, icon)) = found { let _ = self.set(id, |t| { let is = |k: &str| t.get(k).map(text).unwrap_or_default(); if truthy(t.get("page").unwrap_or(&Value::Null)) || (is("detectedPage") == page && is("detectedIcon") == icon) { return false } put(t, "detectedIcon", None); t.insert("detectedPage".into(), page.as_str().into()); if !icon.is_empty() { t.insert("detectedIcon".into(), icon.as_str().into()); } true }); return Some((page, icon)) }
            if !retry { return None } let wait = match self.waits.retry.get(i) { Some(w) => *w, None if self.runs(id) && begun.elapsed().as_millis() < u128::from(self.waits.most) => self.waits.slow, None => return None };
            let until = Instant::now() + Duration::from_millis(wait); while Instant::now() < until { if !mine() { return None } std::thread::sleep((until - Instant::now()).min(Duration::from_millis(100))); }
        } None
    }
    pub fn remove(&self, id: &str) -> Result<()> { self.end(id, false); self.change(|l| { l.retain(|t| t["id"] != id); true })?; let _ = fs::remove_file(self.log_file(id)); Ok(()) }

    /// Where a command runs: its folder, else the folder of the file it names, else ours.
    fn folder_for(&self, t: &Value) -> String {
        if truthy(&t["cwd"]) { return text(&t["cwd"]) } let c = text(&t["command"]); let first = re!(r#"^"([^"]+)"|^(\S+)"#).captures(&c).and_then(|m| m.get(1).or(m.get(2))).map(|m| m.as_str()).unwrap_or(""); if js::is_absolute(first) && Path::new(first).exists() { js::dirname(first) } else { self.dir.to_string_lossy().into_owned() }
    }
    /// One the user stopped by hand stays off at the next start of the app, until they start it again.
    fn remember(&self, id: &str, stopped: bool) { let _ = self.set(id, |t| { if t.get("stopped").is_some_and(truthy) == stopped { return false } put(t, "stopped", stopped.then(|| true.into())); true }); }
    pub fn start(&self, id: &str, auto: bool) -> Result<String> {
        let t = self.read().into_iter().find(|t| t["id"] == id).ok_or_else(|| anyhow!("Tool not found."))?; if !auto { self.remember(id, false); } let command = text(&t["command"]); if command.is_empty() { bail!("{} has no command to run.", text(&t["name"])) }
        let mut running = self.running.lock().unwrap(); if running.get(id).is_some_and(|l| l.lock().unwrap().exit.is_none()) { return Ok(term_name(id)) }
        // Through the shell as typed, quotes untouched, so "start-api.bat", "npm start" and "python server.py --port 8000" all work.
        let now = js::iso(js::now()); let slot: Arc<Mutex<Option<Arc<Mutex<Live>>>>> = Default::default(); let (me, mine, name) = (self.me.clone(), slot.clone(), term_name(id)); let file = self.log_file(id); let held = slot.lock().unwrap();
        let (shell_file, line) = if cfg!(windows) { (std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into()), format!("/d /s /c \"{command}\"")) } else { ("/bin/zsh".into(), format!("exec {command}")) };
        let term = pty::spawn(&Start { file: shell_file, line: Some(line), cwd: self.folder_for(&t), cols: 110, rows: 30, ..Default::default() }, move |s| {
            let Some(live) = mine.lock().unwrap().clone() else { return }; let mut l = live.lock().unwrap(); let trimmed = |t: &mut String| if js::len(t) > LOG_MAX * 3 / 2 { *t = js::last(t, LOG_MAX).into(); };
            match s {
                // Chatty programs send many pieces a second: text goes to the window every 50 ms and to the log file every half second.
                Said::Text(d) => {
                    l.output.push_str(&d); trimmed(&mut l.output); l.log.push_str(&re!(r"\n{3,}").replace_all(&strip(&d), "\n\n")); trimmed(&mut l.log); let (send, save) = (l.pending.is_empty(), !l.save); l.pending.push_str(&d); l.save = true; drop(l);
                    if send { let (me, live, name) = (me.clone(), live.clone(), name.clone()); std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(50)); let d = std::mem::take(&mut live.lock().unwrap().pending); if let Some(me) = me.upgrade() { (me.tell)("terminal", json!({ "name": name, "data": d })); } }); }
                    if save { let (live, file) = (live.clone(), file.clone()); std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(500)); let mut l = live.lock().unwrap(); l.save = false; let _ = fs::write(file, &l.log); }); }
                }
                Said::Exit(c) => { l.exit = Some(c); l.log.push_str(&format!("\n[Dispatch] stopped (exit code {c})\n")); let _ = fs::write(&file, &l.log); drop(l); if let Some(me) = me.upgrade() { (me.tell)("custom-tools-changed", Value::Null); } }
            }
        })?;
        let log = format!("[Dispatch] {now} started: {command}\n"); if let Some(d) = self.log_file(id).parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(self.log_file(id), &log); let live = Arc::new(Mutex::new(Live { term, output: String::new(), log, started: now, exit: None, pending: String::new(), save: false }));
        let mut held = held; *held = Some(live.clone()); drop(held); running.insert(id.into(), live); drop(running); (self.tell)("custom-tools-changed", Value::Null); self.look(id, true); Ok(term_name(id))
    }
    /// With everything it started: a .bat that starts node that starts Chrome leaves nothing behind.
    fn end(&self, id: &str, keep: bool) -> bool {
        self.next_look(id); if keep { self.remember(id, true); } let Some(l) = self.running.lock().unwrap().remove(id) else { return false }; let (term, on) = { let l = l.lock().unwrap(); (l.term.clone(), l.exit.is_none()) };
        if on { crate::back::js::kill_tree(term.pid); let _ = term.kill().join(); } (self.tell)("custom-tools-changed", Value::Null); true
    }
    pub fn stop(&self, id: &str) -> bool { self.end(id, true) }
    /// Stopped without counting as the user turning it off (a restart, an update).
    pub fn stop_quiet(&self, id: &str) -> bool { self.end(id, false) }
    /// Quitting: does not count as the user turning a tool off.
    pub fn stop_all(&self) { let ids: Vec<String> = self.running.lock().unwrap().keys().cloned().collect(); std::thread::scope(|s| for id in &ids { s.spawn(move || self.end(id, false)); }); }
    /// The tools in `held` start later, with `start_held`.
    pub fn autostart(&self, held: &HashSet<String>) {
        for t in self.read() { if !truthy(&t["page"]) && !ports_of(&t).is_empty() { self.look(&text(&t["id"]), !truthy(&t["command"]) || truthy(&t["stopped"])); } }
        for t in self.read() { if !held.contains(&text(&t["id"])) { self.auto(&t); } }
    }
    pub fn start_held(&self, id: &str) { if let Some(t) = self.read().into_iter().find(|t| t["id"] == id) { self.auto(&t); } }
    fn auto(&self, t: &Value) { if truthy(&t["autostart"]) && !truthy(&t["stopped"]) && let Err(e) = self.start(&text(&t["id"]), true) { eprintln!("Custom tool {}: {e}", text(&t["name"])); } }
    /// What agents are told about them. The boss may start and stop them; others report a broken one to their lead.
    pub fn prompt(&self, boss: bool) -> String {
        let mut cut = false;
        let l: Vec<String> = self.read().iter().filter(|t| truthy(&t["agents"])).map(|t| { let id = text(&t["id"]); let w = |k: &str| text(&t[k]); let (note, less) = gist(&re!(r"\s*\n\s*").replace_all(&w("note"), " ")); cut |= less;
            format!("- {}{}{}", w("name"), if truthy(&t["command"]) { format!(" [id {id}]") } else { String::new() }, if note.is_empty() { String::new() } else { format!(": {note}") }) }).collect(); if l.is_empty() { return String::new() }
        let manage = if boss { "If one is down or erroring, run dispatch tool log <id> and dispatch tool restart <id> (also list, start, stop); if its terminal waits for the user (a sign-in, a question), tell the user." } else { "If a custom tool is not running or its terminal waits for the user (a sign-in, a question), tell your lead; do not try to start it yourself." };
        let logs = if l.iter().any(|line| line.contains(" [id ")) {
            format!(" Dispatch runs tools marked [id ...]. Check the end of {} for readiness or prompts.", self.log_file("<id>").display())
        } else { String::new() };
        format!("\nCustom tools the user added (use them when they fit the task):{logs}{}\n{}\n{manage}", if cut { " Notes that end in … are only the beginning. Before your first use of such a tool in a chat run dispatch capabilities tool \"<name>\": it shows the address, how to use it and the user's rules for it, and those rules count." } else { "" }, l.join("\n"))
    }
    /// The last lines of a tool's log.
    pub fn tail(&self, id: &str, lines: i64) -> String { let t = match self.live(id) { Some(l) => l.lock().unwrap().log.clone(), None => js::read_text(&self.log_file(id)).unwrap_or_default() }; let l: Vec<&str> = t.split('\n').collect(); l[l.len().saturating_sub(lines.clamp(1, 200) as usize)..].join("\n") }
    fn by_term(&self, name: &str) -> Option<Arc<Mutex<Live>>> { self.live(name.strip_prefix("ctool-")?) }
    pub fn output(&self, name: &str) -> Option<String> { Some(self.by_term(name)?.lock().unwrap().output.clone()) }
    fn with(&self, name: &str, f: impl FnOnce(&Term)) -> bool { let Some(l) = self.by_term(name) else { return false }; let (t, on) = { let l = l.lock().unwrap(); (l.term.clone(), l.exit.is_none()) }; if on { f(&t); } on }
    pub fn input(&self, name: &str, data: &str) -> bool { self.with(name, |t| t.write(data)) }
    pub fn resize(&self, name: &str, cols: u16, rows: u16) -> bool { self.with(name, |t| t.resize(cols, rows)) }
    pub fn ids(&self) -> HashSet<String> { self.running.lock().unwrap().keys().cloned().collect() }
}
