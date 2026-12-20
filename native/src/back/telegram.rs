//! Telegram bridge: the user talks to the boss from their phone through their own bot. No server: Dispatch long-polls the Bot API
//! while it runs. Config in ~/.dispatch/telegram.json. Linking: the user opens t.me/<bot>?start=<one-time code>; the chat that sends
//! that code becomes the only allowed chat.
use super::{js, net};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Value, json};
use std::{fs, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, Ordering}}, time::Duration};

static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{5,}:[A-Za-z0-9_-]{30,}$").unwrap());
pub fn looks_like_token(t: &str) -> bool { TOKEN.is_match(js::trim(t)) }

/// What the bridge asks of Dispatch. A command answer is text, or { text, buttons }; None lets the message through to the boss.
pub type OnMessage = dyn Fn(&str, Vec<Value>, &str) -> Result<()> + Send + Sync;
pub type OnCommand = dyn Fn(&str, &str) -> Result<Option<Value>> + Send + Sync;
pub type OnButton = dyn Fn(&str, &Value) -> Result<Option<Value>> + Send + Sync;
pub struct Hooks { pub message: Box<OnMessage>, pub command: Box<OnCommand>, pub button: Box<OnButton>, pub commands: Vec<(String, String)>, pub log: Box<dyn Fn(&str) + Send + Sync> }

/// The most an agent's answer may take on the phone: letters and lines.
pub const PHONE: (usize, usize) = (500, 8);
/// An agent's answer as a chat message: no code blocks, tables, pictures or Markdown signs, and short. True when something
/// was left out, so that the rest can be offered.
pub fn phone(text: &str) -> (String, bool) { plain(text, false) }
/// The same answer whole, for a user who asked for it: code and the words of tables stay, only the signs go.
pub fn whole(text: &str) -> String { plain(text, true).0 }
/// An agent starts an answer with [long] when the user asked for a long one. The mark itself is never shown.
pub fn asked_long(text: &str) -> (bool, &str) { let t = text.trim_start(); match t.get(..6) { Some(m) if m.eq_ignore_ascii_case("[long]") => (true, t[6..].trim_start()), _ => (false, text) } }
fn plain(text: &str, all: bool) -> (String, bool) {
    static RE: std::sync::LazyLock<[Regex; 5]> = std::sync::LazyLock::new(|| [r"!\[[^\]]*\]\([^)]*\)", r"\[([^\]]+)\]\((https?://[^)\s]+)\)", r"\[([^\]]+)\]\([^)]*\)", r"\*\*([^*]+)\*\*|__([^_]+)__|`([^`]+)`", r"^\s*(?:#{1,6}\s+|>\s?)+"].map(|r| Regex::new(r).unwrap()));
    let mut out: Vec<String> = vec![]; let mut code = false; let mut left = false;
    for l in text.lines() {
        let x = l.trim(); if x.starts_with("```") || x.starts_with("~~~") { code = !code; left = true; continue } if code { if all { out.push(l.to_string()); } continue }
        if x.starts_with('|') { left = true; if all && !x.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) { out.push(x.trim_matches('|').split('|').map(|c| RE[3].replace_all(c.trim(), "$1$2$3").into_owned()).collect::<Vec<_>>().join(" · ")); } continue }
        if x.len() > 2 && x.chars().all(|c| matches!(c, '-' | '*' | '_')) { continue }
        let l = RE[4].replace(l, ""); let l = RE[0].replace_all(&l, |_: &regex::Captures| { left = true; "" }); let l = RE[1].replace_all(&l, "$1 ($2)"); let l = RE[2].replace_all(&l, "$1"); let l = RE[3].replace_all(&l, "$1$2$3").trim().to_string();
        if l.is_empty() && out.last().is_none_or(|p| p.is_empty()) { continue } out.push(l);
    }
    while out.last().is_some_and(|l| l.is_empty()) { out.pop(); }
    if all { return (if out.is_empty() { text.trim().into() } else { out.join("\n") }, false) }
    let mut n = 0; let mut kept = String::new();
    for (i, l) in out.iter().enumerate() {
        let full = !l.is_empty(); if full { n += 1; } if n > PHONE.1 { left = true; break }
        let used = kept.chars().count(); let room = PHONE.0.saturating_sub(used + 1);
        if l.chars().count() > room {
            left = true; let part: String = l.chars().take(room).collect();
            // To the end of a sentence where there is one, else to the end of a word.
            let end = part.rmatch_indices(['.', '!', '?', '…']).map(|(i, m)| i + m.len()).find(|i| part[*i..].starts_with(' ')).filter(|i| used + i > PHONE.0 / 3);
            match end { Some(e) => { if i > 0 { kept.push('\n'); } kept.push_str(&part[..e]); } None if used < PHONE.0 / 2 => { if i > 0 { kept.push('\n'); } kept.push_str(part.rfind(' ').map_or(part.as_str(), |e| &part[..e])); kept.push('…'); } None => {} }
            break
        }
        if i > 0 { kept.push('\n'); } kept.push_str(l);
    }
    let kept = kept.trim().to_string(); (if kept.is_empty() { "The answer is in Dispatch.".into() } else { kept }, left)
}

