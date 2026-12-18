//! The servers bridge: the dispatch-servers MCP tool of every agent talks to it; commands on servers set to "ask" wait
//! here until the user approves them on the Servers page.
use super::{engine::Engine, httpd, js, seal::Seal, servers, vpns::Vpns};
use serde_json::{Value, json};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{Arc, Mutex, mpsc}, time::Duration};

#[derive(Clone, Default)]
pub struct Bridge { pub url: String, pending: Arc<Mutex<HashMap<String, mpsc::Sender<bool>>>>, log: Arc<Mutex<Vec<Value>>>, workspace: Arc<Mutex<String>> }
fn s(v: &Value) -> String { js::text(v) }

impl Engine {
    pub fn start_servers_bridge(&mut self) {
        if !self.servers_bridge.url.is_empty() { *self.servers_bridge.workspace.lock().unwrap() = self.workspace.clone(); return }
        let token = js::hex(16); let b = self.servers_bridge.clone(); *b.workspace.lock().unwrap() = self.workspace.clone();
        let (g, me, tk) = (self.global_dir(), self.me.clone(), token.clone());
        let handler: Arc<httpd::Handler> = Arc::new(move |req, _s| {
            if req.method != "POST" || req.path != format!("/{tk}") { return httpd::Reply::Send(404, "text/plain", vec![]) }
            let v = req.json(); httpd::json(200, &handle(&b, &g, &me, &v).unwrap_or_else(|e| json!({ "error": e })))
        });
        if let Ok(port) = httpd::serve("127.0.0.1:0", 4 << 20, handler) {
            self.servers_bridge.url = format!("http://127.0.0.1:{port}/{token}");
            if let Some(h) = std::env::var_os("DISPATCH_TEST_HOME") { let _ = std::fs::write(Path::new(&h).join("servers-bridge-url"), &self.servers_bridge.url); }
        }
    }
    pub fn servers_approve(&self, id: &str, ok: bool) -> bool { if let Some(t) = self.servers_bridge.pending.lock().unwrap().remove(id) { let _ = t.send(ok); } true }
    pub fn servers_pending(&self) -> Value { let log = self.servers_bridge.log.lock().unwrap(); self.servers_bridge.pending.lock().unwrap().keys().filter_map(|id| log.iter().find(|l| l["id"] == id.as_str()).cloned()).collect::<Vec<_>>().into() }
    pub fn servers_log(&self) -> Value { let log = self.servers_bridge.log.lock().unwrap(); log[log.len().saturating_sub(100)..].to_vec().into() }
}
fn handle(b: &Bridge, g: &PathBuf, me: &super::engine::Handle, v: &Value) -> Result<Value, String> {
    let seal = Seal::new(g); let store = servers::Servers::new(&g.join("servers.json"), Some(&seal));
    let notify = |ch: &'static str, val: Value| me.post(move |e| e.notify(ch, val));
    let log_call = |entry: &Value| { let mut l = b.log.lock().unwrap(); l.push(entry.clone()); if l.len() > 200 { l.remove(0); } notify("servers-log", entry.clone()); };
    let update = |entry: &Value| { if let Some(x) = b.log.lock().unwrap().iter_mut().find(|x| x["id"] == entry["id"]) { *x = entry.clone(); } notify("servers-log", entry.clone()); };
    let tool = s(&v["tool"]); let args = if v["args"].is_object() { v["args"].clone() } else { json!({}) }; let agent = if v["agent"].is_null() { "agent".to_string() } else { js::lit(v.get("agent")) };
    if tool == "server_add" {
        if let Some(x) = store.get(&s(&args["name"])) { return Ok(json!({ "error": format!("A server named \"{}\" already exists.", s(&x["name"])) })) }
        let mut input = json!({ "name": args["name"], "host": args["host"], "port": args["port"], "user": args["user"], "key": args["key_file"], "note": args["note"], "access": "ask" });
        for k in ["password", "passphrase"] { if args[k].is_string() { input[k] = args[k].clone(); } }
        let saved = store.save(&input).map_err(|e| e.to_string())?; notify("servers-changed", Value::Null);
        log_call(&json!({ "id": js::uuid(), "time": js::now(), "agent": agent, "server": saved["name"], "serverId": saved["id"], "tool": tool, "action": format!("add {}{}:{}", if js::truthy(&saved["user"]) { format!("{}@", s(&saved["user"])) } else { String::new() }, s(&saved["host"]), js::lit(saved.get("port"))), "status": "done" }));
        return Ok(json!({ "text": format!("Added {}. It is set to \"ask\": the user approves each command (they can change that under Servers). Test it with server_run \"echo ok\".", s(&saved["name"])) }))
    }
    let usable: Vec<Value> = store.list().into_iter().filter(|x| x["access"] != "off").collect();
    if tool == "servers_list" {
        return Ok(json!({ "text": if usable.is_empty() { "No servers are shared with agents. The user can allow them under Servers in Dispatch.".to_string() } else { usable.iter().map(|x| format!("- {} ({}{}{}){}{}", s(&x["name"]), if js::truthy(&x["user"]) { format!("{}@", s(&x["user"])) } else { String::new() }, s(&x["host"]), if x["port"].as_f64() != Some(22.) { format!(":{}", js::lit(x.get("port"))) } else { String::new() }, if x["access"] == "ask" { " [each command needs the user's approval]" } else { "" }, if js::truthy(&x["note"]) { format!(": {}", s(&x["note"])) } else { String::new() })).collect::<Vec<_>>().join("\n") } }))
    }
    let want = if args["server"].is_null() { String::new() } else { js::lit(args.get("server")) };
    let Some(sv) = usable.iter().find(|x| s(&x["name"]).to_lowercase() == want.to_lowercase()).cloned() else { return Ok(json!({ "error": format!("No server named \"{}\" is shared with agents. Call servers_list.", if args["server"].is_null() { "undefined".into() } else { want }) })) };
    let lit = |k: &str| js::lit(args.get(k));
    let action = match tool.as_str() { "server_run" => if args["command"].is_null() { String::new() } else { lit("command") }, "server_upload" => format!("upload {} -> {}", lit("local_path"), lit("remote_path")), "server_download" => format!("download {} -> {}", lit("remote_path"), lit("local_path")), _ => String::new() };
    if js::trim(&action).is_empty() { return Ok(json!({ "error": "Unknown tool or empty command" })) }
    let mut entry = json!({ "id": js::uuid(), "time": js::now(), "agent": agent, "server": sv["name"], "serverId": sv["id"], "tool": tool, "action": action, "status": if sv["access"] == "ask" { "waiting" } else { "running" } });
    log_call(&entry);
    if sv["access"] == "ask" {
        let (tx, rx) = mpsc::channel(); b.pending.lock().unwrap().insert(s(&entry["id"]), tx);
        if !rx.recv().unwrap_or(false) { entry["status"] = "denied".into(); update(&entry); return Ok(json!({ "error": "The user denied this. Do not retry it; ask the user what to do instead." })) }
        entry["status"] = "running".into(); update(&entry);
    }
    let secs = { let n = super::vault_tools::number(&args["timeout_s"]); if n.is_finite() && n != 0. { n } else { 120. } }.clamp(5., 1800.);
    let raw = store.get(&s(&sv["id"])); let pw = raw.as_ref().map(|r| store.secrets(r)).unwrap_or(servers::Secrets { password: String::new(), passphrase: String::new() });
    let way = match Vpns::new(&g.join("vpns.json"), &seal, g).prepare(&sv, &store.list()) { Ok(w) => w, Err(e) => { entry["status"] = "failed".into(); update(&entry); return Ok(json!({ "error": e.to_string() })) } };
    let ws = b.workspace.lock().unwrap().clone(); let res = |p: &str| js::full(&Path::new(&ws).join(p).to_string_lossy());
    let r = match tool.as_str() { "server_run" => servers::exec(&sv, &action, Duration::from_secs_f64(secs), &pw, &way), "server_upload" => servers::upload(&sv, &res(&lit("local_path")), &lit("remote_path"), Duration::from_secs(600), &pw, &way), _ => servers::download(&sv, &lit("remote_path"), &res(&lit("local_path")), Duration::from_secs(600), &pw, &way) };
    entry["status"] = if r.code == 0 { "done" } else { "failed" }.into(); entry["code"] = r.code.into(); update(&entry);
    Ok(json!({ "text": format!("exit code {}\n{}", r.code, if r.output.is_empty() { "(no output)".into() } else { r.output }) }))
}
