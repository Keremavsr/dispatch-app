//! The "apps" tool list: one small gateway in front of the MCP apps the user connected (MCP page). A CLI puts every tool, or at least its name, in every
//! request, and some apps have hundreds; here it sees only the app names, looks up an app's tools when it
//! needs them and calls them through us. Apps are read from DISPATCH_APPS_FILE (`{apps: [{id, name, desc, url} | {id, name, desc, command, args, env}],
//! catalog: [{name, desc}]}`), or DISPATCH_APPS and DISPATCH_APPS_CATALOG as JSON.
use super::{js::{self, lit, read_json, text, trim, truthy}, mcp::{Server, Tool, Work}, net, small::WS};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Value, json};
use crate::back::js::Quiet as _;
use std::{collections::HashMap, io::{BufRead as _, Write as _}, process::{Child, ChildStdin, Command, Stdio}, sync::{atomic::{AtomicBool, Ordering}, Arc, LazyLock, Mutex, OnceLock, mpsc}, time::Duration};

const PROTOCOL: &str = "2025-06-18";
pub static SERVER: Server = Server { id: "apps", name: "dispatch-apps", version: "1.0.0", work: Work::Gateway { instructions, call: run }, tools: &[
    Tool { name: "apps_list", about: "List the MCP apps the user connected (name and what each is for).", takes: r#"{"type":"object","properties":{}}"# },
    Tool { name: "app_tools", about: "List one app's tools (name and one line each); query filters them. Give tool to get that tool's full input schema before calling it.", takes: r#"{"type":"object","properties":{"app":{"type":"string","description":"App id or name from apps_list"},"query":{"type":"string","description":"Words to filter tool names and descriptions"},"tool":{"type":"string","description":"One tool name: returns its full description and input schema"}},"required":["app"]}"# },
    Tool { name: "app_call", about: "Call one tool of a connected app with its arguments (see app_tools for the schema).", takes: r#"{"type":"object","properties":{"app":{"type":"string"},"tool":{"type":"string"},"arguments":{"type":"object"}},"required":["app","tool"]}"# },
    Tool { name: "apps_catalog", about: "Every app Dispatch can connect, marked connected or not. To add one, ask the user to connect it on Dispatch's MCP page.", takes: r#"{"type":"object","properties":{}}"# },
] };

struct Config { apps: Vec<Value>, catalog: Vec<Value> }
/// `JSON.parse(s || '') || d`: the parsed value unless it is empty or falsy.
fn parse(s: &str) -> Option<Value> { serde_json::from_str::<Value>(s).ok().filter(truthy) }
fn config() -> &'static Config {
    static C: OnceLock<Config> = OnceLock::new();
    C.get_or_init(|| { let file = std::env::var("DISPATCH_APPS_FILE").ok().and_then(|f| read_json(std::path::Path::new(&f))).unwrap_or(Value::Null); let from = |k: &str, env: &str| match file.get(k) { Some(Value::Array(a)) => a.clone(), _ => parse(&std::env::var(env).unwrap_or_default()).and_then(|v| v.as_array().cloned()).unwrap_or_default() };
        Config { apps: from("apps", "DISPATCH_APPS"), catalog: from("catalog", "DISPATCH_APPS_CATALOG") } })
}
macro_rules! re { ($p:expr) => {{ static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).unwrap()); &*R }}; }
/// The first sentence, at most 160 characters.
fn first(s: &Value) -> String {
    let t = Regex::new(&format!("[{WS}]+")).unwrap().replace_all(&text(s), " ").into_owned(); let t = trim(&t); let end = t.char_indices().zip(t.chars().skip(1)).find(|((_, c), n)| ".!?".contains(*c) && *n == ' ').map_or(t.len(), |((i, c), _)| i + c.len_utf8()); js::cut(&t[..end], 160)
}
fn field(a: &Value, k: &str) -> String { lit(a.get(k)) }
fn instructions() -> String {
    let apps = &config().apps; if apps.is_empty() { "No apps are connected. apps_catalog lists the apps the user can connect on Dispatch's MCP page.".into() }
    else { format!("Connected apps: {}. Their tools are not listed here: find them with app_tools (query narrows the list) and call them with app_call. apps_catalog lists apps the user could still connect.", apps.iter().map(|a| field(a, "name")).collect::<Vec<_>>().join(", ")) }
}
fn find_app(key: &Value) -> Result<&'static Value> {
    let apps = &config().apps; let k = trim(&text(key).to_lowercase()).to_string(); let low = |a: &Value, f: &str| field(a, f).to_lowercase();
    apps.iter().find(|a| low(a, "id") == k).or_else(|| apps.iter().find(|a| low(a, "name") == k)).or_else(|| { let mut m: Vec<&Value> = apps.iter().filter(|a| low(a, "name").contains(&k)).collect(); m.sort_by_key(|a| js::len(&field(a, "name"))); m.first().copied() })
        .ok_or_else(|| anyhow!("No connected app \"{}\". Connected: {}.", if key.is_null() { "undefined".into() } else { lit(Some(key)) }, if apps.is_empty() { "none".into() } else { apps.iter().map(|a| field(a, "id")).collect::<Vec<_>>().join(", ") }))
}

