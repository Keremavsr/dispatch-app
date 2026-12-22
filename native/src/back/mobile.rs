//! Dispatch Mobile (mobile/*.cjs): paired phones reach this desktop through the user's own Supabase project. Both sides only
//! dial out. Each phone has its own private Realtime channel "dispatch:<device>" and its own AES key from the pairing QR,
//! so messages are end-to-end encrypted on top; Supabase sees only ciphertext.
use super::js;
use aes_gcm::{Aes256Gcm, KeyInit as _, Nonce, aead::{Aead as _, Payload}};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use sha2::Digest as _;
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{Arc, Mutex, Weak, mpsc}, time::{Duration, Instant}};

pub const SETUP_SQL: &str = include_str!("../../assets/mobile/setup.sql");
static PROTOCOL: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::from_str(include_str!("../../assets/mobile/protocol.json")).unwrap_or_default());
static MCP_ICONS: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| serde_json::from_str(include_str!("../../assets/mcp-icons.json")).unwrap_or_default());
const PAIR_TTL: Duration = Duration::from_secs(600);
const SCHEMA: &str = "1";
const EVENT_GAP: Duration = Duration::from_millis(700);
fn s(v: &Value) -> String { js::text(v) }
fn str_or(v: &Value, d: &str) -> String { v.as_str().map(String::from).unwrap_or_else(|| d.into()) }
fn arg(a: &Value, i: usize) -> Value { a.get(i).cloned().unwrap_or(Value::Null) }

// ── The wire: AES-256-GCM envelopes with the channel topic as associated data, split into parts when big ──
pub mod wire {
    use super::*;
    pub const WIRE: i64 = 1; pub const PART: usize = 48 * 1024; const MAX_PARTS: usize = 256; const SKEW_MS: i64 = 600_000; const PART_TTL_MS: i64 = 60_000;
    pub fn b64u(b: &[u8]) -> String { use base64::Engine as _; base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b) }
    pub fn unb64u(s: &str) -> Vec<u8> { use base64::Engine as _; base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).unwrap_or_default() }
    pub fn seal(key: &[u8], topic: &str, text: &str) -> String {
        let nonce: [u8; 12] = rand_bytes(); let c = Aes256Gcm::new_from_slice(key).expect("key");
        let sealed = c.encrypt(Nonce::from_slice(&nonce), Payload { msg: text.as_bytes(), aad: topic.as_bytes() }).unwrap_or_default();
        let mut out = nonce.to_vec(); out.extend(sealed); b64u(&out)
    }
    pub fn open(key: &[u8], topic: &str, sealed: &str) -> Result<String> {
        let raw = unb64u(sealed); if raw.len() < 28 { bail!("short frame") } let c = Aes256Gcm::new_from_slice(key).map_err(|_| anyhow!("bad key"))?;
        let plain = c.decrypt(Nonce::from_slice(&raw[..12]), Payload { msg: &raw[12..], aad: topic.as_bytes() }).map_err(|_| anyhow!("Unsupported state or unable to authenticate data"))?; Ok(String::from_utf8(plain)?)
    }
    pub fn rand_bytes<const N: usize>() -> [u8; N] { let mut b = [0u8; N]; let h = js::hex(N); for (i, x) in b.iter_mut().enumerate() { *x = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap_or(0); } b }
    /// Envelope -> broadcast payloads ({ c } or { c, p: { id, i, n } }).
    pub fn encode(key: &[u8], topic: &str, msg: &Value) -> Result<Vec<Value>> {
        let mut m = msg.clone(); m["w"] = json!(WIRE); if m["ts"].is_null() { m["ts"] = json!(js::now()); } let text = m.to_string(); let bytes = text.as_bytes();
        if bytes.len() <= PART { return Ok(vec![json!({ "c": seal(key, topic, &text) })]) }
        let n = bytes.len().div_ceil(PART); if n > MAX_PARTS { bail!("message too large") } let id = js::uuid(); use base64::Engine as _;
        Ok((0..n).map(|i| json!({ "c": seal(key, topic, &base64::engine::general_purpose::STANDARD.encode(&bytes[i * PART..((i + 1) * PART).min(bytes.len())])), "p": { "id": id, "i": i, "n": n } })).collect())
    }
    struct Pending { at: i64, n: usize, parts: Vec<Option<Vec<u8>>>, got: usize }
    pub struct Decoder { key: Vec<u8>, topic: String, pending: HashMap<String, Pending> }
    impl Decoder {
        pub fn new(key: &[u8], topic: &str) -> Self { Self { key: key.into(), topic: topic.into(), pending: HashMap::new() } }
        /// The envelope once it is whole, else None; an error for a bad frame.
        pub fn feed(&mut self, payload: &Value) -> Result<Option<Value>> {
            let Some(c) = payload["c"].as_str() else { bail!("bad frame") }; let now = js::now();
            let text = if payload["p"].is_object() {
                let p = &payload["p"]; let (Some(id), Some(i), Some(n)) = (p["id"].as_str(), p["i"].as_u64(), p["n"].as_u64()) else { bail!("bad part") }; let (i, n) = (i as usize, n as usize);
                if n < 1 || n > MAX_PARTS || i >= n { bail!("bad part") }
                self.pending.retain(|_, v| now - v.at <= PART_TTL_MS);
                let e = self.pending.entry(id.into()).or_insert_with(|| Pending { at: now, n, parts: vec![None; n], got: 0 }); if e.n != n { bail!("bad part") }
                if e.parts[i].is_none() { use base64::Engine as _; e.parts[i] = Some(base64::engine::general_purpose::STANDARD.decode(open(&self.key, &self.topic, c)?)?); e.got += 1; }
                if e.got < n { return Ok(None) } let e = self.pending.remove(id).unwrap(); String::from_utf8(e.parts.into_iter().flatten().flatten().collect())?
            } else { open(&self.key, &self.topic, c)? };
            let m: Value = serde_json::from_str(&text)?; if !m.is_object() || m["w"].as_i64() != Some(WIRE) { bail!("unsupported wire version") }
            match m["ts"].as_f64() { Some(t) if (now as f64 - t).abs() <= SKEW_MS as f64 => Ok(Some(m)), _ => bail!("stale message") }
        }
    }
}

