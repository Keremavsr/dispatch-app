//! Requests: straight out, with the certificates Windows trusts, an answer for every status.
use anyhow::{Result, anyhow, bail};
use serde_json::Value;
use std::{io::Read, time::Duration};
/// kind: its Content-Type.
pub struct Answer { pub status: u16, pub kind: String, pub body: Vec<u8> }
impl Answer { pub fn ok(&self) -> bool { (200..300).contains(&self.status) } pub fn json(&self) -> Result<Value> { Ok(serde_json::from_slice(&self.body)?) } }
fn config() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> { ureq::Agent::config_builder().http_status_as_error(false).proxy(None).user_agent("dispatch").tls_config(tls()) }
/// Windows' own TLS and certificates: the only provider this build has (ureq's default, Rustls, is not in it and panics on any https address).
pub fn tls() -> ureq::tls::TlsConfig { ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build() }
pub fn agent(limit: Duration) -> ureq::Agent { config().timeout_global(Some(limit)).build().new_agent() }
fn taken(r: Result<ureq::http::Response<ureq::Body>, ureq::Error>, most: u64) -> Result<Answer> {
    let mut a = r.map_err(|e| anyhow!("{e}"))?; let kind = a.headers().get("content-type").and_then(|k| k.to_str().ok()).unwrap_or("").to_string(); Ok(Answer { status: a.status().as_u16(), kind, body: a.body_mut().with_config().limit(most).read_to_vec()? })
}
pub fn get(url: &str, headers: &[(&str, &str)], limit: Duration) -> Result<Answer> { let mut r = agent(limit).get(url); for (k, v) in headers { r = r.header(*k, *v); } taken(r.call(), 2 << 30) }
pub fn post(url: &str, body: &Value, limit: Duration) -> Result<Answer> { taken(agent(limit).post(url).header("content-type", "application/json").send(body.to_string().as_bytes()), 2 << 30) }
/// A tool on this computer: never led elsewhere, never more than `most` bytes.
pub fn local(url: &str, accept: &str, limit: Duration, most: u64) -> Result<Answer> { let a = taken(config().timeout_global(Some(limit)).max_redirects(0).max_redirects_will_error(false).build().new_agent().get(url).header("accept", accept).call(), most)?; if (300..400).contains(&a.status) { bail!("It leads elsewhere") } Ok(a) }
/// For big files: the status, then the body as it comes. The limit is for the answer to begin.
pub fn stream(url: &str, limit: Duration) -> Result<(u16, Box<dyn Read + Send>)> { let a = config().timeout_connect(Some(limit)).timeout_recv_response(Some(limit)).build().new_agent().get(url).call().map_err(|e| anyhow!("{e}"))?; Ok((a.status().as_u16(), Box::new(a.into_body().into_reader()))) }
/// A body of any kind (a form with files).
pub fn post_raw(url: &str, kind: &str, body: &[u8], limit: Duration) -> Result<Answer> { taken(agent(limit).post(url).header("content-type", kind).send(body), 2 << 30) }
/// multipart/form-data: text fields and files (name, file name, bytes). Returns the content type and the body.
pub fn form(fields: &[(&str, &str)], files: &[(&str, &str, &[u8])]) -> (String, Vec<u8>) {
    let b = format!("----dispatch{}", super::js::hex(12)); let mut out = Vec::new();
    for (k, v) in fields { out.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes()); }
    for (k, name, data) in files { out.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"{k}\"; filename=\"{}\"\r\nContent-Type: application/octet-stream\r\n\r\n", name.replace('"', "_")).as_bytes()); out.extend_from_slice(data); out.extend(b"\r\n"); }
    out.extend(format!("--{b}--\r\n").as_bytes()); (format!("multipart/form-data; boundary={b}"), out)
}
/// An agent for long answers (event streams): only connecting has a limit.
pub fn agent_open(connect: Duration) -> ureq::Agent { config().timeout_connect(Some(connect)).build().new_agent() }
/// Any method, with headers and a body; the answer is read whole (up to most bytes).
pub fn send(method: &str, url: &str, headers: &[(String, String)], body: Option<&[u8]>, limit: Duration) -> Result<(Answer, Vec<(String, String)>)> {
    let a = agent(limit); let mut b = ureq::http::Request::builder().method(method).uri(url); for (k, v) in headers { b = b.header(k.as_str(), v.as_str()); }
    let req = b.body(body.map(|x| x.to_vec()).unwrap_or_default()).map_err(|e| anyhow!("{e}"))?;
    let mut r = a.run(req).map_err(|e| anyhow!("{e}"))?; let hs: Vec<(String, String)> = r.headers().iter().map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string())).collect();
    let kind = r.headers().get("content-type").and_then(|k| k.to_str().ok()).unwrap_or("").to_string(); let status = r.status().as_u16(); let body = r.body_mut().with_config().limit(64 << 20).read_to_vec()?;
    Ok((Answer { status, kind, body }, hs))
}

#[cfg(test)] mod every_agent_has_tls {
    /// A ureq agent made without tls() panics on its first https address in the release build (it has no Rustls): 0.2.1 closed at
    /// start like that. Every agent in the program goes through tls().
    #[test] fn no_agent_without_windows_tls() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"); let mut bad = vec![];
        let mut dirs = vec![src]; while let Some(d) = dirs.pop() { for e in std::fs::read_dir(d).unwrap().flatten() { let p = e.path(); if p.is_dir() { dirs.push(p); continue } if p.extension().is_none_or(|x| x != "rs") { continue }
            for (i, l) in std::fs::read_to_string(&p).unwrap().lines().enumerate() { if l.contains("Agent::config_builder()") && !l.contains("tls_config(") && !l.contains("contains(") { bad.push(format!("{}:{}", p.display(), i + 1)); } } } }
        assert!(bad.is_empty(), "ureq agents without tls_config(net::tls()): {bad:?}");
    }
}
