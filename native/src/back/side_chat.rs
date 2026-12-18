//! Side chat: a quick question next to the work. Each answer is one run of a CLI in a folder of its own, continuing the same session, so
//! follow-up questions keep their context. It may read the project when a question needs it, never change it. The team hears nothing.
use super::js::{self, or, text, trim, truthy};
use anyhow::{Result, bail};
use serde_json::{Map, Value, json};
use std::{io::{BufRead as _, BufReader, Read as _}, path::PathBuf, process::{Child, Command, Stdio}, sync::{Arc, Mutex}};

const PROVIDERS: [&str; 4] = ["claude", "codex", "antigravity", "local"];
/// A custom AI, as the question needs it: config for OpenCode, or arguments and a key when it runs on Codex.
pub struct Custom { pub model: String, pub config: String, pub codex: Option<(Vec<String>, String, String)> }
#[derive(Default, Clone, Debug)]
pub struct Run { pub cmd: &'static str, pub parser: &'static str, pub session: String, pub args: Vec<String>, pub env: Vec<(String, String)> }
fn folder() -> PathBuf { let d = js::dispatch_home().join("side-chat"); let _ = std::fs::create_dir_all(&d); d }
fn rules(ws: &str) -> String {
    let look = if ws.is_empty() { String::new() } else { format!(" Only when a question needs it, look at the project in {ws}: read just the few files you need (to find a function or component, run dispatch index search <name> if you can run commands, then read only those lines).") };
    format!("You are a side assistant in Dispatch. Answer questions briefly and clearly. You start with no context about the user's project, and most questions need none.{look} You cannot change anything there.")
}
/// The command for one question. session: the CLI's own id from the answer before, empty for a new one.
pub fn command(c: &Value, question: &str, ws: &str, custom: Option<&Custom>) -> Result<Run> {
    let (provider, model, effort, session) = (text(&c["provider"]), text(&c["model"]), text(&c["effort"]), text(&c["session"])); let first = || format!("{}\n\n{question}", rules(ws)); let ask = || if session.is_empty() { first() } else { question.into() };
    let mut a: Vec<String> = vec![]; let flag = |a: &mut Vec<String>, f: &str, v: &str| if !v.is_empty() { a.extend([f.into(), v.into()]); }; let words = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let codex = |more: Vec<String>, env| {
        let mut a = if session.is_empty() { let mut a = words(&["exec", "--sandbox", "read-only", "-C", &folder().to_string_lossy()]); flag(&mut a, "--add-dir", ws); a } else { words(&["exec", "resume", &session]) };
        a.extend(words(&["--json", "--skip-git-repo-check"])); a.extend(more); a.push(ask()); Run { cmd: "codex", parser: "codex", args: a, env, ..Default::default() }
    };
    Ok(match provider.as_str() {
        "claude" => {
            let id = if session.is_empty() { js::uuid() } else { session.clone() }; a.extend(words(&["-p", question, "--output-format", "stream-json", "--include-partial-messages", "--verbose", "--tools", if ws.is_empty() { "" } else { "Read,Grep,Glob" }])); flag(&mut a, "--add-dir", ws);
            if session.is_empty() { a.extend(words(&["--session-id", &id, "--append-system-prompt", &rules(ws)])); } else { flag(&mut a, "--resume", &id); } flag(&mut a, "--model", &model); flag(&mut a, "--effort", &effort); Run { cmd: "claude", parser: "claude", session: id, args: a, env: vec![] }
        }
        "codex" => { flag(&mut a, "-m", &model); if !effort.is_empty() { flag(&mut a, "-c", &format!("model_reasoning_effort=\"{effort}\"")); } codex(a, vec![]) }
        // Plan mode: it may look at files but changes nothing.
        "antigravity" => { a.extend(words(&["-p", &ask(), "--output-format", "stream-json", "--mode", "plan"])); flag(&mut a, "--add-dir", ws); flag(&mut a, "--conversation", &session); flag(&mut a, "--model", &model); flag(&mut a, "--effort", &effort); Run { cmd: "agy", parser: "antigravity", args: a, ..Default::default() } }
        "local" => {
            let Some(x) = custom else { bail!("Add this model under Providers, Custom AI first.") };
            // OpenCode lost the conversation on a Responses API server: every follow-up came back empty.
            if let Some((args, key, value)) = &x.codex { return Ok(codex(args.clone(), vec![(key.clone(), if value.is_empty() { "none".into() } else { value.clone() })])) }
            let mut config: Value = serde_json::from_str(&x.config)?; let mut tools = json!({ "bash": false, "edit": false, "write": false, "patch": false, "webfetch": false }); if ws.is_empty() { for t in ["read", "grep", "glob", "list"] { tools[t] = false.into(); } } config["tools"] = tools;
            a.extend(words(&["run", "--format", "json", "-m", &format!("dispatch-local/{}", x.model)])); flag(&mut a, "--session", &session); a.push(ask()); Run { cmd: "opencode", parser: "opencode", args: a, env: vec![("OPENCODE_CONFIG_CONTENT".into(), config.to_string())], ..Default::default() }
        }
        p => bail!("Side chat does not support {p}."),
    })
}
/// What one line of the CLI's stream says: delta, block, session, done, final, error; only what it has.
pub fn parse(provider: &str, line: &str) -> Map<String, Value> {
    let mut o = Map::new(); let Ok(e) = serde_json::from_str::<Value>(line) else { return o }; let mut put = |k: &str, v: Value| if !v.is_null() { o.insert(k.into(), v); }; let failed = Value::from("The answer failed."); let kind = e["type"].as_str().unwrap_or("");
    match provider {
        "claude" => if kind == "stream_event" && e["event"]["type"] == "content_block_delta" && e["event"]["delta"]["type"] == "text_delta" { put("delta", e["event"]["delta"]["text"].clone()); }
            else if kind == "result" { put("done", true.into()); put("final", e["result"].as_str().unwrap_or("").into()); put("error", if truthy(&e["is_error"]) { text(or(&e["result"], &failed)) } else { String::new() }.into()); },
        "codex" => if kind == "thread.started" { put("session", e["thread_id"].clone()); } else if kind == "item.completed" && e["item"]["type"] == "agent_message" { put("delta", e["item"]["text"].clone()); put("block", true.into()); } else if kind == "turn.failed" || kind == "error" { put("error", or(or(&e["error"]["message"], &e["message"]), &failed).clone()); },
        "antigravity" => if e["event"] == "init" { put("session", e["conversation_id"].clone()); } else if e["event"] == "result" { let r = &e["result"]; put("done", true.into()); put("session", r["conversation_id"].clone()); put("final", text(&r["response"]).into()); put("error", if r["status"] == "ERROR" { text(or(&r["error"], &failed)).split('\n').next().unwrap_or("").to_string() } else { String::new() }.into()); },
        _ => { let (s, t) = (&e["sessionID"], &e["part"]["text"]); if truthy(s) && !truthy(t) { put("session", s.clone()); } else if kind == "text" && truthy(t) { put("delta", t.clone()); put("block", true.into()); put("session", s.clone()); } else if kind == "error" { put("error", or(or(&e["error"]["data"]["message"], &e["error"]["message"]), &failed).clone()); } }
    } o
}