// ── MCP client: streamable HTTP (the loopback proxy) or stdio, opened on first use ──
/// The app answered that it does not know our session.
#[derive(Debug)] struct Forgot(String);
impl std::fmt::Display for Forgot { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "{} ended the session", self.0) } }
impl std::error::Error for Forgot {}
enum Client {
    Http { url: String, name: String, session: Mutex<String>, next: Mutex<u64> },
    Stdio { stdin: Mutex<ChildStdin>, waiting: Arc<Mutex<HashMap<u64, mpsc::Sender<Result<Value, String>>>>>, dead: Arc<Mutex<Option<String>>>, next: Mutex<u64>, child: Mutex<Child> },
}
fn rpc_error(e: &Value) -> String { if truthy(&e["message"]) { text(&e["message"]) } else { e.to_string() } }
impl Client {
    fn http(app: &Value) -> Self { Self::Http { url: field(app, "url"), name: field(app, "name"), session: Mutex::new(String::new()), next: Mutex::new(1) } }
    fn stdio(app: &Value) -> Result<Self> {
        let name = field(app, "name"); let Some(command) = app["command"].as_str().map(String::from) else { bail!("The \"file\" argument must be of type string. Received {}", if app["command"].is_null() { "undefined".into() } else { lit(app.get("command")) }) }; let mut c = Command::new(&command);
        c.args(app["args"].as_array().into_iter().flatten().map(|a| lit(Some(a)))).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x0800_0000);
        for (k, v) in app["env"].as_object().into_iter().flatten() { c.env(k, lit(Some(v))); }
        let mut child = c.spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { anyhow!("spawn {command} ENOENT") } else { anyhow!("{e}") })?;
        let (stdin, out) = (child.stdin.take().unwrap(), child.stdout.take().unwrap()); let waiting: Arc<Mutex<HashMap<u64, mpsc::Sender<Result<Value, String>>>>> = Default::default(); let dead: Arc<Mutex<Option<String>>> = Default::default();
        let (w, d, pid) = (waiting.clone(), dead.clone(), child.id());
        std::thread::spawn(move || { for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            let Some(m) = parse(&l) else { continue }; let Some(id) = m["id"].as_u64() else { continue }; let Some(tx) = w.lock().unwrap().remove(&id) else { continue };
            let _ = tx.send(if truthy(&m["error"]) { Err(rpc_error(&m["error"])) } else { Ok(m["result"].clone()) }); }
            // The program closed its output: it is gone. Everyone still waiting is told.
            let code = wait_exit(pid); let msg = format!("{name} stopped (exit {code})"); *d.lock().unwrap() = Some(msg.clone()); for (_, tx) in w.lock().unwrap().drain() { let _ = tx.send(Err(msg.clone())); } });
        Ok(Self::Stdio { stdin: Mutex::new(stdin), waiting, dead, next: Mutex::new(1), child: Mutex::new(child) })
    }
    fn ended(&self) -> bool { matches!(self, Self::Stdio { dead, .. } if dead.lock().unwrap().is_some()) }
    fn request(&self, method: &str, params: Value) -> Result<Value> {
        match self {
            Self::Http { next, .. } => { let id = { let mut n = next.lock().unwrap(); let i = *n; *n += 1; i }; self.post(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }), Some(id)) }
            Self::Stdio { stdin, waiting, dead, next, .. } => {
                if let Some(e) = dead.lock().unwrap().clone() { bail!("{e}") } let id = { let mut n = next.lock().unwrap(); let i = *n; *n += 1; i }; let (tx, rx) = mpsc::channel(); waiting.lock().unwrap().insert(id, tx);
                // The program may have ended between the look and the entry: then nobody will answer.
                if let Some(e) = dead.lock().unwrap().clone() { waiting.lock().unwrap().remove(&id); bail!("{e}") }
                { let mut s = stdin.lock().unwrap(); let _ = writeln!(s, "{}", json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })); let _ = s.flush(); }
                rx.recv().map_err(|_| anyhow!("stopped"))?.map_err(|e| anyhow!("{e}"))
            }
        }
    }
    fn notify(&self, method: &str, params: Value) { match self { Self::Http { .. } => { let _ = self.post(json!({ "jsonrpc": "2.0", "method": method, "params": params }), None); } Self::Stdio { stdin, dead, .. } => if dead.lock().unwrap().is_none() { let mut s = stdin.lock().unwrap(); let _ = writeln!(s, "{}", json!({ "jsonrpc": "2.0", "method": method, "params": params })); let _ = s.flush(); } } }
    /// One POST to an HTTP app; with `want` the answer for that request id (plain JSON or a stream of events).
    fn post(&self, body: Value, want: Option<u64>) -> Result<Value> {
        let Self::Http { url, name, session, .. } = self else { unreachable!() };
        let mut r = net::agent(Duration::from_secs(10 * 60)).post(url).header("content-type", "application/json").header("accept", "application/json, text/event-stream").header("mcp-protocol-version", PROTOCOL);
        let had = { let s = session.lock().unwrap(); if !s.is_empty() { r = r.header("mcp-session-id", s.as_str()); } !s.is_empty() };
        let mut a = r.send(body.to_string().as_bytes()).map_err(|e| anyhow!("{e}"))?;
        if let Some(s) = a.headers().get("mcp-session-id").and_then(|h| h.to_str().ok()).filter(|s| !s.is_empty()) { *session.lock().unwrap() = s.to_string(); }
        let (status, kind) = (a.status().as_u16(), a.headers().get("content-type").and_then(|h| h.to_str().ok()).unwrap_or("").to_string()); let raw = a.body_mut().read_to_vec().unwrap_or_default();
        let Some(want) = want else { return Ok(Value::Null) }; let body = String::from_utf8_lossy(&raw).into_owned();
        if status == 404 && had { return Err(Forgot(name.clone()).into()) }
        if !(200..300).contains(&status) && body.is_empty() { bail!("{name} answered HTTP {status}") }
        let msgs: Vec<Value> = if kind.to_lowercase().contains("text/event-stream") {
            re!(r"\r?\n\r?\n").split(&body).map(|ev| re!(r"\r?\n").split(ev).filter(|l| l.starts_with("data:")).map(|l| l[5..].trim_start_matches(js::space)).collect::<Vec<_>>().join("\n")).filter(|d| !d.is_empty()).filter_map(|d| parse(&d)).collect()
        } else { parse(&body).into_iter().collect() };
        let flat: Vec<Value> = msgs.into_iter().flat_map(|m| match m { Value::Array(a) => a, m => vec![m] }).collect();
        let Some(msg) = flat.iter().find(|m| truthy(m) && m["id"].as_u64() == Some(want)) else { bail!("{name} answered HTTP {status} without a result") };
        if truthy(&msg["error"]) { bail!("{}", rpc_error(&msg["error"])) } Ok(msg["result"].clone())
    }
}
impl Drop for Client { fn drop(&mut self) { if let Self::Stdio { child, .. } = self { let _ = child.lock().unwrap().kill(); } } }
/// The exit code of a process that is already closing its output (-1 when it cannot be found any more).
#[cfg(windows)]
fn wait_exit(pid: u32) -> i64 {
    use windows::Win32::{Foundation::CloseHandle, System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, WaitForSingleObject}};
    unsafe { let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | windows::Win32::System::Threading::PROCESS_SYNCHRONIZE, false, pid) else { return -1 }; WaitForSingleObject(h, 3000); let mut c = 0u32; let ok = GetExitCodeProcess(h, &mut c).is_ok(); let _ = CloseHandle(h); if ok { c as i32 as i64 } else { -1 } }
}
/// Not a child of this process any more on the mac: its code cannot be read, only whether it ended.
#[cfg(not(windows))]
fn wait_exit(pid: u32) -> i64 { for _ in 0..60 { if unsafe { libc::kill(pid as i32, 0) } != 0 { return 0 } std::thread::sleep(std::time::Duration::from_millis(50)); } -1 }

