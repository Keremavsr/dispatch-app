//! A bridge to VoiceStudio's own MCP server (Streamable HTTP at <url>/mcp/): VoiceStudio is started on demand, and generated audio is
//! saved into the workspace (<workspace>/.dispatch/outputs) and logged so it shows under Outputs. Env: VOICE_URL, DISPATCH_OUTPUTS,
//! DISPATCH_AGENT, OMNIVOICE_API_KEY (optional).
use super::{js, net, tools};
use anyhow::{Result, bail};
use base64::Engine as _;
use serde_json::{Value, json};
use std::{io::{BufRead as _, Write as _}, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}, time::{Duration, Instant}};

fn env(k: &str) -> String { std::env::var(k).unwrap_or_default() }
fn base() -> String { let u = env("VOICE_URL"); (if u.is_empty() { "http://127.0.0.1:3900".to_string() } else { u }).trim_end_matches('/').into() }
fn agent() -> String { let a = env("DISPATCH_AGENT"); if a.is_empty() { "agent".into() } else { a } }
fn log(mut e: Value) {
    let l = env("DISPATCH_OUTPUTS"); if l.is_empty() { return }
    let mut o = json!({ "time": js::now(), "agent": agent(), "tool": "voicestudio" }); for (k, v) in e.as_object_mut().into_iter().flatten() { o[k.as_str()] = v.take(); }
    if let Some(d) = Path::new(&l).parent() { let _ = std::fs::create_dir_all(d); } if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(&l) { let _ = writeln!(f, "{o}"); }
}
fn outdir() -> Option<PathBuf> { let l = env("DISPATCH_OUTPUTS"); (!l.is_empty()).then(|| Path::new(&l).parent().unwrap_or(Path::new("")).join("outputs")) }
fn up() -> bool { net::send("GET", &format!("{}/", base()), &[], None, Duration::from_secs(2)).is_ok_and(|(a, _)| a.status < 500) }

