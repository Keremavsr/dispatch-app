//! MCP connectors: one-click remote MCP servers (OAuth in the browser), shared with every agent. Agents never see a token:
//! each connection is served on a loopback proxy that adds the token and renews it, so a long-running agent keeps working.
use super::{httpd, js, net, seal::Seal};
use anyhow::{Result, anyhow, bail};
use base64::{Engine as _, engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD as B64URL}};
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{collections::{HashMap, HashSet}, fs, io::{Read as _, Write as _}, net::TcpStream, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex, Weak, mpsc}, time::{Duration, Instant}};

static CATALOG_JSON: &str = include_str!("connectors_catalog.json");
pub static CATALOG: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(CATALOG_JSON).unwrap_or(json!({ "groups": [], "items": [] })));
fn items() -> &'static Vec<Value> { CATALOG["items"].as_array().unwrap() }
fn s(v: &Value) -> String { js::text(v) }
pub fn slug(t: &str) -> String { let l = t.to_lowercase(); let x = Regex::new(r"[^a-z0-9]+").unwrap().replace_all(&l, "_"); let x = x.trim_matches('_'); let x: String = x.chars().take(40).collect(); if x.is_empty() { "mcp".into() } else { x } }
const T: Duration = Duration::from_secs(15);
fn init() -> Value { json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "Dispatch", "version": "1" } } }) }
fn get_json(url: &str) -> Option<Value> { net::get(url, &[("accept", "application/json")], T).ok().filter(|a| a.ok()).and_then(|a| a.json().ok()) }
fn hdr<'a>(h: &'a [(String, String)], k: &str) -> &'a str { h.iter().find(|x| x.0.eq_ignore_ascii_case(k)).map(|x| x.1.as_str()).unwrap_or("") }
fn host_of(u: &str) -> String { url::Url::parse(u).ok().and_then(|x| x.host_str().map(|h| match x.port() { Some(p) => format!("{h}:{p}"), None => h.into() })).unwrap_or_default() }
fn post_json(url: &str, headers: &[(&str, &str)], body: &Value, limit: Duration) -> Result<(net::Answer, Vec<(String, String)>)> {
    let mut h: Vec<(String, String)> = vec![("content-type".into(), "application/json".into())]; h.extend(headers.iter().map(|(a, b)| (a.to_string(), b.to_string()))); net::send("POST", url, &h, Some(body.to_string().as_bytes()), limit)
}
fn post_form(url: &str, form: &[(&str, String)], limit: Duration) -> Result<(u16, Value)> {
    let body = form.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&");
    let (a, _) = net::send("POST", url, &[("content-type".into(), "application/x-www-form-urlencoded".into()), ("accept".into(), "application/json".into())], Some(body.as_bytes()), limit)?;
    Ok((a.status, serde_json::from_slice(&a.body).unwrap_or(json!({}))))
}
fn enc(v: &str) -> String { url::form_urlencoded::byte_serialize(v.as_bytes()).collect() }
/// A JSON-RPC reply from a plain JSON or an event-stream answer.
pub fn read_rpc(a: &net::Answer, id: i64) -> Option<Value> {
    let text = String::from_utf8_lossy(&a.body);
    if !a.kind.contains("event-stream") { return serde_json::from_str(&text).ok() }
    for line in text.split('\n') { let line = line.trim_end_matches('\r'); if let Some(d) = line.strip_prefix("data:") { if let Ok(m) = serde_json::from_str::<Value>(d) { if m["id"] == id { return Some(m) } } } }
    None
}
/// Where to sign in: the protected resource metadata (MCP 2025-06) or, for older servers, the server's own origin.
pub fn discover(url: &str, want_auth: bool) -> Result<Value> {
    let (r, h) = post_json(url, &[("accept", "application/json, text/event-stream")], &init(), T).map_err(|e| anyhow!("Could not reach {}: {e}", host_of(url)))?;
    let ok = (200..300).contains(&r.status);
    if r.status != 401 && r.status != 403 && !(want_auth && ok) { if ok { return Ok(json!({ "auth": "none" })) } bail!("{} answered {}. Check the address.", host_of(url), r.status) }
    let www = hdr(&h, "www-authenticate").to_string(); let u = url::Url::parse(url)?; let origin = u.origin().ascii_serialization(); let pathname = u.path().to_string();
    let prm = Regex::new(r#"resource_metadata="([^"]+)""#).unwrap().captures(&www).and_then(|m| get_json(&m[1]))
        .or_else(|| get_json(&format!("{origin}/.well-known/oauth-protected-resource{}", if pathname == "/" { "" } else { &pathname }))).or_else(|| get_json(&format!("{origin}/.well-known/oauth-protected-resource")));
    let issuer = prm.as_ref().and_then(|p| p["authorization_servers"][0].as_str().map(String::from)).unwrap_or_else(|| origin.clone());
    let a = url::Url::parse(&issuer)?; let ao = a.origin().ascii_serialization(); let p = a.path().trim_end_matches('/').to_string();
    let meta = get_json(&format!("{ao}/.well-known/oauth-authorization-server{p}")).or_else(|| get_json(&format!("{ao}/.well-known/openid-configuration{p}")))
        .or_else(|| if p.is_empty() { None } else { get_json(&format!("{ao}{p}/.well-known/openid-configuration")) }).or_else(|| if p.is_empty() { None } else { get_json(&format!("{ao}/.well-known/oauth-authorization-server")) });
    let host = host_of(url);
    let Some(meta) = meta.filter(|m| js::truthy(&m["authorization_endpoint"]) && js::truthy(&m["token_endpoint"])) else { bail!("{host} needs a sign-in Dispatch cannot start (no OAuth metadata). Use a token instead.") };
    if !js::truthy(&meta["registration_endpoint"]) { bail!("{host} only signs in apps it approved in advance, so Dispatch cannot connect to it by itself.") }
    let mut scope = Regex::new(r#"scope="([^"]+)""#).unwrap().captures(&www).map(|m| m[1].to_string()).unwrap_or_else(|| prm.as_ref().and_then(|p| p["scopes_supported"].as_array()).map(|l| l.iter().map(s).collect::<Vec<_>>().join(" ")).unwrap_or_default());
    if meta["scopes_supported"].as_array().is_some_and(|l| l.iter().any(|x| x == "offline_access")) && !scope.split(' ').any(|x| x == "offline_access") { scope = js::trim(&format!("{scope} offline_access")).to_string(); }
    let resource = prm.as_ref().map(|p| s(&p["resource"])).filter(|r| !r.is_empty()).unwrap_or_else(|| url.into());
    Ok(json!({ "auth": "oauth", "meta": meta, "scope": scope, "resource": resource }))
}
fn escape_html(v: &str) -> String { v.chars().map(|c| match c { '&' => "&amp;".into(), '<' => "&lt;".into(), '>' => "&gt;".into(), '"' => "&quot;".into(), '\'' => "&#39;".into(), c => c.to_string() }).collect() }
fn landing(ok: bool, text: &str) -> String { format!("<!doctype html><meta charset=\"utf-8\"><title>Dispatch</title><style>body{{font:15px/1.5 system-ui,sans-serif;background:#111;color:#eee;display:grid;place-items:center;height:100vh;margin:0}}@media(prefers-color-scheme:light){{body{{background:#f6f6f4;color:#111}}}}main{{max-width:420px;padding:24px}}h1{{font-size:20px;margin:0 0 8px}}p{{margin:0;opacity:.75}}</style><main><h1>{}</h1><p>{text}</p></main>", if ok { "Connected to Dispatch" } else { "Sign-in did not finish" }) }
const OVER: [&str; 3] = ["invalid_grant", "invalid_client", "unauthorized_client"];
struct Fail { msg: String, over: bool }
impl From<anyhow::Error> for Fail { fn from(e: anyhow::Error) -> Self { Fail { msg: e.to_string(), over: false } } }

pub struct Hub { file: PathBuf, vault: Arc<Seal>, open: Box<dyn Fn(&str) + Send + Sync>, listeners: Mutex<Vec<(u64, Box<dyn Fn() + Send + Sync>)>>, pending: Mutex<HashMap<String, mpsc::Sender<()>>>, refreshing: Mutex<HashMap<String, Arc<Mutex<()>>>>, tried: Mutex<HashMap<String, i64>>, token: String, url: Mutex<String>, io: Mutex<()> }
static HUBS: LazyLock<Mutex<HashMap<String, Arc<Hub>>>> = LazyLock::new(Default::default);
static LISTENER_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// One hub for the whole app: two tabs renewing the same one-time refresh token at once dropped the sign-in.
pub fn shared(file: &Path, vault: Arc<Seal>, open: Box<dyn Fn(&str) + Send + Sync>, notify: Box<dyn Fn() + Send + Sync>) -> (Arc<Hub>, u64) {
    let key = js::full(&file.to_string_lossy()).to_lowercase(); let mut m = HUBS.lock().unwrap();
    let h = m.entry(key).or_insert_with(|| Hub::create(file, vault, open)).clone(); let id = LISTENER_ID.fetch_add(1, std::sync::atomic::Ordering::SeqCst); h.listeners.lock().unwrap().push((id, notify)); (h, id)
}
/// After sleep: tokens may have run out meanwhile.
pub fn wake() { let l: Vec<Arc<Hub>> = HUBS.lock().unwrap().values().cloned().collect(); for h in l { std::thread::spawn(move || h.keep_alive()); } }

impl Hub {
    fn create(file: &Path, vault: Arc<Seal>, open: Box<dyn Fn(&str) + Send + Sync>) -> Arc<Hub> {
        let h = Arc::new(Hub { file: file.into(), vault, open, listeners: Default::default(), pending: Default::default(), refreshing: Default::default(), tried: Default::default(), token: js::hex(16), url: Default::default(), io: Mutex::new(()) });
        let w: Weak<Hub> = Arc::downgrade(&h);
        let handler: Arc<httpd::Handler> = Arc::new(move |req, stream| match w.upgrade() { Some(h) => h.serve(req, stream), None => httpd::Reply::Send(404, "text/plain", vec![]) });
        if let Ok(port) = httpd::serve("127.0.0.1:0", 64 << 20, handler) { *h.url.lock().unwrap() = format!("http://127.0.0.1:{port}/{}", h.token); }
        let w = Arc::downgrade(&h);
        std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(15)); loop { match w.upgrade() { Some(h) => h.keep_alive(), None => return } std::thread::sleep(Duration::from_secs(300)); } });
        h
    }
    pub fn close(&self, listener: u64) { self.listeners.lock().unwrap().retain(|x| x.0 != listener); }
    fn notify(&self) { for (_, f) in self.listeners.lock().unwrap().iter() { f(); } }
    fn read(&self) -> Value { js::read_json(&self.file).filter(|v| v["connections"].is_object()).unwrap_or(json!({ "connections": {} })) }
    fn write(&self, d: &Value) { if let Some(p) = self.file.parent() { let _ = fs::create_dir_all(p); } let text = serde_json::to_string_pretty(d).unwrap_or_default(); let tmp = PathBuf::from(format!("{}.{}.tmp", self.file.display(), std::process::id())); if fs::write(&tmp, &text).and_then(|_| fs::rename(&tmp, &self.file)).is_err() { let _ = fs::write(&self.file, &text); let _ = fs::remove_file(&tmp); } self.notify(); }
    fn update(&self, id: &str, patch: Value) -> Option<Value> { let _g = self.io.lock().unwrap(); let mut d = self.read(); let c = d["connections"].get_mut(id)?; if let (Some(o), Some(p)) = (c.as_object_mut(), patch.as_object()) { for (k, v) in p { o.insert(k.clone(), v.clone()); } } let out = c.clone(); self.write(&d); Some(out) }
    fn secrets(&self, c: &Value) -> Value { let sec = s(&c["secret"]); if sec.is_empty() { return json!({}) } self.vault.open(&sec).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({})) }
    fn seal(&self, v: &Value) -> Result<String> { self.vault.seal(&v.to_string()) }
    fn entry(id: &str) -> Option<&'static Value> { items().iter().find(|c| c["id"] == id).or_else(|| { let b = Regex::new(r"__\d+$").unwrap().replace(id, "").into_owned(); items().iter().find(|c| c["id"] == b.as_str()) }) }
    fn public_view(c: &Value) -> Value {
        json!({ "id": c["id"], "catalog": if js::truthy(&c["catalog"]) { s(&c["catalog"]) } else if js::truthy(&c["custom"]) { String::new() } else { s(&c["id"]) }, "label": s(&c["label"]), "name": c["name"], "url": s(&c["url"]), "auth": c["auth"], "icon": s(&c["icon"]), "custom": js::truthy(&c["custom"]), "status": c["status"], "tools": if c["tools"].is_null() { Value::Null } else { c["tools"].clone() }, "account": s(&c["account"]), "addedAt": c["addedAt"], "error": s(&c["error"]) })
    }
    pub fn catalog(&self) -> Value { json!({ "groups": CATALOG["groups"], "items": items().iter().map(|x| { let mut y = x.clone(); if let Some(o) = y.as_object_mut() { for k in ["command", "args", "keyCheck"] { o.shift_remove(k); } } y }).collect::<Vec<_>>() }) }
    pub fn list(&self) -> Vec<Value> { self.read()["connections"].as_object().map(|o| o.values().map(Self::public_view).collect()).unwrap_or_default() }
    pub fn pending(&self) -> Vec<String> { self.pending.lock().unwrap().keys().cloned().collect() }

    fn refresh(&self, id: &str) -> std::result::Result<String, Fail> {
        let gate = self.refreshing.lock().unwrap().entry(id.into()).or_default().clone(); let before = self.secrets(&self.read()["connections"][id]); let _g = gate.lock().unwrap();
        // Another caller renewed it while this one waited: take that one.
        let now = self.secrets(&self.read()["connections"][id]); if js::truthy(&now["access_token"]) && now["refresh_token"] != before["refresh_token"] { return Ok(s(&now["access_token"])) }
        let c = self.read()["connections"][id].clone(); let sec = self.secrets(&c);
        if !js::truthy(&sec["refresh_token"]) { return Err(Fail { msg: "The server gave no refresh token, so the sign-in ends with the access token.".into(), over: true }) }
        let mut form = vec![("grant_type", "refresh_token".to_string()), ("refresh_token", s(&sec["refresh_token"])), ("client_id", s(&sec["client_id"]))];
        if js::truthy(&sec["client_secret"]) { form.push(("client_secret", s(&sec["client_secret"]))); } if js::truthy(&c["resource"]) { form.push(("resource", s(&c["resource"]))); }
        let (status, t) = post_form(&s(&sec["token_endpoint"]), &form, Duration::from_secs(30))?;
        if !(200..300).contains(&status) || !js::truthy(&t["access_token"]) {
            let over = OVER.contains(&s(&t["error"]).as_str());
            if over { for wait in [0u64, 1500] { if wait > 0 { std::thread::sleep(Duration::from_millis(wait)); } let now = self.secrets(&self.read()["connections"][id]); if js::truthy(&now["access_token"]) && now["refresh_token"] != sec["refresh_token"] { return Ok(s(&now["access_token"])) } } }
            let msg = [s(&t["error_description"]), s(&t["error"])].into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| format!("refresh failed ({status})")); return Err(Fail { msg, over })
        }
        let mut next = sec.clone(); next["access_token"] = t["access_token"].clone(); if js::truthy(&t["refresh_token"]) { next["refresh_token"] = t["refresh_token"].clone(); }
        next["expires_at"] = t["expires_in"].as_f64().filter(|x| *x > 0.).map(|e| json!(js::now() + (e * 1000.) as i64)).unwrap_or(json!(0)); next["refreshed_at"] = js::now().into();
        self.update(id, json!({ "secret": self.seal(&next)?, "status": "connected", "error": "" })); Ok(s(&next["access_token"]))
    }
    /// A valid access token, renewed two minutes before it ends. rejected: the token the server just answered 401 to.
    pub fn token(&self, id: &str, rejected: Option<&str>) -> Result<String> {
        let c = self.read()["connections"][id].clone(); if c.is_null() { return Ok(String::new()) } let sec = self.secrets(&c);
        if c["auth"] == "token" { return Ok(s(&sec["access_token"])) } if c["auth"] != "oauth" { return Ok(String::new()) }
        let at = s(&sec["access_token"]); if let Some(r) = rejected { if !at.is_empty() && at != r { return Ok(at) } }
        let exp = sec["expires_at"].as_f64().unwrap_or(0.) as i64;
        if rejected.is_some() || (exp != 0 && exp - 120000 < js::now()) {
            return match self.refresh(id) { Ok(t) => Ok(t), Err(e) if e.over => { self.update(id, json!({ "status": "expired", "error": e.msg })); Ok(String::new()) } Err(e) => { if rejected.is_none() && exp > js::now() { Ok(at) } else { Err(anyhow!(e.msg)) } } }
        }
        Ok(at)
    }
    /// Renewed ahead of time, also while no agent uses it: a refresh token left alone for long is dropped by many servers.
    pub fn keep_alive(&self) {
        let all: Vec<Value> = self.read()["connections"].as_object().map(|o| o.values().cloned().collect()).unwrap_or_default();
        for c in all {
            let id = s(&c["id"]);
            let r: std::result::Result<(), Fail> = (|| {
                if c["auth"] == "oauth" {
                    let sec = self.secrets(&c); if !js::truthy(&sec["refresh_token"]) { return Ok(()) }
                    let last = sec["refreshed_at"].as_f64().or(c["addedAt"].as_f64()).unwrap_or(0.) as i64; let exp = sec["expires_at"].as_f64().unwrap_or(0.) as i64; let soon = exp != 0 && exp - 600000 < js::now();
                    if c["status"] == "expired" && js::now() - self.tried.lock().unwrap().get(&id).copied().unwrap_or(0) < 3600000 { return Ok(()) }
                    if soon || c["status"] == "expired" || js::now() - last > 86400000 { self.tried.lock().unwrap().insert(id.clone(), js::now()); self.refresh(&id)?; if c["status"] != "connected" { self.check(&id); } }
                    else if c["status"] == "error" { self.check(&id); }
                } else if c["status"] == "error" && c["auth"] != "local" && !Regex::new(r"(?i)^https?://(127\.0\.0\.1|localhost)[:/]").unwrap().is_match(&s(&c["url"])) { self.check(&id); }
                Ok(())
            })();
            if let Err(e) = r { if e.over { self.update(&id, json!({ "status": "expired", "error": e.msg })); } }
        }
    }
    fn check_key(e: &Value, key: &str) -> Result<Option<Value>> {
        for v in e["keyCheck"].as_array().into_iter().flatten() {
            let user = s(&v["user"]); let basic = B64.encode(if user.is_empty() { key.to_string() } else { format!("{user}:{key}") });
            let a = net::get(&s(&v["url"]), &[("accept", "application/json"), ("authorization", &format!("Basic {basic}"))], T)?;
            if a.ok() { return Ok(Some(v.clone())) } if a.status != 401 && a.status != 403 { bail!("answered {}", a.status) }
        }
        Ok(None)
    }
    /// initialize + tools/list through the server, to confirm the connection and count tools.
    pub fn check(&self, id: &str) -> Value {
        let c = self.read()["connections"][id].clone(); if c.is_null() { return c }
        if c["auth"] == "local" {
            let Some(e) = Self::entry(&if js::truthy(&c["catalog"]) { s(&c["catalog"]) } else { id.into() }).filter(|e| js::truthy(&e["keyCheck"])) else { return c };
            let r = match Self::check_key(e, &s(&self.secrets(&c)["access_token"])) { Ok(Some(f)) => json!({ "status": "connected", "error": "", "keyEnvExtra": if f["env"].is_object() { f["env"].clone() } else { json!({}) } }), Ok(None) => json!({ "status": "error", "error": "The key was refused. Check it and connect again." }), Err(err) => json!({ "status": "error", "error": format!("Could not check the key: {err}") }) };
            return self.update(id, r).unwrap_or(Value::Null)
        }
        let url = s(&c["url"]);
        let call = |msg: &Value, session: &str| -> Result<(net::Answer, Vec<(String, String)>)> {
            let mut rejected: Option<String> = None;
            loop {
                let t = self.token(id, rejected.as_deref())?; let mut h: Vec<(&str, String)> = vec![("accept", "application/json, text/event-stream".into()), ("mcp-protocol-version", "2025-06-18".into())];
                if !t.is_empty() { h.push(("authorization", format!("Bearer {t}"))); } if !session.is_empty() { h.push(("mcp-session-id", session.into())); }
                let hh: Vec<(&str, &str)> = h.iter().map(|(a, b)| (*a, b.as_str())).collect(); let r = post_json(&url, &hh, msg, Duration::from_secs(20))?;
                if r.0.status == 401 && rejected.is_none() && c["auth"] == "oauth" { rejected = Some(t); continue } return Ok(r)
            }
        };
        let r = (|| -> Result<Value> {
            let (r, h) = call(&init(), "")?;
            if r.status == 401 { return Ok(json!({ "status": "expired", "error": "Sign-in expired" })) } if !r.ok() { return Ok(json!({ "status": "error", "error": format!("Server answered {}", r.status) })) }
            let session = hdr(&h, "mcp-session-id").to_string(); let init_r = read_rpc(&r, 1);
            let _ = call(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }), &session);
            let tl = read_rpc(&call(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }), &session)?.0, 2);
            Ok(json!({ "status": "connected", "error": "", "tools": tl.and_then(|t| t["result"]["tools"].as_array().map(Vec::len)).map_or(Value::Null, Value::from), "serverName": init_r.map(|i| s(&i["result"]["serverInfo"]["name"])).unwrap_or_default() }))
        })();
        let patch = r.unwrap_or_else(|e| { let m = e.to_string(); let refused = m.contains("refused") || m.contains("10061"); json!({ "status": "error", "error": if refused { match Self::entry(id).map(|x| s(&x["hint"])).filter(|h| !h.is_empty()) { Some(h) => format!("Not running. {h}"), None => "Not running".into() } } else { m } }) });
        self.update(id, patch).unwrap_or(Value::Null)
    }
    /// Browser sign-in: register Dispatch with the server, open the consent page, catch the code on loopback.
    fn sign_in(&self, found: &Value, cancel: mpsc::Receiver<()>) -> Result<Value> {
        let (meta, scope, resource) = (&found["meta"], s(&found["scope"]), s(&found["resource"]));
        let (tx, rx) = mpsc::channel::<std::result::Result<String, String>>(); let state = B64URL.encode(js::random(16)); let st2 = state.clone(); let tx2 = Mutex::new(Some(tx));
        let handler: Arc<httpd::Handler> = Arc::new(move |req, _s| {
            if req.path != "/callback" { return httpd::Reply::Send(404, "text/plain", vec![]) }
            let q = |k: &str| req.query.get(k).cloned().unwrap_or_default(); let ok = q("state") == st2 && !q("code").is_empty();
            let why = [q("error_description"), q("error")].into_iter().find(|x| !x.is_empty());
            if let Some(t) = tx2.lock().unwrap().take() { let _ = t.send(if ok { Ok(q("code")) } else { Err(why.clone().unwrap_or_else(|| "Sign-in was not completed.".into())) }); }
            httpd::Reply::Send(200, "text/html; charset=utf-8", landing(ok, &if ok { "You can close this tab and go back to Dispatch.".into() } else { escape_html(&why.unwrap_or_else(|| "Go back to Dispatch and try again.".into())) }).into_bytes())
        });
        let port = httpd::serve("127.0.0.1:0", 1 << 20, handler)?; let redirect = format!("http://127.0.0.1:{port}/callback");
        let mut reg = json!({ "client_name": "Dispatch", "redirect_uris": [redirect], "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"], "token_endpoint_auth_method": "none" }); if !scope.is_empty() { reg["scope"] = scope.clone().into(); }
        let (r, _) = post_json(&s(&meta["registration_endpoint"]), &[("accept", "application/json")], &reg, T)?; let client: Value = serde_json::from_slice(&r.body).unwrap_or(json!({}));
        if !r.ok() || !js::truthy(&client["client_id"]) { bail!("The server refused to register Dispatch ({}).", [s(&client["error_description"]), s(&client["error"])].into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| r.status.to_string())) }
        let verifier = B64URL.encode(js::random(32)); let challenge = B64URL.encode(Sha256::digest(verifier.as_bytes()));
        let mut auth = url::Url::parse(&s(&meta["authorization_endpoint"]))?;
        { let mut q: Vec<(String, String)> = auth.query_pairs().map(|(a, b)| (a.into_owned(), b.into_owned())).collect(); let mut set = |k: &str, v: String| { q.retain(|x| x.0 != k); q.push((k.into(), v)); };
          set("response_type", "code".into()); set("client_id", s(&client["client_id"])); set("redirect_uri", redirect.clone()); set("code_challenge", challenge); set("code_challenge_method", "S256".into()); set("state", state); set("resource", resource.clone()); if !scope.is_empty() { set("scope", scope.clone()); }
          auth.query_pairs_mut().clear().extend_pairs(q.iter()); }
        (self.open)(auth.as_str());
        let end = Instant::now() + Duration::from_secs(300); let code = loop {
            if cancel.try_recv().is_ok() { bail!("cancelled") } if Instant::now() > end { bail!("Sign-in timed out. Try again.") }
            match rx.recv_timeout(Duration::from_millis(200)) { Ok(Ok(c)) => break c, Ok(Err(e)) => bail!("{e}"), Err(_) => {} }
        };
        let mut form = vec![("grant_type", "authorization_code".to_string()), ("code", code), ("redirect_uri", redirect), ("client_id", s(&client["client_id"])), ("code_verifier", verifier), ("resource", resource)];
        if js::truthy(&client["client_secret"]) { form.push(("client_secret", s(&client["client_secret"]))); }
        let (status, t) = post_form(&s(&meta["token_endpoint"]), &form, T)?;
        if !(200..300).contains(&status) || !js::truthy(&t["access_token"]) { bail!("Sign-in failed: {}", [s(&t["error_description"]), s(&t["error"])].into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| status.to_string())) }
        Ok(json!({ "client_id": client["client_id"], "client_secret": s(&client["client_secret"]), "token_endpoint": meta["token_endpoint"], "access_token": t["access_token"], "refresh_token": s(&t["refresh_token"]), "expires_at": t["expires_in"].as_f64().filter(|x| *x > 0.).map(|e| json!(js::now() + (e * 1000.) as i64)).unwrap_or(json!(0)), "refreshed_at": js::now() }))
    }
    /// Adds a catalog entry or a custom { name, url, token? }; opens the browser when the server needs a sign-in.
    pub fn connect(&self, input: &Value) -> Result<Value> {
        let base = if let Some(id) = input.as_str() { Self::entry(id) } else if js::truthy(&input["catalog"]) { Self::entry(&s(&input["catalog"])) } else { None };
        let mut c = match base { Some(b) => b.clone(), None => { let n = js::trim(&s(&input["name"])).to_string(); let u = js::trim(&s(&input["url"])).to_string(); json!({ "id": format!("custom_{}", slug(if !n.is_empty() { &n } else { &u })), "name": n, "url": u, "auth": if js::truthy(&input["token"]) { "token" } else { "auto" }, "custom": true }) } };
        let existing = self.read()["connections"].clone(); let mut label: String = js::trim(&s(&input["label"])).chars().take(40).collect();
        if let Some(b) = base { let bid = s(&b["id"]); let iid = s(&input["id"]);
            if !iid.is_empty() && (iid == bid || iid.starts_with(&format!("{bid}__"))) { c["id"] = iid.clone().into(); if label.is_empty() { label = s(&existing[&iid]["label"]); } }
            else if js::truthy(&input["another"]) && !existing[&bid].is_null() { let mut n = 2; while !existing[format!("{bid}__{n}")].is_null() { n += 1; } c["id"] = format!("{bid}__{n}").into(); if label.is_empty() { label = format!("Account {n}"); } } }
        let (id, name) = (s(&c["id"]), s(&c["name"]));
        if name.is_empty() { bail!("Give the server a name.") } if c["auth"] != "local" && !Regex::new(r"(?i)^https?://").unwrap().is_match(&s(&c["url"])) { bail!("The address must start with https://") }
        let (ctx, crx) = mpsc::channel();
        { let mut p = self.pending.lock().unwrap(); if p.contains_key(&id) { bail!("{name} is already waiting for the browser.") } p.insert(id.clone(), ctx); } self.notify();
        let r = (|| -> Result<()> {
            let mut secret = json!({});
            if c["auth"] == "token" || js::truthy(&c["keyEnv"]) {
                let tk = js::trim(&s(&input["token"])).to_string(); if tk.is_empty() { bail!("{}", if js::truthy(&c["keyEnv"]) { format!("Paste your {name} {}.", if js::truthy(&c["keyLabel"]) { s(&c["keyLabel"]) } else { "API key".into() }) } else { "Paste a token.".into() }) }
                if js::truthy(&c["keyCheck"]) { let ok = Self::check_key(&c, &tk).map_err(|e| anyhow!("Could not check the key: {e}"))?; let Some(ok) = ok else { bail!("{name} refused this key. Check it and try again.") }; c["keyEnvExtra"] = if ok["env"].is_object() { ok["env"].clone() } else { json!({}) }; }
                secret = json!({ "access_token": tk });
            } else if c["auth"] == "oauth" || c["auth"] == "auto" {
                let found = discover(&s(&c["url"]), c["auth"] == "oauth")?; c["auth"] = found["auth"].clone();
                if found["auth"] == "oauth" { secret = self.sign_in(&found, crx)?; c["resource"] = found["resource"].clone(); }
            } else if c["auth"] == "none" && Regex::new(r"(?i)^https?://(127\.0\.0\.1|localhost)[:/]").unwrap().is_match(&s(&c["url"])) {
                if post_json(&s(&c["url"]), &[("accept", "application/json, text/event-stream")], &init(), T).is_err() { bail!("{name} is not running on this computer. {}", if js::truthy(&c["hint"]) { s(&c["hint"]) } else { format!("Start it and try again ({}).", s(&c["url"])) }) }
            }
            let _g = self.io.lock().unwrap(); let mut d = self.read();
            d["connections"][&id] = json!({ "id": id, "catalog": base.map(|b| s(&b["id"])).unwrap_or_default(), "label": label, "name": name, "url": s(&c["url"]), "auth": c["auth"], "icon": s(&c["icon"]), "custom": base.is_none(), "resource": s(&c["resource"]), "command": c.get("command").cloned().unwrap_or(Value::Null), "args": c.get("args").cloned().unwrap_or(Value::Null), "keyEnv": s(&c["keyEnv"]), "keyEnvExtra": if c["keyEnvExtra"].is_object() { c["keyEnvExtra"].clone() } else { json!({}) }, "secret": if secret.as_object().is_some_and(|o| !o.is_empty()) { self.seal(&secret)? } else { String::new() }, "status": "connected", "addedAt": js::now() });
            if let Some(o) = d["connections"][&id].as_object_mut() { if o["command"].is_null() { o.shift_remove("command"); } if o["args"].is_null() { o.shift_remove("args"); } }
            self.write(&d); Ok(())
        })();
        self.pending.lock().unwrap().remove(&id); self.notify(); r?;
        self.check(&id); Ok(Self::public_view(&self.read()["connections"][&id]))
    }
    /// 'custom' cancels whichever custom server is waiting.
    pub fn cancel(&self, id: &str) { for (k, v) in self.pending.lock().unwrap().iter() { if k == id || (id == "custom" && k.starts_with("custom_")) { let _ = v.send(()); } } }
    pub fn remove(&self, id: &str) -> bool { let _g = self.io.lock().unwrap(); let mut d = self.read(); if let Some(o) = d["connections"].as_object_mut() { o.shift_remove(id); } self.write(&d); true }
    pub fn rename(&self, id: &str, label: &str) -> Value { Self::public_view(&self.update(id, json!({ "label": js::trim(label).chars().take(40).collect::<String>() })).unwrap_or(json!({}))) }
    /// What agents get: loopback proxy addresses for remote servers, a command for local ones.
    pub fn for_agents(&self) -> Vec<Value> {
        let all: Vec<Value> = self.read()["connections"].as_object().map(|o| o.values().cloned().collect()).unwrap_or_default(); let url = self.url.lock().unwrap().clone();
        let app = |c: &Value| if js::truthy(&c["catalog"]) { s(&c["catalog"]) } else { s(&c["id"]) };
        let named = |c: &Value| { let many = all.iter().filter(|x| app(x) == app(c)).count() > 1; if many || js::truthy(&c["label"]) { format!("{} ({})", s(&c["name"]), if js::truthy(&c["label"]) { s(&c["label"]) } else { "Account 1".into() }) } else { s(&c["name"]) } };
        let desc = |c: &Value| items().iter().find(|x| x["id"] == app(c).as_str()).map(|x| s(&x["desc"])).unwrap_or_else(|| s(&c["desc"]));
        all.iter().filter(|c| c["status"] != "expired").map(|c| if c["auth"] == "local" {
            let mut o = json!({ "id": slug(&s(&c["id"])), "name": named(c), "desc": desc(c), "command": c["command"], "args": if c["args"].is_array() { c["args"].clone() } else { json!([]) } });
            if js::truthy(&c["keyEnv"]) { let mut env = Map::new(); env.insert(s(&c["keyEnv"]), s(&self.secrets(c)["access_token"]).into()); if let Some(x) = c["keyEnvExtra"].as_object() { for (k, v) in x { env.insert(k.clone(), v.clone()); } } o["env"] = env.into(); } o
        } else { json!({ "id": slug(&s(&c["id"])), "name": named(c), "desc": desc(c), "url": if url.is_empty() { String::new() } else { format!("{url}/{}", enc_path(&s(&c["id"]))) } }) }).filter(|x| js::truthy(&x["command"]) || js::truthy(&x["url"])).collect()
    }
    /// Loopback proxy: /<secret>/<id>; answers (event streams too) go back to the agent as they come.
    fn serve(&self, req: httpd::Request, stream: &mut TcpStream) -> httpd::Reply {
        let m = Regex::new(r"^/([0-9a-f]{32})/([^/?]+)").unwrap(); let Some(cap) = m.captures(&req.path) else { return httpd::Reply::Send(404, "text/plain", vec![]) };
        if cap[1] != self.token { return httpd::Reply::Send(404, "text/plain", vec![]) }
        let id = percent_decode(&cap[2]);
        let c = self.read()["connections"][&id].clone(); if c.is_null() || c["auth"] == "local" { return httpd::Reply::Send(404, "text/plain", vec![]) }
        let get = req.method == "GET" || req.method == "HEAD";
        let send = |rejected: Option<&str>| -> Result<(ureq::http::Response<ureq::Body>, String)> {
            let t = self.token(&id, rejected)?; let mut b = ureq::http::Request::builder().method(req.method.as_str()).uri(s(&c["url"]));
            for h in ["content-type", "accept", "mcp-session-id", "mcp-protocol-version", "last-event-id"] { let v = req.header(h); if !v.is_empty() { b = b.header(h, v); } }
            if !t.is_empty() { b = b.header("authorization", format!("Bearer {t}")); }
            let r = net::agent_open(Duration::from_secs(30)).run(b.body(if get { vec![] } else { req.body.clone() }).map_err(|e| anyhow!("{e}"))?).map_err(|e| anyhow!("{e}"))?; Ok((r, t))
        };
        let r = (|| -> Result<ureq::http::Response<ureq::Body>> {
            let (mut r, used) = send(None)?; if r.status().as_u16() == 401 && c["auth"] == "oauth" { r = send(Some(&used))?.0; } Ok(r)
        })();
        match r {
            Ok(r) if r.status().as_u16() == 401 => { self.update(&id, json!({ "status": "expired", "error": "Sign-in expired" })); httpd::json(503, &json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32001, "message": format!("{} needs a new sign-in. Ask the user to reconnect it in Dispatch under MCP.", s(&c["name"])) } })) }
            Ok(r) => {
                let mut head = format!("HTTP/1.1 {} {}\r\n", r.status().as_u16(), r.status().canonical_reason().unwrap_or("")); for h in ["content-type", "mcp-session-id", "cache-control"] { if let Some(v) = r.headers().get(h).and_then(|v| v.to_str().ok()) { head.push_str(&format!("{h}: {v}\r\n")); } }
                head.push_str("Connection: close\r\n\r\n"); if stream.write_all(head.as_bytes()).is_err() { return httpd::Reply::Kept }
                let mut body = r.into_body().into_reader(); let mut b = [0u8; 16384]; while let Ok(n) = body.read(&mut b) { if n == 0 || stream.write_all(&b[..n]).and_then(|_| stream.flush()).is_err() { break } }
                httpd::Reply::Kept
            }
            Err(e) => httpd::json(502, &json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32002, "message": format!("{} could not be reached: {e}", s(&c["name"])) } })),
        }
    }
}
fn enc_path(v: &str) -> String { v.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }
#[allow(dead_code)] fn _u(_: HashSet<()>) {}
fn percent_decode(v: &str) -> String { let b = v.as_bytes(); let mut o = vec![]; let mut i = 0; while i < b.len() { if b[i] == b'%' && i + 2 < b.len() + 0 && i + 2 <= b.len() - 1 { if let Ok(x) = u8::from_str_radix(&v[i + 1..i + 3], 16) { o.push(x); i += 3; continue } } o.push(b[i]); i += 1; } String::from_utf8_lossy(&o).into_owned() }
