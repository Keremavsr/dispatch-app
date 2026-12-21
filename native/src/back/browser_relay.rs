//! Browser relay: one local CDP endpoint (127.0.0.1:9556) for every agent's agent-browser. With the Dispatch extension
//! connected it plays a Chrome DevTools "browser" endpoint and runs each command in the user's own browser through the
//! extension; agents see only tabs they opened there. Without it, the connection goes straight to Dispatch's own Chrome.
//! Agents connect to ws://127.0.0.1:9556/devtools/browser/<agent session>. Only one process can hold the port.
use super::js;
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Value, json};
use std::{collections::HashMap, io::{Read as _, Write as _}, net::{TcpListener, TcpStream}, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex, OnceLock, atomic::{AtomicU64, Ordering}, mpsc}, time::Duration};
use tungstenite::{Message, WebSocket, handshake::server::{Request, Response}};

pub const RELAY_PORT: u16 = 9556;
const EXTENSION_IDS: [&str; 1] = ["apfenmkglgbpjfigpmkhmbemoohlpcmh"];
const PROTOCOL: &str = "1.3";
fn s(v: &Value) -> String { js::text(v) }

type Out = mpsc::Sender<Message>;
struct Ext { id: u64, tx: Out, browser: String, ext_version: String, build: String, paused: bool, pending: HashMap<u64, mpsc::Sender<std::result::Result<Value, String>>> }
struct Tab { target: String, url: String, title: String }
struct Sess { tab: i64, child: Option<String> }
struct ClientState { tabs: Vec<(i64, Tab)>, sessions: Vec<(String, Sess)>, discover: bool, auto_attach: bool, n: u64, synced: bool }
struct Client { id: u64, tx: Out, session: String, ext: u64, st: Mutex<ClientState> }
#[derive(Default)] struct State { agents: HashMap<String, (String, String)>, exts: Vec<Ext>, clients: Vec<Arc<Client>>, listeners: Vec<Arc<dyn Fn(&Value) + Send + Sync>>, tried_reload: Vec<String> }
static ST: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
static NEXT: AtomicU64 = AtomicU64::new(1);
static STARTED: OnceLock<bool> = OnceLock::new();
static ENSURE: Mutex<Option<Arc<dyn Fn() -> Result<String> + Send + Sync>>> = Mutex::new(None);
static CHROME_PORT: Mutex<u16> = Mutex::new(9555);

fn status_of(st: &State) -> Value { match st.exts.last() { Some(e) => json!({ "mode": "extension", "browser": e.browser, "paused": e.paused, "extVersion": e.ext_version }), None => json!({ "mode": "chrome" }) } }
pub fn status() -> Value { status_of(&ST.lock().unwrap()) }
fn changed() { let (v, l) = { let st = ST.lock().unwrap(); (status_of(&st), st.listeners.clone()) }; for f in l { f(&v); } }
pub fn on_change(f: Arc<dyn Fn(&Value) + Send + Sync>) { ST.lock().unwrap().listeners.push(f); }
pub fn set_agent(session: &str, provider: &str, icon: &str) { ST.lock().unwrap().agents.insert(session.into(), (provider.into(), icon.into())); }
pub fn endpoint(session: &str) -> String { format!("ws://127.0.0.1:{RELAY_PORT}/devtools/browser/{session}") }

fn ext_call(ext: u64, op: &str, args: Value, timeout: Duration) -> Result<Value> {
    let id = NEXT.fetch_add(1, Ordering::SeqCst); let (tx, rx) = mpsc::channel();
    { let mut st = ST.lock().unwrap(); let Some(e) = st.exts.iter_mut().find(|e| e.id == ext) else { bail!("The browser extension disconnected") }; e.pending.insert(id, tx);
      let mut m = json!({ "type": "cmd", "id": id, "op": op }); if let Some(o) = args.as_object() { for (k, v) in o { m[k] = v.clone(); } }
      if e.tx.send(Message::text(m.to_string())).is_err() { e.pending.remove(&id); bail!("The browser extension disconnected") } }
    match rx.recv_timeout(timeout) { Ok(Ok(v)) => Ok(v), Ok(Err(e)) => Err(anyhow!(e)), Err(_) => { if let Some(e) = ST.lock().unwrap().exts.iter_mut().find(|e| e.id == ext) { e.pending.remove(&id); } bail!("{op} timed out") } }
}