static SESSION: Mutex<String> = Mutex::new(String::new());
static READY: Mutex<bool> = Mutex::new(false);
fn post(body: &Value) -> Result<Option<Value>> {
    let mut h = vec![("content-type".to_string(), "application/json".to_string()), ("accept".into(), "application/json, text/event-stream".into()), ("X-OmniVoice-Client-Id".into(), "dispatch".into())];
    let s = SESSION.lock().unwrap().clone(); if !s.is_empty() { h.push(("mcp-session-id".into(), s)); } let key = env("OMNIVOICE_API_KEY"); if !key.is_empty() { h.push(("authorization".into(), format!("Bearer {key}"))); }
    let (a, hs) = net::send("POST", &format!("{}/mcp/", base()), &h, Some(body.to_string().as_bytes()), Duration::from_secs(15 * 60))?;
    if let Some((_, v)) = hs.iter().find(|(k, _)| k.eq_ignore_ascii_case("mcp-session-id")) { *SESSION.lock().unwrap() = v.clone(); }
    if a.status == 202 || body.get("id").is_none() { return Ok(None) }
    let text = String::from_utf8_lossy(&a.body).into_owned();
    if !a.ok() { bail!("VoiceStudio {}: {}", a.status, js::cut(&text, 400)) }
    if !a.kind.contains("event-stream") { return Ok(Some(serde_json::from_str(&text)?)) }
    let msgs: Vec<Value> = text.lines().filter_map(|l| l.strip_prefix("data:")).filter_map(|l| serde_json::from_str(l).ok()).collect();
    Ok(msgs.iter().find(|m| m["id"] == body["id"]).cloned().or_else(|| msgs.last().cloned()))
}
fn connect() -> Result<()> {
    let mut ready = READY.lock().unwrap(); if *ready { return Ok(()) }
    if !up() {
        tools::voice_start()?; log(json!({ "kind": "job", "id": format!("voice-start-{}", js::now()), "status": "starting VoiceStudio" }));
        let end = Instant::now() + Duration::from_secs(180);
        while !up() { if Instant::now() > end { bail!("VoiceStudio did not start within 3 minutes at {}. Ask the user to open it.", base()) } std::thread::sleep(Duration::from_secs(2)); }
    }
    let init = post(&json!({ "jsonrpc": "2.0", "id": "init", "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "dispatch", "version": "1.0.0" } } }))?;
    if let Some(i) = &init && !i["error"].is_null() { bail!("{}", js::text(&i["error"]["message"])) }
    post(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?; *ready = true; Ok(())
}
fn save(buf: &[u8], ext: &str) -> String {
    let Some(out) = outdir() else { return String::new() }; let _ = std::fs::create_dir_all(&out);
    let stamp = js::iso(js::now()).replace([':', '.'], "-"); let file = out.join(format!("voice_{stamp}_{}.{ext}", js::hex(2))).to_string_lossy().into_owned();
    let _ = std::fs::write(&file, buf); log(json!({ "kind": "file", "file": file, "size": buf.len() })); file
}
/// Base64 audio is saved to a file and replaced by its path, so the agent's context stays small.
pub fn capture(mut result: Value) -> Value {
    let b64 = base64::engine::general_purpose::STANDARD;
    for item in result["content"].as_array_mut().into_iter().flatten() {
        if item["type"] == "audio" && js::truthy(&item["data"]) {
            let mime = js::text(&item["mimeType"]); let ext = mime.split('/').nth(1).filter(|x| !x.is_empty()).unwrap_or("wav").to_string(); let data = b64.decode(js::text(&item["data"])).unwrap_or_default();
            item["type"] = "text".into(); item["text"] = format!("Saved audio: {}", save(&data, &ext)).into(); if let Some(o) = item.as_object_mut() { o.shift_remove("data"); } continue
        }
        if item["type"] != "text" { continue } let Ok(mut obj) = serde_json::from_str::<Value>(&js::text(&item["text"])) else { continue }; let mut changed = false;
        if js::truthy(&obj["wav_base64"]) { let d = b64.decode(js::text(&obj["wav_base64"])).unwrap_or_default(); obj["saved_path"] = save(&d, "wav").into(); if let Some(o) = obj.as_object_mut() { o.shift_remove("wav_base64"); } changed = true; }
        else if js::truthy(&obj["output_path"]) && Path::new(&js::text(&obj["output_path"])).exists() { let f = js::text(&obj["output_path"]); let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0); log(json!({ "kind": "file", "file": f, "size": size })); }
        else if js::truthy(&obj["audio_url"]) {
            let u = js::text(&obj["audio_url"]); let full = if u.starts_with("http") { u.clone() } else { format!("{}/{}", base(), u.trim_start_matches('/')) };
            if let Ok((a, _)) = net::send("GET", &full, &[], None, Duration::from_secs(120)) && a.ok() { let ext = Path::new(u.split('?').next().unwrap_or("")).extension().map(|e| e.to_string_lossy().into_owned()).filter(|e| !e.is_empty()).unwrap_or_else(|| "wav".into()); obj["saved_path"] = save(&a.body, &ext).into(); changed = true; }
        }
        if changed { item["text"] = obj.to_string().into(); }
    }
    result
}
fn handle(m: &Value, next: &AtomicU64) -> Option<Value> {
    let reply = |r: Value| { let mut o = json!({ "jsonrpc": "2.0", "id": m["id"] }); if let Some(x) = r.as_object() { for (k, v) in x { o[k.as_str()] = v.clone(); } } Some(o) };
    if m["method"] == "initialize" { return reply(json!({ "result": { "protocolVersion": js::or(&m["params"]["protocolVersion"], &"2025-06-18".into()), "capabilities": { "tools": {} }, "serverInfo": { "name": "dispatch-voicestudio", "version": "1.0.0" } } })) }
    m.get("id")?;
    // Listing the tools must not launch the app: every agent asks at start-up. Only a real call starts VoiceStudio.
    if m["method"] == "tools/list" && !up() { return reply(json!({ "result": { "tools": idle_tools() } })) }
    if m["method"] == "ping" { return reply(json!({ "result": {} })) }
    // Only a tool call needs the app; anything else (prompts, resources, logging, ...) is answered empty.
    if m["method"] != "tools/call" && m["method"] != "tools/list" { return reply(json!({ "result": match m["method"].as_str() { Some("resources/list") => json!({ "resources": [] }), Some("resources/templates/list") => json!({ "resourceTemplates": [] }), Some("prompts/list") => json!({ "prompts": [] }), _ => json!({}) } })) }
    let r = (|| -> Result<Value> {
        connect()?; let mut up_msg = m.clone(); up_msg["id"] = next.fetch_add(1, Ordering::Relaxed).into();
        let Some(r) = post(&up_msg)? else { return Ok(json!({ "result": {} })) };
        if !r["error"].is_null() { return Ok(json!({ "error": r["error"] })) }
        Ok(json!({ "result": if m["method"] == "tools/call" { capture(r["result"].clone()) } else { r["result"].clone() } }))
    })();
    match r { Ok(x) => reply(x), Err(e) => { if e.to_string().contains("did not start") || e.to_string().contains("error sending") { *READY.lock().unwrap() = false; } reply(json!({ "error": { "code": -32000, "message": e.to_string() } })) } }
}
/// `--mcp voicestudio`: serves until the CLI closes the line.
pub fn serve() -> i32 {
    let out = Arc::new(Mutex::new(std::io::stdout())); let next = Arc::new(AtomicU64::new(1));
    for l in std::io::stdin().lock().split(b'\n').map_while(Result::ok) {
        let Ok(m) = serde_json::from_slice::<Value>(&l) else { continue }; let (out, next) = (out.clone(), next.clone());
        std::thread::spawn(move || if let Some(r) = handle(&m, &next) { let mut o = out.lock().unwrap(); let _ = writeln!(o, "{r}"); let _ = o.flush(); });
    }
    0
}

/// The tool names shown while VoiceStudio is off; the first call starts the app and runs the real tool.
fn idle_tools() -> Value {
    let any = json!({ "type": "object", "additionalProperties": true });
    let t = |n: &str, d: &str| json!({ "name": n, "description": format!("{d} (VoiceStudio starts on the first call.)"), "inputSchema": any.clone() });
    json!([t("check_health", "Check that VoiceStudio is running"), t("clone_voice", "Clone a voice from a sample"), t("describe_voice", "Describe a voice"), t("design_voice", "Design a new voice from a description"),
        t("generate_speech", "Generate speech from text"), t("list_languages", "List supported languages"), t("list_personalities", "List personalities"), t("list_voices", "List voices"), t("transcribe", "Transcribe audio to text")])
}
