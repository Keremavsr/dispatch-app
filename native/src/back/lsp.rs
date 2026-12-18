//! Language servers for the editor, over stdio JSON-RPC. `lsp_servers` knows the servers; this starts one per language and project folder and
//! speaks with it. The editor uses paths relative to the workspace; they become file:// addresses here and back.
use super::{js::{self, text}, lsp_servers as catalog};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Value, json};
use std::{collections::HashMap, io::{Read as _, Write as _}, os::windows::process::CommandExt as _, process::{Child, ChildStdin, Command, Stdio}, sync::{Arc, Condvar, LazyLock, Mutex, atomic::{AtomicU64, Ordering}, mpsc}, time::Duration};

pub type Tell = Arc<dyn Fn(Value) + Send + Sync>;
const LANGS: [&str; 5] = ["go", "rust", "cpp", "typescript", "csharp"];

/// What the server calls the language of a file.
pub fn language_id(lang: &str, rel: &str) -> String {
    let ext = js::ext(rel);
    match lang { "typescript" => match ext.as_str() { ".tsx" => "typescriptreact", ".jsx" => "javascriptreact", ".js" | ".mjs" | ".cjs" => "javascript", _ => "typescript" }.into(), "cpp" => if ext == ".c" { "c" } else { "cpp" }.into(), l => l.into() }
}
/// Libraries the server cannot find make every line that uses them look wrong. Then only the missing include is shown, as a warning; the errors
/// that follow from it are not. Trouble inside a library's own header (a compiler feature clang lacks) is not a problem in this file.
pub fn calm_c(diagnostics: &Value) -> Value {
    static MISSING: LazyLock<Regex> = LazyLock::new(|| Regex::new("file not found").unwrap()); static INCLUDED: LazyLock<Regex> = LazyLock::new(|| Regex::new("^In included file:").unwrap());
    let all = diagnostics.as_array().cloned().unwrap_or_default(); let missing: Vec<&Value> = all.iter().filter(|d| d["code"] == "pp_file_not_found" || MISSING.is_match(&text(&d["message"]))).collect();
    if missing.is_empty() { return all.iter().filter(|d| !INCLUDED.is_match(&text(&d["message"]))).cloned().collect() }
    missing.into_iter().map(|d| { let mut o = d.as_object().cloned().unwrap_or_default(); o.insert("severity".into(), 2.into());
        let first = js::lit(d.get("message")).split(|c: char| !(' '..='~').contains(&c)).next().unwrap_or("").to_string(); o.insert("message".into(), format!("{first}. Other errors are hidden until it is found: choose where the project's settings come from above the editor.").into()); Value::from(o) }).collect()
}

/// pathToFileURL(...).href
fn file_url(p: &str) -> String {
    let mut o = String::from("file://"); let p = js::full(p); if !p.starts_with('/') { o.push('/'); }
    for b in p.replace('\\', "/").bytes() { if b <= 0x20 || b >= 0x7f || b"\"#%<>?[]^`{|}~".contains(&b) { o.push_str(&format!("%{b:02X}")); } else { o.push(b as char); } } o
}
/// fileURLToPath(...), None for anything that is not a file address.
fn from_url(u: &str) -> Option<String> {
    let rest = u.strip_prefix("file:///")?; let (mut bytes, b) = (vec![], rest.as_bytes()); let mut i = 0;
    while i < b.len() { if b[i] == b'%' && i + 2 < b.len() + 0 && let Ok(v) = u8::from_str_radix(&rest[i + 1..i + 3], 16) { bytes.push(v); i += 3 } else { bytes.push(b[i]); i += 1 } }
    Some(String::from_utf8_lossy(&bytes).replace('/', "\\"))
}

struct Doc { version: Value, text: String }
struct Srv { child: Mutex<Child>, stdin: Mutex<ChildStdin>, pending: Mutex<HashMap<u64, mpsc::Sender<Result<Value, String>>>>, next: AtomicU64 }
impl Srv {
    fn send(&self, msg: Value) {
        let mut o = json!({ "jsonrpc": "2.0" }); o.as_object_mut().unwrap().extend(msg.as_object().cloned().unwrap_or_default()); let body = o.to_string(); let mut s = self.stdin.lock().unwrap(); let _ = write!(s, "Content-Length: {}\r\n\r\n{body}", body.len()); let _ = s.flush();
    }
    fn notify(&self, method: &str, params: Value) { self.send(json!({ "method": method, "params": params })); }
    fn request(&self, method: &str, params: Value, ms: u64) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::SeqCst); let (tx, rx) = mpsc::channel(); self.pending.lock().unwrap().insert(id, tx); self.send(json!({ "id": id, "method": method, "params": params }));
        match rx.recv_timeout(Duration::from_millis(ms)) { Ok(r) => r.map_err(|e| anyhow!("{e}")), Err(_) => { self.pending.lock().unwrap().remove(&id); bail!("timeout") } }
    }
}
/// A server being started or running: whoever needs it waits until it is ready or failed.
struct Slot { done: Mutex<Option<Result<Arc<Srv>, String>>>, cv: Condvar }
impl Slot { fn wait(&self) -> Result<Arc<Srv>> { let mut g = self.done.lock().unwrap(); while g.is_none() { g = self.cv.wait(g).unwrap(); } g.clone().unwrap().map_err(|e| anyhow!("{e}")) } fn ready(&self) -> bool { self.done.lock().unwrap().as_ref().is_some_and(|r| r.is_ok()) } }
#[derive(Default)] struct State { servers: HashMap<String, Arc<Slot>>, docs: HashMap<String, HashMap<String, Doc>>, homes: HashMap<String, String>, starts: HashMap<String, u64> }
struct Place { file: String, root: String, key: String, uri: String }

