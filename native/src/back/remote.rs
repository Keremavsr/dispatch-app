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
fn host_name() -> String { std::env::var("COMPUTERNAME").ok().filter(|n| !n.is_empty()).unwrap_or_else(|| "localhost".into()).trim_end_matches(".local").to_string() }
/// The addresses of this computer on the network, the private ones first.
fn lan_addresses() -> Vec<String> {
    let mut out = vec![];
    if let Ok(u) = std::net::UdpSocket::bind("0.0.0.0:0") && u.connect("8.8.8.8:80").is_ok() && let Ok(a) = u.local_addr() && !a.ip().is_loopback() { out.push(a.ip().to_string()); }
    out.sort_by_key(|a| !(a.starts_with("192.168") || a.starts_with("10.") || a.starts_with("172."))); out
}
pub fn parse_link(text: &str) -> Result<Value> {
    let Some(m) = regex::Regex::new(r"^dispatch://([^/:?#]+):(\d+)/([A-Za-z0-9]+)(?:\?(.*))?$").unwrap().captures(js::trim(text)) else { bail!("This is not a Dispatch link. It starts with dispatch://") };
    let q: Vec<(String, String)> = url::form_urlencoded::parse(m.get(4).map_or("", |x| x.as_str()).as_bytes()).into_owned().collect();
    let mut hosts = vec![m[1].to_string()]; hosts.extend(q.iter().filter(|(k, _)| k == "alt").map(|(_, v)| v.clone()));
    Ok(json!({ "hosts": hosts, "port": m[2].parse::<u16>().unwrap_or(0), "token": &m[3], "name": q.iter().find(|(k, _)| k == "name").map_or(m[1].to_string(), |(_, v)| v.clone()) }))
}
fn agent(timeout: Duration) -> ureq::Agent { ureq::Agent::config_builder().timeout_global(Some(timeout)).http_status_as_error(false).tls_config(super::net::tls()).build().new_agent() }
fn ping(host: &str, port: u64, token: &str) -> Value {
    match agent(Duration::from_secs(3)).get(format!("http://{host}:{port}/ping?token={}", enc(token))).call() {
        Ok(mut r) => { let code = r.status().as_u16(); match r.body_mut().read_to_string().ok().and_then(|b| serde_json::from_str::<Value>(&b).ok()) { Some(v) if code == 200 => json!({ "ok": true, "name": v["name"] }), Some(v) => json!({ "ok": false, "error": if js::truthy(&v["error"]) { s(&v["error"]) } else { format!("HTTP {code}") } }), None => json!({ "ok": false, "error": "That address is not a Dispatch computer." }) } }
        Err(ureq::Error::Timeout(_)) => json!({ "ok": false, "error": "It did not answer." }),
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => json!({ "ok": false, "error": "Dispatch is not running there, or sharing is off." }),
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut => json!({ "ok": false, "error": "It did not answer." }),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    }
}
/// Tries every address of the target; the first that answers moves to the front.
fn reach_target(target: &Value) -> Value {
    let mut last = json!({ "ok": false, "error": "No address" });
    for host in target["hosts"].as_array().into_iter().flatten().map(s) {
        last = ping(&host, target["port"].as_u64().unwrap_or(0), &s(&target["token"]));
        if last["ok"] == json!(true) { let mut t = target.clone(); if js::truthy(&last["name"]) { t["name"] = last["name"].clone(); } let mut hosts = vec![json!(host)]; hosts.extend(target["hosts"].as_array().into_iter().flatten().filter(|h| s(h) != host).cloned()); t["hosts"] = hosts.into(); return json!({ "ok": true, "name": last["name"], "target": t }) }
    }
    last
}