// ── updates: the extension shipped with Dispatch is reloaded once when the browser still runs an older build ──
fn extension_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?; let base = exe.parent()?.to_path_buf();
    [base.join("resources").join("extension"), base.join("extension"), base.join("..").join("..").join("..").join("extension")].into_iter().find(|d| d.join("build.js").exists())
}
fn bundled_build() -> Option<(PathBuf, String)> { static B: OnceLock<Option<(PathBuf, String)>> = OnceLock::new(); B.get_or_init(|| { let d = extension_dir()?; let t = std::fs::read_to_string(d.join("build.js")).ok()?; let b = Regex::new(r"BUILD\s*=\s*'([^']+)'").unwrap().captures(&t)?[1].to_string(); Some((d, b)) }).clone() }
/// Whether build `a` is older than `b` ("0.1.65" < "1.0.0"), compared number by number.
fn older(a: &str, b: &str) -> bool { let n = |v: &str| v.split('.').map(|x| x.trim().parse::<u64>().unwrap_or(0)).collect::<Vec<_>>(); n(a) < n(b) }
#[test] fn builds_compare_by_number() { assert!(older("0.1.65", "1.0.0")); assert!(older("0.1.9", "0.1.10")); assert!(!older("1.0.0", "0.1.65")); assert!(!older("1.0.0", "1.0.0")); }
fn check_update(ext: u64) {
    let Some((dir, build)) = bundled_build() else { return }; let (browser, b, tx) = { let st = ST.lock().unwrap(); let Some(e) = st.exts.iter().find(|e| e.id == ext) else { return }; (e.browser.clone(), e.build.clone(), e.tx.clone()) };
    // Only an older build is outdated: one loaded from a newer download stays as it is.
    if b.is_empty() || !older(&b, &build) { return } let key = format!("{browser}|{b}");
    let first = { let mut st = ST.lock().unwrap(); if st.tried_reload.contains(&key) { false } else { st.tried_reload.push(key); true } };
    if first { std::thread::spawn(move || { let _ = ext_call(ext, "reload", json!({}), Duration::from_secs(3)); }); return }
    let _ = tx.send(Message::text(json!({ "type": "outdated", "latest": build, "folder": dir }).to_string()));
}
fn for_each_client(f: impl Fn(&Client)) { let l = ST.lock().unwrap().clients.clone(); for c in l { f(&c); } }