// ── Push notifications through the user's own Supabase Edge Function (dispatch-push) ──
const KINDS: [(&str, &str); 5] = [("approval", "notifyApproval"), ("boss", "notifyBossAsks"), ("done", "notifyMissionDone"), ("error", "notifyErrors"), ("output", "notifyNewOutput")];
fn clip(v: &str, n: usize) -> String { let t = regex::Regex::new(r"\s+").unwrap().replace_all(v, " ").trim().to_string(); if js::len(&t) > n { format!("{}…", js::cut(&t, n - 1)) } else { t } }
pub struct Push { file: PathBuf, data: Mutex<Value>, last: Mutex<HashMap<String, i64>>, disabled_until: Mutex<i64> }
impl Push {
    fn new(dir: &Path) -> Self { let file = dir.join("mobile-push.json"); Self { data: Mutex::new(js::read_json(&file).filter(Value::is_object).unwrap_or_else(|| json!({}))), file, last: Default::default(), disabled_until: Mutex::new(0) } }
    fn save(&self) { let d = self.data.lock().unwrap().clone(); let _ = std::fs::write(&self.file, serde_json::to_string_pretty(&d).unwrap_or_default()); }
    pub fn register(&self, device: &str, input: &Value) -> Result<Value> {
        if device.is_empty() { bail!("Unknown phone") } let mut data = self.data.lock().unwrap(); let mut rec = data[device].clone(); if !rec.is_object() { rec = json!({}); }
        if input["token"].is_null() && input.get("token").is_some() || input["token"] == json!("") { if let Some(o) = data.as_object_mut() { o.shift_remove(device); } drop(data); self.save(); return Ok(json!({ "ok": true, "registered": false })) }
        if let Some(t) = input.get("token") { let Some(t) = t.as_str().filter(|t| regex::Regex::new("^[0-9a-fA-F]{32,256}$").unwrap().is_match(t)) else { bail!("Invalid APNs device token") }; rec["token"] = json!(t); }
        if let Some(e) = input.get("env") { if e != "sandbox" && e != "production" { bail!("Invalid push env") } rec["env"] = e.clone(); }
        if !js::truthy(&rec["env"]) { rec["env"] = json!("production"); } if !js::truthy(&rec["token"]) { bail!("No push token") }
        if input["prefs"].is_object() { if !rec["prefs"].is_object() { rec["prefs"] = json!({}); } for (_, k) in KINDS { if let Some(b) = input["prefs"][k].as_bool() { rec["prefs"][k] = json!(b); } } }
        if let Some(f) = input["foreground"].as_bool() { rec["foreground"] = json!(f); } rec["updatedAt"] = json!(js::iso(js::now()));
        data[device] = rec; drop(data); self.save(); Ok(json!({ "ok": true, "registered": true }))
    }
    pub fn forget(&self, device: &str) { let had = self.data.lock().unwrap().as_object_mut().and_then(|o| o.shift_remove(device)).is_some(); if had { self.save(); } }
    pub fn registered(&self) -> usize { self.data.lock().unwrap().as_object().map_or(0, |o| o.len()) }
    fn notify(&self, kind: &str, msg: &Value, auth: Option<(String, String, String)>, live: &dyn Fn(&str) -> bool) -> usize {
        let Some((_, sw)) = KINDS.iter().find(|(k, _)| *k == kind) else { return 0 }; let t = js::now(); if t < *self.disabled_until.lock().unwrap() { return 0 }
        let (mut pushes, mut devices) = (vec![], vec![]);
        for (device, rec) in self.data.lock().unwrap().as_object().cloned().unwrap_or_default() {
            if !js::truthy(&rec["token"]) || rec["prefs"][*sw] == json!(false) || (*sw == "notifyNewOutput" && rec["prefs"][*sw] != json!(true)) { continue }
            if rec["foreground"] == json!(true) && live(&device) { continue }
            let key = format!("{device}|{kind}"); { let mut l = self.last.lock().unwrap(); if t - l.get(&key).copied().unwrap_or(0) < 10_000 { continue } l.insert(key, t); }
            let mut data = json!({ "kind": kind }); if let Some(m) = msg["data"].as_object() { for (k, v) in m { data[k] = v.clone(); } }
            let mut p = json!({ "token": rec["token"], "env": if rec["env"] == "sandbox" { "sandbox" } else { "production" }, "title": clip(&s(&msg["title"]), 60), "body": clip(&s(&msg["body"]), 140), "data": data });
            if let Some(b) = msg["badge"].as_f64() { p["badge"] = json!(b.floor().max(0.) as i64); } pushes.push(p); devices.push(device);
        }
        if pushes.is_empty() { return 0 } let Some((url, token, anon)) = auth else { return 0 }; let mut sent = 0;
        for (batch, devs) in pushes.chunks(20).zip(devices.chunks(20)) {
            let mut req = ureq::Agent::config_builder().http_status_as_error(false).tls_config(super::net::tls()).build().new_agent().post(format!("{url}/functions/v1/dispatch-push")).header("content-type", "application/json").header("accept", "application/json").header("authorization", &format!("Bearer {token}"));
            if !anon.is_empty() { req = req.header("apikey", &anon); }
            match req.send(json!({ "pushes": batch }).to_string()) {
                Ok(mut r) => { let code = r.status().as_u16(); if code == 404 || code == 501 { *self.disabled_until.lock().unwrap() = t + 3_600_000; return sent } if !(200..300).contains(&code) { continue }
                    let body: Value = r.body_mut().read_to_string().ok().and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null); let results = body["results"].as_array().cloned().unwrap_or_default();
                    for (i, x) in results.iter().enumerate() { if x["drop"] == json!(true) && let Some(d) = devs.get(i) { self.forget(d); } }
                    sent += if results.is_empty() { batch.len() } else { results.iter().filter(|x| x["ok"] != json!(false)).count() }; }
                Err(e) => eprintln!("push failed {e}"),
            }
        }
        sent
    }
}

// ── Supabase: auth, tables, and Realtime broadcast over a websocket ──
struct Supa { url: String, key: String, session_file: PathBuf, session: Mutex<Value> }
impl Supa {
    fn storage_key(&self) -> String { let host = url::Url::parse(&self.url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default(); format!("sb-{}-auth-token", host.split('.').next().unwrap_or("")) }
    fn read_session(&self) -> Value { let all = js::read_json(&self.session_file).unwrap_or(Value::Null); let v = &all[self.storage_key()]; match v { Value::String(t) => serde_json::from_str(t).unwrap_or(Value::Null), Value::Object(_) => v.clone(), _ => Value::Null } }
    fn write_session(&self, v: &Value) { let mut all = js::read_json(&self.session_file).filter(Value::is_object).unwrap_or_else(|| json!({})); all[self.storage_key()] = json!(v.to_string()); let _ = std::fs::write(&self.session_file, serde_json::to_string_pretty(&all).unwrap_or_default()); *self.session.lock().unwrap() = v.clone(); }
    fn agent() -> ureq::Agent { ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).http_status_as_error(false).tls_config(super::net::tls()).build().new_agent() }
    fn auth_post(&self, path: &str, body: Value) -> Result<Value> {
        let mut r = Self::agent().post(format!("{}/auth/v1/{path}", self.url)).header("apikey", &self.key).header("authorization", &format!("Bearer {}", self.key)).header("content-type", "application/json").send(body.to_string())?;
        let code = r.status().as_u16(); let v: Value = serde_json::from_str(&r.body_mut().read_to_string()?).unwrap_or(Value::Null);
        if !(200..300).contains(&code) { bail!("{}", [&v["msg"], &v["message"], &v["error_description"], &v["error"]].iter().map(|x| s(x)).find(|x| !x.is_empty()).unwrap_or_else(|| format!("HTTP {code}"))) }
        let mut v = v; if v["expires_at"].is_null() && let Some(e) = v["expires_in"].as_i64() { v["expires_at"] = json!(js::now() / 1000 + e); } Ok(v)
    }
    /// The signed-in session, refreshed when it is about to run out; None when there is none.
    fn session(&self) -> Result<Option<Value>> {
        let mut v = { let s = self.session.lock().unwrap().clone(); if s.is_object() { s } else { self.read_session() } }; if !v.is_object() || !js::truthy(&v["access_token"]) { return Ok(None) }
        if v["expires_at"].as_i64().unwrap_or(0) - js::now() / 1000 < 60 { v = self.auth_post("token?grant_type=refresh_token", json!({ "refresh_token": v["refresh_token"] }))?; self.write_session(&v); }
        *self.session.lock().unwrap() = v.clone(); Ok(Some(v))
    }
    fn token(&self) -> Result<String> { Ok(s(&self.session()?.ok_or_else(|| anyhow!("Not signed in"))?["access_token"])) }
    /// A table call: method, table and query (`select=id&id=eq.x`), and a body for insert/update.
    fn rest(&self, method: &str, table_query: &str, body: Option<Value>) -> Result<Value> {
        let url = format!("{}/rest/v1/{table_query}", self.url); let t = self.token()?;
        let req = Self::agent(); let mut r = match method { "GET" => req.get(&url).header("apikey", &self.key).header("authorization", &format!("Bearer {t}")).call()?, "DELETE" => req.delete(&url).header("apikey", &self.key).header("authorization", &format!("Bearer {t}")).call()?,
            m => { let b = match m { "PATCH" => req.patch(&url), _ => req.post(&url) }.header("apikey", &self.key).header("authorization", &format!("Bearer {t}")).header("content-type", "application/json").header("prefer", "return=representation"); b.send(body.unwrap_or(Value::Null).to_string())? } };
        let code = r.status().as_u16(); let text = r.body_mut().read_to_string().unwrap_or_default(); let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if !(200..300).contains(&code) { bail!("{}", if js::truthy(&v["message"]) { s(&v["message"]) } else { format!("HTTP {code}") }) } Ok(v)
    }
    fn first(&self, table_query: &str) -> Result<Value> { Ok(self.rest("GET", table_query, None)?.as_array().and_then(|a| a.first().cloned()).unwrap_or(Value::Null)) }
}

enum Out { Send(String), Close }
struct Chan { key: Vec<u8>, topic: String, decoder: wire::Decoder, seen: HashMap<String, i64>, joined: bool, last_seen: i64 }
struct Pairing { device: String, key: String, expires_at: String, link: String, qr: String, started: Instant }
#[derive(Default)]
struct MSt { config: Value, state: String, error: String, schema_ok: bool, chans: HashMap<String, Chan>, pairing: Option<Pairing>, out: Option<mpsc::Sender<Out>>, refs: u64, era: u64, pending: HashMap<String, Arc<Mutex<Option<Lazy>>>> }
pub type Call = dyn Fn(&str, Value) -> Result<Value> + Send + Sync;
enum Lazy { Value(Value), Api(String, Value) }

