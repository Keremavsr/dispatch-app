//! Working on another computer (remote.cjs and the window's side of host.cjs). One Dispatch shares itself on the local
//! network (`Remote`), another uses it as if it were local (`Away`): plain HTTP for calls (POST /invoke, /send) and
//! Server-Sent Events for what happens there. Only Dispatch itself may call, with the link's token.
use super::{httpd, js};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::{collections::HashMap, io::{BufRead as _, BufReader, Write as _}, net::TcpStream, path::{Path, PathBuf}, sync::{Arc, Mutex, Weak, atomic::{AtomicBool, AtomicU64, Ordering}, mpsc}, time::Duration};

pub const DEFAULT_PORT: u16 = 7420;
fn s(v: &Value) -> String { js::text(v) }
/// Channels only this computer may use: remote control itself, the small windows, the tray and the phone.
fn local_only(c: &str) -> bool { ["remote:", "overlay:", "tray:", "mobile:"].iter().any(|p| c.starts_with(p)) }
fn enc(s: &str) -> String { url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>().replace('+', "%20") }
fn host_name() -> String {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| std::env::var("COMPUTERNAME").ok().or_else(|| std::process::Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())).filter(|n| !n.is_empty()).unwrap_or_else(|| "localhost".into()).trim_end_matches(".local").to_string()).clone()
}
/// The IPv4 addresses a name leads to.
fn ips(name: &str) -> Vec<String> { use std::net::ToSocketAddrs as _; (name, 0).to_socket_addrs().map(|l| l.filter(|a| a.is_ipv4()).map(|a| a.ip().to_string()).collect()).unwrap_or_default() }
/// The addresses of this computer on the network, the private ones first. The way out alone is not enough: with a VPN on,
/// that is an address the computer next to it cannot reach.
fn lan_addresses() -> Vec<String> {
    let mut out = vec![];
    if let Ok(u) = std::net::UdpSocket::bind("0.0.0.0:0") && u.connect("8.8.8.8:80").is_ok() && let Ok(a) = u.local_addr() { out.push(a.ip().to_string()); }
    if cfg!(windows) { out.extend(ips(&host_name())); }
    let mut seen = std::collections::HashSet::new(); out.retain(|a| !a.starts_with("127.") && !a.starts_with("169.254.") && a != "0.0.0.0" && seen.insert(a.clone()));
    out.sort_by_key(|a| !(a.starts_with("192.168.") || a.starts_with("10.") || a.starts_with("172."))); out
}
pub fn parse_link(text: &str) -> Result<Value> {
    let Some(m) = regex::Regex::new(r"^dispatch://([^/:?#]+):(\d+)/([A-Za-z0-9]+)(?:\?(.*))?$").unwrap().captures(js::trim(text)) else { bail!("This is not a Dispatch link. It starts with dispatch://") };
    let q: Vec<(String, String)> = url::form_urlencoded::parse(m.get(4).map_or("", |x| x.as_str()).as_bytes()).into_owned().collect();
    let mut hosts = vec![m[1].to_string()]; hosts.extend(q.iter().filter(|(k, _)| k == "alt").map(|(_, v)| v.clone()));
    Ok(json!({ "hosts": hosts, "port": m[2].parse::<u16>().unwrap_or(0), "token": &m[3], "name": q.iter().find(|(k, _)| k == "name").map_or(m[1].to_string(), |(_, v)| v.clone()) }))
}
fn ping(host: &str, port: u64, token: &str) -> Value {
    match super::net::agent(Duration::from_secs(3)).get(format!("http://{host}:{port}/ping?token={}", enc(token))).call() {
        Ok(mut r) => { let code = r.status().as_u16(); match r.body_mut().read_to_string().ok().and_then(|b| serde_json::from_str::<Value>(&b).ok()) { Some(v) if code == 200 => json!({ "ok": true, "name": v["name"] }), Some(v) => json!({ "ok": false, "error": if js::truthy(&v["error"]) { s(&v["error"]) } else { format!("HTTP {code}") } }), None => json!({ "ok": false, "error": "That address is not a Dispatch computer." }) } }
        Err(ureq::Error::Timeout(_)) => json!({ "ok": false, "error": "It did not answer." }),
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => json!({ "ok": false, "error": "Dispatch is not running there, or sharing is off." }),
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut => json!({ "ok": false, "error": "It did not answer." }),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    }
}
/// Tries every address of the target, then those its name leads to now (a router gives out new addresses); the first that
/// answers moves to the front.
fn reach_target(target: &Value) -> Value {
    let hosts: Vec<String> = target["hosts"].as_array().into_iter().flatten().map(s).collect(); let mut last = json!({ "ok": false, "error": "No address" });
    let mut answers = |host: &str, keep: bool| -> Option<Value> {
        let r = ping(host, target["port"].as_u64().unwrap_or(0), &s(&target["token"])); if r["ok"] != json!(true) { if keep { last = r; } return None }
        let mut t = target.clone(); if js::truthy(&r["name"]) { t["name"] = r["name"].clone(); } t["hosts"] = std::iter::once(host.to_string()).chain(hosts.iter().filter(|h| *h != host).cloned()).collect::<Vec<_>>().into();
        Some(json!({ "ok": true, "name": r["name"], "target": t }))
    };
    for h in &hosts { if let Some(r) = answers(h, true) { return r } }
    let name = s(&target["name"]); if name.is_empty() || name == "localhost" { return last }
    for h in [name.clone(), format!("{name}.local")].iter().flat_map(|n| ips(n)) { if !hosts.contains(&h) && !h.starts_with("127.") && let Some(r) = answers(&h, false) { return r } }
    last
}