pub type Serve = dyn Fn(&str, Value, &str) -> Result<Value> + Send + Sync;
struct Client { id: String, stream: TcpStream }
/// This computer, shared with others.
pub struct Remote { me: Weak<Remote>, file: PathBuf, config: Mutex<Value>, serve: Box<Serve>, awake: Box<dyn Fn(bool) + Send + Sync>, clients: Mutex<Vec<Client>>, stop: Mutex<Option<Arc<AtomicBool>>>, dialogs: Mutex<HashMap<String, mpsc::Sender<Value>>>, caller: Mutex<Vec<String>> }
impl Remote {
    pub fn new(dir: &Path, serve: Box<Serve>, awake: Box<dyn Fn(bool) + Send + Sync>) -> Arc<Self> {
        let file = dir.join("remote.json"); let config = js::read_json(&file).filter(Value::is_object).unwrap_or_else(|| json!({}));
        let r = Arc::new_cyclic(|me| Self { me: me.clone(), file, config: Mutex::new(config), serve, awake, clients: Default::default(), stop: Default::default(), dialogs: Default::default(), caller: Default::default() });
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
        json!({ "share": share, "link": if share { self.link() } else { String::new() }, "clients": ids.len(), "target": if c["target"].is_object() { c["target"].clone() } else { Value::Null }, "loginItem": super::app::login_item_on(), "host": host_name() })
    }
    pub fn share(&self, on: bool) -> Result<Value> {
        if on { { let mut c = self.config.lock().unwrap(); if !js::truthy(&c["token"]) { c["token"] = js::hex(18).into(); } c["share"] = json!(true); } self.save(); self.start_server()?; }
        else { self.config.lock().unwrap()["share"] = json!(false); self.save(); self.stop(); }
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
    fn start_server(&self) -> Result<()> {
        if self.sharing() { return Ok(()) }
        let stop = Arc::new(AtomicBool::new(false)); let me = self.me.clone(); let port = self.config.lock().unwrap()["port"].as_u64().unwrap_or(DEFAULT_PORT as u64);
        httpd::serve_until(&format!("0.0.0.0:{port}"), 512 << 20, Arc::new(move |req, stream| me.upgrade().map_or(httpd::Reply::None, |r| r.handle(req, stream))), stop.clone())?;
        *self.stop.lock().unwrap() = Some(stop); (self.awake)(true); Ok(())
    }
    pub fn stop(&self) {
        if let Some(s) = self.stop.lock().unwrap().take() { s.store(true, Ordering::Relaxed); (self.awake)(false); }
        self.drop_clients(); for (_, d) in self.dialogs.lock().unwrap().drain() { let _ = d.send(json!({ "canceled": true, "filePaths": [] })); }
    }
    /// An event of the first tab, for every computer that works here.
    pub fn broadcast(&self, channel: &str, value: &Value) {
        let mut all = self.clients.lock().unwrap(); if all.is_empty() { return }
        let line = format!("data: {}\n\n", json!({ "channel": channel, "value": value })); all.retain_mut(|c| c.stream.write_all(line.as_bytes()).and_then(|_| c.stream.flush()).is_ok());
    }
    /// The other computer that asks right now, while one of its calls runs.
    pub fn caller(&self) -> Option<String> { self.caller.lock().unwrap().last().cloned() }
    /// A picker shown on the caller's screen, over this computer's files.
    pub fn dialog(&self, client: &str, mode: &str, options: Value) -> Value {
        let id = js::uuid(); let (tx, rx) = mpsc::channel(); self.dialogs.lock().unwrap().insert(id.clone(), tx);
        self.broadcast("remote:dialog", &json!({ "client": client, "id": id, "mode": mode, "options": options })); rx.recv().unwrap_or_else(|_| json!({ "canceled": true, "filePaths": [] }))
    }
    pub fn browse(&self, client: &str, dir: &str, select: &str) { self.broadcast("remote:dialog", &json!({ "client": client, "id": js::uuid(), "mode": "browse", "options": { "defaultPath": dir, "select": select } })); }
    fn handle(&self, req: httpd::Request, stream: &mut TcpStream) -> httpd::Reply {
        let origin = req.header("origin").to_string(); if !(origin.is_empty() || origin == "null") { return httpd::Reply::Send(403, "text/plain", vec![]) }
        if req.method == "OPTIONS" { let _ = write!(stream, "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: null\r\nAccess-Control-Allow-Headers: *\r\nAccess-Control-Allow-Methods: GET, POST\r\nConnection: close\r\n\r\n"); return httpd::Reply::None }
        let token = req.query.get("token").cloned().unwrap_or_default(); let mine = s(&self.config.lock().unwrap()["token"]);
        if mine.is_empty() || token.len() != mine.len() || token.bytes().zip(mine.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) != 0 { return httpd::json(401, &json!({ "error": "Wrong or expired link." })) }
        let client = req.query.get("client").cloned().unwrap_or_default();
        if req.path == "/ping" { return httpd::json(200, &json!({ "ok": true, "name": host_name(), "platform": "win32" })) }
        if req.path == "/events" {
            if !httpd::events(stream) { return httpd::Reply::None }
            if let Ok(c) = stream.try_clone() { self.clients.lock().unwrap().push(Client { id: client, stream: c }); }
            let mut beat = stream.try_clone().ok(); std::thread::spawn(move || while let Some(b) = beat.as_mut() { std::thread::sleep(Duration::from_secs(15)); if b.write_all(b": beat\n\n").is_err() { beat = None; } });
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
            "/send" => { if let Err(e) = call(&channel, args) { eprintln!("remote send {channel} {e}"); } httpd::json(200, &json!({ "ok": true })) }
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
    Ok(json!({ "path": dir, "parent": if parent == dir { Value::Null } else { parent.into() }, "sep": "\\", "home": js::home().to_string_lossy(), "entries": entries.iter().map(|(n, d)| json!({ "name": n, "dir": d })).collect::<Vec<_>>() }))
}

/// This window, working on another computer.
pub type Tell = dyn Fn(&str, Value) + Send + Sync;
pub type Local = dyn Fn(&str, Value) -> Result<Value> + Send + Sync;
pub struct Away { me: Weak<Away>, st: Mutex<AwaySt>, tell: Box<Tell>, local: Box<Local>, ear: AtomicU64, client: String, asked: Mutex<HashMap<String, mpsc::Sender<Value>>> }
#[derive(Default)] struct AwaySt { target: Value, state: String, error: String, versions: Value, later: String }
fn older(a: &str, b: &str) -> bool { let p = |s: &str| s.split('.').map(|x| x.parse::<f64>().unwrap_or(0.)).collect::<Vec<_>>(); let (x, y) = (p(a), p(b)); for i in 0..3 { let (u, v) = (x.get(i).copied().unwrap_or(0.), y.get(i).copied().unwrap_or(0.)); if u != v { return u < v } } false }
impl Away {
    pub fn new(tell: Box<Tell>, local: Box<Local>) -> Arc<Self> { Arc::new_cyclic(|me| Self { me: me.clone(), st: Mutex::new(AwaySt { state: "local".into(), ..Default::default() }), tell, local, ear: AtomicU64::new(0), client: js::uuid(), asked: Default::default() }) }
    pub fn on(&self) -> bool { self.st.lock().unwrap().target.is_object() }
    pub fn state(&self) -> Value { let st = self.st.lock().unwrap(); json!({ "state": st.state, "error": st.error, "versions": st.versions, "name": s(&st.target["name"]), "host": s(&st.target["hosts"][0]) }) }
    fn set(&self, state: &str, error: &str) { { let mut st = self.st.lock().unwrap(); st.state = state.into(); st.error = error.into(); } (self.tell)("remote:state", self.state()); }
    fn there(&self, p: &str) -> Result<String> { let t = self.st.lock().unwrap().target.clone(); if !t.is_object() { bail!("Not connected") } Ok(format!("http://{}:{}{p}?token={}&client={}", s(&t["hosts"][0]), t["port"].as_u64().unwrap_or(0), enc(&s(&t["token"])), self.client)) }
    fn post(&self, p: &str, payload: &Value) -> Result<Value> {
        let mut r = agent(Duration::from_secs(600)).post(self.there(p)?).send(payload.to_string())?; let code = r.status().as_u16();
        let v: Value = r.body_mut().with_config().limit(256 << 20).read_to_string().ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or_else(|| json!({ "error": format!("HTTP {code}") }));
        if code != 200 || js::truthy(&v["error"]) { bail!("{}", if js::truthy(&v["error"]) { s(&v["error"]) } else { format!("HTTP {code}") }) } Ok(v)
    }
    pub fn invoke(&self, channel: &str, args: Value) -> Result<Value> { Ok(self.post("/invoke", &json!({ "channel": channel, "args": args }))?["value"].take()) }
    pub fn send(&self, channel: &str, args: Value) { let (me, c) = (self.me.upgrade(), channel.to_string()); std::thread::spawn(move || { if let Some(m) = me { let _ = m.post("/send", &json!({ "channel": c, "args": args })); } }); }
    pub fn reach_out(&self, remote: &Remote) -> Value {
        self.ear.fetch_add(1, Ordering::Relaxed); self.set("connecting", "");
        let r = remote.reach(); if r["ok"] != json!(true) { self.set("failed", &s(&r["error"])); return self.state() }
        self.st.lock().unwrap().target = r["target"].clone(); let era = self.ear.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some(me) = self.me.upgrade() { std::thread::spawn(move || me.listen(era)); } self.state()
    }
    /// At the start: the computer this Dispatch worked on last, before anything is read.
    pub fn settle(&self, remote: &Remote) { if remote.target().is_object() { self.st.lock().unwrap().target = remote.target(); self.reach_out(remote); } }
    fn listen(&self, era: u64) {
        while self.ear.load(Ordering::Relaxed) == era {
            if let Ok(url) = self.there("/events") && let Ok(mut r) = ureq::Agent::config_builder().http_status_as_error(false).tls_config(super::net::tls()).build().new_agent().get(url).call() {
                if r.status() != 200 { if self.ear.load(Ordering::Relaxed) == era { self.set("failed", "The other computer refused the connection. Its link may have changed."); } return }
                self.set("connected", ""); if let Some(me) = self.me.upgrade() { std::thread::spawn(move || me.compare()); }
                for line in BufReader::new(r.body_mut().as_reader()).lines() {
                    if self.ear.load(Ordering::Relaxed) != era { return }
                    let Ok(line) = line else { break }; let Some(data) = line.strip_prefix("data: ") else { continue }; let Ok(mut v) = serde_json::from_str::<Value>(data) else { continue };
                    let channel = s(&v["channel"]); let value = v["value"].take();
                    if channel == "remote:clipboard" { if s(&value["client"]) == self.client { (self.tell)("desk", json!({ "op": "copy", "text": s(&value["text"]) })); } continue }
                    if channel == "remote:dialog" { if s(&value["client"]) == self.client { (self.tell)(&channel, value); } continue }
                    if !super::app::local_channel(&channel) && !super::app::SHARED.contains(&channel.as_str()) { (self.tell)(&channel, value); }
                }
            }
            if self.ear.load(Ordering::Relaxed) != era { return }
            if self.st.lock().unwrap().state == "connected" { self.set("lost", ""); }
            std::thread::sleep(Duration::from_secs(3));
        }
    }
    pub fn leave(&self) { self.ear.fetch_add(1, Ordering::Relaxed); { let mut st = self.st.lock().unwrap(); st.target = Value::Null; st.versions = Value::Null; } self.set("local", ""); }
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