struct Entry { client: Client, tools: Mutex<Option<Vec<Value>>>, guide: String, told: AtomicBool }
static CLIENTS: LazyLock<Mutex<HashMap<String, Arc<Mutex<Option<Arc<Entry>>>>>>> = LazyLock::new(Default::default);
/// The app's client, started and greeted on first use; a failed start is tried again on the next call.
fn client(app: &Value) -> Result<Arc<Entry>> {
    let slot = CLIENTS.lock().unwrap().entry(field(app, "id")).or_default().clone(); let mut g = slot.lock().unwrap(); if let Some(e) = g.as_ref() { return Ok(e.clone()) }
    let c = if truthy(&app["url"]) { Client::http(app) } else { Client::stdio(app)? };
    let hello = c.request("initialize", json!({ "protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": { "name": "dispatch-apps", "version": "1.0.0" } }))?; c.notify("notifications/initialized", Value::Null);
    let e = Arc::new(Entry { client: c, tools: Mutex::new(None), guide: js::cut(trim(&text(&hello["instructions"])), 6000), told: AtomicBool::new(false) }); *g = Some(e.clone()); Ok(e)
}
/// One request to an app. An app that forgot our session (it restarted, or the sign-in was renewed) did nothing with the request: greet it again and
/// send it once more. A program that ended is started again by the next call; this one may have been carried out, so it is not repeated.
fn ask(app: &Value, method: &str, params: Value) -> Result<Value> {
    let e = client(app)?; let r = e.client.request(method, params.clone()); let Err(x) = &r else { return r };
    let forgot = x.is::<Forgot>(); if !forgot && !e.client.ended() { return r }
    if let Some(slot) = CLIENTS.lock().unwrap().get(&field(app, "id")).cloned() { let mut g = slot.lock().unwrap(); if g.as_ref().is_some_and(|x| Arc::ptr_eq(x, &e)) { *g = None; } }
    if forgot { client(app)?.client.request(method, params) } else { r }
}
fn tools_of(app: &Value) -> Result<Vec<Value>> {
    let e = client(app)?; let mut t = e.tools.lock().unwrap(); if let Some(t) = t.as_ref() { return Ok(t.clone()) }
    let (mut all, mut cursor) = (vec![], Value::Null);
    loop { let r = ask(app, "tools/list", if cursor.is_null() { json!({}) } else { json!({ "cursor": cursor }) })?; all.extend(r["tools"].as_array().cloned().unwrap_or_default()); cursor = r["nextCursor"].clone(); if !truthy(&cursor) { break } }
    *t = Some(all.clone()); Ok(all)
}
/// `JSON.stringify(v, null, 1)`
fn indent1(v: &Value) -> String { let mut b = vec![]; let mut s = serde_json::Serializer::with_formatter(&mut b, serde_json::ser::PrettyFormatter::with_indent(b" ")); serde::Serialize::serialize(v, &mut s).unwrap(); String::from_utf8(b).unwrap() }