pub struct Lsp { notify: Tell, status: Tell, releases: String, st: Arc<Mutex<State>> }
impl Lsp {
    /// `notify` gets `{lang, rel, diagnostics}`, `status` gets `{lang, root, text}` while a server is being found or installed. `releases`: where clangd is fetched from.
    pub fn new(notify: Tell, status: Tell, releases: &str) -> Self { Self { notify, status, releases: releases.into(), st: Default::default() } }
    fn place(&self, lang: &str, ws: &str, rel: &str) -> Result<Place> {
        if !LANGS.contains(&lang) { bail!("No language server for {lang}.") }
        let file = js::resolve(ws, rel); let r = catalog::relative(ws, &file); if r.starts_with("..") || js::is_absolute(&r) { bail!("Path is outside the workspace") }
        let root = catalog::root_for(lang, ws, &file); let key = format!("{lang}|{root}"); let uri = file_url(&file); let home = format!("{lang}|{file}");
        let mut st = self.st.lock().unwrap(); let before = st.homes.insert(home, key.clone());
        // A project file that appeared (platformio.ini, Cargo.toml) gives an open file another root: it moves to that server.
        if let Some(b) = before.filter(|b| *b != key) && let Some(doc) = st.docs.get_mut(&b).and_then(|d| d.remove(&file)) {
            let (version, text) = (doc.version.clone(), doc.text.clone()); st.docs.entry(key.clone()).or_default().insert(file.clone(), doc);
            let (old, new) = (st.servers.get(&b).cloned(), st.servers.get(&key).cloned()); drop(st); let (u, l) = (uri.clone(), language_id(lang, rel));
            std::thread::spawn(move || { if let Some(Ok(s)) = old.map(|s| s.wait()) { s.notify("textDocument/didClose", json!({ "textDocument": { "uri": u } })); } });
            let u = uri.clone(); std::thread::spawn(move || { if let Some(Ok(s)) = new.map(|s| s.wait()) { s.notify("textDocument/didOpen", json!({ "textDocument": { "uri": u, "languageId": l, "version": version, "text": text } })); } });
        }
        Ok(Place { file, root, key, uri })
    }
    fn start(&self, lang: &str, ws: &str, p: &Place) -> Result<Arc<Srv>> {
        let slot = { let mut st = self.st.lock().unwrap(); if let Some(s) = st.servers.get(&p.key) { s.clone() } else {
            let mine = { let g = st.starts.entry(p.key.clone()).or_default(); *g += 1; *g }; let slot = Arc::new(Slot { done: Mutex::new(None), cv: Condvar::new() }); st.servers.insert(p.key.clone(), slot.clone());
            let (lang, ws, root, key, st2, notify, status, releases, me) = (lang.to_string(), ws.to_string(), p.root.clone(), p.key.clone(), self.st.clone(), self.notify.clone(), self.status.clone(), self.releases.clone(), slot.clone());
            std::thread::spawn(move || { let r = boot(&lang, &ws, &root, &key, mine, &st2, &notify, &status, &releases, &me); if r.is_err() { status(json!({ "lang": lang, "root": root, "text": "" })); let mut st = st2.lock().unwrap(); if st.servers.get(&key).is_some_and(|s| Arc::ptr_eq(s, &me)) { st.servers.remove(&key); } }
                *me.done.lock().unwrap() = Some(r.map_err(|e| e.to_string())); me.cv.notify_all(); }); slot } };
        slot.wait()
    }
    /// Stops the server of a key and forgets it; one still starting is dropped when it is up.
    fn drop_key(&self, key: &str) { let slot = { let mut st = self.st.lock().unwrap(); *st.starts.entry(key.into()).or_default() += 1; st.servers.remove(key) }; if let Some(s) = slot { std::thread::spawn(move || { if let Ok(s) = s.wait() { let _ = s.child.lock().unwrap().kill(); } }); } }
    /// The text is remembered first: a server that is still being installed opens the file once it runs.
    pub fn open(&self, lang: &str, ws: &str, rel: &str, text: &str) -> Result<bool> {
        let p = self.place(lang, ws, rel)?; let ready = self.st.lock().unwrap().servers.get(&p.key).is_some_and(|s| s.ready());
        self.st.lock().unwrap().docs.entry(p.key.clone()).or_default().insert(p.file.clone(), Doc { version: 1.into(), text: text.into() });
        let s = self.start(lang, ws, &p)?; if ready { s.notify("textDocument/didOpen", json!({ "textDocument": { "uri": p.uri, "languageId": language_id(lang, rel), "version": 1, "text": text } })); } Ok(true)
    }
    pub fn change(&self, lang: &str, ws: &str, rel: &str, version: &Value, text: &str) -> Result<bool> {
        let p = self.place(lang, ws, rel)?; { let mut st = self.st.lock().unwrap(); let d = st.docs.entry(p.key.clone()).or_default(); if !d.contains_key(&p.file) { return Ok(false) } d.insert(p.file.clone(), Doc { version: version.clone(), text: text.into() }); }
        let s = self.start(lang, ws, &p)?; s.notify("textDocument/didChange", json!({ "textDocument": { "uri": p.uri, "version": version }, "contentChanges": [{ "text": text }] })); Ok(true)
    }
    pub fn close(&self, lang: &str, ws: &str, rel: &str) -> Result<bool> {
        let file = js::resolve(ws, rel); let (slot, _) = { let mut st = self.st.lock().unwrap(); let Some(key) = st.homes.get(&format!("{lang}|{file}")).cloned() else { return Ok(true) }; st.docs.entry(key.clone()).or_default().remove(&file); (st.servers.get(&key).cloned(), key) };
        if let Some(Ok(s)) = slot.map(|s| s.wait()) { s.notify("textDocument/didClose", json!({ "textDocument": { "uri": file_url(&file) } })); } Ok(true)
    }
    pub fn request(&self, lang: &str, ws: &str, method: &str, rel: &str, position: &Value) -> Result<Value> { let p = self.place(lang, ws, rel)?; self.start(lang, ws, &p)?.request(method, json!({ "textDocument": { "uri": p.uri }, "position": position }), 20000) }
    pub fn resolve(&self, lang: &str, ws: &str, rel: &str, item: &Value) -> Result<Value> { let p = self.place(lang, ws, rel)?; self.start(lang, ws, &p)?.request("completionItem/resolve", item.clone(), 5000) }
    /// C and C++: where the project's settings come from, and changing it.
    pub fn c_options(&self, ws: &str, rel: &str) -> Result<Value> { let p = self.place("cpp", ws, rel)?; let mut o = catalog::c_options(ws, &p.root); o["using"] = catalog::resolve_choice(ws, &p.root).into(); Ok(o) }
    pub fn c_choose(&self, ws: &str, rel: &str, value: &str) -> Result<bool> {
        let p = self.place("cpp", ws, rel)?; if !catalog::c_options(ws, &p.root)["options"].as_array().is_some_and(|o| o.iter().any(|x| x["id"] == value)) { bail!("Unknown choice.") }
        catalog::set_choice(ws, &p.root, value)?; self.drop_key(&p.key);
        let files: Vec<String> = self.st.lock().unwrap().docs.get(&p.key).map(|d| d.keys().cloned().collect()).unwrap_or_default(); for f in files { (self.notify)(json!({ "lang": "cpp", "rel": catalog::relative(ws, &f).replace('\\', "/"), "diagnostics": [] })); }
        if value != "off" { self.start("cpp", ws, &p)?; } Ok(true)
    }
    pub fn stop_all(&self) { let keys: Vec<String> = self.st.lock().unwrap().servers.keys().cloned().collect(); for k in keys { self.drop_key(&k); } self.st.lock().unwrap().docs.clear(); }
}

