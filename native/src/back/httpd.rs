//! A small HTTP/1.1 server for Dispatch's own bridges on this computer (Bellyflop's image model, the browser relay, working
//! from another computer). One thread per connection; a handler gets the request and answers it, or keeps the stream for
//! server-sent events.
use std::{collections::HashMap, io::{BufRead, BufReader, Read, Write}, net::{TcpListener, TcpStream}, sync::Arc};

pub struct Request { pub method: String, pub path: String, pub query: HashMap<String, String>, pub headers: HashMap<String, String>, pub body: Vec<u8>, pub peer: String }
impl Request { pub fn header(&self, k: &str) -> &str { self.headers.get(&k.to_lowercase()).map(String::as_str).unwrap_or("") } pub fn json(&self) -> serde_json::Value { serde_json::from_slice(&self.body).unwrap_or(serde_json::json!({})) } }
pub enum Reply { Send(u16, &'static str, Vec<u8>), /// The handler keeps the connection (events); the headers were written.
    Kept, None }
pub fn json(code: u16, v: &serde_json::Value) -> Reply { Reply::Send(code, "application/json", v.to_string().into_bytes()) }
pub type Handler = dyn Fn(Request, &mut TcpStream) -> Reply + Send + Sync;

fn decode(s: &str) -> String { let b = s.as_bytes(); let mut out = Vec::new(); let mut i = 0; while i < b.len() { match b[i] { b'+' => { out.push(b' '); i += 1 } b'%' if i + 2 < b.len() => { if let Ok(x) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16) { out.push(x); i += 3 } else { out.push(b'%'); i += 1 } } c => { out.push(c); i += 1 } } } String::from_utf8_lossy(&out).into_owned() }
fn status_text(c: u16) -> &'static str { match c { 200 => "OK", 204 => "No Content", 400 => "Bad Request", 401 => "Unauthorized", 403 => "Forbidden", 404 => "Not Found", 413 => "Payload Too Large", 503 => "Service Unavailable", _ => "OK" } }
pub fn write(stream: &mut TcpStream, code: u16, kind: &str, body: &[u8]) { write_with(stream, code, kind, "", body) }
/// As `write`, with more header lines, each ended by \r\n.
pub fn write_with(stream: &mut TcpStream, code: u16, kind: &str, more: &str, body: &[u8]) { let _ = write!(stream, "HTTP/1.1 {code} {}\r\n{more}Content-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", status_text(code), body.len()); let _ = stream.write_all(body); let _ = stream.flush(); }
/// Starts the head of an event stream; then write `data: ...\n\n` lines to the stream.
pub fn events_with(stream: &mut TcpStream, more: &str) -> bool { write!(stream, "HTTP/1.1 200 OK\r\n{more}Content-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\n: hello\n\n").and_then(|_| stream.flush()).is_ok() }

fn read(stream: &TcpStream, most: usize) -> Option<Request> {
    let mut r = BufReader::new(stream.try_clone().ok()?); let mut line = String::new(); r.read_line(&mut line).ok()?;
    let mut parts = line.trim_end().splitn(3, ' '); let method = parts.next()?.to_string(); let target = parts.next()?.to_string();
    let mut headers = HashMap::new();
    loop { let mut h = String::new(); if r.read_line(&mut h).ok()? == 0 { break } let h = h.trim_end(); if h.is_empty() { break } if let Some((k, v)) = h.split_once(':') { headers.insert(k.trim().to_lowercase(), v.trim().to_string()); } }
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0); if len > most { return None }
    let mut body = vec![0; len]; r.read_exact(&mut body).ok()?;
    let (path, q) = target.split_once('?').unwrap_or((&target, ""));
    let query = q.split('&').filter(|x| !x.is_empty()).map(|kv| { let (k, v) = kv.split_once('=').unwrap_or((kv, "")); (decode(k), decode(v)) }).collect();
    Some(Request { method, path: decode(path), query, headers, body, peer: stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default() })
}
/// Listens on `addr` ("127.0.0.1:0" for any free port) and returns the port. Bodies over `most` bytes are refused.
pub fn serve(addr: &str, most: usize, handler: Arc<Handler>) -> std::io::Result<u16> {
    let l = TcpListener::bind(addr)?; let port = l.local_addr()?.port();
    std::thread::Builder::new().name(format!("httpd-{port}")).spawn(move || for s in l.incoming().flatten() {
        let h = handler.clone();
        std::thread::spawn(move || { let mut s = s; let Some(req) = read(&s, most) else { write(&mut s, 413, "text/plain", b""); return }; match h(req, &mut s) { Reply::Send(c, k, b) => write(&mut s, c, k, &b), Reply::Kept | Reply::None => {} } });
    })?;
    Ok(port)
}
/// As `serve`, until `stop` is set: then the listener lets go of its port.
pub fn serve_until(addr: &str, most: usize, handler: Arc<Handler>, stop: Arc<std::sync::atomic::AtomicBool>) -> std::io::Result<u16> {
    let l = TcpListener::bind(addr)?; let port = l.local_addr()?.port(); l.set_nonblocking(true)?;
    std::thread::Builder::new().name(format!("httpd-{port}")).spawn(move || loop {
        if stop.load(std::sync::atomic::Ordering::Relaxed) { return }
        match l.accept() {
            Ok((s, _)) => { let _ = s.set_nonblocking(false); let h = handler.clone(); std::thread::spawn(move || { let mut s = s; let Some(req) = read(&s, most) else { write(&mut s, 413, "text/plain", b""); return }; match h(req, &mut s) { Reply::Send(c, k, b) => write(&mut s, c, k, &b), Reply::Kept | Reply::None => {} } }); }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(std::time::Duration::from_millis(60)),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(200)),
        }
    })?;
    Ok(port)
}