/// How many tools a search shows.
const MOST: usize = 15;
/// The tools that hold any of the words, best first: a word in the name counts more than one in the description. Without words: all, as the app lists them.
fn matching<'a>(tools: &'a [Value], words: &[String]) -> Vec<&'a Value> {
    if words.is_empty() { return tools.iter().collect() }
    let mut l: Vec<(usize, usize, &Value)> = tools.iter().filter_map(|t| { let (n, d) = (field(t, "name").to_lowercase(), text(&t["description"]).to_lowercase()); let points = words.iter().map(|w| if n.contains(w.as_str()) { 3 } else { usize::from(d.contains(w.as_str())) }).sum::<usize>(); (points > 0).then_some((points, n.len(), t)) }).collect();
    l.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1))); l.into_iter().map(|x| x.2).collect()
}

fn run(tool: &str, a: &Value) -> Result<Value> {
    let c = config(); let said = |t: String| Ok(json!({ "content": [{ "type": "text", "text": t }] })); let g = |k: &str| a.get(k).cloned().unwrap_or(Value::Null);
    if tool == "apps_list" { return said(if c.apps.is_empty() { "No MCP apps are connected. See apps_catalog.".into() } else { c.apps.iter().map(|x| format!("{}: {}{}", field(x, "id"), field(x, "name"), if truthy(&x["desc"]) { format!(" - {}", first(&x["desc"])) } else { String::new() })).collect::<Vec<_>>().join("\n") }) }
    if tool == "apps_catalog" {
        let on: Vec<String> = c.apps.iter().map(|x| re!(r"[\t\n\x0B\x0C\r \x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}]*\([^\n\r\x{2028}\x{2029}]*\)$").replace(&field(x, "name"), "").to_lowercase()).collect();
        return said(format!("{}\n\nTo add an app, ask the user to connect it on Dispatch's MCP page.", c.catalog.iter().map(|x| format!("{}{}: {}", if on.contains(&field(x, "name").to_lowercase()) { "[connected] " } else { "" }, field(x, "name"), first(&x["desc"]))).collect::<Vec<_>>().join("\n")));
    }
    let app = find_app(&g("app"))?;
    if tool == "app_tools" {
        let tools = tools_of(app)?; let name = field(app, "name");
        if truthy(&g("tool")) { let want = lit(Some(&g("tool"))); let Some(t) = tools.iter().find(|x| field(x, "name") == want).or_else(|| tools.iter().find(|x| field(x, "name").to_lowercase() == want.to_lowercase())) else { bail!("{name} has no tool \"{want}\".") };
            return said(indent1(&json!({ "name": t["name"], "description": js::or(&t["description"], &json!("")), "inputSchema": js::or(&t["inputSchema"], &json!({})) }))) }
        let words: Vec<String> = Regex::new(&format!("[{WS},]+")).unwrap().split(&text(&g("query")).to_lowercase()).filter(|w| !w.is_empty()).map(String::from).collect();
        let hits = matching(&tools, &words);
        if hits.is_empty() { return said(format!("No {name} tool matches \"{}\". It has {} tools; call again without query to see all.", lit(a.get("query")), tools.len())) }
        // What the app itself says about its use comes with the first list of its tools.
        let e = client(app)?; let guide = if !e.guide.is_empty() && !e.told.swap(true, Ordering::Relaxed) { format!("\n\nHow {name} says its tools are used:\n{}", e.guide) } else { String::new() };
        // A search shows the best matches; the whole list of a large app is names only.
        let shown = if words.is_empty() { hits.len() } else { hits.len().min(MOST) }; let bare = words.is_empty() && hits.len() > 60;
        let list = hits[..shown].iter().map(|t| if bare { field(t, "name") } else { format!("{}: {}", field(t, "name"), first(&t["description"])) }).collect::<Vec<_>>().join(if bare { ", " } else { "\n" });
        let more = if shown < hits.len() { format!("\n{} more match loosely; use other words to see them.", hits.len() - shown) } else { String::new() };
        return said(format!("{name}: {shown} of {} tools. Get one's schema with app_tools {{app, tool}} before calling it.\n{list}{more}{guide}", tools.len()));
    }
    if tool == "app_call" {
        if !truthy(&g("tool")) { bail!("Give the tool name (see app_tools).") }
        let r = ask(app, "tools/call", json!({ "name": g("tool"), "arguments": js::or(&g("arguments"), &json!({})) }))?; return Ok(if truthy(&r) { r } else { json!({ "content": [] }) })
    }
    bail!("Unknown tool {tool}")
}