/// One socket: messages out come through the channel, messages in go to on_message; on_close when it ends.
fn pump(mut ws: WebSocket<TcpStream>, rx: mpsc::Receiver<Message>, on_message: impl Fn(String), ping: bool) {
    let _ = ws.get_ref().set_read_timeout(Some(Duration::from_millis(20))); let mut last_ping = std::time::Instant::now();
    loop {
        loop { match rx.try_recv() { Ok(Message::Close(_)) => { let _ = ws.close(None); let _ = ws.flush(); return } Ok(m) => { if ws.send(m).is_err() { return } } Err(mpsc::TryRecvError::Empty) => break, Err(_) => { let _ = ws.close(None); return } } }
        if ping && last_ping.elapsed() > Duration::from_secs(20) { last_ping = std::time::Instant::now(); if ws.send(Message::text("{\"type\":\"ping\"}")).is_err() { return } }
        match ws.read() {
            Ok(Message::Text(t)) => on_message(t.to_string()), Ok(Message::Binary(b)) => on_message(String::from_utf8_lossy(&b).into_owned()), Ok(Message::Close(_)) => return, Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => { let _ = ws.flush(); }
            Err(_) => return,
        }
    }
}
fn on_extension(ws: WebSocket<TcpStream>) {
    let id = NEXT.fetch_add(1, Ordering::SeqCst); let (tx, rx) = mpsc::channel(); let tx2 = tx.clone(); let joined = std::sync::atomic::AtomicBool::new(false);
    pump(ws, rx, |text| {
        let Ok(m) = serde_json::from_str::<Value>(&text) else { return }; let ty = s(&m["type"]);
        match ty.as_str() {
            "hello" => { { let mut st = ST.lock().unwrap(); let browser: String = { let b = s(&m["browser"]); if b.is_empty() { "Browser".into() } else { b.chars().take(40).collect() } }; st.exts.push(Ext { id, tx: tx2.clone(), browser, ext_version: s(&m["extVersion"]), build: s(&m["build"]), paused: js::truthy(&m["paused"]), pending: HashMap::new() }); } joined.store(true, Ordering::SeqCst); changed(); check_update(id); }
            "reply" => { let p = ST.lock().unwrap().exts.iter_mut().find(|e| e.id == id).and_then(|e| e.pending.remove(&m["id"].as_u64().unwrap_or(0))); if let Some(p) = p { let _ = p.send(if js::truthy(&m["error"]) { Err(s(&m["error"])) } else { Ok(m["result"].clone()) }); } }
            "event" => { let tab = m["tabId"].as_i64().unwrap_or(-1); let sid = m["sessionId"].as_str().map(String::from); for_each_client(|c| c.on_tab_event(tab, sid.as_deref(), &s(&m["method"]), &m["params"])); }
            "detached" => { let tab = m["tabId"].as_i64().unwrap_or(-1); for_each_client(|c| c.on_tab_detached(tab, &s(&m["reason"]))); }
            "tabRemoved" => { let tab = m["tabId"].as_i64().unwrap_or(-1); for_each_client(|c| c.on_tab_gone(tab)); }
            "tabUpdated" => { let tab = m["tabId"].as_i64().unwrap_or(-1); for_each_client(|c| c.on_tab_updated(tab, &s(&m["url"]), m.get("title").and_then(|t| t.as_str()))); }
            "user" => { let a = s(&m["action"]); if a == "pause" || a == "resume" { if let Some(e) = ST.lock().unwrap().exts.iter_mut().find(|e| e.id == id) { e.paused = a == "pause"; } changed(); } if a == "release" { let tab = m["tabId"].as_i64().unwrap_or(-1); for_each_client(|c| c.on_tab_gone(tab)); } }
            _ => {}
        }
    }, true);
    let gone = { let mut st = ST.lock().unwrap(); let i = st.exts.iter().position(|e| e.id == id); i.map(|i| st.exts.remove(i)) };
    if let Some(e) = gone { for (_, p) in e.pending { let _ = p.send(Err("The browser extension disconnected".into())); } }
    for_each_client(|c| if c.ext == id { let _ = c.tx.send(Message::Close(None)); });
    let _ = joined; changed();
}

