//! Which of Dispatch's own tool lists and which connected apps an agent gets, and how each CLI is told about them: Claude and Antigravity,
//! Gemini, Copilot take a JSON file or flag, Codex `-c` words, OpenCode its config. The tool lists Dispatch ships are served by the Dispatch
//! program itself (`<exe> --mcp <id>`), so a built-in one is `exe` + those arguments and needs no environment of its own.
use super::{js, usage::Spec};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};
use std::fs;

const SUPPORTED: [&str; 7] = ["claude", "codex", "opencode", "local", "antigravity", "gemini", "copilot"];
/// How a preset runs: a program found on the PATH (with its arguments, and whether it gets the engine's environment), a list Dispatch serves itself, or an HTTP server somebody else runs.
enum Kind { Program(&'static str, bool), Builtin, Remote }
/// id, name, kind, bossOnly (never taken from a template), auto (added by Dispatch alone)
const PRESETS: [(&str, &str, Kind, bool, bool); 9] = [("bellyflop", "Bellyflop", Kind::Program("bellyflop", true), false, false), ("rustxng", "RustXNG", Kind::Program("rustxng", false), false, false), ("ddgs", "DDGS", Kind::Program("ddgs", false), false, false),
    ("comfyui", "ComfyUI", Kind::Builtin, false, false), ("voicestudio", "VoiceStudio", Kind::Builtin, false, false), ("memory", "Memory", Kind::Builtin, true, false), ("unreal", "Unreal", Kind::Remote, false, false), ("blender", "Blender", Kind::Builtin, false, false), ("servers", "Servers", Kind::Builtin, false, true)];

/// What the engine passes along: the running program (it serves the built-in lists), the bellyflop program, where Unreal listens,
/// the extra environment of a preset, and the connected apps.
#[derive(Default)] pub struct Opts<'a> {
    pub memory: bool, pub servers: bool, pub connectors: Vec<Value>, pub catalog: Vec<Value>, pub apps_dir: Option<String>, pub agent: Option<String>,
    pub exe: String, pub bellyflop: Option<String>, pub remote_url: Option<&'a dyn Fn(&str) -> String>, pub builtin_env: Option<&'a dyn Fn(&str) -> Value>,
}

/// The tool lists a template asks for, each once.
pub fn selected(template: &Value) -> Result<Vec<String>> {
    let mut ids: Vec<String> = vec![]; for id in js::text(&template["extra"]["dispatch_mcp"]).split(',').map(|s| js::trim(s).to_string()).filter(|s| !s.is_empty()) {
        if !PRESETS.iter().any(|p| p.0 == id && !p.3 && !p.4) { bail!("Unknown Dispatch MCP: {id}") } if !ids.contains(&id) { ids.push(id); }
    } Ok(ids)
}
fn slug(s: &str) -> String { let t = regex::Regex::new(r"[^a-z0-9]+").unwrap().replace_all(&s.to_lowercase(), "_").into_owned(); js::cut(t.trim_matches('_'), 40) }
fn entries(servers: &Map<String, Value>, f: impl Fn(&Value) -> Value) -> Value { json!({ "mcpServers": servers.iter().map(|(k, v)| (k.clone(), f(v))).collect::<Map<_, _>>() }) }
/// `{...a, ...b}`
fn spread(a: Value, b: &Value) -> Value { let mut o = a.as_object().cloned().unwrap_or_default(); o.extend(b.as_object().cloned().unwrap_or_default()); o.into() }

/// What to pass the CLI of `provider`; `resolve` finds a program on the PATH. Fails with the words shown to the user.
pub fn configure(provider: &str, template: &Value, resolve: &dyn Fn(&str) -> Result<Spec>, local_config: Option<&str>, o: &Opts) -> Result<Value> {
    let mut ids = selected(template)?; let ok = SUPPORTED.contains(&provider);
    if o.memory && ok { ids.push("memory".into()); } if o.servers && ok { ids.push("servers".into()); }
    // The Boss can always work the computer itself. Its CLI loads these tools on demand, so they cost nothing per message.
    if ok && o.agent.as_deref() == Some("boss") && o.bellyflop.is_some() && !ids.iter().any(|i| i == "bellyflop") { ids.push("bellyflop".into()); }
    if !ids.is_empty() && !ok { bail!("Dispatch MCP is not yet supported for {provider}.") }
    let env_of = |id: &str| o.builtin_env.map_or(json!({}), |f| f(id)); let mut servers = Map::new();
    for id in &ids {
        let p = PRESETS.iter().find(|p| p.0 == id).unwrap(); let key = format!("dispatch_{id}");
        match &p.2 {
            Kind::Remote => { servers.insert(key, json!({ "url": o.remote_url.map_or_else(|| if id == "unreal" { "http://127.0.0.1:8000/mcp".into() } else { String::new() }, |f| f(id)) })); }
            Kind::Builtin => { servers.insert(key, json!({ "command": o.exe, "args": ["--mcp", id], "env": env_of(id) }).as_object().map(|m| { let mut m = m.clone(); if m["env"].as_object().is_some_and(|e| e.is_empty()) { m.shift_remove("env"); } Value::from(m) }).unwrap()); }
            Kind::Program(cmd, env) => {
                let cmd = if *id == "bellyflop" { o.bellyflop.as_deref().unwrap_or(cmd) } else { cmd };
                let spec = resolve(cmd).map_err(|_| anyhow!("{} MCP is not installed or not in PATH.", p.1))?; let all = [spec.args, vec!["mcp".to_string()]].concat(); let mut s = json!({ "command": spec.file, "args": all }); if *env { s["env"] = env_of(id); } servers.insert(key, s);
            }
        }
    }
    // Connectors (MCP page): every agent on a supported CLI gets them; other CLIs simply go without. A template may limit them: dispatch_apps is unset (all), "none", or a comma list of connection ids.
    let rule = js::trim(&js::text(&template["extra"]["dispatch_apps"])).to_string();
    let allowed: Option<Vec<String>> = if rule.is_empty() || rule == "all" { None } else if rule == "none" { Some(vec![]) } else { Some(rule.split(',').map(|x| slug(js::trim(x))).filter(|x| !x.is_empty()).collect()) };
    // Every agent gets one gateway that shows only the app names and looks tools up on demand: most CLIs put every tool's schema in every request, and
    // Claude Code, which leaves the schemas out, still lists every tool name (Vercel alone has over 300).
    let (mut gateway, mut connected) = (vec![], vec![]);
    if ok { for c in o.connectors.iter().filter(|c| allowed.as_ref().is_none_or(|a| a.contains(&js::lit(c.get("id"))))) {
        let app = if js::truthy(&c["url"]) { json!({ "url": c["url"] }) } else {
            let Ok(spec) = resolve(&js::text(&c["command"])) else { continue };
            let extra: Vec<String> = match &c["args"] { Value::Array(a) => a.iter().map(|x| js::lit(Some(x))).collect(), Value::String(s) => s.chars().map(String::from).collect(), _ => continue };
            let all = [spec.args, extra].concat(); let mut a = json!({ "command": spec.file, "args": all }); if js::truthy(&c["env"]) { a["env"] = c["env"].clone(); } a
        };
        gateway.push(spread(json!({ "id": c["id"], "name": c["name"], "desc": js::or(&c["desc"], &json!("")) }), &app));
        connected.push(c["name"].clone());
    } }
    // The app list goes in a file: on the command line it passed cmd.exe's 8191-character limit and the agent died at once.
    if !gateway.is_empty() {
        let dir = o.apps_dir.clone().unwrap_or_else(|| std::env::temp_dir().join("dispatch-apps").to_string_lossy().into_owned()); let agent = o.agent.clone().unwrap_or_else(|| "agent".into());
        let file = js::join(&dir, &format!("{}.json", regex::Regex::new(r"[^a-zA-Z0-9_-]").unwrap().replace_all(&agent, "_")));
        fs::create_dir_all(&dir)?; fs::write(&file, json!({ "apps": gateway, "catalog": o.catalog.iter().map(|x| json!({ "name": x["name"], "desc": js::cut(&js::text(&x["desc"]), 90) })).collect::<Vec<_>>() }).to_string())?;
        servers.insert("dispatch_apps".into(), json!({ "command": o.exe, "args": ["--mcp", "apps"], "env": { "DISPATCH_APPS_FILE": file } }));
    }
    let mut config = match local_config.filter(|c| !c.is_empty()) { Some(c) => serde_json::from_str::<Value>(c)?, None => json!({}) }; let has = !servers.is_empty(); let mut args: Vec<Value> = vec![];
    let url_or = |s: &Value, f: &dyn Fn(&str) -> Value, other: &dyn Fn(&Value) -> Value| s["url"].as_str().map_or_else(|| other(s), f);
    if provider == "claude" && has { args.push("--mcp-config".into()); args.push(entries(&servers, |s| url_or(s, &|u| json!({ "type": "http", "url": u }), &|s| s.clone())).to_string().into()); }
    if provider == "codex" { for (id, s) in &servers { args.push("-c".into()); args.push(match s["url"].as_str() {
        Some(u) => format!("mcp_servers.{id}={{url={}}}", json!(u)),
        None => format!("mcp_servers.{id}={{command={},args=[{}]{}}}", s["command"], s["args"].as_array().into_iter().flatten().map(|x| x.to_string()).collect::<Vec<_>>().join(","), s["env"].as_object().map_or(String::new(), |e| format!(",env={{{}}}", e.iter().map(|(k, v)| format!("{k}={}", json!(js::lit(Some(v))))).collect::<Vec<_>>().join(",")))) }.into()); } }
    if (provider == "opencode" || provider == "local") && has {
        let mcp: Map<String, Value> = servers.iter().map(|(id, s)| (id.clone(), match s["url"].as_str() { Some(u) => json!({ "type": "remote", "url": u, "enabled": true }),
            None => { let command = [vec![s["command"].clone()], s["args"].as_array().cloned().unwrap_or_default()].concat(); let mut m = json!({ "type": "local", "command": command, "enabled": true }); if js::truthy(&s["env"]) { m["environment"] = s["env"].clone(); } m } })).collect();
        if let Some(c) = config.as_object_mut() { c.insert("mcp".into(), mcp.into()); }
    }
    let json_of = |on: bool, f: &dyn Fn(&Value) -> Value| if on && has { entries(&servers, f) } else { Value::Null };
    let antigravity = json_of(provider == "antigravity", &|s| url_or(s, &|u| json!({ "url": u }), &|s| s.clone())); let gemini = json_of(provider == "gemini", &|s| url_or(s, &|u| json!({ "httpUrl": u }), &|s| s.clone()));
    let copilot = json_of(provider == "copilot", &|s| url_or(s, &|u| json!({ "type": "http", "url": u }), &|s| spread(json!({ "type": "local" }), s)));
    // An array of settings: the old core hung the tool list on it as a property, which counts as a key.
    let keys = match &config { Value::Object(m) => m.len(), Value::Array(a) => a.len() + usize::from((provider == "opencode" || provider == "local") && has), Value::String(s) => s.chars().count(), Value::Null => bail!("Cannot convert undefined or null to object"), _ => 0 };
    Ok(json!({ "codexServers": if provider == "codex" { Value::Object(servers.clone()) } else { Value::Null }, "args": args, "env": if keys > 0 { json!({ "OPENCODE_CONFIG_CONTENT": config.to_string() }) } else { json!({}) }, "ids": ids, "connected": connected, "antigravityConfig": antigravity, "geminiConfig": gemini, "copilotConfig": copilot }))
}
/// Every preset as the window's status list sees it: id → { remote, builtin, command }.
pub fn presets() -> Vec<(String, Value)> { PRESETS.iter().map(|p| (p.0.to_string(), match &p.2 { Kind::Program(c, _) => serde_json::json!({ "command": c }), Kind::Builtin => serde_json::json!({ "builtin": true }), Kind::Remote => serde_json::json!({ "remote": true }) })).collect() }

#[cfg(test)] mod apps {
    use super::*;
    #[::core::prelude::v1::test] fn claude_gets_one_gateway_and_no_app_of_its_own() {
        let dir = std::env::temp_dir().join(js::uuid()); let app = |id: &str| json!({ "id": id, "name": id, "url": "http://127.0.0.1:1/x" });
        for provider in ["claude", "codex"] {
            let o = Opts { exe: "dispatch.exe".into(), connectors: vec![app("vercel"), app("framer")], apps_dir: Some(dir.to_string_lossy().into_owned()), agent: Some("boss".into()), ..Opts::default() };
            let r = configure(provider, &json!({ "extra": {} }), &|_: &str| bail!("none"), None, &o).unwrap(); let args = r["args"].to_string();
            assert!(args.contains("dispatch_apps") && !args.contains("mcp_vercel") && !args.contains("mcp_framer"), "{provider}: {args}"); assert_eq!(r["connected"], json!(["vercel", "framer"]));
        }
        let listed = fs::read_to_string(dir.join("boss.json")).unwrap(); assert!(listed.contains("vercel") && listed.contains("framer")); let _ = fs::remove_dir_all(&dir);
    }
}