const PAGE: &str = "Access-Control-Allow-Origin: null\r\n";
pub type Serve = dyn Fn(&str, Value, &str) -> Result<Value> + Send + Sync;
/// What is only told, with no answer: keystrokes and sizes.
pub type Hear = dyn Fn(&str, Value, &str) + Send + Sync;
struct Client { id: String, n: u64, stream: TcpStream }
impl Client {
    /// False when it is gone. One that takes nothing any more is cut off, so that it notices and comes back.
    fn tell(&mut self, line: &str) -> bool { let ok = self.stream.write_all(line.as_bytes()).and_then(|_| self.stream.flush()).is_ok(); if !ok { let _ = self.stream.shutdown(std::net::Shutdown::Both); } ok }
}
/// How often sharing is tried again while its port is taken, and how long a connection may be silent (it beats every 15 seconds).
const AGAIN: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 5000 });
const SILENT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 50 });
/// This computer, shared with others.
pub struct Remote { me: Weak<Remote>, file: PathBuf, config: Mutex<Value>, serve: Box<Serve>, hear: Box<Hear>, awake: Box<dyn Fn(bool) + Send + Sync>, clients: Mutex<Vec<Client>>, stop: Mutex<Option<Arc<AtomicBool>>>, dialogs: Mutex<HashMap<String, mpsc::Sender<Value>>>, caller: Mutex<Vec<String>>, error: Mutex<String>, trying: AtomicBool, count: AtomicU64 }
impl Remote {
    pub fn new(dir: &Path, serve: Box<Serve>, hear: Box<Hear>, awake: Box<dyn Fn(bool) + Send + Sync>) -> Arc<Self> {
        let file = dir.join("remote.json"); let config = js::read_json(&file).filter(Value::is_object).unwrap_or_else(|| json!({}));
        let r = Arc::new_cyclic(|me| Self { me: me.clone(), file, config: Mutex::new(config), serve, hear, awake, clients: Default::default(), stop: Default::default(), dialogs: Default::default(), caller: Default::default(), error: Default::default(), trying: Default::default(), count: Default::default() });
        if r.config.lock().unwrap()["share"] == json!(true) && let Err(e) = r.start_server() { eprintln!("Remote sharing could not start: {e}"); }
        r
    }
    fn save(&self) { let c = self.config.lock().unwrap().clone(); let _ = std::fs::create_dir_all(self.file.parent().unwrap_or(Path::new("."))); let _ = std::fs::write(&self.file, serde_json::to_string_pretty(&c).unwrap_or_default()); }
    fn link(&self) -> String {
        let c = self.config.lock().unwrap(); if !js::truthy(&c["token"]) { return String::new() } let hosts = lan_addresses();
        format!("dispatch://{}:{}/{}?name={}{}", hosts.first().map_or("127.0.0.1", String::as_str), c["port"].as_u64().unwrap_or(DEFAULT_PORT as u64), s(&c["token"]), enc(&host_name()), hosts.iter().skip(1).map(|h| format!("&alt={}", enc(h))).collect::<String>())
    }
    fn sharing(&self) -> bool { self.stop.lock().unwrap().is_some() }
    pub fn status(&self) -> Value {
        let share = self.sharing(); let ids: std::collections::HashSet<String> = self.clients.lock().unwrap().iter().map(|c| c.id.clone()).collect(); let c = self.config.lock().unwrap().clone();
        json!({ "share": share, "wanted": c["share"] == json!(true), "shareError": if share { String::new() } else { self.error.lock().unwrap().clone() }, "link": if share { self.link() } else { String::new() }, "clients": ids.len(), "target": if c["target"].is_object() { c["target"].clone() } else { Value::Null }, "loginItem": super::app::login_item_on(), "host": host_name() })
    }
    pub fn share(&self, on: bool) -> Result<Value> {
        if on { { let mut c = self.config.lock().unwrap(); if !js::truthy(&c["token"]) { c["token"] = js::hex(18).into(); } c["share"] = json!(true); } self.save(); self.start_server()?; }
        else { self.config.lock().unwrap()["share"] = json!(false); self.save(); self.error.lock().unwrap().clear(); self.stop(); }
        Ok(self.status())
    }
    pub fn new_link(&self) -> Value { self.config.lock().unwrap()["token"] = js::hex(18).into(); self.save(); self.drop_clients(); self.status() }
    fn drop_clients(&self) { for c in self.clients.lock().unwrap().drain(..) { let _ = c.stream.shutdown(std::net::Shutdown::Both); } }
    pub fn connect(&self, text: &str) -> Result<Value> {
        let r = reach_target(&parse_link(text)?); if r["ok"] != json!(true) { bail!("Could not reach that computer: {}", s(&r["error"])) }
        self.config.lock().unwrap()["target"] = r["target"].clone(); self.save(); Ok(r["target"].clone())
    }
    pub fn reach(&self) -> Value {
        let t = self.config.lock().unwrap()["target"].clone(); if !t.is_object() { return json!({ "ok": false, "error": "Not connected" }) }
        let r = reach_target(&t); if r["ok"] == json!(true) { self.config.lock().unwrap()["target"] = r["target"].clone(); self.save(); json!({ "ok": true, "target": r["target"] }) } else { r }
    }
    pub fn target(&self) -> Value { self.config.lock().unwrap()["target"].clone() }
    pub fn disconnect(&self) { if let Some(o) = self.config.lock().unwrap().as_object_mut() { o.shift_remove("target"); } self.save(); }
    /// Opens the port. When another program has it, that is said in Settings and it is tried again until it works.
    fn start_server(&self) -> Result<()> {
        let mut held = self.stop.lock().unwrap(); if held.is_some() { return Ok(()) }
        let stop = Arc::new(AtomicBool::new(false)); let me = self.me.clone(); let port = self.config.lock().unwrap()["port"].as_u64().unwrap_or(DEFAULT_PORT as u64);
        if let Err(e) = httpd::serve_until(&format!("0.0.0.0:{port}"), 512 << 20, Arc::new(move |req, stream| me.upgrade().map_or(httpd::Reply::None, |r| r.handle(req, stream))), stop.clone()) {
            drop(held); let why = format!("Sharing could not start: port {port} is in use or not allowed on this computer ({e}). Dispatch keeps trying."); *self.error.lock().unwrap() = why.clone(); self.try_again(); bail!("{why}")
        }
        *held = Some(stop); drop(held); self.error.lock().unwrap().clear(); (self.awake)(true); Ok(())
    }
    fn try_again(&self) {
        if self.trying.swap(true, Ordering::Relaxed) { return } let me = self.me.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(AGAIN); let Some(r) = me.upgrade() else { return };
            if r.config.lock().unwrap()["share"] != json!(true) || r.start_server().is_ok() { r.trying.store(false, Ordering::Relaxed); return }
        });
    }
    pub fn stop(&self) {
        if let Some(s) = self.stop.lock().unwrap().take() { s.store(true, Ordering::Relaxed); (self.awake)(false); }
        self.drop_clients(); for (_, d) in self.dialogs.lock().unwrap().drain() { let _ = d.send(json!({ "canceled": true, "filePaths": [] })); }
    }
    pub fn anyone(&self) -> bool { !self.clients.lock().unwrap().is_empty() }
    /// What each computer that works here is told, if anything.
    pub fn tell_each(&self, f: impl Fn(&str) -> Option<(String, Value)>) { self.clients.lock().unwrap().retain_mut(|c| f(&c.id).is_none_or(|(channel, value)| c.tell(&format!("data: {}\n\n", json!({ "channel": channel, "value": value }))))); }
    pub fn tell(&self, client: &str, channel: &str, value: &Value) { self.tell_each(|c| (c == client).then(|| (channel.into(), value.clone()))) }
    /// An event for every computer that works here.
    pub fn broadcast(&self, channel: &str, value: &Value) {
        let mut all = self.clients.lock().unwrap(); if all.is_empty() { return }
        let line = format!("data: {}\n\n", json!({ "channel": channel, "value": value })); all.retain_mut(|c| c.tell(&line));
    }
    /// The other computer that asks right now, while one of its calls runs.
    pub fn caller(&self) -> Option<String> { self.caller.lock().unwrap().last().cloned() }
    /// A picker shown on the caller's screen, over this computer's files.
    pub fn dialog(&self, client: &str, mode: &str, options: Value) -> Value {
        let id = js::uuid(); let (tx, rx) = mpsc::channel(); self.dialogs.lock().unwrap().insert(id.clone(), tx);
        self.broadcast("remote:dialog", &json!({ "client": client, "id": id, "mode": mode, "options": options })); rx.recv().unwrap_or_else(|_| json!({ "canceled": true, "filePaths": [] }))
    }
    pub fn browse(&self, client: &str, dir: &str, select: &str) { self.broadcast("remote:dialog", &json!({ "client": client, "id": js::uuid(), "mode": "browse", "options": { "defaultPath": dir, "select": select } })); }
    /// The window of a Dispatch before 0.2 was a web page: it may read an answer only when the answer says so.
    fn handle(&self, req: httpd::Request, stream: &mut TcpStream) -> httpd::Reply {
        match self.answer(req, stream) {
            httpd::Reply::Send(code, kind, body) => { httpd::write_with(stream, code, kind, PAGE, &body); httpd::Reply::None }
            r => r,
        }
    }
    fn answer(&self, req: httpd::Request, stream: &mut TcpStream) -> httpd::Reply {
        let origin = req.header("origin").to_string(); if !(origin.is_empty() || origin == "null") { return httpd::Reply::Send(403, "text/plain", vec![]) }
        if req.method == "OPTIONS" { let _ = write!(stream, "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: null\r\nAccess-Control-Allow-Headers: *\r\nAccess-Control-Allow-Methods: GET, POST\r\nConnection: close\r\n\r\n"); return httpd::Reply::None }
        let token = req.query.get("token").cloned().unwrap_or_default(); let mine = s(&self.config.lock().unwrap()["token"]);
        if mine.is_empty() || token.len() != mine.len() || token.bytes().zip(mine.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) != 0 { return httpd::json(401, &json!({ "error": "Wrong or expired link." })) }
        let client = req.query.get("client").cloned().unwrap_or_default();
        if req.path == "/ping" { return httpd::json(200, &json!({ "ok": true, "name": host_name(), "platform": if cfg!(windows) { "win32" } else { "darwin" } })) }
        if req.path == "/events" {
            let _ = stream.set_write_timeout(Some(Duration::from_secs(10))); if !httpd::events_with(stream, PAGE) { return httpd::Reply::None }
            let n = self.count.fetch_add(1, Ordering::Relaxed); let Ok(c) = stream.try_clone() else { return httpd::Reply::None }; self.clients.lock().unwrap().push(Client { id: client, n, stream: c });
            let me = self.me.clone(); std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_secs(15)); let Some(r) = me.upgrade() else { return }; let mut all = r.clients.lock().unwrap();
                let Some(i) = all.iter().position(|c| c.n == n) else { return }; if !all[i].tell(": beat\n\n") { all.remove(i); return }
            });
            return httpd::Reply::Kept
        }
        if req.method != "POST" { return httpd::json(404, &json!({ "error": "Not found" })) }
        let Ok(msg) = serde_json::from_slice::<Value>(if req.body.is_empty() { b"{}" } else { &req.body }) else { return httpd::json(400, &json!({ "error": "Bad request" })) };
        let channel = s(&msg["channel"]); let args = if msg["args"].is_array() { msg["args"].clone() } else { json!([]) };
        if req.path == "/dialog" { if let Some(d) = self.dialogs.lock().unwrap().remove(&s(&msg["id"])) { let _ = d.send(if msg["result"].is_object() { msg["result"].clone() } else { json!({ "canceled": true, "filePaths": [] }) }); } return httpd::json(200, &json!({ "ok": true })) }
        if local_only(&channel) { return httpd::json(403, &json!({ "error": format!("{channel} is not available remotely") })) }
        let call = |c: &str, a: Value| -> Result<Value> {
            match c { "remote-fs:list" => list_dir(a.get(0).and_then(Value::as_str).filter(|x| !x.is_empty())), "remote-fs:join" => Ok(js::join(&s(&a[0]), &s(&a[1])).into()), _ => { self.caller.lock().unwrap().push(client.clone()); let r = (self.serve)(c, a, &client); let mut l = self.caller.lock().unwrap(); if let Some(i) = l.iter().rposition(|x| *x == client) { l.remove(i); } r } }
        };
        match req.path.as_str() {
            "/send" => { (self.hear)(&channel, args, &client); httpd::json(200, &json!({ "ok": true })) }
            "/invoke" => match call(&channel, args) { Ok(v) => httpd::json(200, &json!({ "value": v })), Err(e) if e.to_string().starts_with("No handler") => httpd::json(404, &json!({ "error": e.to_string() })), Err(e) => httpd::json(200, &json!({ "error": e.to_string() })) },
            _ => httpd::json(404, &json!({ "error": "Not found" })),
        }
    }
}
fn list_dir(target: Option<&str>) -> Result<Value> {
    let dir = js::full(&target.map(String::from).unwrap_or_else(|| js::home().to_string_lossy().into_owned()));
    let mut entries: Vec<(String, bool)> = std::fs::read_dir(&dir)?.flatten().filter_map(|d| { let n = d.file_name().to_string_lossy().into_owned(); if n.starts_with('.') { return None } let is_dir = std::fs::metadata(d.path()).map(|m| m.is_dir()).unwrap_or(false); Some((n, is_dir)) }).collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| js::compare(&a.0, &b.0)));
    let parent = js::dirname(&dir);
    Ok(json!({ "path": dir, "parent": if parent == dir { Value::Null } else { parent.into() }, "sep": std::path::MAIN_SEPARATOR_STR, "home": js::home().to_string_lossy(), "entries": entries.iter().map(|(n, d)| json!({ "name": n, "dir": d })).collect::<Vec<_>>() }))
}