impl Client {
    fn send(&self, v: Value) { let _ = self.tx.send(Message::text(v.to_string())); }
    fn event(&self, method: &str, params: Value, session: Option<&str>) { let mut m = json!({ "method": method, "params": params }); if let Some(x) = session { m["sessionId"] = x.into(); } self.send(m); }
    fn target_info(st: &ClientState, tab: i64) -> Value {
        let t = &st.tabs.iter().find(|x| x.0 == tab).unwrap().1;
        json!({ "targetId": t.target, "type": "page", "title": t.title, "url": if t.url.is_empty() { "about:blank".into() } else { t.url.clone() }, "attached": st.sessions.iter().any(|(_, x)| x.tab == tab && x.child.is_none()), "canAccessOpener": false, "browserContextId": "default" })
    }
    fn tab_of(st: &ClientState, target: &str) -> Option<i64> { st.tabs.iter().find(|x| x.1.target == target).map(|x| x.0) }
    fn attach(&self, st: &mut ClientState, tab: i64, waiting: bool) -> String { st.n += 1; let sid = format!("dispatch-{tab}-{}", st.n); st.sessions.push((sid.clone(), Sess { tab, child: None })); self.event("Target.attachedToTarget", json!({ "sessionId": sid, "targetInfo": Self::target_info(st, tab), "waitingForDebugger": waiting }), None); sid }
    fn handle(self: Arc<Self>, msg: Value) {
        let id = msg["id"].clone(); let method = s(&msg["method"]); let params = if msg["params"].is_object() { msg["params"].clone() } else { json!({}) }; let sid = msg["sessionId"].as_str().map(String::from);
        let r = match &sid { Some(x) => self.on_session(x, &method, &params), None => self.on_browser(&method, &params) };
        let mut out = match r { Ok(v) => json!({ "id": id, "result": if v.is_null() { json!({}) } else { v } }), Err(e) => json!({ "id": id, "error": { "code": -32000, "message": e.to_string() } }) };
        if let Some(x) = sid { out["sessionId"] = x.into(); } self.send(out);
    }
    /// Adopts this agent's tabs the extension already holds (after an agent-browser restart the pinned tab is still there).
    fn sync(&self) {
        if std::mem::replace(&mut self.st.lock().unwrap().synced, true) { return }
        let r = ext_call(self.ext, "listTabs", json!({}), Duration::from_secs(60)).unwrap_or(json!({ "tabs": [] }));
        for t in r["tabs"].as_array().into_iter().flatten() {
            let tab = t["tabId"].as_i64().unwrap_or(-1); if t["agent"] != self.session.as_str() || self.st.lock().unwrap().tabs.iter().any(|x| x.0 == tab) { continue }
            if !js::truthy(&t["attached"]) { let _ = ext_call(self.ext, "attach", json!({ "tabId": tab }), Duration::from_secs(60)); }
            self.st.lock().unwrap().tabs.push((tab, Tab { target: format!("tab-{tab}"), url: s(&t["url"]), title: s(&t["title"]) }));
        }
    }
    fn on_browser(&self, method: &str, p: &Value) -> Result<Value> {
        let (provider, icon) = ST.lock().unwrap().agents.get(&self.session).cloned().unwrap_or_default(); let call = |op: &str, a: Value| ext_call(self.ext, op, a, Duration::from_secs(60));
        Ok(match method {
            "Browser.getVersion" => { let (b, v) = ST.lock().unwrap().exts.iter().find(|e| e.id == self.ext).map(|e| (e.browser.clone(), e.ext_version.clone())).unwrap_or_default(); json!({ "protocolVersion": PROTOCOL, "product": format!("{}/{}", b.replace('/', " "), if v.is_empty() { "0".into() } else { v }), "revision": "", "userAgent": "", "jsVersion": "" }) }
            "Runtime.runIfWaitingForDebugger" => json!({}),
            "Target.setDiscoverTargets" => { self.sync(); let st = &mut *self.st.lock().unwrap(); st.discover = js::truthy(&p["discover"]); if st.discover { let ids: Vec<i64> = st.tabs.iter().map(|x| x.0).collect(); for t in ids { self.event("Target.targetCreated", json!({ "targetInfo": Self::target_info(st, t) }), None); } } json!({}) }
            "Target.setAutoAttach" => { self.sync(); let st = &mut *self.st.lock().unwrap(); st.auto_attach = js::truthy(&p["autoAttach"]); if st.auto_attach { let ids: Vec<i64> = st.tabs.iter().map(|x| x.0).collect(); for t in ids { if !st.sessions.iter().any(|(_, x)| x.tab == t && x.child.is_none()) { self.attach(st, t, false); } } } json!({}) }
            "Target.getTargets" => { self.sync(); let st = self.st.lock().unwrap(); json!({ "targetInfos": st.tabs.iter().map(|x| Self::target_info(&st, x.0)).collect::<Vec<_>>() }) }
            "Target.getTargetInfo" => { let st = self.st.lock().unwrap(); match p["targetId"].as_str().and_then(|t| Self::tab_of(&st, t)) { Some(t) => json!({ "targetInfo": Self::target_info(&st, t) }), None => json!({ "targetInfo": { "targetId": "browser", "type": "browser", "title": "", "url": "", "attached": true, "canAccessOpener": false } }) } }
            "Target.getBrowserContexts" => json!({ "browserContextIds": [] }), "Target.createBrowserContext" => json!({ "browserContextId": "default" }), "Target.disposeBrowserContext" => json!({}),
            "Target.createTarget" => {
                let r = call("createTab", json!({ "url": if js::truthy(&p["url"]) { s(&p["url"]) } else { "about:blank".into() }, "agent": self.session, "provider": provider, "icon": icon }))?;
                let tab = r["tabId"].as_i64().unwrap_or(-1); let target = format!("tab-{tab}"); let st = &mut *self.st.lock().unwrap(); st.tabs.push((tab, Tab { target: target.clone(), url: s(&r["url"]), title: s(&r["title"]) }));
                if st.discover { self.event("Target.targetCreated", json!({ "targetInfo": Self::target_info(st, tab) }), None); } if st.auto_attach { self.attach(st, tab, false); } json!({ "targetId": target })
            }
            "Target.attachToTarget" => { let st = &mut *self.st.lock().unwrap(); let Some(t) = Self::tab_of(st, &s(&p["targetId"])) else { bail!("No target with given id found") }; json!({ "sessionId": self.attach(st, t, false) }) }
            "Target.detachFromTarget" => { let st = &mut *self.st.lock().unwrap(); let sid = s(&p["sessionId"]); let Some(i) = st.sessions.iter().position(|x| x.0 == sid) else { return Ok(json!({})) }; let (_, x) = st.sessions.remove(i); let target = st.tabs.iter().find(|t| t.0 == x.tab).map(|t| t.1.target.clone()); self.event("Target.detachedFromTarget", json!({ "sessionId": sid, "targetId": target }), None); json!({}) }
            "Target.closeTarget" => { let tab = Self::tab_of(&self.st.lock().unwrap(), &s(&p["targetId"])); let Some(t) = tab else { return Ok(json!({ "success": false })) }; let _ = call("closeTab", json!({ "tabId": t })); self.on_tab_gone(t); json!({ "success": true }) }
            "Target.activateTarget" => { let tab = Self::tab_of(&self.st.lock().unwrap(), &s(&p["targetId"])); if let Some(t) = tab { call("activateTab", json!({ "tabId": t }))?; } json!({}) }
            "Browser.setDownloadBehavior" | "Browser.grantPermissions" | "Browser.resetPermissions" | "Target.setRemoteLocations" | "Browser.setWindowBounds" | "Browser.close" => json!({}),
            "Browser.getWindowForTarget" => json!({ "windowId": 1, "bounds": { "left": 0, "top": 0, "width": 1280, "height": 860, "windowState": "normal" } }),
            _ => bail!("{method} is not available in the user's browser"),
        })
    }
    fn on_session(&self, sid: &str, method: &str, params: &Value) -> Result<Value> {
        let (tab, child) = { let st = self.st.lock().unwrap(); let Some((_, x)) = st.sessions.iter().find(|x| x.0 == sid) else { bail!("Session with given id not found: {sid}") }; (x.tab, x.child.clone()) };
        if child.is_none() { match method {
            "Page.close" => { let _ = ext_call(self.ext, "closeTab", json!({ "tabId": tab }), Duration::from_secs(60)); self.on_tab_gone(tab); return Ok(json!({})) }
            "Browser.setDownloadBehavior" | "Browser.grantPermissions" | "Browser.resetPermissions" | "Browser.setContentsSize" | "Browser.close" => return Ok(json!({})),
            "Browser.getWindowForTarget" | "Browser.getVersion" | "Target.createTarget" | "Target.attachToTarget" | "Target.closeTarget" | "Target.activateTarget" | "Target.getTargets" => return self.on_browser(method, params),
            "Target.getTargetInfo" => { let st = self.st.lock().unwrap(); return Ok(json!({ "targetInfo": Self::target_info(&st, tab) })) }
            "Network.clearBrowserCookies" | "Network.clearBrowserCache" | "Storage.clearCookies" | "Storage.clearDataForOrigin" => bail!("{method} is blocked in the user's browser: it would sign the user out of their sites"),
            "Network.getAllCookies" => return ext_call(self.ext, "cdp", json!({ "tabId": tab, "method": "Network.getCookies", "params": {} }), Duration::from_secs(60)),
            _ => {}
        } }
        let mut a = json!({ "tabId": tab, "method": method, "params": params }); if let Some(c) = child { a["sessionId"] = c.into(); } ext_call(self.ext, "cdp", a, Duration::from_secs(60))
    }
    fn on_tab_event(&self, tab: i64, child: Option<&str>, method: &str, params: &Value) {
        let st = &mut *self.st.lock().unwrap(); if !st.tabs.iter().any(|x| x.0 == tab) { return }
        if method == "Target.attachedToTarget" { if let Some(x) = params["sessionId"].as_str() { st.sessions.push((x.into(), Sess { tab, child: Some(x.into()) })); } }
        if method == "Target.detachedFromTarget" { if let Some(x) = params["sessionId"].as_str() { st.sessions.retain(|s| s.0 != x); } }
        if let Some(c) = child { if st.sessions.iter().any(|x| x.0 == c) { self.event(method, params.clone(), Some(c)); } return }
        for (sid, x) in &st.sessions { if x.tab == tab && x.child.is_none() { self.event(method, params.clone(), Some(sid)); } }
    }
    fn on_tab_updated(&self, tab: i64, url: &str, title: Option<&str>) {
        let st = &mut *self.st.lock().unwrap(); let Some((_, t)) = st.tabs.iter_mut().find(|x| x.0 == tab) else { return }; if !url.is_empty() { t.url = url.into(); } if let Some(x) = title { t.title = x.into(); }
        if st.discover { self.event("Target.targetInfoChanged", json!({ "targetInfo": Self::target_info(st, tab) }), None); }
    }
    fn detach_all(&self, st: &mut ClientState, tab: i64, target: &str) { let gone: Vec<(String, bool)> = st.sessions.iter().filter(|x| x.1.tab == tab).map(|x| (x.0.clone(), x.1.child.is_none())).collect(); st.sessions.retain(|x| x.1.tab != tab); for (sid, top) in gone { if top { self.event("Target.detachedFromTarget", json!({ "sessionId": sid, "targetId": target }), None); } } }
    fn on_tab_detached(&self, tab: i64, reason: &str) { { let st = &mut *self.st.lock().unwrap(); let Some(t) = st.tabs.iter().find(|x| x.0 == tab).map(|x| x.1.target.clone()) else { return }; self.detach_all(st, tab, &t); } if reason == "canceled_by_user" { self.on_tab_gone(tab); } }
    fn on_tab_gone(&self, tab: i64) {
        let st = &mut *self.st.lock().unwrap(); let Some(t) = st.tabs.iter().find(|x| x.0 == tab).map(|x| x.1.target.clone()) else { return }; self.detach_all(st, tab, &t);
        st.tabs.retain(|x| x.0 != tab); if st.discover { self.event("Target.targetDestroyed", json!({ "targetId": t }), None); }
    }
}

