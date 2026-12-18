//! Tools for Blender: a bridge to the "MCP for Blender" add-on (github.com/ahujasid/blender-mcp), which listens on a TCP socket inside Blender
//! (port DISPATCH_BLENDER_PORT, default 9876) and takes `{type, params}` JSON commands. Blender is started (DISPATCH_BLENDER_EXE) when a tool
//! needs it and nothing is listening.
use super::{js, mcp::{Server, Tool, Work, text}};
use anyhow::{Result, anyhow, bail};
use base64::Engine as _;
use serde_json::{Value, json};
use std::{io::{Read as _, Write as _}, net::{SocketAddr, TcpStream}, os::windows::process::CommandExt as _, sync::Mutex, time::{Duration, Instant}};

pub static SERVER: Server = Server { id: "blender", name: "dispatch-blender", version: "1.0.0", work: Work::Here(call), tools: &[
    Tool { name: "blender_scene_info", about: "Objects, materials and settings of the open Blender scene. Call this first.", takes: r#"{"type":"object","properties":{}}"# },
    Tool { name: "blender_object_info", about: "Details of one object: transform, mesh stats, materials, modifiers.", takes: r#"{"type":"object","properties":{"name":{"type":"string"}},"required":["name"]}"# },
    Tool { name: "blender_execute_python", about: "Run Python (bpy) inside the open Blender and return what it prints. Use it for everything else: import/export (FBX, glTF, OBJ), cleanup, remesh/decimate, UV unwrap, baking, materials and textures, scale and pivot, saving the .blend. Work in small steps and check the result.", takes: r#"{"type":"object","properties":{"code":{"type":"string"}},"required":["code"]}"# },
    Tool { name: "blender_viewport_screenshot", about: "Image of the current 3D viewport, to check your work visually.", takes: r#"{"type":"object","properties":{"max_size":{"type":"number","description":"Largest side in pixels, default 800"}}}"# },
] };

fn port() -> u16 { let n = super::small::number(&json!(std::env::var("DISPATCH_BLENDER_PORT").unwrap_or_default())); if n.is_finite() && n >= 1. && n <= 65535. { n as u16 } else { 9876 } }
fn listening() -> bool { TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port())), Duration::from_secs(2)).is_ok() }
/// One command: its `result`, or the add-on's own error message. The add-on answers with one JSON document and the socket then closes.
fn command(kind: &str, params: Value, secs: u64) -> Result<Option<Value>> {
    let mut s = TcpStream::connect(("127.0.0.1", port())).map_err(|e| if e.kind() == std::io::ErrorKind::ConnectionRefused { anyhow!("connect ECONNREFUSED 127.0.0.1:{}", port()) } else { anyhow!("{e}") })?;
    s.write_all(json!({ "type": kind, "params": params }).to_string().as_bytes())?; let end = Instant::now() + Duration::from_secs(secs); let (mut buf, mut chunk) = (vec![], [0u8; 65536]);
    loop {
        let Some(left) = end.checked_duration_since(Instant::now()) else { break }; s.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
        match s.read(&mut chunk) { Ok(0) | Err(_) => break, Ok(n) => buf.extend(&chunk[..n]) }
        if let Ok(j) = serde_json::from_slice::<Value>(&buf) { if j["status"] == "error" { bail!("{}", if js::truthy(&j["message"]) { js::text(&j["message"]) } else { "Blender error".into() }) } return Ok(j.get("result").cloned()) }
    }
    bail!("Blender did not answer within {secs}s.")
}
static STARTING: Mutex<()> = Mutex::new(());
/// Blender running with its add-on listening; started when it is not (calls wait for the same start).
fn ensure_blender() -> Result<()> {
    if listening() { return Ok(()) } let _one = STARTING.lock().unwrap(); if listening() { return Ok(()) }
    let exe = std::env::var("DISPATCH_BLENDER_EXE").unwrap_or_default(); if exe.is_empty() || !std::path::Path::new(&exe).exists() { bail!("Blender is not running and Dispatch does not know where it is installed. Open Tools > Blender in Dispatch.") }
    // Detached and visible, as the user would start it.
    std::process::Command::new(&exe).creation_flags(0x0000_0208).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map_err(|e| anyhow!("{e}"))?;
    for _ in 0..90 { std::thread::sleep(Duration::from_secs(1)); if listening() { return Ok(()) } }
    bail!("Blender started but the MCP add-on did not answer on port {}. Install it from Tools > Blender in Dispatch.", port())
}
/// What an answer says as text: a string as it is, a lone `result` as that, anything else as indented JSON.
fn say(r: Option<Value>) -> Vec<Value> {
    match r { None => vec![json!({ "type": "text" })], Some(Value::String(s)) => vec![text(s)], Some(v) => vec![text(match v.as_object() { Some(o) if o.len() == 1 && o.contains_key("result") => js::lit(o.get("result")), _ => serde_json::to_string_pretty(&v).unwrap_or_default() })] }
}
fn call(tool: &str, a: &Value) -> Result<Vec<Value>> {
    ensure_blender()?; let one = |k: &str| a.get(k).map(|v| json!({ k: v })).unwrap_or(json!({}));
    match tool {
        "blender_scene_info" => Ok(say(command("get_scene_info", json!({}), 180)?)),
        "blender_object_info" => Ok(say(command("get_object_info", one("name"), 180)?)),
        "blender_execute_python" => Ok(say(command("execute_code", one("code"), 180)?)),
        "blender_viewport_screenshot" => {
            let file = std::env::temp_dir().join(format!("dispatch-blender-{}-{}.png", std::process::id(), js::now())); let size = if js::truthy(&a["max_size"]) { a["max_size"].clone() } else { json!(800) };
            command("get_viewport_screenshot", json!({ "max_size": size, "filepath": file.to_string_lossy(), "format": "png" }), 180)?;
            let bytes = std::fs::read(&file).map_err(|_| anyhow!("ENOENT: no such file or directory, open '{}'", file.display()))?; let _ = std::fs::remove_file(&file);
            Ok(vec![json!({ "type": "image", "data": base64::engine::general_purpose::STANDARD.encode(bytes), "mimeType": "image/png" })])
        }
        _ => bail!("Unknown tool: {tool}"),
    }
}