/// This window, working on another computer.
pub type Tell = dyn Fn(&str, Value) + Send + Sync;
pub type Local = dyn Fn(&str, Value) -> Result<Value> + Send + Sync;
pub struct Away { me: Weak<Away>, st: Mutex<AwaySt>, tell: Box<Tell>, local: Box<Local>, ear: AtomicU64, client: String, asked: Mutex<HashMap<String, mpsc::Sender<Value>>>, line: Mutex<Option<mpsc::Sender<(String, Value)>>> }
#[derive(Default)] struct AwaySt { tabs: bool, front: String, target: Value, state: String, error: String, versions: Value, later: String }
fn older(a: &str, b: &str) -> bool { let p = |s: &str| s.split('.').map(|x| x.parse::<f64>().unwrap_or(0.)).collect::<Vec<_>>(); let (x, y) = (p(a), p(b)); for i in 0..3 { let (u, v) = (x.get(i).copied().unwrap_or(0.), y.get(i).copied().unwrap_or(0.)); if u != v { return u < v } } false }
impl Away {
    pub fn new(tell: Box<Tell>, local: Box<Local>) -> Arc<Self> { Arc::new_cyclic(|me| Self { me: me.clone(), st: Mutex::new(AwaySt { state: "local".into(), ..Default::default() }), tell, local, ear: AtomicU64::new(0), client: js::uuid(), asked: Default::default(), line: Default::default() }) }
    pub fn on(&self) -> bool { self.st.lock().unwrap().target.is_object() }
    pub fn state(&self) -> Value { let st = self.st.lock().unwrap(); json!({ "state": st.state, "error": st.error, "versions": st.versions, "name": s(&st.target["name"]), "host": s(&st.target["hosts"][0]) }) }
    /// The other computer shows all of its projects, and this window goes between them by itself.
    pub fn tabs(&self) -> bool { self.st.lock().unwrap().tabs }
    fn set(&self, state: &str, error: &str) { { let mut st = self.st.lock().unwrap(); st.state = state.into(); st.error = error.into(); } (self.tell)("remote:state", self.state()); }
    fn there(&self, p: &str) -> Result<String> { let t = self.st.lock().unwrap().target.clone(); if !t.is_object() { bail!("Not connected") } Ok(format!("http://{}:{}{p}?token={}&client={}", s(&t["hosts"][0]), t["port"].as_u64().unwrap_or(0), enc(&s(&t["token"])), self.client)) }
    fn post(&self, p: &str, payload: &Value) -> Result<Value> { self.post_in(p, payload, 600) }
    fn post_in(&self, p: &str, payload: &Value, secs: u64) -> Result<Value> {
        let mut r = super::net::agent(Duration::from_secs(secs)).post(self.there(p)?).send(payload.to_string())?; let code = r.status().as_u16();
        let v: Value = r.body_mut().with_config().limit(256 << 20).read_to_string().ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or_else(|| json!({ "error": format!("HTTP {code}") }));
        if code != 200 || js::truthy(&v["error"]) { bail!("{}", if js::truthy(&v["error"]) { s(&v["error"]) } else { format!("HTTP {code}") }) } Ok(v)
    }
    pub fn invoke(&self, channel: &str, args: Value) -> Result<Value> { Ok(self.post("/invoke", &json!({ "channel": channel, "args": args }))?["value"].take()) }
    /// One after the other, so that typed letters arrive in their order; those that wait for the same terminal go together.
    pub fn send(&self, channel: &str, args: Value) {
        let mut line = self.line.lock().unwrap();
        let tx = line.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<(String, Value)>(); let me = self.me.clone();
            std::thread::spawn(move || { let mut next = None; while let Some((c, mut a)) = next.take().or_else(|| rx.recv().ok()) {
                if c == "input" { while let Ok((c2, a2)) = rx.try_recv() { if c2 == "input" && a2[0] == a[0] { a[1] = format!("{}{}", s(&a[1]), s(&a2[1])).into(); } else { next = Some((c2, a2)); break } } }
                let Some(m) = me.upgrade() else { return }; let _ = m.post_in("/send", &json!({ "channel": c, "args": a }), 10);
            } });
            tx
        });
        let _ = tx.send((channel.to_string(), args));
    }
    pub fn reach_out(&self, remote: &Remote) -> Value {
        self.ear.fetch_add(1, Ordering::Relaxed); self.set("connecting", "");
        let r = remote.reach(); if r["ok"] != json!(true) { self.set("failed", &s(&r["error"])); return self.state() }
        self.st.lock().unwrap().target = r["target"].clone(); let era = self.ear.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some(me) = self.me.upgrade() { std::thread::spawn(move || me.listen(era)); } self.state()
    }
    /// At the start: the computer this Dispatch worked on last, before anything is read.
    pub fn settle(&self, remote: &Remote) { if remote.target().is_object() { self.st.lock().unwrap().target = remote.target(); self.reach_out(remote); } }
    /// Opens the stream of what happens there: its status and its lines. HTTP/1.0, so that an older Dispatch does not cut it in
    /// chunks, and with a limit on silence: a computer that went to sleep or off never says goodbye.
    fn events(&self) -> Result<(u16, BufReader<TcpStream>)> {
        use std::net::ToSocketAddrs as _; let t = self.st.lock().unwrap().target.clone(); if !t.is_object() { bail!("Not connected") }
        let (host, port) = (s(&t["hosts"][0]), t["port"].as_u64().unwrap_or(0) as u16); let at = (host.as_str(), port).to_socket_addrs()?.next().ok_or_else(|| anyhow!("No address"))?;
        let mut c = TcpStream::connect_timeout(&at, Duration::from_secs(5))?; c.set_read_timeout(Some(SILENT))?;
        write!(c, "GET /events?token={}&client={} HTTP/1.0\r\nHost: {host}:{port}\r\n\r\n", enc(&s(&t["token"])), self.client)?;
        let mut r = BufReader::new(c); let mut l = String::new(); r.read_line(&mut l)?; let code = l.split(' ').nth(1).and_then(|x| x.parse().ok()).ok_or_else(|| anyhow!("Not a Dispatch computer"))?;
        loop { l.clear(); if r.read_line(&mut l)? == 0 || l.trim().is_empty() { break } } Ok((code, r))
    }
    fn listen(&self, era: u64) {
        while self.ear.load(Ordering::Relaxed) == era {
            if let Ok((code, lines)) = self.events() {
                if code != 200 { if self.ear.load(Ordering::Relaxed) == era { self.set("failed", "The other computer refused the connection. Its link may have changed."); } return }
                let front = self.st.lock().unwrap().front.clone(); let there = self.invoke("tabs:enter", json!([front])).ok(); self.st.lock().unwrap().tabs = there.is_some();
                self.set("connected", ""); if let Some(v) = there { self.st.lock().unwrap().front = s(&v["shown"]["path"]); (self.tell)("tab-shown", v["shown"].clone()); (self.tell)("tabs", v["tabs"].clone()); } if let Some(me) = self.me.upgrade() { std::thread::spawn(move || me.compare()); }
                for line in lines.lines() {
                    if self.ear.load(Ordering::Relaxed) != era { return }
                    let Ok(line) = line else { break }; let Some(data) = line.strip_prefix("data: ") else { continue }; let Ok(mut v) = serde_json::from_str::<Value>(data) else { continue };
                    let channel = s(&v["channel"]); let value = v["value"].take();
                    if channel == "remote:clipboard" { if s(&value["client"]) == self.client { (self.tell)("desk", json!({ "op": "copy", "text": s(&value["text"]) })); } continue }
                    if channel == "remote:dialog" { if s(&value["client"]) == self.client { (self.tell)(&channel, value); } continue }
                    if channel == "tabs" || channel == "tab-shown" { if self.tabs() { if channel == "tab-shown" { self.st.lock().unwrap().front = s(&value["path"]); } (self.tell)(&channel, value); } continue }
                    if !super::app::local_channel(&channel) && !super::app::SHARED.contains(&channel.as_str()) { (self.tell)(&channel, value); }
                }
            }
            if self.ear.load(Ordering::Relaxed) != era { return }
            if self.st.lock().unwrap().state == "connected" { self.set("lost", ""); }
            std::thread::sleep(Duration::from_secs(if cfg!(test) { 1 } else { 3 }));
            // It may be back under another of its addresses.
            let t = self.st.lock().unwrap().target.clone(); let r = reach_target(&t); let mut st = self.st.lock().unwrap(); if r["ok"] == json!(true) && st.target == t && self.ear.load(Ordering::Relaxed) == era { st.target = r["target"].clone(); }
        }
    }
    pub fn leave(&self) { self.ear.fetch_add(1, Ordering::Relaxed); { let mut st = self.st.lock().unwrap(); st.target = Value::Null; st.versions = Value::Null; st.tabs = false; st.front.clear(); } self.set("local", ""); }
    pub fn answer(&self, id: &str, result: Value) -> Result<Value> { if let Some(t) = self.asked.lock().unwrap().remove(id) { let _ = t.send(result); return Ok(json!(true)) } self.post("/dialog", &json!({ "id": id, "result": result }))?; Ok(json!(true)) }
    pub fn list(&self, dir: &Value) -> Result<Value> { Ok(self.post("/invoke", &json!({ "channel": "remote-fs:list", "args": if js::truthy(dir) { json!([dir]) } else { json!([]) } }))?["value"].take()) }
    // ── Two computers, two versions: the window offers to update the older one ──
    fn set_versions(&self, patch: Option<Value>) { { let mut st = self.st.lock().unwrap(); st.versions = match patch { Some(Value::Object(p)) => { let mut v = if st.versions.is_object() { st.versions.clone() } else { json!({}) }; for (k, x) in p { v[k] = x; } v } _ => Value::Null }; } let (state, error) = { let st = self.st.lock().unwrap(); (st.state.clone(), st.error.clone()) }; self.set(&state, &error); }
    fn compare(&self) {
        let r = (|| -> Result<(String, String)> { Ok((s(&(self.local)("update:status", json!([]))?["current"]), s(&self.invoke("update:status", json!([]))?["current"]))) })();
        match r { Ok((mine, theirs)) => { let pair = format!("{mine} {theirs}"); let later = self.st.lock().unwrap().later == pair; self.set_versions(Some(json!({ "mine": mine, "theirs": theirs, "later": later, "old": if older(&theirs, &mine) { "there" } else if older(&mine, &theirs) { "here" } else { "" }, "step": "", "progress": 0, "error": "" }))); } Err(_) => self.st.lock().unwrap().versions = Value::Null }
    }
    pub fn later(&self) -> Value { let v = self.st.lock().unwrap().versions.clone(); if v.is_object() { self.st.lock().unwrap().later = format!("{} {}", s(&v["mine"]), s(&v["theirs"])); self.set_versions(Some(json!({ "later": true, "error": "" }))); } json!(true) }
    /// Brings the older one up to date: it looks for the update, loads it and restarts. side: 'there' or 'here'.
    pub fn update(&self, side: &str) -> Value {
        let v = self.st.lock().unwrap().versions.clone(); if !v.is_object() || js::truthy(&v["step"]) { return json!(false) }
        let on = |c: &str| -> Result<Value> { if side == "there" { self.invoke(c, json!([])) } else { (self.local)(c, json!([])) } };
        self.st.lock().unwrap().later.clear(); self.set_versions(Some(json!({ "step": "checking", "progress": 0, "error": "", "later": false })));
        let r = (|| -> Result<()> {
            let mut st = on("update:status")?; if st["ready"] != json!(true) { let c = on("update:check")?; if c.is_object() { st = c; } }
            let mut i = 0; while st["ready"] != json!(true) {
                if js::truthy(&st["error"]) { bail!("{}", s(&st["error"])) }
                if !js::truthy(&st["available"]) && st["checking"] != json!(true) && i > 2 { bail!("No update was found for it. Install the newest version there by hand.") }
                if i > 800 { bail!("The download takes too long. Try again later.") }
                self.set_versions(Some(json!({ "step": if js::truthy(&st["available"]) { "loading" } else { "checking" }, "progress": st["progress"].as_f64().unwrap_or(0.) }))); std::thread::sleep(Duration::from_millis(1500)); st = on("update:status")?; i += 1;
            }
            self.set_versions(Some(json!({ "step": "installing" }))); if on("update:install")? != json!(true) { bail!("The update could not be started.") } Ok(())
        })();
        match r {
            Ok(()) => { let me = self.me.clone(); let wait = if std::env::var_os("DISPATCH_TEST_UPDATE").is_some() { 1500 } else { 60000 }; std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(wait)); if let Some(a) = me.upgrade() { let go = { let st = a.st.lock().unwrap(); st.state == "connected" && st.versions["step"] == "installing" }; if go { a.compare(); } } }); json!(true) }
            Err(e) => { self.set_versions(Some(json!({ "step": "", "error": e.to_string() }))); json!(false) }
        }
    }
    // ── Files: the window reads and writes on this computer, so what it shows is fetched, and what it sends is sent over ──
    fn kept(name: &str, bytes: &[u8]) -> Result<String> {
        let h = super::lsp_servers::sha1(bytes); let dir = std::env::temp_dir().join("dispatch-away").join(&h[..16]);
        let base = js::basename(&name.replace('\\', "/")); let clean = regex::Regex::new(r#"[<>:"|?*\x00-\x1f]"#).unwrap().replace_all(&base, "_").into_owned(); let file = dir.join(if clean.is_empty() { "file".into() } else { clean });
        if !file.exists() { std::fs::create_dir_all(&dir)?; std::fs::write(&file, bytes)?; } Ok(file.to_string_lossy().into_owned())
    }
    fn unpacked(name: &str, url: &Value) -> String { let u = s(url); match u.find(";base64,") { Some(i) if u.starts_with("data:") => { use base64::Engine as _; base64::engine::general_purpose::STANDARD.decode(&u[i + 8..]).ok().and_then(|b| Self::kept(name, &b).ok()).unwrap_or_default() } _ => String::new() } }
    /// kind: 'chat' a picture, sound or film an agent shows, 'sent' an attachment, 'project' a file of the project by its path in it.
    pub fn fetch(&self, kind: &str, file: &str) -> Result<Value> {
        let got = match kind {
            "sent" => { let r = self.invoke("attachments:preview", json!([file, true]))?; Self::unpacked(&if js::truthy(&r["name"]) { s(&r["name"]) } else { file.into() }, &r["image"]) }
            "chat" => { let mut g = Self::unpacked(file, &self.invoke("chat:image", json!([file]))?); if g.is_empty() { let root = s(&self.invoke("info", json!([]))?["workspace"]).replace('\\', "/").trim_end_matches('/').to_string(); let full = file.replace('\\', "/"); if !root.is_empty() && full.to_lowercase().starts_with(&format!("{}/", root.to_lowercase())) { g = Self::unpacked(file, &self.invoke("files:media", json!([&full[root.len() + 1..]]))?["url"]); } } g }
            _ => Self::unpacked(file, &self.invoke("files:media", json!([file]))?["url"]),
        };
        if got.is_empty() { bail!("{} is not available from here: it may be gone, or larger than 20 MB.", js::basename(&file.replace('\\', "/"))) } Ok(got.into())
    }
    pub fn attach(&self, files: &Value) -> Result<Value> {
        use base64::Engine as _; let mut out = vec![];
        for f in files.as_array().into_iter().flatten().map(s) { if std::fs::metadata(&f)?.len() > 20 * 1024 * 1024 { bail!("{} is larger than 20 MB. Files for another computer must be smaller.", js::basename(&f)) } out.push(json!({ "name": js::basename(&f), "data": { "__bin": base64::engine::general_purpose::STANDARD.encode(std::fs::read(&f)?), "t": "u8" } })); }
        self.invoke("attachments:save", json!([out]))
    }
    pub fn drop_files(&self, dir: &str, files: &Value) -> Result<Value> {
        use base64::Engine as _; let mut items = vec![]; let mut size = 0u64;
        fn walk(f: &Path, name: &str, items: &mut Vec<Value>, size: &mut u64) -> Result<()> {
            let m = std::fs::metadata(f)?; if m.is_dir() { items.push(json!({ "name": name, "data": null })); for e in std::fs::read_dir(f)?.flatten() { walk(&e.path(), &format!("{name}/{}", e.file_name().to_string_lossy()), items, size)?; } return Ok(()) }
            *size += m.len(); if *size > 200 * 1024 * 1024 { bail!("Drop at most 200 MB at a time on another computer.") }
            items.push(json!({ "name": name, "data": { "__bin": base64::engine::general_purpose::STANDARD.encode(std::fs::read(f)?), "t": "u8" } })); Ok(())
        }
        for f in files.as_array().into_iter().flatten().map(s) { walk(Path::new(&f), &js::basename(&f), &mut items, &mut size)?; }
        self.invoke("files:import", json!([dir, items]))
    }
    /// A file or folder of the other computer, chosen in the window's own list. Null when nothing was chosen.
    pub fn pick(&self, options: &Value) -> Value {
        let id = js::uuid(); let (tx, rx) = mpsc::channel(); self.asked.lock().unwrap().insert(id.clone(), tx);
        (self.tell)("remote:dialog", json!({ "client": self.client, "id": id, "mode": if options["save"] == json!(true) { "save" } else { "open" }, "options": { "properties": if options["folder"] == json!(true) { json!(["openDirectory"]) } else { json!(["openFile"]) }, "title": s(&options["title"]), "defaultPath": s(&options["path"]) } }));
        let r = rx.recv().unwrap_or(Value::Null); if r["canceled"] == json!(true) { return Value::Null }
        r["filePaths"][0].as_str().or(r["filePath"].as_str()).filter(|x| !x.is_empty()).map_or(Value::Null, Value::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn port() -> u16 { std::net::TcpListener::bind("0.0.0.0:0").unwrap().local_addr().unwrap().port() }
    fn until(what: &str, f: impl Fn() -> bool) { for _ in 0..150 { if f() { return } std::thread::sleep(Duration::from_millis(100)); } panic!("never: {what}") }
    fn home(name: &str, v: Value) -> PathBuf { let d = std::env::temp_dir().join(format!("dispatch-remote-{name}-{}", js::uuid())); std::fs::create_dir_all(&d).unwrap(); js::write_json(&d.join("remote.json"), &v).unwrap(); d }
    fn host(dir: &Path) -> Arc<Remote> { host_that(dir, Default::default()) }
    fn host_that(dir: &Path, told: Arc<Mutex<String>>) -> Arc<Remote> { Remote::new(dir, Box::new(|c, a, _| if c == "update:status" { Ok(json!({ "current": "0.2.9" })) } else { Ok(json!([c, a])) }), Box::new(move |c, a, _| if c == "input" { told.lock().unwrap().push_str(&s(&a[1])); }), Box::new(|_| {})) }
    type Heard = Arc<Mutex<Vec<(String, Value)>>>;
    fn window() -> (Arc<Away>, Heard) { let h: Heard = Default::default(); let h2 = h.clone(); (Away::new(Box::new(move |c, v| h2.lock().unwrap().push((c.into(), v))), Box::new(|_, _| Ok(json!({ "current": "0.2.9" })))), h) }
    fn state(a: &Away, s: &str) -> bool { a.state()["state"] == s }

    #[test] fn two_computers_work_together_and_find_each_other_again() {
        let (d, e) = (home("there", json!({ "port": port() })), home("here", json!({}))); let there = host(&d); let link = s(&there.share(true).unwrap()["link"]);
        let here = host(&e); here.connect(&link).unwrap(); let (a, heard) = window(); a.reach_out(&here); until("connected", || state(&a, "connected"));
        assert_eq!(a.invoke("files:list", json!(["ü"])).unwrap(), json!(["files:list", ["ü"]]));
        there.broadcast("status", &json!("çalışıyor")); until("the event", || heard.lock().unwrap().iter().any(|(c, v)| c == "status" && v == "çalışıyor"));
        there.stop(); until("lost", || state(&a, "lost")); drop(there);
        let again = host(&d); until("shared again at the start", || again.sharing()); until("connected again", || state(&a, "connected")); assert!(a.invoke("x", json!([])).is_ok());
        again.new_link(); until("the old link is refused", || state(&a, "failed")); a.leave(); again.stop(); let _ = (std::fs::remove_dir_all(d), std::fs::remove_dir_all(e));
    }
    #[test] fn typed_letters_arrive_in_their_order() {
        let (d, e) = (home("typed", json!({ "port": port() })), home("typist", json!({}))); let told: Arc<Mutex<String>> = Default::default(); let there = host_that(&d, told.clone()); let link = s(&there.share(true).unwrap()["link"]);
        let here = host(&e); here.connect(&link).unwrap(); let (a, _) = window(); a.reach_out(&here); let text = "git status && echo \u{e7}al\u{131}\u{15f}t\u{131}\r".repeat(4);
        for (i, l) in text.chars().enumerate() { a.send("input", json!(["boss", l.to_string()])); if i % 9 == 0 { std::thread::sleep(Duration::from_millis(15)); } }
        until("every letter", || told.lock().unwrap().chars().count() >= text.chars().count()); assert_eq!(*told.lock().unwrap(), text); a.leave(); there.stop(); let _ = (std::fs::remove_dir_all(d), std::fs::remove_dir_all(e));
    }
    #[test] fn sharing_starts_when_its_port_is_free_again() {
        let taken = std::net::TcpListener::bind("0.0.0.0:0").unwrap(); let d = home("taken", json!({ "port": taken.local_addr().unwrap().port(), "share": true, "token": "abc" })); let r = host(&d);
        let st = r.status(); assert_eq!((&st["share"], &st["wanted"]), (&json!(false), &json!(true))); assert!(s(&st["shareError"]).contains("port")); drop(taken);
        until("sharing", || r.sharing()); assert_eq!(r.status()["shareError"], ""); r.stop(); let _ = std::fs::remove_dir_all(d);
    }
    #[test] fn the_link_names_every_address_of_this_computer() {
        let d = home("link", json!({ "port": port() })); let r = host(&d); let v = parse_link(&s(&r.share(true).unwrap()["link"])).unwrap(); r.stop();
        if cfg!(windows) { for ip in ips(&host_name()).iter().filter(|a| !a.starts_with("127.") && !a.starts_with("169.254.")) { assert!(v["hosts"].as_array().unwrap().contains(&json!(ip)), "{ip} is missing: {v}"); } } let _ = std::fs::remove_dir_all(d);
    }
    #[test] fn an_address_that_changed_is_found_by_name() {
        if !cfg!(windows) || lan_addresses().is_empty() { return } let p = port(); let d = home("moved", json!({ "port": p })); let r = host(&d); r.share(true).unwrap(); let token = r.config.lock().unwrap()["token"].clone();
        let got = reach_target(&json!({ "hosts": ["127.0.0.77.invalid"], "port": p, "token": token, "name": host_name() })); r.stop(); assert_eq!(got["ok"], json!(true), "{got}"); let _ = std::fs::remove_dir_all(d);
    }
    #[test] fn the_window_of_an_older_dispatch_may_read_the_answers() {
        use std::io::Read as _; let p = port(); let d = home("old", json!({ "port": p, "share": true, "token": "abc" })); let r = host(&d); let body = r#"{"channel":"x","args":[]}"#;
        for (req, stream) in [(format!("POST /invoke?token=abc&client=1 HTTP/1.1\r\nOrigin: null\r\nContent-Length: {}\r\n\r\n{body}", body.len()), false), ("GET /events?token=abc&client=1 HTTP/1.1\r\nOrigin: null\r\n\r\n".into(), true)] {
            let mut c = TcpStream::connect(("127.0.0.1", p)).unwrap(); c.set_read_timeout(Some(Duration::from_secs(3))).unwrap(); c.write_all(req.as_bytes()).unwrap(); let mut b = vec![]; let mut one = [0]; while !b.ends_with(b"\r\n\r\n") && c.read(&mut one).unwrap() == 1 { b.push(one[0]); } let t = String::from_utf8_lossy(&b).into_owned();
            assert!(t.starts_with("HTTP/1.1 200") && t.contains("Access-Control-Allow-Origin: null\r\n"), "{stream}: {t}");
        }
        r.stop(); let _ = std::fs::remove_dir_all(d);
    }
    #[test] fn a_computer_that_went_silent_is_noticed() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); let p = l.local_addr().unwrap().port();
        std::thread::spawn(move || { let mut kept = vec![]; for c in l.incoming().flatten() { let mut c = c; let mut l = String::new(); let _ = BufReader::new(c.try_clone().unwrap()).read_line(&mut l); if l.contains("/ping") { httpd::write(&mut c, 200, "application/json", b"{\"ok\":true,\"name\":\"localhost\"}"); } else if l.contains("/events") { httpd::events_with(&mut c, ""); kept.push(c); } } });
        let e = home("silent", json!({})); let here = host(&e); here.connect(&format!("dispatch://127.0.0.1:{p}/abc")).unwrap(); let (a, heard) = window(); a.reach_out(&here);
        let was = |x: &str| heard.lock().unwrap().iter().any(|(c, v)| c == "remote:state" && v["state"] == x); until("connected", || was("connected")); until("lost", || was("lost")); a.leave(); let _ = std::fs::remove_dir_all(e);
    }
}