pub struct Mobile { me: Weak<Mobile>, dir: PathBuf, file: PathBuf, st: Mutex<MSt>, supa: Mutex<Option<Arc<Supa>>>, call: Box<Call>, listeners: Mutex<Vec<Arc<dyn Fn(Value) + Send + Sync>>>, pub push: Push, pushed: Mutex<HashMap<String, Vec<String>>> }
impl Mobile {
    pub fn new(dir: &Path, call: Box<Call>) -> Arc<Self> {
        let file = dir.join("mobile.json"); let config = js::read_json(&file).filter(Value::is_object).unwrap_or_else(|| json!({}));
        Arc::new_cyclic(|me| Self { me: me.clone(), dir: dir.into(), file, st: Mutex::new(MSt { config, state: "off".into(), ..Default::default() }), supa: Mutex::new(None), call, listeners: Default::default(), push: Push::new(dir), pushed: Default::default() })
    }
    pub fn on_status(&self, f: impl Fn(Value) + Send + Sync + 'static) { self.listeners.lock().unwrap().push(Arc::new(f)); }
    fn save(&self) { let c = self.st.lock().unwrap().config.clone(); let _ = std::fs::create_dir_all(&self.dir); let _ = std::fs::write(&self.file, serde_json::to_string_pretty(&c).unwrap_or_default()); }
    fn set_state(&self, state: Option<&str>, error: Option<&str>) { { let mut st = self.st.lock().unwrap(); if let Some(x) = state { st.state = x.into(); } if let Some(e) = error { st.error = e.into(); } } let v = self.status(); for f in self.listeners.lock().unwrap().clone() { f(v.clone()); } }
    pub fn status(&self) -> Value {
        let st = self.st.lock().unwrap(); let c = &st.config;
        json!({ "state": st.state, "error": st.error, "url": s(&c["url"]), "configured": js::truthy(&c["url"]) && js::truthy(&c["key"]), "schemaOk": st.schema_ok, "machineId": s(&c["machineId"]),
            "devices": c["devices"].as_object().into_iter().flatten().map(|(id, d)| json!({ "id": id, "name": if js::truthy(&d["name"]) { s(&d["name"]) } else { "Phone".into() }, "pairedAt": s(&d["pairedAt"]), "online": st.chans.get(id).is_some_and(|c| c.joined) })).collect::<Vec<_>>(),
            "pairing": st.pairing.as_ref().map(|p| json!({ "device": p.device, "link": p.link, "qr": p.qr, "expiresAt": p.expires_at })), "api": PROTOCOL["api"], "wire": PROTOCOL["wire"] })
    }
    fn supa(&self) -> Option<Arc<Supa>> { self.supa.lock().unwrap().clone() }
    fn auth(&self) -> Option<(String, String, String)> { let sp = self.supa()?; let t = sp.token().ok()?; Some((sp.url.clone(), t, sp.key.clone())) }
    fn machine_name() -> String { std::env::var("COMPUTERNAME").ok().filter(|x| !x.is_empty()).unwrap_or_else(|| "Dispatch".into()) }

    pub fn connect(&self) -> Value {
        let c = self.st.lock().unwrap().config.clone(); if !js::truthy(&c["url"]) || !js::truthy(&c["key"]) { self.set_state(Some("off"), Some("")); return self.status() }
        self.set_state(Some("connecting"), Some(""));
        if let Err(e) = self.connect_once(&c) { self.set_state(Some("error"), Some(&e.to_string())); }
        self.status()
    }
    fn connect_once(&self, c: &Value) -> Result<()> {
        let sp = Arc::new(Supa { url: s(&c["url"]), key: s(&c["key"]), session_file: self.dir.join("mobile-session.json"), session: Mutex::new(Value::Null) });
        if sp.session()?.is_none() { let r = sp.auth_post("signup", json!({ "data": {} })).map_err(|e| if e.to_string().to_lowercase().contains("anonymous") { anyhow!("Turn on anonymous sign-ins in Supabase: Authentication > Sign In / Providers.") } else { e })?; sp.write_session(&r); }
        *self.supa.lock().unwrap() = Some(sp.clone());
        let meta = sp.first("dispatch_meta?select=value&key=eq.schema"); let ok = meta.as_ref().is_ok_and(|m| s(&m["value"]) == SCHEMA); self.st.lock().unwrap().schema_ok = ok;
        if !ok { self.set_state(Some("needs-setup"), Some("Run the setup SQL in your Supabase project first.")); return Ok(()) }
        self.ensure_machine(&sp)?; self.open_socket(&sp)?; self.sync_devices(&sp)?; self.set_state(Some("online"), Some("")); Ok(())
    }
    fn ensure_machine(&self, sp: &Supa) -> Result<()> {
        let id = s(&self.st.lock().unwrap().config["machineId"]);
        if !id.is_empty() && sp.first(&format!("dispatch_machines?select=id&id=eq.{id}"))?.is_object() { sp.rest("PATCH", &format!("dispatch_machines?id=eq.{id}"), Some(json!({ "name": Self::machine_name() })))?; return Ok(()) }
        let r = sp.rest("POST", "dispatch_machines?select=id", Some(json!({ "name": Self::machine_name() })))?; let id = s(&r[0]["id"]); if id.is_empty() { bail!("Could not register this computer") }
        { let mut st = self.st.lock().unwrap(); st.config["machineId"] = json!(id); st.config["devices"] = json!({}); } self.save(); Ok(())
    }
    /// Paired devices are rows with a user; local keys whose row is gone (revoked elsewhere) are dropped, the rest joined.
    fn sync_devices(&self, sp: &Supa) -> Result<()> {
        let mid = s(&self.st.lock().unwrap().config["machineId"]); let rows = sp.rest("GET", &format!("dispatch_devices?select=id,name,paired_at,user_id&machine_id=eq.{mid}"), None)?;
        let rows: HashMap<String, Value> = rows.as_array().into_iter().flatten().filter(|d| js::truthy(&d["user_id"])).map(|d| (s(&d["id"]), d.clone())).collect();
        let ids: Vec<String> = { let mut st = self.st.lock().unwrap(); if !st.config["devices"].is_object() { st.config["devices"] = json!({}); } st.config["devices"].as_object().unwrap().keys().cloned().collect() };
        for id in &ids { if !rows.contains_key(id) { if let Some(o) = self.st.lock().unwrap().config["devices"].as_object_mut() { o.shift_remove(id); } self.leave(id); self.push.forget(id); } }
        for (id, row) in &rows { let known = { let mut st = self.st.lock().unwrap(); if st.config["devices"][id].is_object() { st.config["devices"][id]["name"] = row["name"].clone(); st.config["devices"][id]["pairedAt"] = row["paired_at"].clone(); true } else { false } }; if known { self.join(id); } }
        self.save(); Ok(())
    }
    // ── The websocket (Phoenix protocol, version 1.0.0) ──
    fn next_ref(&self) -> String { let mut st = self.st.lock().unwrap(); st.refs += 1; st.refs.to_string() }
    fn out(&self, v: Value) { if let Some(o) = &self.st.lock().unwrap().out { let _ = o.send(Out::Send(v.to_string())); } }
    fn open_socket(&self, sp: &Arc<Supa>) -> Result<()> {
        let ws = format!("{}/realtime/v1/websocket?apikey={}&vsn=1.0.0", sp.url.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1), sp.key);
        let (mut sock, _) = tungstenite::connect(ws.as_str())?;
        match sock.get_mut() { tungstenite::stream::MaybeTlsStream::Plain(t) => { let _ = t.set_read_timeout(Some(Duration::from_millis(200))); } tungstenite::stream::MaybeTlsStream::NativeTls(t) => { let _ = t.get_mut().set_read_timeout(Some(Duration::from_millis(200))); } _ => {} }
        let (tx, rx) = mpsc::channel::<Out>(); let era = { let mut st = self.st.lock().unwrap(); if let Some(o) = st.out.take() { let _ = o.send(Out::Close); } st.out = Some(tx); st.era += 1; for c in st.chans.values_mut() { c.joined = false; } st.era };
        let me = self.me.clone();
        std::thread::spawn(move || {
            let (mut beat, mut token_at) = (Instant::now(), Instant::now());
            loop {
                while let Ok(o) = rx.try_recv() { match o { Out::Send(t) => { if sock.send(tungstenite::Message::Text(t.into())).is_err() { break } } Out::Close => { let _ = sock.close(None); return } } }
                let Some(m) = me.upgrade() else { return };
                if beat.elapsed() > Duration::from_secs(25) { beat = Instant::now(); let r = m.next_ref(); let _ = sock.send(tungstenite::Message::Text(json!({ "topic": "phoenix", "event": "heartbeat", "payload": {}, "ref": r }).to_string().into())); }
                if token_at.elapsed() > Duration::from_secs(600) { token_at = Instant::now(); if let Some(sp) = m.supa() && let Ok(t) = sp.token() { let topics: Vec<String> = m.st.lock().unwrap().chans.values().map(|c| c.topic.clone()).collect(); for tp in topics { let _ = sock.send(tungstenite::Message::Text(json!({ "topic": format!("realtime:{tp}"), "event": "access_token", "payload": { "access_token": t }, "ref": m.next_ref() }).to_string().into())); } } }
                match sock.read() {
                    Ok(tungstenite::Message::Text(t)) => { if let Ok(v) = serde_json::from_str::<Value>(&t) { let m2 = m.clone(); std::thread::spawn(move || m2.on_socket(v)); } }
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                    Err(_) => { if m.st.lock().unwrap().era == era { let me2 = m.me.clone(); std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(5)); if let Some(m) = me2.upgrade() && m.st.lock().unwrap().era == era && let Some(sp) = m.supa() && m.open_socket(&sp).is_ok() { let ids: Vec<String> = m.st.lock().unwrap().chans.keys().cloned().collect(); for id in ids { m.send_join(&id); } m.set_state(None, None); } }); } return }
                }
            }
        });
        Ok(())
    }
    fn send_join(&self, id: &str) {
        let Some(sp) = self.supa() else { return }; let token = sp.token().unwrap_or_default(); let r = self.next_ref();
        self.out(json!({ "topic": format!("realtime:dispatch:{id}"), "event": "phx_join", "payload": { "config": { "broadcast": { "self": false, "ack": false }, "presence": { "key": "" }, "postgres_changes": [], "private": true }, "access_token": token }, "ref": r, "join_ref": r }));
    }
    fn join(&self, id: &str) {
        { let mut st = self.st.lock().unwrap(); if st.chans.contains_key(id) { return } let key = hex_to(&s(&st.config["devices"][id]["key"])); let topic = format!("dispatch:{id}"); st.chans.insert(id.into(), Chan { decoder: wire::Decoder::new(&key, &topic), key, topic, seen: HashMap::new(), joined: false, last_seen: 0 }); }
        self.send_join(id);
    }
    fn leave(&self, id: &str) { if self.st.lock().unwrap().chans.remove(id).is_some() { let r = self.next_ref(); self.out(json!({ "topic": format!("realtime:dispatch:{id}"), "event": "phx_leave", "payload": {}, "ref": r })); } }
    fn on_socket(&self, v: Value) {
        let topic = s(&v["topic"]); let Some(id) = topic.strip_prefix("realtime:dispatch:").map(String::from) else { return };
        match s(&v["event"]).as_str() {
            "phx_reply" => { let ok = v["payload"]["status"] == "ok"; if let Some(c) = self.st.lock().unwrap().chans.get_mut(&id) { c.joined = ok; } if !ok { eprintln!("mobile channel error {id}"); } self.set_state(None, None); }
            "phx_close" | "phx_error" => { if let Some(c) = self.st.lock().unwrap().chans.get_mut(&id) { c.joined = false; } self.set_state(None, None); }
            "broadcast" if v["payload"]["event"] == "m" => self.on_frame(&id, &v["payload"]["payload"]),
            _ => {}
        }
    }
    fn send_to(&self, id: &str, msg: &Value) -> Result<()> {
        let (key, topic) = { let st = self.st.lock().unwrap(); let c = st.chans.get(id).ok_or_else(|| anyhow!("gone"))?; (c.key.clone(), c.topic.clone()) };
        for payload in wire::encode(&key, &topic, msg)? { let r = self.next_ref(); self.out(json!({ "topic": format!("realtime:{topic}"), "event": "broadcast", "payload": { "type": "broadcast", "event": "m", "payload": payload }, "ref": r })); } Ok(())
    }
    fn on_frame(&self, id: &str, payload: &Value) {
        let msg = { let mut st = self.st.lock().unwrap(); let Some(c) = st.chans.get_mut(id) else { return }; match c.decoder.feed(payload) { Ok(Some(m)) => { c.last_seen = js::now(); m } Ok(None) => return, Err(e) => { eprintln!("mobile frame dropped {e}"); return } } };
        if msg["t"] == "hello" { let _ = self.send_to(id, &json!({ "t": "welcome", "id": msg["id"], "wire": PROTOCOL["wire"], "api": PROTOCOL["api"], "minApi": PROTOCOL["minApi"], "channels": PROTOCOL["channels"].as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()), "events": PROTOCOL["events"].as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()), "app": env!("CARGO_PKG_VERSION"), "machine": Self::machine_name() })); return }
        let (Some(mid), Some(ch)) = (msg["id"].as_str(), msg["ch"].as_str()) else { return }; if msg["t"] != "req" { return }
        { let now = js::now(); let mut st = self.st.lock().unwrap(); let Some(c) = st.chans.get_mut(id) else { return }; c.seen.retain(|_, at| now - *at <= 11 * 60_000); if c.seen.contains_key(mid) { return } c.seen.insert(mid.into(), now); }
        let reply = match self.api(ch, &msg["args"], id) { Ok(v) => json!({ "t": "res", "id": mid, "ok": true, "data": v }), Err(e) => json!({ "t": "res", "id": mid, "ok": false, "err": e.to_string() }) };
        if let Err(e) = self.send_to(id, &reply) { eprintln!("mobile reply failed {e}"); }
    }
    fn live(&self, id: &str) -> bool { self.st.lock().unwrap().chans.get(id).is_some_and(|c| c.joined && js::now() - c.last_seen < 45_000) }
    /// An event for every paired phone. Bursts of the same event collapse into one, sent with the latest data.
    fn event_lazy(&self, ch: &str, key: &str, data: Lazy) {
        if !PROTOCOL["events"].as_object().is_some_and(|o| o.contains_key(ch)) { return }
        let slot = { let mut st = self.st.lock().unwrap(); if st.chans.is_empty() { return } if let Some(p) = st.pending.get(key) { *p.lock().unwrap() = Some(data); return } let slot = Arc::new(Mutex::new(Some(data))); st.pending.insert(key.into(), slot.clone()); slot };
        let (me, key, ch) = (self.me.clone(), key.to_string(), ch.to_string());
        std::thread::spawn(move || { std::thread::sleep(EVENT_GAP); let Some(m) = me.upgrade() else { return }; m.st.lock().unwrap().pending.remove(&key);
            let value = match slot.lock().unwrap().take() { Some(Lazy::Value(v)) => v, Some(Lazy::Api(c, a)) => match m.api(&c, &a, "") { Ok(v) => v, Err(_) => return }, None => return };
            let ids: Vec<String> = m.st.lock().unwrap().chans.iter().filter(|(_, c)| c.joined).map(|(i, _)| i.clone()).collect(); for id in ids { let _ = m.send_to(&id, &json!({ "t": "evt", "ch": ch, "data": value })); } });
    }
    pub fn event(&self, ch: &str, data: Value) { self.event_lazy(ch, ch, Lazy::Value(data)) }
    pub fn event_api(&self, ch: &str, key: &str, api: &str, args: Value) { self.event_lazy(ch, key, Lazy::Api(api.into(), args)) }
    /// A tab's event: what the phones show changes.
    pub fn tab_event(&self, project: &str, open: bool, channel: &str, value: &Value) {
        if !open || self.st.lock().unwrap().chans.is_empty() { return }
        let (from, to) = (s(&value["from"]), s(&value["to"]));
        if channel == "message" && ((from == "boss" && to == "you") || (["you", "user"].contains(&from.as_str()) && to == "boss")) { self.event_api("chat:update", &format!("chat:{project}"), "chat:update", json!([project])); }
        if ["agent-action", "starting", "enlisted", "attention", "question", "activity"].contains(&channel) { self.event_lazy("agents:changed", &format!("agents:{project}"), Lazy::Value(json!({ "projectId": project }))); }
        if channel == "attention" || channel == "question" { self.event_lazy("approvals:changed", &format!("approvals:{project}"), Lazy::Value(json!({ "projectId": project }))); }
        if self.push.registered() > 0 && let Some(me) = self.me.upgrade() { let (p, c, v) = (project.to_string(), channel.to_string(), value.clone()); std::thread::spawn(move || me.push_for(&p, &c, &v)); }
    }
    /// Pushes to paired phones. Short plain text only: names and a few words, never file contents.
    fn push_for(&self, project_id: &str, channel: &str, value: &Value) {
        let b = js::basename(project_id); let project = if b.is_empty() { "Dispatch".to_string() } else { b }; let data = json!({ "projectId": project_id }); let live = |d: &str| self.live(d);
        let with = |screen: &str| { let mut d = data.clone(); d["screen"] = json!(screen); d };
        let approvals = || self.api("approvals:list", &json!([]), "").ok().and_then(|l| l.as_array().map(|a| a.len()));
        let text = s(&value["text"]);
        if channel == "message" && value["from"] == "boss" && value["to"] == "you" {
            let kind = if regex::Regex::new(r"(?i)(done|complete[d]?|finished|shipped)").unwrap().is_match(&js::cut(&text, 200)) { "done" } else { "boss" };
            let body = regex::Regex::new(r"!\[[^\]]*\]\([^)]*\)").unwrap().replace_all(&regex::Regex::new(r"^\[via [^\]]*\]\s*").unwrap().replace(&text, ""), "").to_string(); let body = js::cut(&body, 140);
            self.push.notify(kind, &json!({ "title": format!("Boss · {project}"), "body": if body.is_empty() { "New message".into() } else { body }, "data": with("chat") }), self.auth(), &live);
        } else if channel == "message" && value["from"] == "dispatch" && value["to"] == "you" && text.contains("exited unexpectedly") {
            self.push.notify("error", &json!({ "title": format!("Agent stopped · {project}"), "body": js::cut(&text, 100), "data": with("agents") }), self.auth(), &live);
        } else if channel == "question" && js::truthy(&value["question"]) {
            self.push.notify("approval", &json!({ "title": format!("{} needs you", s(&value["name"])), "body": format!("{project}: waiting for your answer"), "badge": approvals(), "data": with("approvals") }), self.auth(), &live);
        } else if channel == "attention" && js::truthy(&value["reason"]) && value["reason"] != "Exited" {
            self.push.notify("approval", &json!({ "title": format!("{} needs you", s(&value["name"])), "body": format!("{project}: {}", js::cut(&s(&value["reason"]), 80)), "badge": approvals(), "data": with("approvals") }), self.auth(), &live);
        } else if channel == "outputs" && let Some(list) = value.as_array() {
            let ids: Vec<String> = list.iter().map(|o| [&o["id"], &o["file"], &o["path"]].iter().map(|x| s(x)).find(|x| !x.is_empty()).unwrap_or_default()).collect();
            let seen = self.pushed.lock().unwrap().insert(project_id.into(), ids.clone()); let Some(seen) = seen else { return };
            let fresh: Vec<&Value> = list.iter().zip(&ids).filter(|(_, id)| !seen.contains(id)).map(|(o, _)| o).collect();
            if !fresh.is_empty() { let one = &fresh[0]; let name = if js::truthy(&one["name"]) { s(&one["name"]) } else { js::basename(&[&one["file"], &one["path"]].iter().map(|x| s(x)).find(|x| !x.is_empty()).unwrap_or_default()) };
                self.push.notify("output", &json!({ "title": format!("New output · {project}"), "body": if fresh.len() > 1 { format!("{} new files", fresh.len()) } else if name.is_empty() { "New file".into() } else { js::cut(&name, 80) }, "data": with("outputs") }), self.auth(), &live); }
        }
    }
    pub fn pair(&self) -> Result<Value> {
        if self.st.lock().unwrap().state != "online" { bail!("Connect to Supabase first") }
        self.drop_pairing(); let sp = self.supa().ok_or_else(|| anyhow!("Connect to Supabase first"))?;
        let code = wire::b64u(&wire::rand_bytes::<18>()); let key = wire::rand_bytes::<32>(); let expires_at = js::iso(js::now() + PAIR_TTL.as_millis() as i64);
        let mid = s(&self.st.lock().unwrap().config["machineId"]); let hash = hex(&sha2::Sha256::digest(code.as_bytes()));
        let r = sp.rest("POST", "dispatch_devices?select=id", Some(json!({ "machine_id": mid, "code_hash": hash, "expires_at": expires_at })))?; let device = s(&r[0]["id"]);
        let c = self.st.lock().unwrap().config.clone();
        let q: String = url::form_urlencoded::Serializer::new(String::new()).append_pair("u", &s(&c["url"])).append_pair("k", &s(&c["key"])).append_pair("d", &device).append_pair("c", &code).append_pair("e", &wire::b64u(&key)).append_pair("m", &Self::machine_name()).append_pair("v", &PROTOCOL["wire"].to_string()).finish();
        let link = format!("dispatch-mobile://pair?{q}");
        self.st.lock().unwrap().pairing = Some(Pairing { device: device.clone(), key: hex(&key), expires_at, qr: qr_png(&link).unwrap_or_default(), link, started: Instant::now() });
        let me = self.me.clone(); std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(2)); let Some(m) = me.upgrade() else { return }; let Some(sp) = m.supa() else { return };
            let (dev, started) = match m.st.lock().unwrap().pairing.as_ref() { Some(p) if p.device == device => (p.device.clone(), p.started), _ => return };
            if started.elapsed() > PAIR_TTL { m.drop_pairing(); let _ = sp.rest("DELETE", &format!("dispatch_devices?id=eq.{dev}"), None); return }
            if let Ok(row) = sp.first(&format!("dispatch_devices?select=id,name,paired_at,user_id&id=eq.{dev}")) && js::truthy(&row["user_id"]) {
                { let mut st = m.st.lock().unwrap(); let key = st.pairing.as_ref().map(|p| p.key.clone()).unwrap_or_default(); if !st.config["devices"].is_object() { st.config["devices"] = json!({}); } st.config["devices"][s(&row["id"])] = json!({ "key": key, "name": row["name"], "pairedAt": row["paired_at"] }); }
                m.save(); m.drop_pairing(); m.join(&s(&row["id"])); m.set_state(Some("online"), None); return
            }
        });
        self.set_state(Some("online"), None); Ok(self.status())
    }
    fn drop_pairing(&self) { self.st.lock().unwrap().pairing = None; }
    pub fn cancel_pairing(&self) -> Value {
        let dead = self.st.lock().unwrap().pairing.take().map(|p| p.device);
        if let (Some(d), Some(sp)) = (dead, self.supa()) { let _ = sp.rest("DELETE", &format!("dispatch_devices?id=eq.{d}&user_id=is.null"), None); }
        self.set_state(None, None); self.status()
    }
    pub fn revoke(&self, id: &str) -> Value {
        self.leave(id); self.push.forget(id); if let Some(o) = self.st.lock().unwrap().config["devices"].as_object_mut() { o.shift_remove(id); } self.save();
        if let Some(sp) = self.supa() { let _ = sp.rest("DELETE", &format!("dispatch_devices?id=eq.{id}"), None); }
        self.set_state(None, None); self.status()
    }
    pub fn setup(&self, url: &str, key: &str) -> Result<Value> {
        let url = js::trim(url).trim_end_matches('/').to_string(); let key = js::trim(key).to_string();
        if !regex::Regex::new(r"^https://[\w.-]+(:\d+)?$").unwrap().is_match(&url) && !regex::Regex::new(r"^http://(127\.0\.0\.1|localhost)(:\d+)?$").unwrap().is_match(&url) { bail!("Enter your project URL, like https://abcd.supabase.co") }
        if key.len() < 20 { bail!("Enter the project's anon or publishable key") }
        let role = key.split('.').nth(1).and_then(|p| { use base64::Engine as _; base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(p.trim_end_matches('=')).or_else(|_| base64::engine::general_purpose::STANDARD.decode(p)).ok() }).and_then(|b| serde_json::from_slice::<Value>(&b).ok()).map(|v| s(&v["role"])).unwrap_or_default();
        if key.contains("service_role") || key.starts_with("sb_secret_") || role == "service_role" { bail!("That is the secret key. Use the anon or publishable key: the secret key must never leave the server.") }
        let same = s(&self.st.lock().unwrap().config["url"]) == url;
        if !same { self.stop(); self.st.lock().unwrap().config = json!({ "url": url, "key": key }); let _ = std::fs::remove_file(self.dir.join("mobile-session.json")); } else { self.st.lock().unwrap().config["key"] = json!(key); }
        self.save(); Ok(self.connect())
    }
    pub fn stop(&self) { let mut st = self.st.lock().unwrap(); st.pairing = None; st.chans.clear(); st.era += 1; if let Some(o) = st.out.take() { let _ = o.send(Out::Close); } drop(st); *self.supa.lock().unwrap() = None; }
    pub fn forget(&self) -> Value { self.stop(); self.st.lock().unwrap().config = json!({}); self.save(); let _ = std::fs::remove_file(self.dir.join("mobile-session.json")); self.st.lock().unwrap().schema_ok = false; self.set_state(Some("off"), Some("")); self.status() }

    // ── The API a phone may call (protocol.json), each mapped onto the desktop's own channels ──
    fn tab_id(&self, project: &Value) -> Option<u64> { let p = s(project); if p.is_empty() { return None } (self.call)("tabs:list", json!([])).ok()?["tabs"].as_array()?.iter().find(|t| s(&t["path"]) == p)?["id"].as_u64() }
    fn on(&self, project: &Value, ch: &str, args: Value) -> Result<Value> { match self.tab_id(project) { Some(id) => (self.call)(&format!("tab:{id}|{ch}"), args), None => (self.call)(ch, args) } }
    fn map_tabs(raw: &Value) -> Value {
        let list: Vec<&Value> = raw["tabs"].as_array().into_iter().flatten().filter(|t| js::truthy(&t["path"])).collect();
        json!({ "open": list.iter().map(|t| { let p = s(&t["path"]); json!({ "path": p, "name": if js::truthy(&t["name"]) { s(&t["name"]) } else { p.split(['\\', '/']).next_back().filter(|x| !x.is_empty()).unwrap_or("project").to_string() }, "agentsWorking": t["working"].as_i64().unwrap_or(0) }) }).collect::<Vec<_>>(),
            "active": list.iter().find(|t| t["active"] == json!(true)).or(list.first()).map(|t| s(&t["path"])).unwrap_or_default(), "recent": [] })
    }
    fn hhmm(t: &Value) -> String { let ms = t.as_f64().or_else(|| t.as_str().and_then(|x| x.parse::<jiff::Timestamp>().ok()).map(|x| x.as_millisecond() as f64)).unwrap_or(js::now() as f64); jiff::Timestamp::from_millisecond(ms as i64).ok().map(|x| x.to_zoned(jiff::tz::TimeZone::system()).strftime("%H:%M").to_string()).unwrap_or_default() }
    fn ago(t: &Value) -> String { let ms = t.as_f64().or_else(|| t.as_str().and_then(|x| x.parse::<jiff::Timestamp>().ok()).map(|x| x.as_millisecond() as f64)); let Some(ms) = ms else { return "now".into() }; let s = ((js::now() as f64 - ms) / 1000.).max(0.); if s < 60. { "now".into() } else if s < 3600. { format!("{}m", (s / 60.).round()) } else if s < 86400. { format!("{}h", (s / 3600.).round()) } else { format!("{}d", (s / 86400.).round()) } }
    fn map_chat(m: &Value) -> Value { json!({ "id": if m["id"].is_string() { s(&m["id"]) } else { js::lit(m.get("time")) }, "sender": if m["from"] == "boss" { "boss" } else { "user" }, "time": Self::hhmm(&m["time"]), "text": regex::Regex::new(r"^\[via (?:Telegram|Mobile)[^\]]*\]\s*").unwrap().replace(&s(&m["text"]), "").to_string() }) }
    fn map_schedules(raw: &Value) -> Value { raw.as_array().into_iter().flatten().map(|x| { let paused = x["paused"].as_bool().unwrap_or(x["status"] == "paused"); let mut o = json!({ "id": s(&x["id"]), "title": if js::truthy(&x["title"]) { s(&x["title"]) } else { s(&x["name"]) }, "cron": if js::truthy(&x["cron"]) { s(&x["cron"]) } else { s(&x["every"]) }, "paused": paused, "nextRun": str_or(&x["nextRun"], if paused { "Paused" } else { "Soon" }) }); if js::truthy(&x["lastRun"]) { o["lastRun"] = json!(js::lit(x.get("lastRun"))); } if x["runs"].is_number() { o["runs"] = x["runs"].clone(); } o }).collect::<Vec<_>>().into() }
    fn map_outputs(raw: &Value) -> Vec<Value> {
        let media = regex::Regex::new(r"(?i)\.(png|jpe?g|webp|gif|mp4|mov|mp3|wav|m4a)$").unwrap();
        let l: Vec<&Value> = raw.as_array().into_iter().flatten().filter(|o| ["image", "video", "audio"].contains(&s(&o["kind"]).as_str()) || (o["kind"] == "file" && media.is_match(&s(&o["file"])))).collect();
        l[l.len().saturating_sub(100)..].iter().rev().enumerate().map(|(i, o)| { let file = if js::truthy(&o["file"]) { s(&o["file"]) } else { s(&o["path"]) }; let ext = js::ext(&file).to_lowercase(); let k = s(&o["kind"]);
            let kind = if ["image", "video", "audio"].contains(&k.as_str()) { k } else if regex::Regex::new(r"\.(png|jpe?g|webp|gif)$").unwrap().is_match(&ext) { "image".into() } else if regex::Regex::new(r"\.(mp4|mov)$").unwrap().is_match(&ext) { "video".into() } else { "audio".into() };
            json!({ "id": if js::truthy(&o["id"]) { s(&o["id"]) } else if !file.is_empty() { file.clone() } else { i.to_string() }, "agentName": str_or(&o["agent"], "boss"), "title": if js::truthy(&o["name"]) { s(&o["name"]) } else { let b = js::basename(&file); if b.is_empty() { "Output".into() } else { b } }, "kind": kind, "assetKey": file, "createdAt": if js::truthy(&o["time"]) { Self::ago(&o["time"]) } else { String::new() } }) }).collect()
    }
    fn small_icon(v: &Value) -> Value { let Some(x) = v.as_str() else { return if js::truthy(v) { v.clone() } else { json!("") } }; if x.starts_with("data:image/") || x.to_lowercase().starts_with("https://") { return json!(x) } match std::fs::metadata(x) { Ok(m) if m.is_file() && m.len() <= 2 * 1024 * 1024 => json!(super::app::image_url(x, 96).unwrap_or_default()), _ => json!("") } }
    fn svg_uri(svg: &str) -> Value { if svg.is_empty() { Value::Null } else { use base64::Engine as _; json!(format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(svg))) } }
    fn plugin_icon(key: &str) -> Value { if key.is_empty() { return Value::Null } let m = &MCP_ICONS[key]; if !m.is_object() { return Value::Null } if js::truthy(&m["src"]) { return m["src"].clone() } if js::truthy(&m["svg"]) { return Self::svg_uri(&s(&m["svg"])) } if js::truthy(&m["d"]) { return Self::svg_uri(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><path fill=\"{}\" d=\"{}\"/></svg>", if js::truthy(&m["color"]) { s(&m["color"]) } else { "#F5F5F7".into() }, s(&m["d"]))) } Value::Null }
    fn agents(&self, p: &Value) -> Result<Value> {
        let info = self.on(p, "info", json!([]))?; let ops = info["operations"].as_array().cloned().unwrap_or_default(); let op = ops.iter().find(|o| !js::truthy(&o["ended"])).or(ops.first()).cloned().unwrap_or(Value::Null);
        let mut live: HashMap<String, &str> = HashMap::new(); if let Ok(att) = self.on(p, "attention:list", json!([])) { for n in att.as_object().into_iter().flatten().map(|(k, _)| k.clone()) { live.insert(n, "attention"); } }
        let list = op["agents"].as_array().cloned().unwrap_or_default();
        for a in &list { let n = s(&a["name"]); if !live.contains_key(&n) && !js::truthy(&a["stopped"]) && self.on(p, "agent:working", json!([n])).is_ok_and(|w| js::truthy(&w)) { live.insert(n, "working"); } }
        const PALETTE: [&str; 5] = ["#27324A", "#23382E", "#6B2E22", "#333842", "#4F3833"];
        Ok(list.iter().enumerate().map(|(i, a)| { let name = str_or(&a["name"], "agent"); let t = &a["template"]; let st = live.get(&name).copied();
            let mut o = json!({ "id": name, "name": name, "initial": name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "A".into()), "color": PALETTE[i % 5], "provider": str_or(&t["provider"], "claude"), "model": if js::truthy(&a["model"]) { s(&a["model"]) } else if js::truthy(&t["model"]) { s(&t["model"]) } else { "default".into() } });
            if js::truthy(&t["effort"]) { o["effort"] = t["effort"].clone(); } if js::truthy(&t["permission"]) { o["permission"] = t["permission"].clone(); }
            o["status"] = json!(if js::truthy(&a["stopped"]) { "idle" } else if st == Some("attention") { "waiting" } else if st == Some("working") { "working" } else { "idle" }); o["elapsed"] = json!("live"); o["task"] = json!(str_or(&t["description"], "")); o["terminalTail"] = json!([]); o }).collect::<Vec<_>>().into())
    }
    fn approvals(&self, p: &Value) -> Value {
        let q = self.on(p, "questions:list", json!([])).unwrap_or(json!({})); let att = self.on(p, "attention:list", json!([])).unwrap_or(json!({})); let mut out = vec![];
        for (name, question) in q.as_object().into_iter().flatten() { out.push(json!({ "id": format!("q:{name}"), "agentName": name, "command": "question", "reason": ([s(&question["questions"][0]["question"]), s(&question["text"])].into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| "Waiting for an answer".into())), "dangerous": false, "createdAt": "now" })); }
        for (name, reason) in att.as_object().into_iter().flatten() { if q[name].is_null() { let r = js::lit(Some(reason)); out.push(json!({ "id": format!("att:{name}"), "agentName": name, "command": r, "reason": r, "dangerous": false, "createdAt": "now" })); } }
        out.into()
    }
    fn api(&self, ch: &str, args: &Value, device: &str) -> Result<Value> {
        if ch == "chat:update" { let p = arg(args, 0); return Ok(json!({ "projectId": s(&p), "messages": self.api("chat:list", &json!([null, p]), device)? })) }
        if ch == "tabs:changed" { return self.api("tabs:list", &json!([]), device) }
        if !PROTOCOL["channels"].as_object().is_some_and(|o| o.contains_key(ch)) { bail!("Not available on this desktop: {ch}") }
        let a = |i: usize| arg(args, i); let call = |c: &str, x: Value| (self.call)(c, x);
        Ok(match ch {
            "tabs:list" => Self::map_tabs(&call("tabs:list", json!([]))?),
            "tabs:switch" => { let id = self.tab_id(&a(0)).ok_or_else(|| anyhow!("Project is not open"))?; call("tabs:activate", json!([id]))?; Self::map_tabs(&call("tabs:list", json!([]))?) }
            "tabs:open" => { call("tabs:open", json!([s(&a(0))]))?; Self::map_tabs(&call("tabs:list", json!([]))?) }
            "tabs:close" => { if let Some(id) = self.tab_id(&a(0)) { call("tabs:close", json!([id]))?; } Self::map_tabs(&call("tabs:list", json!([]))?) }
            "chat:list" => self.on(&a(1), "chat:recent", json!([80]))?.as_array().into_iter().flatten().map(Self::map_chat).collect::<Vec<_>>().into(),
            "chat:send" => { let t = js::trim(&s(&a(0))).to_string(); if t.is_empty() { bail!("Empty message") } self.on(&a(1), "send", json!(["boss", format!("[via Mobile] {t}")]))?; self.on(&a(1), "chat:recent", json!([80]))?.as_array().into_iter().flatten().map(Self::map_chat).collect::<Vec<_>>().into() }
            "overview:agents" => self.agents(&a(1))?,
            "overview:agentSetting" => { let c = match s(&a(1)).as_str() { "model" => "agent:set-model", "effort" => "agent:set-effort", "permission" => "agent:set-permission", _ => bail!("Unknown setting") }; self.on(&a(3), c, json!([js::lit(Some(&a(0))), js::lit(Some(&a(2))), "phone"]))?; self.agents(&a(3))? }
            "overview:agentAction" => { let act = s(&a(1)); if act != "stop" && act != "restart" { bail!("Unknown action") } self.on(&a(2), "agent:action", json!([js::lit(Some(&a(0))), act]))?; self.agents(&a(2))? }
            "overview:tasks" => self.on(&a(1), "tasks:list", json!([]))?.as_array().into_iter().flatten().enumerate().map(|(i, t)| { let owner = [&t["owner"], &t["agent"]].iter().map(|x| s(x)).find(|x| !x.is_empty()).unwrap_or_else(|| "boss".into()); let st = s(&t["status"]); json!({ "id": str_or(&t["id"], &format!("t-{i}")), "title": ([&t["subject"], &t["title"]].iter().map(|x| s(x)).find(|x| !x.is_empty()).unwrap_or_else(|| "Task".into())), "agentId": owner, "agentName": owner, "status": if st == "done" || st == "completed" { "done" } else if st == "waiting" || st == "blocked" { "waiting" } else { "working" }, "age": if js::truthy(&t["updatedAt"]) { Self::ago(&t["updatedAt"]) } else { "now".into() } }) }).collect::<Vec<_>>().into(),
            "overview:messages" => { let l = self.on(&a(1), "chat:recent", json!([200]))?.as_array().cloned().unwrap_or_default(); l[l.len().saturating_sub(50)..].iter().rev().map(|m| json!({ "id": s(&m["id"]), "from": s(&m["from"]), "to": s(&m["to"]), "time": Self::hhmm(&m["time"]), "text": s(&m["text"]) })).collect::<Vec<_>>().into() }
            "overview:agentActivity" => self.activity(&s(&a(0)), &a(1), &a(2), &a(3))?,
            "approvals:list" => self.approvals(&Value::Null),
            "approvals:resolve" => { let id = js::lit(Some(&a(0))); let Some(name) = id.strip_prefix("q:") else { bail!("Only questions can be answered from the phone") }; self.on(&a(2), "question:answer", json!([name, { "label": if a(1) == "no" { "No" } else { "Yes" } }]))?; self.approvals(&a(2)) }
            "providers:list" => { let list = call("providers:list", json!([]))?; let usage = call("usage:get", json!([])).unwrap_or(json!({})); let mut by: HashMap<String, Vec<Value>> = HashMap::new(); for u in usage.as_object().into_iter().flatten().map(|(_, u)| u) { if js::truthy(&u["provider"]) { by.entry(s(&u["provider"])).or_default().push(json!({ "plan": u["plan"], "updatedAt": s(&u["updatedAt"]), "windows": if u["windows"].is_array() { u["windows"].clone() } else { json!([]) } })); } }
                list.as_array().into_iter().flatten().map(|p| { let id = s(&p["id"]); let svg = super::engine_browser::provider_svg(&id); json!({ "id": id, "icon": if svg.is_empty() { Value::Null } else { json!(svg) }, "iconUri": Self::svg_uri(&svg), "models": call("providers:models", json!([id])).ok().filter(|m| m.is_array()).unwrap_or(json!([])), "usage": by.get(&id).cloned().unwrap_or_default() }) }).collect::<Vec<_>>().into() }
            "servers:list" => { let list = call("servers:list", json!([]))?; let vpns = call("vpns:list", json!([])).unwrap_or(json!([])); let by: HashMap<String, Value> = vpns.as_array().into_iter().flatten().map(|v| (s(&v["id"]), v.clone())).collect();
                list.as_array().into_iter().flatten().map(|x| { let vpn = by.get(&s(&x["vpnId"])).filter(|_| js::truthy(&x["vpnId"])); let auth = if js::truthy(&x["key"]) { if js::truthy(&x["hasPassphrase"]) { "SSH key + passphrase" } else { "SSH key" } } else if js::truthy(&x["hasPassword"]) { "Password" } else { "SSH agent" };
                    let mut o = json!({ "id": s(&x["id"]), "name": s(&x["name"]), "host": s(&x["host"]), "port": x["port"].as_f64().filter(|n| *n != 0.).unwrap_or(22.), "user": s(&x["user"]), "note": s(&x["note"]), "icon": Self::small_icon(&x["icon"]), "access": if x["access"] == "on" || x["access"] == "ask" { x["access"].clone() } else { json!("off") }, "authType": auth });
                    if let Some(v) = vpn { o["vpnName"] = json!(s(&v["name"])); o["vpnType"] = json!(s(&v["type"])); } o }).collect::<Vec<_>>().into() }
            "outputs:list" => Self::map_outputs(&call("outputs:list", json!([]))?).into(),
            "outputs:media" => { let id = js::lit(Some(&a(0))); let Some(item) = Self::map_outputs(&call("outputs:list", json!([]))?).into_iter().find(|o| s(&o["id"]) == id) else { return Ok(Value::Null) }; if item["kind"] != "image" { return Ok(Value::Null) }
                let f = s(&item["assetKey"]); match std::fs::metadata(&f) { Ok(m) if m.is_file() && m.len() <= 40 * 1024 * 1024 => {} _ => return Ok(Value::Null) }
                let Ok(img) = image::open(&f) else { return Ok(Value::Null) }; let img = if img.width() > 1600 { img.resize(1600, u32::MAX, image::imageops::FilterType::Triangle) } else { img }; let mut out = std::io::Cursor::new(vec![]); let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82).encode_image(&img.to_rgb8()); use base64::Engine as _; json!(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(out.get_ref()))) }
            "brain:skills" => { let r = call("skills:list", json!([]))?; if r.is_array() { r } else if r["skills"].is_array() { r["skills"].clone() } else { json!([]) } }
            "brain:templates" => { let r = call("templates:list", json!([]))?; let l = if r.is_array() { r } else { r["items"].clone() }; l.as_array().into_iter().flatten().map(|t| { let mut o = json!({ "name": s(&t["name"]), "provider": s(&t["provider"]), "scope": str_or(&t["scope"], "project") }); if js::truthy(&t["model"]) { o["model"] = t["model"].clone(); } if js::truthy(&t["description"]) { o["description"] = t["description"].clone(); } o }).collect::<Vec<_>>().into() }
            "brain:memory" => { let r = call("memory:get", json!([]))?; r["scopes"].as_object().into_iter().flatten().flat_map(|(_, sc)| sc["entities"].as_array().cloned().unwrap_or_default()).map(|e| json!({ "name": s(&e["name"]), "entityType": s(&e["entityType"]), "observations": e["observations"].as_array().into_iter().flatten().map(|o| if o.is_string() { o.clone() } else { json!(s(&o["text"])) }).collect::<Vec<_>>() })).collect::<Vec<_>>().into() }
            "more:schedules" => Self::map_schedules(&call("schedules:list", json!([]))?),
            "more:toggleSchedule" => { let id = s(&a(0)); let list = Self::map_schedules(&call("schedules:list", json!([]))?); let x = list.as_array().and_then(|l| l.iter().find(|x| s(&x["id"]) == id).cloned()).ok_or_else(|| anyhow!("Schedule not found"))?; Self::map_schedules(&call("schedules:status", json!([id, if x["paused"] == json!(true) { "active" } else { "paused" }]))?) }
            "more:runSchedule" => { call("schedules:run-now", json!([js::lit(Some(&a(0)))]))?; Self::map_schedules(&call("schedules:list", json!([]))?) }
            "extensions:tools" => call("custom-tools:list", json!([]))?.as_array().into_iter().flatten().map(|t| json!({ "id": s(&t["id"]), "name": s(&t["name"]), "note": s(&t["note"]), "page": s(&t["page"]), "autostart": js::truthy(&t["autostart"]), "running": js::truthy(&t["running"]) })).collect::<Vec<_>>().into(),
            "extensions:restartTool" => { call("custom-tools:start", json!([js::lit(Some(&a(0)))]))?; return self.api("extensions:tools", &json!([]), device) }
            "extensions:plugins" => call("connectors:list", json!([]))?["connections"].as_array().into_iter().flatten().map(|c| { let id = s(&c["id"]); let icon = [Self::plugin_icon(&s(&c["icon"])), Self::plugin_icon(&s(&c["catalog"])), Self::plugin_icon(id.split("__").next().unwrap_or(""))].into_iter().find(|x| !x.is_null()).unwrap_or(Value::Null); json!({ "id": id, "name": s(&c["name"]), "url": s(&c["url"]), "auth": s(&c["auth"]), "status": str_or(&c["status"], "connected"), "addedAt": c["addedAt"].as_f64().unwrap_or(0.), "icon": if js::truthy(&c["icon"]) { c["icon"].clone() } else { Value::Null }, "iconUri": icon }) }).collect::<Vec<_>>().into(),
            "extensions:catalog" => { let r = call("connectors:catalog", json!([]))?; json!({ "groups": if r["groups"].is_array() { r["groups"].clone() } else { json!([]) }, "items": r["items"].as_array().into_iter().flatten().map(|i| { let mut o = i.clone(); o["icon"] = Self::small_icon(&i["icon"]); o["iconUri"] = [Self::plugin_icon(&s(&i["icon"])), Self::plugin_icon(&s(&i["id"]))].into_iter().find(|x| !x.is_null()).unwrap_or(Value::Null); o }).collect::<Vec<_>>() }) }
            "extensions:connectPlugin" => call("connectors:connect", json!([a(0)]))?,
            "push:register" => self.push.register(device, &a(0))?,
            _ => bail!("Not available on this desktop: {ch}"),
        })
    }
    fn activity(&self, id: &str, cursor: &Value, limit: &Value, p: &Value) -> Result<Value> {
        let max = limit.as_f64().filter(|n| *n != 0.).unwrap_or(60.).clamp(1., 100.) as usize;
        let info = self.on(p, "info", json!([])).unwrap_or(Value::Null); let msgs = self.on(p, "chat:recent", json!([200])).unwrap_or(json!([])); let working = self.on(p, "agent:working", json!([id])).is_ok_and(|w| js::truthy(&w));
        let ops = info["operations"].as_array().cloned().unwrap_or_default(); let op = ops.iter().find(|o| !js::truthy(&o["ended"])).or(ops.first()).cloned().unwrap_or(Value::Null);
        let agent = op["agents"].as_array().and_then(|l| l.iter().find(|x| s(&x["name"]) == id).cloned()).unwrap_or(Value::Null);
        let task = [s(&agent["template"]["description"]), s(&op["name"])].into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| "Session".into()); let provider = s(&agent["template"]["provider"]);
        let steps = if !provider.is_empty() && js::truthy(&agent["sessionId"]) { super::activity::read_steps(&provider, &s(&info["workspace"]), &s(&agent["sessionId"]), agent["accountDir"].as_str(), 180) } else { vec![] };
        let mut events: Vec<Value> = steps.iter().enumerate().map(|(i, x)| { let text = s(&x["text"]); let time = if js::truthy(&x["time"]) { Self::ago(&x["time"]) } else { String::new() }; let eid = format!("{id}-step-{i}");
            match s(&x["kind"]).as_str() {
                "tool" => { let (title, command) = match text.find(" · ") { Some(k) if k > 0 => (text[..k].to_string(), Some(text[k + 3..].to_string())), _ => (if text.is_empty() { "Tool".into() } else { text.clone() }, None) }; let mut o = json!({ "id": eid, "kind": "tool", "task": task, "title": title, "time": time }); if let Some(c) = command { o["command"] = json!(c); } o }
                "thinking" => { let mut o = json!({ "id": eid, "kind": "thinking", "task": task, "title": "Thinking", "time": time }); if !text.is_empty() { o["text"] = json!(text); } o }
                _ => { let first = js::cut(js::trim(text.split('\n').next().unwrap_or("")), 80); let mut o = json!({ "id": eid, "kind": "message", "task": task, "title": if first.is_empty() { "Message".into() } else { first }, "time": time }); if !text.is_empty() { o["text"] = json!(text); } o }
            } }).collect();
        if events.is_empty() && let Some(l) = msgs.as_array() {
            let mine: Vec<&Value> = l.iter().filter(|m| s(&m["from"]) == id || s(&m["to"]) == id).collect();
            for (i, m) in mine[mine.len().saturating_sub(180)..].iter().enumerate() { let incoming = s(&m["to"]) == id; events.push(json!({ "id": format!("{id}-msg-{}", str_or(&m["id"], &i.to_string())), "kind": "message", "task": task, "title": if incoming { format!("{} → {id}", str_or(&m["from"], "user")) } else { format!("{id} → {}", str_or(&m["to"], "boss")) }, "time": if js::truthy(&m["time"]) { Self::ago(&m["time"]) } else { String::new() }, "direction": if incoming { "in" } else { "out" }, "peer": if incoming { s(&m["from"]) } else { s(&m["to"]) }, "text": s(&m["text"]) })); }
        }
        if working && let Some(last) = events.last_mut() { last["live"] = json!(true); if s(&last["time"]).is_empty() { last["time"] = json!("now"); } }
        let end = cursor.as_f64().map_or(events.len(), |c| (c.max(0.) as usize).min(events.len())); let start = end.saturating_sub(max);
        Ok(json!({ "events": events[start..end], "nextCursor": if start > 0 { json!(start) } else { Value::Null } }))
    }
}
fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }
fn hex_to(h: &str) -> Vec<u8> { (0..h.len() / 2).filter_map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()).collect() }
/// The pairing link as a QR code picture (a data: URL), black on white, 320 px.
fn qr_png(text: &str) -> Option<String> {
    let code = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M).ok()?; let w = code.width(); let colors = code.to_colors(); let modules = w + 2; let scale = (320 / modules as u32).max(1); let size = modules as u32 * scale;
    let img = image::GrayImage::from_fn(size, size, |x, y| { let (mx, my) = ((x / scale) as i64 - 1, (y / scale) as i64 - 1); let dark = mx >= 0 && my >= 0 && (mx as usize) < w && (my as usize) < w && colors[my as usize * w + mx as usize] == qrcode::Color::Dark; image::Luma([if dark { 0 } else { 255 }]) });
    let mut out = std::io::Cursor::new(vec![]); image::DynamicImage::ImageLuma8(img).write_to(&mut out, image::ImageFormat::Png).ok()?; use base64::Engine as _; Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(out.get_ref())))
}