struct State { cfg: Value, running: bool, standby: bool, error: String, commands_set: bool, era: u64 }
pub struct Telegram { dir: PathBuf, st: Mutex<State>, hooks: Hooks, listeners: Mutex<Vec<Arc<dyn Fn(Value) + Send + Sync>>>, api_base: String, stop_now: Arc<AtomicBool> }

fn pid() -> u32 { std::process::id() }
impl Telegram {
    pub fn new(dir: &Path, hooks: Hooks) -> Arc<Self> { Self::with_api(dir, hooks, "https://api.telegram.org") }
    pub fn with_api(dir: &Path, hooks: Hooks, api: &str) -> Arc<Self> {
        let t = Arc::new(Self { dir: dir.into(), st: Mutex::new(State { cfg: json!({}), running: false, standby: false, error: String::new(), commands_set: false, era: 0 }), hooks, listeners: Default::default(), api_base: api.trim_end_matches('/').into(), stop_now: Default::default() });
        t.st.lock().unwrap().cfg = t.read(); t
    }
    fn file(&self) -> PathBuf { self.dir.join("telegram.json") }
    fn lock_file(&self) -> PathBuf { self.dir.join("telegram.lock") }
    fn read(&self) -> Value { js::read_json(&self.file()).filter(Value::is_object).unwrap_or(json!({})) }
    fn write(&self, v: &Value) { let _ = fs::create_dir_all(&self.dir); let _ = fs::write(self.file(), serde_json::to_string_pretty(v).unwrap_or_default()); }
    fn cfg(&self) -> Value { self.st.lock().unwrap().cfg.clone() }
    fn take_lock(&self) -> bool {
        if let Some(l) = js::read_json(&self.lock_file()) { let p = l["pid"].as_u64().unwrap_or(0) as u32; if p != pid() && super::memory_graph::alive(p) && js::now() - l["beat"].as_i64().unwrap_or(0) < 90_000 { return false } }
        let _ = fs::create_dir_all(&self.dir); let _ = fs::write(self.lock_file(), json!({ "pid": pid(), "beat": js::now() }).to_string()); true
    }
    fn drop_lock(&self) { if js::read_json(&self.lock_file()).is_some_and(|l| l["pid"].as_u64() == Some(pid() as u64)) { let _ = fs::remove_file(self.lock_file()); } }
    fn changed(&self) { let s = self.status(); for f in self.listeners.lock().unwrap().iter() { f(s.clone()); } }
    pub fn on_change(&self, f: impl Fn(Value) + Send + Sync + 'static) { self.listeners.lock().unwrap().push(Arc::new(f)); }

    fn call(&self, method: &str, body: &Value, token: Option<&str>, wait: Duration) -> Result<Value> {
        let token = token.map(String::from).unwrap_or_else(|| js::text(&self.cfg()["token"]));
        let a = net::post(&format!("{}/bot{token}/{method}", self.api_base), body, wait)?; self.answer(a)
    }
    fn call_form(&self, method: &str, fields: &[(&str, &str)], files: &[(&str, &str, &[u8])]) -> Result<Value> {
        let token = js::text(&self.cfg()["token"]); let (kind, body) = net::form(fields, files);
        let a = net::post_raw(&format!("{}/bot{token}/{method}", self.api_base), &kind, &body, Duration::from_secs(300))?; self.answer(a)
    }
    fn answer(&self, a: net::Answer) -> Result<Value> { let j: Value = a.json().unwrap_or(json!({})); if j["ok"] != json!(true) { bail!("{}", if js::truthy(&j["description"]) { js::text(&j["description"]) } else { format!("Telegram answered {}", a.status) }) } Ok(j["result"].clone()) }
    fn api(&self, method: &str, body: Value) -> Result<Value> { self.call(method, &body, None, Duration::from_secs(60)) }

    pub fn status(&self) -> Value { let s = self.st.lock().unwrap(); let c = &s.cfg; json!({ "configured": js::truthy(&c["token"]), "bot": if c["bot"].is_object() { c["bot"].clone() } else { Value::Null }, "linked": js::truthy(&c["chatId"]), "chatName": js::text(&c["chatName"]), "polling": s.running && !s.standby, "standby": s.standby, "error": s.error }) }
    pub fn connected(&self) -> bool { js::truthy(&self.cfg()["chatId"]) }
    pub fn set_token(self: &Arc<Self>, token: &str) -> Result<Value> {
        let token = js::trim(token).to_string(); if !TOKEN.is_match(&token) { bail!("That does not look like a bot token. BotFather sends one like 123456789:AAH…") }
        let me = self.call("getMe", &json!({}), Some(&token), Duration::from_secs(30))?; self.stop();
        let cfg = json!({ "token": token, "bot": { "username": me["username"], "name": me["first_name"] }, "code": js::hex(6) });
        self.write(&cfg); { let mut s = self.st.lock().unwrap(); s.cfg = cfg; s.error.clear(); s.commands_set = false; } self.start(); self.changed(); Ok(self.status())
    }
    pub fn link_url(&self) -> Result<String> {
        let mut s = self.st.lock().unwrap(); if !js::truthy(&s.cfg["token"]) { bail!("Add the bot token first.") }
        if !js::truthy(&s.cfg["code"]) { s.cfg["code"] = js::hex(6).into(); let c = s.cfg.clone(); drop(s); self.write(&c); s = self.st.lock().unwrap(); }
        Ok(format!("https://t.me/{}?start={}", js::text(&s.cfg["bot"]["username"]), js::text(&s.cfg["code"])))
    }
    pub fn disconnect(&self) -> Value { self.stop(); { let mut s = self.st.lock().unwrap(); s.cfg = json!({}); s.error.clear(); } let _ = fs::remove_file(self.file()); self.changed(); self.status() }
    pub fn unlink(&self) -> Value { let c = { let mut s = self.st.lock().unwrap(); if let Some(o) = s.cfg.as_object_mut() { o.shift_remove("chatId"); o.shift_remove("chatName"); } s.cfg["code"] = js::hex(6).into(); s.cfg.clone() }; self.write(&c); self.changed(); self.status() }

    fn keyboard(buttons: &Value) -> Value { match buttons.as_array().filter(|l| !l.is_empty()) { Some(rows) => json!({ "reply_markup": { "inline_keyboard": rows.iter().map(|r| r.as_array().into_iter().flatten().map(|b| json!({ "text": js::cut(&js::lit(b.get("text")), 60), "callback_data": js::cut(&js::lit(b.get("data")), 64) })).collect::<Vec<_>>()).collect::<Vec<_>>() } }), None => json!({}) } }
    /// Sends text in 4000-letter parts; the buttons go under the last part. Returns the last message's id.
    pub fn send(&self, text: &str, buttons: &Value) -> Result<Value> {
        let chat = self.cfg()["chatId"].clone(); if !js::truthy(&chat) { bail!("Telegram is not connected. Connect it in Dispatch under Tools, Telegram.") }
        let body = { let t = js::trim(text); if t.is_empty() { "(empty)".to_string() } else { t.to_string() } };
        let units: Vec<u16> = body.encode_utf16().collect(); let mut last = Value::Null; let mut i = 0;
        while i < units.len() { let end = (i + 4000).min(units.len()); let part = String::from_utf16_lossy(&units[i..end]); let mut b = json!({ "chat_id": chat, "text": part, "disable_web_page_preview": true }); if end >= units.len() { if let Some(o) = Self::keyboard(buttons).as_object() { b.as_object_mut().unwrap().extend(o.clone()); } } last = self.api("sendMessage", b)?; i = end; }
        Ok(if last["message_id"].is_null() { true.into() } else { last["message_id"].clone() })
    }
    pub fn edit(&self, message_id: &Value, text: &str, buttons: &Value) -> bool {
        let chat = self.cfg()["chatId"].clone(); if !js::truthy(&chat) || !js::truthy(message_id) { return false }
        let mut b = json!({ "chat_id": chat, "message_id": message_id, "text": js::cut(text, 4000), "disable_web_page_preview": true }); if let Some(o) = Self::keyboard(buttons).as_object() { b.as_object_mut().unwrap().extend(o.clone()); }
        let _ = self.api("editMessageText", b); true
    }
    fn set_commands(&self) {
        let (done, has) = { let s = self.st.lock().unwrap(); (s.commands_set, js::truthy(&s.cfg["token"])) }; if done || !has || self.hooks.commands.is_empty() { return }
        match self.api("setMyCommands", json!({ "commands": self.hooks.commands.iter().map(|(c, d)| json!({ "command": c, "description": d })).collect::<Vec<_>>() })) { Ok(_) => self.st.lock().unwrap().commands_set = true, Err(e) => (self.hooks.log)(&format!("telegram: setMyCommands {e}")) }
    }
    pub fn send_file(&self, file: &str, caption: &str) -> Result<bool> {
        let chat = js::lit(Some(&self.cfg()["chatId"])); if !self.connected() { bail!("Telegram is not connected. Connect it in Dispatch under Tools, Telegram.") }
        let data = fs::read(file)?; if data.len() > 50 * 1024 * 1024 { bail!("Telegram bots can send files up to 50 MB.") }
        let l = file.to_lowercase(); let e = |x: &[&str]| x.iter().any(|s| l.ends_with(s));
        let (method, field) = if e(&[".png", ".jpg", ".jpeg", ".webp"]) && data.len() < 10 * 1024 * 1024 { ("sendPhoto", "photo") } else if e(&[".gif"]) { ("sendAnimation", "animation") } else if e(&[".mp4", ".mov", ".webm"]) { ("sendVideo", "video") } else if e(&[".ogg"]) { ("sendVoice", "voice") } else if e(&[".mp3", ".m4a", ".wav", ".flac"]) { ("sendAudio", "audio") } else { ("sendDocument", "document") };
        let name = Path::new(file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(); let cap = js::cut(caption, 1000).to_string();
        let mut fields = vec![("chat_id", chat.as_str())]; if !caption.is_empty() { fields.push(("caption", cap.as_str())); }
        self.call_form(method, &fields, &[(field, &name, &data)])?; Ok(true)
    }
    /// Saves a file the user sent into `dir`; returns the path. Bots can download up to 20 MB.
    pub fn download(&self, f: &Value, dir: &Path) -> Result<String> {
        if f["size"].as_f64().unwrap_or(0.) > 20. * 1024. * 1024. { bail!("{} is larger than 20 MB, the limit for bots.", js::lit(f.get("name"))) }
        let info = self.api("getFile", json!({ "file_id": f["id"] }))?; let fp = js::text(&info["file_path"]);
        let a = net::get(&format!("{}/file/bot{}/{fp}", self.api_base, js::text(&self.cfg()["token"])), &[], Duration::from_secs(300))?; if !a.ok() { bail!("Download failed ({}).", a.status) }
        let ext = js::ext(&fp); let base = Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).unwrap().replace_all(&Path::new(&js::lit(f.get("name"))).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), "_").into_owned();
        let stamp = js::iso(js::now())[..19].replace([':', 'T'], "-");
        let out = dir.join(format!("{stamp}-{}", if js::ext(&base).is_empty() { format!("{base}{ext}") } else { base }));
        fs::create_dir_all(dir)?; fs::write(&out, a.body)?; Ok(out.to_string_lossy().into_owned())
    }
    pub fn set_profile(&self, photo: &str, name: &str, description: &str, about: &str) -> Result<String> {
        if !js::truthy(&self.cfg()["token"]) { bail!("Telegram is not connected.") } let mut done = vec![];
        if !photo.is_empty() { let d = fs::read(photo)?; let n = Path::new(photo).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(); self.call_form("setMyProfilePhoto", &[("photo", r#"{"type":"static","photo":"attach://pic"}"#)], &[("pic", &n, &d)])?; done.push("photo"); }
        if !name.is_empty() { self.api("setMyName", json!({ "name": js::cut(name, 64) }))?; let c = { let mut s = self.st.lock().unwrap(); if !s.cfg["bot"].is_object() { s.cfg["bot"] = json!({}); } s.cfg["bot"]["name"] = name.into(); s.cfg.clone() }; self.write(&c); done.push("name"); }
        if !description.is_empty() { self.api("setMyDescription", json!({ "description": js::cut(description, 512) }))?; done.push("description"); }
        if !about.is_empty() { self.api("setMyShortDescription", json!({ "short_description": js::cut(about, 120) }))?; done.push("about text"); }
        if done.is_empty() { bail!("Give --photo, --name, --description and/or --about.") }
        Ok(format!("Updated the bot's {}.", done.join(", ")))
    }
    fn reply(&self, r: &Value) -> Result<Value> { if let Some(t) = r.as_str() { self.send(t, &Value::Null) } else { self.send(&js::text(&r["text"]), &r["buttons"]) } }
    fn handle_button(&self, q: &Value) {
        let answer = |t: &str| { let mut b = json!({ "callback_query_id": q["id"] }); if !t.is_empty() { b["text"] = js::cut(t, 190).into(); } let _ = self.api("answerCallbackQuery", b); };
        let chat = self.cfg()["chatId"].clone(); if !js::truthy(&chat) || q["message"]["chat"]["id"] != chat { return answer("This bot is private.") }
        let r = match (self.hooks.button)(&js::text(&q["data"]), &q["message"]["message_id"]) { Ok(r) => r.unwrap_or(Value::Null), Err(e) => return answer(&e.to_string()) };
        answer(&js::text(&r["toast"]));
        if js::truthy(&r["text"]) { self.edit(&q["message"]["message_id"], &js::text(&r["text"]), &r["buttons"]); } else if js::truthy(&r["reply"]) { let _ = self.reply(&r["reply"]); }
    }
    fn handle(&self, u: &Value) {
        if u["callback_query"].is_object() { return self.handle_button(&u["callback_query"]) }
        let m = &u["message"]; if !m["chat"].is_object() { return }
        let text = js::trim(&js::text(if js::truthy(&m["text"]) { &m["text"] } else { &m["caption"] })).to_string();
        let start = Regex::new(r"^/start(?:@\w+)?\s*(\S*)").unwrap().captures(&text).map(|c| c[1].to_string());
        let say = |t: &str| { let _ = self.api("sendMessage", json!({ "chat_id": m["chat"]["id"], "text": t })); };
        let cfg = self.cfg();
        if !js::truthy(&cfg["chatId"]) {
            if let Some(code) = start.as_ref().filter(|c| !c.is_empty() && js::truthy(&cfg["code"]) && **c == js::text(&cfg["code"])) {
                let _ = code; let name = [js::text(&m["from"]["first_name"]), js::text(&m["from"]["last_name"])].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
                let c = { let mut s = self.st.lock().unwrap(); s.cfg["chatId"] = m["chat"]["id"].clone(); s.cfg["chatName"] = if name.is_empty() { js::text(&m["chat"]["title"]) } else { name }.into(); s.cfg.as_object_mut().unwrap().shift_remove("code"); s.cfg.clone() }; self.write(&c); self.changed();
                say("Connected to Dispatch. Write here and the boss answers. Dispatch has to be running on your computer.");
            } else { say("Open this bot from Dispatch (Tools, Telegram, Link chat) to connect it."); }
            return
        }
        if m["chat"]["id"] != cfg["chatId"] { return say("This bot is private.") }
        if start.is_some() { self.set_commands(); if let Ok(Some(r)) = (self.hooks.command)("help", "") { let _ = self.reply(&r); return } let _ = self.send("Already connected. Write your message for the boss.", &Value::Null); return }
        let mut files = vec![]; let id = js::lit(m.get("message_id"));
        if let Some(p) = m["photo"].as_array().and_then(|l| l.last()) { files.push(json!({ "id": p["file_id"], "name": format!("photo-{id}.jpg") })); }
        for (k, ext) in [("document", ""), ("video", ".mp4"), ("voice", ".ogg"), ("audio", ".mp3"), ("video_note", ".mp4"), ("animation", ".mp4")] { let x = &m[k]; if js::truthy(x) { files.push(json!({ "id": x["file_id"], "name": if js::truthy(&x["file_name"]) { x["file_name"].clone() } else { format!("{k}-{id}{ext}").into() }, "size": x["file_size"] })); } }
        if text.is_empty() && files.is_empty() { return say("That kind of message is not supported. Send text, a photo, a file, a voice note or a video.") }
        if let Some(c) = Regex::new(r"^/(\w+)(?:@\w+)?\s*([\s\S]*)$").unwrap().captures(&text) {
            match (self.hooks.command)(&c[1].to_lowercase(), js::trim(&c[2])) { Ok(Some(r)) => { let _ = self.reply(&r); return } Ok(None) => {} Err(e) => { let _ = self.send(&e.to_string(), &Value::Null); return } }
        }
        let reply_to = if m["reply_to_message"]["from"]["is_bot"] == json!(true) { js::text(if js::truthy(&m["reply_to_message"]["text"]) { &m["reply_to_message"]["text"] } else { &m["reply_to_message"]["caption"] }) } else { String::new() };
        // The files are passed as the raw descriptions; the receiver downloads what it keeps.
        if let Err(e) = (self.hooks.message)(&text, files, &reply_to) { let _ = self.send(&format!("Could not reach the boss: {e}"), &Value::Null); }
    }
    fn poll(self: Arc<Self>, era: u64) {
        let mut backoff = 1000u64;
        loop {
            { let s = self.st.lock().unwrap(); if !s.running || s.era != era { break } }
            if !self.take_lock() { let first = { let mut s = self.st.lock().unwrap(); let f = !s.standby; s.standby = true; f }; if first { self.changed(); } for _ in 0..150 { std::thread::sleep(Duration::from_millis(100)); if self.st.lock().unwrap().era != era { return } } continue }
            let back = { let mut s = self.st.lock().unwrap(); let b = s.standby; s.standby = false; b };
            if back { let c = self.read(); let gone = !js::truthy(&c["token"]); { let mut s = self.st.lock().unwrap(); s.cfg = c; if gone { s.running = false; } } if gone { self.drop_lock(); self.changed(); break } self.changed(); }
            if self.connected() { self.set_commands(); }
            let offset = self.cfg()["offset"].clone();
            match self.call("getUpdates", &json!({ "offset": if offset.is_null() { json!(0) } else { offset }, "timeout": 25, "allowed_updates": ["message", "callback_query"] }), None, Duration::from_secs(40)) {
                Ok(ups) => {
                    backoff = 1000; let had = !self.st.lock().unwrap().error.is_empty(); if had { self.st.lock().unwrap().error.clear(); self.changed(); }
                    if self.st.lock().unwrap().era != era { break }
                    for u in ups.as_array().into_iter().flatten() { let c = { let mut s = self.st.lock().unwrap(); s.cfg["offset"] = (u["update_id"].as_i64().unwrap_or(0) + 1).into(); s.cfg.clone() }; self.write(&c); self.handle(u); }
                }
                Err(e) => {
                    { let s = self.st.lock().unwrap(); if !s.running || s.era != era { break } }
                    let msg = e.to_string();
                    if Regex::new(r"(?i)unauthorized").unwrap().is_match(&msg) { { let mut s = self.st.lock().unwrap(); s.error = "The bot token was revoked. Add a new one.".into(); s.running = false; } self.changed(); break }
                    let new = { let mut s = self.st.lock().unwrap(); let n = s.error != msg; if n { s.error = msg; } n }; if new { self.changed(); }
                    for _ in 0..(backoff / 100) { std::thread::sleep(Duration::from_millis(100)); if self.st.lock().unwrap().era != era { return } } backoff = (backoff * 2).min(60000);
                }
            }
        }
    }
    pub fn start(self: &Arc<Self>) { let era = { let mut s = self.st.lock().unwrap(); if s.running || !js::truthy(&s.cfg["token"]) { return } s.running = true; s.era += 1; s.era }; let me = self.clone(); std::thread::Builder::new().name("telegram".into()).spawn(move || me.poll(era)).ok(); self.changed(); }
    /// Stops polling at once; a request still out is left to end on its own and its answer is ignored.
    pub fn stop(&self) { { let mut s = self.st.lock().unwrap(); s.running = false; s.era += 1; } self.stop_now.store(true, Ordering::Relaxed); self.drop_lock(); }
}
#[allow(dead_code)] fn _unused() -> anyhow::Error { anyhow!("") }

#[cfg(test)]
mod phone_tests {
    use super::{PHONE, asked_long, phone, whole};
    #[test] fn a_long_answer_that_was_asked_for_goes_whole() {
        let long = "Uzun bir cümle daha. ".repeat(80); assert_eq!(asked_long(&format!("[long] {long}")), (true, long.as_str())); assert_eq!(asked_long("ğüşiöç"), (false, "ğüşiöç")); assert_eq!(whole(&long).trim(), long.trim());
        assert_eq!(whole("## A\n| **x** | y |\n|---|---|\n```\n  kod\n```"), "A\nx · y\n  kod");
    }
    #[test] fn a_short_answer_goes_as_it_is() { assert_eq!(phone("Oldu, yayında."), ("Oldu, yayında.".into(), false)); assert_eq!(phone("bir_iki_uc.txt 2 * 3 * 4"), ("bir_iki_uc.txt 2 * 3 * 4".into(), false)); }
    #[test] fn markdown_signs_go_and_what_is_dropped_is_said() {
        assert_eq!(phone("## Sonuç\n\n\n**Bitti**, `main` gönderildi. [Sayfa](https://a.b/c) ve [dosya](src/a.rs)"), ("Sonuç\n\nBitti, main gönderildi. Sayfa (https://a.b/c) ve dosya".into(), false));
        assert_eq!(phone("Tamam.\n```rust\nfn main() {}\n```\n| a | b |\n|---|---|"), ("Tamam.".into(), true)); assert_eq!(phone("```\nx\n```"), ("The answer is in Dispatch.".into(), true));
    }
    #[test] fn a_long_answer_ends_at_a_sentence() {
        let (t, left) = phone(&"Şu dosyayı değiştirdim ve testleri çalıştırdım. ".repeat(60)); assert!(left && t.chars().count() <= PHONE.0 && t.ends_with("çalıştırdım."), "{t}");
        let (t, left) = phone(&(1..40).map(|i| format!("- madde {i}")).collect::<Vec<_>>().join("\n")); assert!(left); assert_eq!(t.lines().count(), PHONE.1);
        let (t, left) = phone(&"ğ".repeat(3000)); assert!(left && t.chars().count() <= PHONE.0);
    }
}