// ── pass-through to Dispatch's own Chrome ──
fn chrome_version() -> Result<Value> { let port = *CHROME_PORT.lock().unwrap(); let a = super::net::get(&format!("http://127.0.0.1:{port}/json/version"), &[], Duration::from_millis(1500)).map_err(|_| anyhow!("Dispatch Chrome did not answer"))?; Ok(a.json()?) }
fn pipe_to_chrome(ws: WebSocket<TcpStream>) {
    let r = (|| -> Result<WebSocket<TcpStream>> {
        let v = match chrome_version() { Ok(v) => v, Err(_) => { let f = ENSURE.lock().unwrap().clone(); match f { Some(f) => { f()?; chrome_version()? } None => bail!("Dispatch Chrome is not running") } } };
        let url = s(&v["webSocketDebuggerUrl"]); let u = url::Url::parse(&url)?; let addr = format!("{}:{}", u.host_str().unwrap_or("127.0.0.1"), u.port().unwrap_or(80));
        let stream = TcpStream::connect(addr)?; let mut cfg = tungstenite::protocol::WebSocketConfig::default(); cfg.max_message_size = Some(256 << 20); cfg.max_frame_size = Some(256 << 20);
        let (up, _) = tungstenite::client::client_with_config(url.as_str(), stream, Some(cfg)).map_err(|e| anyhow!("{e}"))?; Ok(up)
    })();
    let mut ws = ws; let mut up = match r { Ok(u) => u, Err(e) => { let msg: String = e.to_string().chars().take(120).collect(); let _ = ws.close(Some(tungstenite::protocol::CloseFrame { code: tungstenite::protocol::frame::coding::CloseCode::Error, reason: msg.into() })); let _ = ws.flush(); return } };
    let _ = ws.get_ref().set_read_timeout(Some(Duration::from_millis(10))); let _ = up.get_ref().set_read_timeout(Some(Duration::from_millis(10)));
    let idle = |e: &tungstenite::Error| matches!(e, tungstenite::Error::Io(x) if matches!(x.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut));
    loop {
        match ws.read() { Ok(m @ (Message::Text(_) | Message::Binary(_))) => { if up.send(m).is_err() { break } } Ok(Message::Close(_)) => break, Ok(_) => {} Err(e) if idle(&e) => { let _ = up.flush(); } Err(_) => break }
        match up.read() { Ok(m @ (Message::Text(_) | Message::Binary(_))) => { if ws.send(m).is_err() { break } } Ok(Message::Close(_)) => break, Ok(_) => {} Err(e) if idle(&e) => { let _ = ws.flush(); } Err(_) => break }
    }
    let _ = ws.close(None); let _ = up.close(None); let _ = ws.flush(); let _ = up.flush();
}

