//! Dispatch's own tools for agents, all made the same way: a name, what it is for, what it takes, and who does the work. A new tool is one
//! entry in a list. An agent's CLI starts `Dispatch.exe --mcp <list>` and talks to it in JSON lines (Model Context Protocol, stdio).
use super::js;
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::{io::{BufRead as _, Write as _}, sync::Arc, time::Duration};

/// takes: a JSON Schema as text.
pub struct Tool { pub name: &'static str, pub about: &'static str, pub takes: &'static str }
/// Does the work: by the running Dispatch (which checks access, asks the user where it has to, and logs the call), or here.
/// `Gateway`: for a list that tells the CLI how to use it (`instructions`) and hands back whole results, as another server's answer must reach the CLI untouched.
pub enum Work { App { address: &'static str, away: &'static str }, Here(fn(&str, &Value) -> Result<Vec<Value>>), Gateway { instructions: fn() -> String, call: fn(&str, &Value) -> Result<Value> } }
pub struct Server { pub id: &'static str, pub name: &'static str, pub version: &'static str, pub tools: &'static [Tool], pub work: Work }
pub const ALL: &[&Server] = &[&super::mcp_servers::SERVER, &super::mcp_apps::SERVER, &super::mcp_blender::SERVER, &super::mcp_comfy::SERVER];

pub fn text(t: impl Into<String>) -> Value { json!({ "type": "text", "text": t.into() }) }
/// Asks the running Dispatch; the answer is its text.
pub fn ask_app(address: &str, away: &str, tool: &str, args: &Value) -> Result<String> {
    let url = std::env::var(address).ok().filter(|u| !u.is_empty()).ok_or_else(|| anyhow!("{away}"))?; let agent = std::env::var("DISPATCH_AGENT").ok().filter(|a| !a.is_empty()).unwrap_or_else(|| "agent".into());
    let r = super::net::post(&url, &json!({ "tool": tool, "args": args, "agent": agent }), Duration::from_secs(40 * 60))?.json()?; if js::truthy(&r["error"]) { bail!("{}", js::text(&r["error"])) } Ok(js::lit(r.get("text")))
}
fn call(s: &Server, tool: &str, args: &Value) -> Value { let r = match &s.work { Work::App { address, away } => ask_app(address, away, tool, args).map(|t| vec![text(t)]), Work::Here(f) => f(tool, args), Work::Gateway { call, .. } => return call(tool, args).unwrap_or_else(|e| json!({ "content": [text(e.to_string())], "isError": true })) }; match r { Ok(c) => json!({ "content": c }), Err(e) => json!({ "content": [text(e.to_string())], "isError": true }) } }
fn answer(s: &Server, m: &Value) -> Option<Value> {
    let id = m.get("id"); let ok = |r: Value| { let mut o = json!({ "jsonrpc": "2.0" }); if let Some(i) = id { o["id"] = i.clone(); } o["result"] = r; Some(o) };
    match m["method"].as_str().unwrap_or("") {
        "initialize" => { let mut r = json!({ "protocolVersion": js::or(&m["params"]["protocolVersion"], &"2025-06-18".into()), "capabilities": { "tools": {} }, "serverInfo": { "name": s.name, "version": s.version } }); if let Work::Gateway { instructions, .. } = &s.work { r["instructions"] = instructions().into(); } ok(r) }
        "tools/list" => ok(json!({ "tools": s.tools.iter().map(|t| json!({ "name": t.name, "description": t.about, "inputSchema": serde_json::from_str::<Value>(t.takes).unwrap_or_default() })).collect::<Vec<_>>() })),
        "tools/call" => { let a = &m["params"]["arguments"]; ok(call(s, m["params"]["name"].as_str().unwrap_or(""), js::or(a, &json!({})))) }
        "ping" => ok(json!({})),
        _ => id.map(|i| json!({ "jsonrpc": "2.0", "id": i, "error": { "code": -32601, "message": "Method not found" } })),
    }
}
/// `--mcp <id>`: serves until the CLI closes the line. Calls run side by side: one may wait for the user.
pub fn run() -> Option<i32> {
    let mut a = std::env::args().skip(1); if a.next().as_deref() != Some("--mcp") { return None } let id = a.next().unwrap_or_default(); if id == "memory" { return Some(super::mcp_memory::serve()) } if id == "voicestudio" { return Some(super::mcp_voice::serve()) } let Some(s) = ALL.iter().find(|s| s.id == id) else { eprintln!("No such tool list: {id}"); return Some(2) };
    let out = Arc::new(std::sync::Mutex::new(std::io::stdout())); let mut busy = vec![];
    for l in std::io::stdin().lock().split(b'\n').map_while(Result::ok) {
        let Ok(m) = serde_json::from_slice::<Value>(&l) else { continue }; let out = out.clone(); let work = move || if let Some(r) = answer(s, &m) { let mut o = out.lock().unwrap(); let _ = writeln!(o, "{r}"); let _ = o.flush(); };
        if l.windows(12).any(|w| w == b"\"tools/call\"") { busy.retain(|t: &std::thread::JoinHandle<()>| !t.is_finished()); busy.push(std::thread::spawn(work)); } else { work(); }
    }
    for t in busy { let _ = t.join(); } Some(0)
}
#[cfg(test)]
mod tests {
    #[test] fn every_tool_is_complete() { for s in super::ALL { let mut seen = vec![]; for t in s.tools { let v: serde_json::Value = serde_json::from_str(t.takes).expect(t.name); assert_eq!(v["type"], "object", "{}", t.name); assert!(!t.about.is_empty() && !seen.contains(&t.name), "{}", t.name); for r in v["required"].as_array().into_iter().flatten() { assert!(v["properties"].get(r.as_str().unwrap()).is_some(), "{} needs {r}", t.name); } seen.push(t.name); } } }
}
