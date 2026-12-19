//! Self-update from GitHub Releases (fatihacan1/dispatch-app), as updater.cjs. Only in the installed app: checks 8 s after
//! start, every 30 minutes and when the window gets focus (at most every 10 minutes), downloads in the background; the
//! version label turns into an Update button when it is ready. Installing restarts Dispatch.
use super::js;
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use sha2::Digest as _;
use std::{io::{Read as _, Write as _}, path::{Path, PathBuf}, sync::{Arc, Mutex, Weak}, time::Duration};

pub const FEED: &str = "https://github.com/fatihacan1/dispatch-app/releases/latest/download/";
pub type Notify = dyn Fn(&str, Value) + Send + Sync;

pub fn newer(a: &str, b: &str) -> bool { let p = |s: &str| s.split('.').map(|x| x.parse::<f64>().unwrap_or(f64::NAN)).collect::<Vec<_>>(); let (x, y) = (p(a), p(b)); for i in 0..3 { let (u, v) = (x.get(i).copied().filter(|n| !n.is_nan()).unwrap_or(0.), y.get(i).copied().filter(|n| !n.is_nan()).unwrap_or(0.)); if u != v { return u > v } } false }
/// What changed, when the release carries a note.
pub fn note_of(i: &Value) -> String { let n = i["releaseNotes"].as_str().map(js::trim).unwrap_or(""); if n.is_empty() || n.starts_with('<') || n == "No content." { String::new() } else { js::cut(n, 8000) } }
/// latest.yml as the release script writes it: plain keys, a list of files, and the note as a block of text.
pub fn read_feed(text: &str) -> Result<Value> {
    let lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let plain = |v: &str| -> String { let v = js::trim(v); if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') { return v[1..v.len() - 1].replace("''", "'") } if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') && let Ok(Value::String(s)) = serde_json::from_str(v) { return s } v.into() };
    let (key, file_line, block_start) = (regex::Regex::new(r"^([A-Za-z]\w*):\s*(.*)$").unwrap(), regex::Regex::new(r"^\s+(?:- )?(url|sha512|size):\s*(.+)$").unwrap(), regex::Regex::new(r"^[|>][-+]?$").unwrap());
    let mut out = serde_json::Map::new(); let mut file = serde_json::Map::new(); let mut i = 0;
    while i < lines.len() {
        match key.captures(lines[i]) {
            None => { if let Some(f) = file_line.captures(lines[i]) && !file.contains_key(&f[1]) { file.insert(f[1].into(), plain(&f[2]).into()); } }
            Some(m) => if block_start.is_match(&m[2]) { let mut block = vec![]; while i + 1 < lines.len() && (lines[i + 1].starts_with(char::is_whitespace) || lines[i + 1].is_empty()) { i += 1; block.push(lines[i].strip_prefix("  ").unwrap_or(lines[i])); } out.insert(m[1].into(), block.join("\n").trim_end().into()); } else { out.insert(m[1].into(), plain(&m[2]).into()); },
        }
        i += 1;
    }
    let g = |m: &serde_json::Map<String, Value>, k: &str| m.get(k).map(js::text).unwrap_or_default();
    let f = if file.contains_key("url") { g(&file, "url") } else { g(&out, "path") }; let sha = if file.contains_key("sha512") { g(&file, "sha512") } else { g(&out, "sha512") };
    if !regex::Regex::new(r"^\d+\.\d+\.\d+").unwrap().is_match(&g(&out, "version")) || !regex::Regex::new(r"^[\w. -]+\.exe$").unwrap().is_match(&f) || sha.is_empty() { bail!("The update list could not be read.") }
    Ok(json!({ "version": g(&out, "version"), "file": f, "sha512": sha, "size": g(&file, "size").parse::<f64>().unwrap_or(0.), "releaseNotes": g(&out, "releaseNotes") }))
}
fn sum_of(file: &Path) -> Option<String> { let mut h = sha2::Sha512::new(); let mut f = std::fs::File::open(file).ok()?; let mut b = vec![0; 1 << 16]; loop { let n = f.read(&mut b).ok()?; if n == 0 { break } h.update(&b[..n]); } use base64::Engine as _; Some(base64::engine::general_purpose::STANDARD.encode(h.finalize())) }

#[derive(Default)]
struct Inner { staged: String, started: bool, busy: bool }
pub struct Updater { me: Weak<Updater>, state: Mutex<Value>, inner: Mutex<Inner>, notify: Box<Notify>, feed: String, dir: PathBuf, enabled: bool, waits: [u64; 2] }
impl Updater {
    pub fn new(notify: Box<Notify>, packaged: bool) -> Arc<Self> {
        let current = env!("CARGO_PKG_VERSION");
        let mut state = json!({ "current": current, "available": "", "ready": false, "progress": 0, "checking": false, "checked": 0, "error": "", "enabled": false, "notes": "" });
        let test = std::env::var_os("DISPATCH_TEST_HOME").is_some();
        let enabled = packaged && !test;
        if !enabled && let Ok(t) = std::env::var("DISPATCH_TEST_UPDATE") && let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&t) { for (k, v) in m { state[k] = v; } }
        if enabled { state["enabled"] = json!(true); }
        let dir = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join("Dispatch").join("update");
        Arc::new_cyclic(|me| Self { me: me.clone(), state: Mutex::new(state), inner: Default::default(), notify, feed: std::env::var("DISPATCH_UPDATE_FEED").unwrap_or_else(|_| FEED.into()), dir, enabled, waits: [2000, 5000] })
    }
    pub fn status(&self) -> Value { self.state.lock().unwrap().clone() }
    fn set(&self, patch: Value) { let s = { let mut s = self.state.lock().unwrap(); if let Value::Object(m) = patch { for (k, v) in m { s[k] = v; } } s.clone() }; (self.notify)("update", s); }
    /// Checks 8 s after start and every 30 minutes.
    pub fn begin(&self) { if !self.enabled { return } let me = self.me.clone(); std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(8)); loop { let Some(u) = me.upgrade() else { return }; u.check(); drop(u); std::thread::sleep(Duration::from_secs(30 * 60)); } }); }
    pub fn focus(&self) { if self.enabled && js::now() - self.state.lock().unwrap()["checked"].as_i64().unwrap_or(0) > 10 * 60_000 && let Some(u) = self.me.upgrade() { std::thread::spawn(move || { u.check(); }); } }
    /// Answers once it knows whether there is something new; the download goes on behind it.
    pub fn check(&self) -> Value {
        if !self.enabled { return self.status() }
        let start = { let mut i = self.inner.lock().unwrap(); !std::mem::replace(&mut i.busy, true) };
        if start && let Some(u) = self.me.upgrade() { std::thread::spawn(move || { u.look(); u.inner.lock().unwrap().busy = false; }); }
        loop { std::thread::sleep(Duration::from_millis(100)); let s = self.status(); if js::truthy(&s["available"]) || s["checking"] != json!(true) || !self.inner.lock().unwrap().busy { return s } }
    }
    fn look(&self) {
        self.set(json!({ "checking": true }));
        if let Err(e) = self.look_once() { self.set(json!({ "error": e.to_string().lines().next().unwrap_or("").to_string() })); }
        self.set(json!({ "checking": false, "checked": js::now() }));
    }
    fn look_once(&self) -> Result<()> {
        let agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).http_status_as_error(false).tls_config(super::net::tls()).build().new_agent();
        // Right after a release GitHub may still lead to the one before it, which is gone by then (404): every question is a new address
        // for its cache, and one bad answer is not the end of the check.
        let ask = || -> Result<Value> { let mut r = agent.get(format!("{}latest.yml?t={}", self.feed, js::now())).header("cache-control", "no-cache").call()?; if r.status() != 200 { bail!("Update check failed ({}).", r.status().as_u16()) } read_feed(&r.body_mut().read_to_string()?) };
        let mut i = ask(); for wait in self.waits { if i.is_ok() { break } std::thread::sleep(Duration::from_millis(wait)); i = ask(); } let i = i?; let version = js::text(&i["version"]); let current = js::text(&self.status()["current"]);
        if !newer(&version, &current) { self.inner.lock().unwrap().staged.clear(); self.set(json!({ "available": "", "ready": false, "error": "" })); return Ok(()) }
        let s = self.status(); if s["ready"] == json!(true) && js::text(&s["available"]) == version { return Ok(()) }
        self.set(json!({ "available": version, "notes": note_of(&i), "error": "", "ready": false, "progress": 0 }));
        let file = self.load(&i)?; self.inner.lock().unwrap().staged = file.to_string_lossy().into_owned(); self.set(json!({ "ready": true, "progress": 100 }));
        if let Ok(r) = std::fs::read_dir(&self.dir) { for f in r.flatten() { if f.path() != file { let p = f.path(); let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) }; } } }
        Ok(())
    }
    fn load(&self, i: &Value) -> Result<PathBuf> {
        std::fs::create_dir_all(&self.dir)?; let file = self.dir.join(format!("Dispatch-Setup-{}.exe", js::text(&i["version"]))); let part = PathBuf::from(format!("{}.part", file.display())); let want = js::text(&i["sha512"]);
        if file.exists() && sum_of(&file).as_deref() == Some(&want) { return Ok(file) }
        // The file of exactly this version, not of whatever is the latest by now.
        let url = format!("{}{}", self.feed.replace("/latest/download/", &format!("/download/v{}/", js::text(&i["version"]))), url::form_urlencoded::byte_serialize(js::text(&i["file"]).as_bytes()).collect::<String>().replace('+', "%20"));
        let agent = ureq::Agent::config_builder().http_status_as_error(false).tls_config(super::net::tls()).build().new_agent(); let mut r = agent.get(&url).call()?;
        if r.status() != 200 { bail!("Download failed ({}).", r.status().as_u16()) }
        let total = i["size"].as_f64().filter(|n| *n > 0.).or_else(|| r.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse().ok())).unwrap_or(0.);
        let mut body = r.body_mut().with_config().limit(u64::MAX).reader(); let mut out = std::fs::File::create(&part)?; let mut h = sha2::Sha512::new(); let (mut got, mut told) = (0f64, -1i64); let mut b = vec![0; 1 << 16];
        loop { let n = body.read(&mut b)?; if n == 0 { break } h.update(&b[..n]); out.write_all(&b[..n])?; got += n as f64; let p = if total > 0. { (got / total * 100.).round().min(99.) as i64 } else { 0 }; if p != told { told = p; self.set(json!({ "progress": p })); } }
        drop(out); use base64::Engine as _;
        if base64::engine::general_purpose::STANDARD.encode(h.finalize()) != want { let _ = std::fs::remove_file(&part); bail!("The downloaded update is damaged. It is loaded again at the next check.") }
        let _ = std::fs::remove_file(&file); std::fs::rename(&part, &file)?; Ok(file)
    }
    /// The installer asks nothing and waits until this Dispatch is closed. --force-run opens the new one afterwards.
    fn launch(&self, again: bool) -> Result<()> {
        let staged = { let mut i = self.inner.lock().unwrap(); if i.started || i.staged.is_empty() { return Ok(()) } i.started = true; i.staged.clone() };
        let mut c = std::process::Command::new(&staged); c.args(["--updated", "/S"]); if again { c.arg("--force-run"); }
        { use std::os::windows::process::CommandExt as _; c.creation_flags(0x0000_0008 | 0x0000_0200); } // detached, own group
        c.spawn().map(|_| ()).map_err(|e| anyhow!("{e}"))
    }
    pub fn install(&self) -> bool {
        if !self.enabled { let s = self.status(); if s["ready"] != json!(true) { return false } self.set(json!({ "current": s["available"], "available": "", "ready": false })); return true }
        let staged = self.inner.lock().unwrap().staged.clone(); if self.status()["ready"] != json!(true) || staged.is_empty() || !Path::new(&staged).exists() { return false }
        if let Err(e) = self.launch(true) { eprintln!("[update] {e}"); } true
    }
    /// Closed with an update waiting: it is installed then, and the next start is the new version.
    pub fn quitting(&self) { if self.enabled && self.status()["ready"] == json!(true) { let _ = self.launch(false); } }
}