#[allow(clippy::too_many_arguments)]
fn boot(lang: &str, ws: &str, root: &str, key: &str, mine: u64, st: &Arc<Mutex<State>>, notify: &Tell, status: &Tell, releases: &str, me: &Arc<Slot>) -> Result<Arc<Srv>> {
    let say = |t: &str| status(json!({ "lang": lang, "root": root, "text": t }));
    let l = catalog::launch(lang, &say, Some((ws, root)), releases)?; if st.lock().unwrap().starts.get(key) != Some(&mine) { bail!("Replaced.") } say("");
    let mut child = Command::new(&l.file).args(&l.args).current_dir(root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x0800_0000).spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { anyhow!("spawn {} ENOENT", l.file) } else { anyhow!("{e}") })?;
    let (stdin, mut out) = (child.stdin.take().unwrap(), child.stdout.take().unwrap()); let srv = Arc::new(Srv { child: Mutex::new(child), stdin: Mutex::new(stdin), pending: Default::default(), next: AtomicU64::new(1) });
    let (s2, st2, notify2, me2, key2, lang2, ws2, root2) = (srv.clone(), st.clone(), notify.clone(), me.clone(), key.to_string(), lang.to_string(), ws.to_string(), root.to_string());
    std::thread::spawn(move || {
        let (mut buf, mut chunk) = (Vec::<u8>::new(), [0u8; 65536]);
        'read: loop {
            match out.read(&mut chunk) { Ok(0) | Err(_) => break 'read, Ok(n) => buf.extend(&chunk[..n]) }
            loop {
                let Some(head) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { break }; let header = String::from_utf8_lossy(&buf[..head]).into_owned();
                let len = Regex::new(r"(?i)Content-Length: (\d+)").unwrap().captures(&header).and_then(|c| c[1].parse::<usize>().ok()).unwrap_or(0); if buf.len() < head + 4 + len { break }
                let msg = serde_json::from_slice::<Value>(&buf[head + 4..head + 4 + len]).ok(); buf.drain(..head + 4 + len); let Some(msg) = msg else { continue };
                let method = msg["method"].as_str().filter(|m| !m.is_empty()); let has_id = !msg["id"].is_null();
                if has_id && method.is_none() && let Some(tx) = msg["id"].as_u64().and_then(|i| s2.pending.lock().unwrap().remove(&i)) { let _ = tx.send(if truthy_err(&msg) { Err(js::text(&msg["error"]["message"])) } else { Ok(msg["result"].clone()) }); }
                else if method == Some("textDocument/publishDiagnostics") {
                    let rel = from_url(&js::text(&msg["params"]["uri"])).map(|f| catalog::relative(&ws2, &f)).filter(|r| !r.starts_with("..") && !js::is_absolute(r)).map(|r| r.replace('\\', "/")).filter(|r| !r.is_empty());
                    if let Some(rel) = rel { let d = &msg["params"]["diagnostics"]; notify2(json!({ "lang": lang2, "rel": rel, "diagnostics": if lang2 == "cpp" { calm_c(d) } else { d.clone() } })); }
                } else if has_id && let Some(m) = method {
                    let result = match m { "workspace/configuration" => Value::Array(msg["params"]["items"].as_array().into_iter().flatten().map(|_| Value::Null).collect()),
                        "workspace/workspaceFolders" => json!([{ "uri": file_url(&root2), "name": std::path::Path::new(&root2).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }]), "workspace/applyEdit" => json!({ "applied": false }), _ => Value::Null };
                    s2.send(json!({ "id": msg["id"], "result": result }));
                }
            }
        }
        // The server is gone: nothing it was asked will be answered, and it is forgotten.
        for (_, tx) in s2.pending.lock().unwrap().drain() { let _ = tx.send(Err("Language server stopped.".into())); }
        let mut st = st2.lock().unwrap(); if st.servers.get(&key2).is_some_and(|s| Arc::ptr_eq(s, &me2)) { st.servers.remove(&key2); }
    });
    let u = file_url(root); let caps = json!({ "textDocument": { "completion": { "completionItem": { "snippetSupport": true, "documentationFormat": ["markdown", "plaintext"], "resolveSupport": { "properties": ["documentation", "detail", "additionalTextEdits"] } } }, "hover": { "contentFormat": ["markdown", "plaintext"] }, "signatureHelp": { "signatureInformation": { "parameterInformation": { "labelOffsetSupport": true } } }, "publishDiagnostics": {}, "synchronization": { "didSave": true } }, "workspace": { "configuration": true, "workspaceFolders": true } });
    let name = std::path::Path::new(root).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let init = json!({ "processId": std::process::id(), "rootUri": u, "rootPath": root, "workspaceFolders": [{ "uri": u, "name": name }], "initializationOptions": l.options.unwrap_or_else(|| json!({})), "capabilities": caps });
    srv.request("initialize", init, 120000)?; srv.notify("initialized", json!({}));
    // Open files come back to a restarted server.
    let docs: Vec<(String, Value, String)> = st.lock().unwrap().docs.get(key).map(|d| d.iter().map(|(f, d)| (f.clone(), d.version.clone(), d.text.clone())).collect()).unwrap_or_default();
    for (f, version, text) in docs { srv.notify("textDocument/didOpen", json!({ "textDocument": { "uri": file_url(&f), "languageId": language_id(lang, &f), "version": version, "text": text } })); } Ok(srv)
}
fn truthy_err(m: &Value) -> bool { js::truthy(&m["error"]) }
