//! Progress and preview pictures of a ComfyUI job, for Outputs. ComfyUI sends them to the client that queued the prompt, so Dispatch
//! listens under that client's id.
use base64::Engine as _;
use serde_json::{Value, json};
use std::{net::TcpStream, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}};
use tungstenite::{Message, client::IntoClientRequest as _};

pub struct Frame<'a> { pub mime: String, pub data: &'a [u8], pub prompt: Option<String> }
/// [u32 event][...]: event 1 is [u32 format][picture], event 4 is [u32 length][words about it as JSON][picture].
pub fn preview_frame(b: &[u8]) -> Option<Frame<'_>> {
    let n = |at: usize| Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?)); let second = n(4)?;
    match n(0)? {
        1 => Some(Frame { mime: if second == 2 { "image/png" } else { "image/jpeg" }.into(), data: &b[8..], prompt: None }),
        4 => { let m = b.get(8..8 + second as usize)?; let m: Value = serde_json::from_slice(m).unwrap_or_default(); Some(Frame { mime: m["image_type"].as_str().filter(|t| !t.is_empty()).unwrap_or("image/jpeg").into(), data: &b[8 + second as usize..], prompt: m["prompt_id"].as_str().map(String::from) }) }
        _ => None,
    }
}
/// What one message means for the job it belongs to: { id, value, max, node } or { id, done }.
pub fn progress(text: &str, current: &mut Option<String>) -> Option<Value> {
    let m: Value = serde_json::from_str(text).ok()?; let d = &m["data"]; let id = d["prompt_id"].as_str().filter(|i| !i.is_empty()).map(String::from); if id.is_some() { *current = id.clone(); }
    match m["type"].as_str()? {
        "progress" => { let mut o = json!({ "id": (*current).as_ref()? }); for k in ["value", "max", "node"] { if let Some(v) = d.get(k) { o[k] = v.clone(); } } Some(o) }
        "executing" => Some(if d["node"].is_null() { json!({ "id": id?, "done": true }) } else { json!({ "id": id?, "node": d["node"] }) }),
        "execution_success" | "execution_error" | "execution_interrupted" => Some(json!({ "id": id?, "done": true })),
        _ => None,
    }
}
/// Listens until dropped; connects again when ComfyUI goes and comes back.
pub struct Listener(Arc<AtomicBool>);
impl Drop for Listener { fn drop(&mut self) { self.0.store(true, Ordering::Relaxed); } }
pub fn listen(url: &str, client: &str, tell: impl Fn(Value) + Send + 'static) -> Listener {
    let off = Arc::new(AtomicBool::new(false)); let o = off.clone(); let id: String = url::form_urlencoded::byte_serialize(client.as_bytes()).collect::<String>().replace('+', "%20"); let base = url.trim_end_matches('/').to_string(); let host = base.split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("").to_string(); let address = format!("{}/ws?clientId={id}", base.replacen("http", "ws", 1));
    std::thread::spawn(move || {
        let (mut current, mut shown): (Option<String>, Option<Instant>) = (None, None); let stop = || o.load(Ordering::Relaxed);
        while !stop() {
            let open = || { let s = TcpStream::connect(if host.contains(':') { host.clone() } else { format!("{host}:80") }).ok()?; s.set_read_timeout(Some(Duration::from_millis(500))).ok()?; Some(tungstenite::client(address.as_str().into_client_request().ok()?, s).ok()?.0) };
            if let Some(mut ws) = open() { while !stop() { match ws.read() {
                Ok(Message::Text(t)) => if let Some(e) = progress(&t, &mut current) { tell(e); },
                Ok(Message::Binary(b)) => if let Some(f) = preview_frame(&b) && let Some(id) = f.prompt.clone().or_else(|| current.clone()) && !f.data.is_empty() && shown.is_none_or(|t| t.elapsed() >= Duration::from_millis(700)) { shown = Some(Instant::now()); tell(json!({ "id": id, "preview": format!("data:{};base64,{}", f.mime, base64::engine::general_purpose::STANDARD.encode(f.data)) })); },
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {} Err(_) | Ok(Message::Close(_)) => break, Ok(_) => {}
            } } if stop() { let _ = ws.close(None); } }
            for _ in 0..30 { if stop() { return } std::thread::sleep(Duration::from_millis(100)); }
        }
    });
    Listener(off)
}