#[cfg(test)]
mod tests {
    use super::*; use std::{io::{BufRead as _, BufReader}, net::TcpListener};
    /// GitHub as it was minutes after a release: the first answers lead to a release that is gone.
    fn feed(gone: usize, version: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap(); let at = format!("http://{}/releases/latest/download/", l.local_addr().unwrap()); let asked = Arc::new(Mutex::new(vec![])); let seen = asked.clone();
        std::thread::spawn(move || for s in l.incoming() {
            let mut s = s.unwrap(); let mut r = BufReader::new(s.try_clone().unwrap()); let mut first = String::new(); r.read_line(&mut first).unwrap(); loop { let mut h = String::new(); if r.read_line(&mut h).unwrap_or(0) < 3 { break } }
            let path = first.split(' ').nth(1).unwrap_or("").to_string(); let n = { let mut a = seen.lock().unwrap(); a.push(path.clone()); a.len() };
            let body = if path.contains("latest.yml") { use base64::Engine as _; format!("version: {version}\nfiles:\n  - url: Dispatch-Setup-{version}.exe\n    sha512: {}\n    size: 5\n", base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(b"setup"))) } else { "setup".into() };
            let _ = s.write_all(format!("HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", if n <= gone { "404 Not Found" } else { "200 OK" }, body.len()).as_bytes());
        }); (at, asked)
    }
    fn updater(feed: String, dir: &str) -> Arc<Updater> { let dir = std::env::temp_dir().join(format!("dispatch-update-{dir}-{}", js::hex(4))); Arc::new_cyclic(|me| Updater { me: me.clone(), state: Mutex::new(json!({ "current": "0.2.5", "available": "", "ready": false, "checking": false, "error": "" })), inner: Default::default(), notify: Box::new(|_, _| {}), feed, dir, enabled: true, waits: [1, 1] }) }
    #[test] fn a_release_that_just_changed_does_not_fail_the_check() {
        let (at, asked) = feed(2, "0.2.6"); let u = updater(at, "new"); u.look(); let s = u.status();
        assert_eq!((s["error"].as_str(), s["available"].as_str(), s["ready"].as_bool()), (Some(""), Some("0.2.6"), Some(true)));
        let a = asked.lock().unwrap(); assert_eq!(a.len(), 4); assert_ne!(a[1], a[0], "GitHub's cache must not answer for it"); assert_eq!(a[3], "/releases/download/v0.2.6/Dispatch-Setup-0.2.6.exe"); let _ = std::fs::remove_dir_all(&u.dir);
    }
    #[test] fn no_answer_at_all_is_said_and_the_next_check_clears_it() {
        let (at, _) = feed(3, "0.2.5"); let u = updater(at, "gone"); u.look(); assert_eq!(u.status()["error"], "Update check failed (404)."); u.look(); assert_eq!(u.status()["error"], "");
    }
}