fn http_reply(mut s: TcpStream, code: u16, v: &Value) { let b = v.to_string(); let _ = write!(s, "HTTP/1.1 {code} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", if code == 200 { "OK" } else if code == 403 { "Forbidden" } else { "Not Found" }, b.len()); }
fn serve(stream: TcpStream) {
    let mut head = vec![0u8; 8192]; let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let n = loop { match stream.peek(&mut head) { Ok(n) if n == 0 => return, Ok(n) => { if head[..n].windows(4).any(|w| w == b"\r\n\r\n") || n == head.len() { break n } std::thread::sleep(Duration::from_millis(5)); } Err(_) => return } };
    let text = String::from_utf8_lossy(&head[..n]).into_owned(); let mut lines = text.split("\r\n"); let first = lines.next().unwrap_or(""); let mut parts = first.split(' '); let method = parts.next().unwrap_or("").to_string(); let target = parts.next().unwrap_or("/").to_string();
    let headers: HashMap<String, String> = lines.take_while(|l| !l.is_empty()).filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))).collect();
    let path = target.split('?').next().unwrap_or("/").to_string(); let origin = headers.get("origin").cloned().unwrap_or_default();
    if headers.get("upgrade").is_some_and(|u| u.eq_ignore_ascii_case("websocket")) {
        let _ = stream.set_read_timeout(None); let mut cfg = tungstenite::protocol::WebSocketConfig::default(); cfg.max_message_size = Some(256 << 20); cfg.max_frame_size = Some(256 << 20);
        if path == "/extension" {
            let id = Regex::new(r"^chrome-extension://([a-p]{32})$").unwrap().captures(&origin).map(|c| c[1].to_string());
            if !id.is_some_and(|i| EXTENSION_IDS.contains(&i.as_str())) { return }
            if let Ok(ws) = tungstenite::accept_hdr_with_config(stream, |_: &Request, r: Response| Ok(r), Some(cfg)) { on_extension(ws); } return
        }
        let m = Regex::new(r"^/devtools/browser/([\p{L}\p{N}_-]{1,80})$").unwrap(); let decoded = percent(&path); let Some(sess) = m.captures(&decoded).map(|c| c[1].to_string()) else { return };
        if !origin.is_empty() { return }
        let Ok(ws) = tungstenite::accept_hdr_with_config(stream, |_: &Request, r: Response| Ok(r), Some(cfg)) else { return };
        let ext = ST.lock().unwrap().exts.last().map(|e| e.id);
        let Some(ext) = ext else { pipe_to_chrome(ws); return };
        let (tx, rx) = mpsc::channel(); let c = Arc::new(Client { id: NEXT.fetch_add(1, Ordering::SeqCst), tx, session: sess, ext, st: Mutex::new(ClientState { tabs: vec![], sessions: vec![], discover: false, auto_attach: false, n: 0, synced: false }) });
        ST.lock().unwrap().clients.push(c.clone()); let c2 = c.clone();
        pump(ws, rx, move |t| { if let Ok(msg) = serde_json::from_str::<Value>(&t) { let c = c2.clone(); std::thread::spawn(move || c.handle(msg)); } }, false);
        ST.lock().unwrap().clients.retain(|x| x.id != c.id); return
    }
    let mut s = stream; let len: usize = headers.get("content-length").and_then(|x| x.parse().ok()).unwrap_or(0); let end = text.find("\r\n\r\n").map(|i| i + 4).unwrap_or(n); let mut skip = vec![0u8; end]; let _ = s.read_exact(&mut skip); let mut body = vec![0u8; len.min(1 << 20)]; let _ = s.read_exact(&mut body);
    if !origin.is_empty() { return http_reply(s, 403, &json!({ "error": "forbidden" })) }
    if path == "/json/version" { let b = ST.lock().unwrap().exts.last().map(|e| format!("{} (Dispatch)", e.browser)).unwrap_or_else(|| "Dispatch Chrome".into()); return http_reply(s, 200, &json!({ "Browser": b, "Protocol-Version": PROTOCOL, "User-Agent": "", "V8-Version": "", "WebKit-Version": "", "webSocketDebuggerUrl": format!("ws://127.0.0.1:{RELAY_PORT}/devtools/browser/dispatch") })) }
    if path == "/json" || path == "/json/list" { return http_reply(s, 200, &json!([])) }
    if path == "/extension/reload" && method == "POST" {
        let exts: Vec<(u64, String)> = ST.lock().unwrap().exts.iter().map(|e| (e.id, e.browser.clone())).collect();
        let done: Vec<Value> = std::thread::scope(|sc| { let hs: Vec<_> = exts.iter().map(|(id, b)| sc.spawn(move || match ext_call(*id, "reload", json!({}), Duration::from_secs(3)) { Ok(r) => { let mut o = json!({ "browser": b }); if let Some(x) = r.as_object() { for (k, v) in x { o[k] = v.clone(); } } o } Err(e) => json!({ "browser": b, "error": e.to_string() }) })).collect(); hs.into_iter().map(|h| h.join().unwrap_or(Value::Null)).collect() });
        return http_reply(s, 200, &json!({ "reloaded": done }))
    }
    http_reply(s, 404, &json!({ "error": "not found" }))
}
fn percent(v: &str) -> String { let b = v.as_bytes(); let mut o = vec![]; let mut i = 0; while i < b.len() { if b[i] == b'%' && i + 2 < b.len() + 1 && i + 2 <= b.len() - 1 { if let Ok(x) = u8::from_str_radix(&v[i + 1..i + 3], 16) { o.push(x); i += 3; continue } } o.push(b[i]); i += 1; } String::from_utf8_lossy(&o).into_owned() }

/// Starts the relay once; false when another Dispatch holds the port (its relay serves everyone).
pub fn start(ensure_chrome: Option<Arc<dyn Fn() -> Result<String> + Send + Sync>>, chrome_port: u16) -> bool {
    if let Some(f) = ensure_chrome { *ENSURE.lock().unwrap() = Some(f); } *CHROME_PORT.lock().unwrap() = chrome_port;
    *STARTED.get_or_init(|| match TcpListener::bind(("127.0.0.1", RELAY_PORT)) { Ok(l) => { std::thread::spawn(move || for c in l.incoming().flatten() { std::thread::spawn(move || serve(c)); }); true } Err(_) => false })
}
#[allow(dead_code)] fn _p(_: &Path) {}