#[cfg(test)] mod tests {
    use super::*;
    use std::{io::Read as _, sync::atomic::AtomicUsize};
    /// An app that forgets its first session after the greeting, as one does that restarted.
    fn forgetful(calls: Arc<AtomicUsize>) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); let url = format!("http://{}/mcp", l.local_addr().unwrap());
        std::thread::spawn(move || { let mut greeted = 0; for s in l.incoming() {
            let mut s = s.unwrap(); let mut r = std::io::BufReader::new(s.try_clone().unwrap()); let (mut size, mut session) = (0, String::new());
            loop { let mut h = String::new(); if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() { break } let h = h.trim().to_lowercase(); if let Some(v) = h.strip_prefix("content-length:") { size = v.trim().parse().unwrap(); } if let Some(v) = h.strip_prefix("mcp-session-id:") { session = v.trim().into(); } }
            let mut b = vec![0; size]; r.read_exact(&mut b).unwrap(); let m: Value = serde_json::from_slice(&b).unwrap(); let mut head = String::new();
            let (status, result) = match m["method"].as_str().unwrap() {
                "initialize" => { greeted += 1; head = format!("mcp-session-id: s{greeted}\r\n"); ("200 OK", json!({ "instructions": "Open a project first." })) }
                "notifications/initialized" => ("202 Accepted", Value::Null), _ if session == "s1" => ("404 Not Found", Value::Null),
                "tools/list" => ("200 OK", json!({ "tools": [{ "name": "list_projects", "description": "Lists projects." }] })), _ => { calls.fetch_add(1, Ordering::Relaxed); ("200 OK", json!({ "content": [{ "type": "text", "text": "done" }] })) }
            };
            let body = json!({ "jsonrpc": "2.0", "id": m["id"], "result": result }).to_string(); let _ = write!(s, "HTTP/1.1 {status}\r\n{head}content-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        } }); url
    }
    #[::core::prelude::v1::test] fn a_search_puts_the_tool_that_was_meant_first() {
        let t = |n: &str, d: &str| json!({ "name": n, "description": d }); let tools = [t("list_project_domains", "Lists domains."), t("get_team", "One of the projects' teams."), t("list_projects", "Lists projects."), t("buy_domain", "Buys.")];
        let names = |q: &[&str]| matching(&tools, &q.iter().map(|w| w.to_string()).collect::<Vec<_>>()).iter().map(|t| field(t, "name")).collect::<Vec<_>>();
        assert_eq!(names(&["list", "projects"]), ["list_projects", "list_project_domains", "get_team"]); assert_eq!(names(&[]).len(), 4); assert!(names(&["nothing"]).is_empty());
    }
    #[::core::prelude::v1::test] fn an_app_that_forgot_the_session_is_greeted_again_and_the_call_runs_once() {
        let calls = Arc::new(AtomicUsize::new(0)); let app = json!({ "id": "forgetful", "name": "Forgetful", "url": forgetful(calls.clone()) });
        assert_eq!(ask(&app, "tools/call", json!({ "name": "list_projects" })).unwrap()["content"][0]["text"], "done"); assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(tools_of(&app).unwrap().len(), 1); assert_eq!(client(&app).unwrap().guide, "Open a project first.");
    }
}