fn file() -> PathBuf { js::dispatch_home().join("side-chat.json") }
fn read() -> Value {
    let v = js::read_json(&file()).unwrap_or_default(); let mut m = v["messages"].as_array().cloned().unwrap_or_default(); if m.len() > 200 { m.drain(..m.len() - 200); } let w = |k: &str, d: &str| or(&v[k], &d.into()).clone();
    json!({ "provider": w("provider", "claude"), "model": w("model", ""), "effort": w("effort", ""), "session": w("session", ""), "messages": m })
}
fn write(s: Value) -> Result<Value> { js::write_json(&file(), &s)?; Ok(s) }
fn pick(s: &mut Value, c: &Value) { for k in ["provider", "model", "effort"] { if let Some(v) = c[k].as_str().filter(|v| k != "provider" || PROVIDERS.contains(v)) { s[k] = v.into(); } } }
/// A program by name: its file and the arguments in front. And where the answer goes as it comes.
pub type Find = dyn Fn(&str) -> Result<(String, Vec<String>)> + Send + Sync;
pub type Send_ = dyn Fn(Value) + Send + Sync;
#[derive(Clone)]
pub struct SideChat { running: Arc<Mutex<Option<(String, Arc<Mutex<Child>>)>>>, find: Arc<Find>, send: Arc<Send_> }
impl SideChat {
    pub fn new(find: Arc<Find>, send: Arc<Send_>) -> Self { Self { running: Default::default(), find, send } }
    pub fn state(&self) -> Value { read() }
    pub fn state_now() -> Value { read() }
    pub fn stop(&self) { if let Some((_, c)) = self.running.lock().unwrap().take() { let _ = c.lock().unwrap().kill(); } }
    pub fn reset(&self, c: &Value) -> Result<Value> { self.stop(); let mut s = read(); pick(&mut s, c); s["session"] = "".into(); s["messages"] = json!([]); write(s) }
    /// Another model starts a fresh session: one CLI cannot go on with another's.
    pub fn choose(&self, c: &Value) -> Result<Value> { let old = read(); let mut s = old.clone(); pick(&mut s, c); if s["provider"] != old["provider"] || s["model"] != old["model"] { s["session"] = "".into(); } write(s) }
    pub fn ask(&self, question: &str, ws: &str, custom: Option<&Custom>) -> Result<String> {
        let q = trim(question); if q.is_empty() { bail!("Write a question.") } let mut running = self.running.lock().unwrap(); if running.is_some() { bail!("Wait for the answer, or stop it.") }
        let mut s = read(); let id = js::uuid(); let resumed = truthy(&s["session"]); let run = command(&s, q, ws, custom)?; let (exe, mut args) = (self.find)(run.cmd)?; args.extend(run.args); let now = js::now();
        let by = (s["provider"].clone(), s["model"].clone()); if let Some(m) = s["messages"].as_array_mut() { m.push(json!({ "id": format!("{id}q"), "role": "you", "text": q, "t": now })); m.push(json!({ "id": id, "role": "ai", "text": "", "t": now, "provider": by.0, "model": by.1, "pending": true })); }
        if !run.session.is_empty() { s["session"] = run.session.into(); } let mut session = text(&s["session"]); write(s)?;
        let finish = { let (me, id) = (self.clone(), id.clone()); move |answer: String, error: String, stopped: bool, said: String, session: String| {
            { let mut r = me.running.lock().unwrap(); if r.as_ref().is_some_and(|r| r.0 == id) { *r = None; } } let mut s = read(); let a = trim(&answer); let mut told = (String::new(), String::new());
            if let Some(m) = s["messages"].as_array_mut().and_then(|l| l.iter_mut().find(|m| m["id"] == id.as_str())) {
                if !a.is_empty() { m["text"] = a.into(); } m["pending"] = false.into();
                if a.is_empty() { let last = trim(&said).rsplit('\n').next().unwrap_or(""); m["error"] = if !error.is_empty() { error } else if stopped { "Stopped.".into() } else { js::cut(if last.is_empty() { "No answer came back." } else { last }, 300) }.into(); }
                told = (text(&m["text"]), text(&m["error"]));
            }
            // A first question without an answer leaves no session to go on with.
            s["session"] = if a.is_empty() && !resumed { String::new() } else { session }.into(); let _ = write(s); (me.send)(json!({ "id": id, "done": true, "text": told.0, "error": told.1 }));
        } };
        use std::os::windows::process::CommandExt as _; let child = Command::new(&exe).args(&args).current_dir(folder()).envs(run.env).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(0x0800_0000).spawn();
        let mut child = match child { Ok(c) => c, Err(e) => { let e = format!("{exe} could not start: {e}"); std::thread::spawn(move || finish(String::new(), e, false, String::new(), session)); return Ok(id) } };
        let (out, mut err) = (child.stdout.take(), child.stderr.take()); let child = Arc::new(Mutex::new(child)); *running = Some((id.clone(), child.clone())); let (me, mine) = (self.clone(), id.clone());
        let said = std::thread::spawn(move || { let mut t = vec![]; if let Some(e) = err.as_mut() { let _ = e.read_to_end(&mut t); } js::last(&String::from_utf8_lossy(&t), 4000).to_string() });
        std::thread::spawn(move || {
            let (mut answer, mut error) = (String::new(), String::new()); let mut tell = |answer: &mut String, t: String| { answer.push_str(&t); (me.send)(json!({ "id": mine, "delta": t })); };
            let mut lines = BufReader::new(out.expect("piped")); let mut l = vec![];
            while lines.read_until(b'\n', &mut l).is_ok_and(|n| n > 0) {
                let r = parse(run.parser, &String::from_utf8_lossy(&l)); l.clear(); let g = |k: &str| r.get(k).map(text).unwrap_or_default(); let (s, e, d, f) = (g("session"), g("error"), g("delta"), g("final")); if !s.is_empty() { session = s; } if !e.is_empty() { error = e; }
                if !d.is_empty() { let d = if r.contains_key("block") && !answer.is_empty() { format!("\n\n{d}") } else { d }; tell(&mut answer, d); } if r.contains_key("done") && !f.is_empty() && answer.is_empty() { tell(&mut answer, f); }
            }
            // Stopped by hand: the entry is already gone.
            let stopped = me.running.lock().unwrap().as_ref().is_none_or(|r| r.0 != mine); let said = said.join().unwrap_or_default(); let _ = child.lock().unwrap().wait(); finish(answer, error, stopped, said, session);
        });
        Ok(id)
    }
}
