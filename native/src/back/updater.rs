//! Self-update from GitHub Releases (fatihacan1/dispatch-app), as updater.cjs. Only in the installed app: checks 8 s after
//! start, every 30 minutes and when the window gets focus (at most every 10 minutes), downloads in the background; the
//! version label turns into an Update button when it is ready. Installing restarts Dispatch. However many versions this one is
//! behind, only the newest is loaded and installed, once. A download that breaks off goes on where it stopped, and what happened
//! is in update.log next to it.
//! Windows runs the release's installer. The Mac takes the zipped app of latest-mac.yml and puts it in the place of this one.
use super::js;
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use sha2::Digest as _;
use std::{io::{Read as _, Write as _}, path::{Path, PathBuf}, sync::{Arc, Mutex, Weak}, time::Duration};

/// Windows reads the latest release; the Mac has a feed of its own, the release tagged mac-latest, so neither release carries the
/// other's files and a Mac release never hides the Windows one (each version also stays under mac-vX.Y.Z).
pub const FEED: &str = if cfg!(target_os = "macos") { "https://github.com/fatihacan1/dispatch-app/releases/download/mac-latest/" } else { "https://github.com/fatihacan1/dispatch-app/releases/latest/download/" };
pub type Notify = dyn Fn(&str, Value) + Send + Sync;
/// The update list of this system, and what the file it names must look like.
const LIST: &str = if cfg!(target_os = "macos") { "latest-mac.yml" } else { "latest.yml" };
const FILE: &str = if cfg!(target_os = "macos") { r"^[\w. -]+\.zip$" } else { r"^[\w. -]+\.exe$" };
/// The name a download is kept under.
fn kept(version: &str) -> String { if cfg!(target_os = "macos") { format!("Dispatch-{version}-arm64.zip") } else { format!("Dispatch-Setup-{version}.exe") } }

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
    if !regex::Regex::new(r"^\d+\.\d+\.\d+").unwrap().is_match(&g(&out, "version")) || !regex::Regex::new(FILE).unwrap().is_match(&f) || sha.is_empty() { bail!("The update list could not be read.") }
    Ok(json!({ "version": g(&out, "version"), "file": f, "sha512": sha, "size": g(&file, "size").parse::<f64>().unwrap_or(0.), "releaseNotes": g(&out, "releaseNotes") }))
}
fn sum_of(file: &Path) -> Option<String> { let mut h = sha2::Sha512::new(); let mut f = std::fs::File::open(file).ok()?; let mut b = vec![0; 1 << 16]; loop { let n = f.read(&mut b).ok()?; if n == 0 { break } h.update(&b[..n]); } use base64::Engine as _; Some(base64::engine::general_purpose::STANDARD.encode(h.finalize())) }

/// What happened to the updates of this computer, a line for each step: when one was loaded, and how long each part of installing it took.
pub const LOG: &str = "update.log";
pub fn log(dir: &Path, line: &str) { let f = dir.join(LOG); if std::fs::metadata(&f).is_ok_and(|m| m.len() > 100_000) { let _ = std::fs::remove_file(&f); } if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(f) { let _ = writeln!(f, "{} {line}", jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S")); } }
/// Everything in the folder of the updates goes, but for the log and the one that waits to be installed.
fn tidy(dir: &Path, keep: Option<&Path>) { for f in std::fs::read_dir(dir).into_iter().flatten().flatten() { let p = f.path(); if Some(p.as_path()) == keep || f.file_name() == LOG { continue } let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) }; } }

/// Where updates are kept until they are installed.
pub fn folder() -> PathBuf {
    #[cfg(windows)] let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    #[cfg(target_os = "macos")] let base = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join("Library").join("Application Support");
    base.join("Dispatch").join("update")
}

#[derive(Default)]
struct Inner { staged: String, started: bool, busy: bool }
pub struct Updater { me: Weak<Updater>, state: Mutex<Value>, inner: Mutex<Inner>, notify: Box<Notify>, feed: String, dir: PathBuf, enabled: bool, waits: [u64; 2], still: Duration }
impl Updater {
    pub fn new(notify: Box<Notify>, packaged: bool) -> Arc<Self> {
        let current = env!("CARGO_PKG_VERSION");
        let mut state = json!({ "current": current, "available": "", "ready": false, "progress": 0, "checking": false, "checked": 0, "error": "", "enabled": false, "notes": "" });
        let test = std::env::var_os("DISPATCH_TEST_HOME").is_some();
        let enabled = packaged && !test;
        if !enabled && let Ok(t) = std::env::var("DISPATCH_TEST_UPDATE") && let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&t) { for (k, v) in m { state[k] = v; } }
        if enabled { state["enabled"] = json!(true); }
        let dir = folder();
        Arc::new_cyclic(|me| Self { me: me.clone(), state: Mutex::new(state), inner: Default::default(), notify, feed: std::env::var("DISPATCH_UPDATE_FEED").unwrap_or_else(|_| FEED.into()), dir, enabled, waits: [2000, 5000], still: Duration::from_secs(30) })
    }
    pub fn status(&self) -> Value { self.state.lock().unwrap().clone() }
    fn set(&self, patch: Value) { let s = { let mut s = self.state.lock().unwrap(); if let Value::Object(m) = patch { for (k, v) in m { s[k] = v; } } s.clone() }; (self.notify)("update", s); }
    /// Checks 8 s after start and every 30 minutes, and sooner after a download that did not come to its end.
    pub fn begin(&self) { if !self.enabled { return } let me = self.me.clone(); std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(8)); let mut cuts = 0; loop { let Some(u) = me.upgrade() else { return }; u.check(); while u.inner.lock().unwrap().busy { std::thread::sleep(Duration::from_secs(1)); } let s = u.status(); drop(u); cuts = if js::truthy(&s["available"]) && s["ready"] != json!(true) { cuts + 1 } else { 0 }; std::thread::sleep(Duration::from_secs([30, 2, 5, 15].get(cuts).copied().unwrap_or(30) * 60)); } }); }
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
        let ask = || -> Result<Value> { let mut r = agent.get(format!("{}{LIST}?t={}", self.feed, js::now())).header("cache-control", "no-cache").call()?; if r.status() != 200 { bail!("Update check failed ({}).", r.status().as_u16()) } read_feed(&r.body_mut().read_to_string()?) };
        let mut i = ask(); for wait in self.waits { if i.is_ok() { break } std::thread::sleep(Duration::from_millis(wait)); i = ask(); } let i = i?; let version = js::text(&i["version"]); let current = js::text(&self.status()["current"]);
        if !newer(&version, &current) { self.inner.lock().unwrap().staged.clear(); tidy(&self.dir, None); self.set(json!({ "available": "", "ready": false, "error": "" })); return Ok(()) }
        let s = self.status(); if s["ready"] == json!(true) && js::text(&s["available"]) == version && self.staged().is_some() { return Ok(()) }
        self.set(json!({ "available": version, "notes": note_of(&i), "error": "", "ready": false, "progress": 0 }));
        let file = self.load(&i)?; self.inner.lock().unwrap().staged = file.to_string_lossy().into_owned(); self.set(json!({ "ready": true, "progress": 100 }));
        tidy(&self.dir, Some(&file)); #[cfg(all(windows, not(test)))] super::take_over::prepare(&self.dir);
        Ok(())
    }
    /// The installer that waits, when it is still there: an antivirus may have taken it away.
    fn staged(&self) -> Option<String> { let f = self.inner.lock().unwrap().staged.clone(); (!f.is_empty() && Path::new(&f).is_file()).then_some(f) }
    fn load(&self, i: &Value) -> Result<PathBuf> {
        std::fs::create_dir_all(&self.dir)?; let file = self.dir.join(kept(&js::text(&i["version"]))); let part = PathBuf::from(format!("{}.part", file.display())); let want = js::text(&i["sha512"]);
        if file.exists() && sum_of(&file).as_deref() == Some(&want) { return Ok(file) }
        // The file of exactly this version, not of whatever is the latest by now.
        let v = js::text(&i["version"]); let url = format!("{}{}", self.feed.replace("/latest/download/", &format!("/download/v{v}/")).replace("/download/mac-latest/", &format!("/download/mac-v{v}/")), url::form_urlencoded::byte_serialize(js::text(&i["file"]).as_bytes()).collect::<String>().replace('+', "%20"));
        // Nothing limits the whole download, which may take long; only a connection that gives nothing any more is let go.
        let agent = ureq::Agent::config_builder().http_status_as_error(false).tls_config(super::net::tls()).timeout_resolve(Some(self.still)).timeout_connect(Some(self.still)).timeout_recv_response(Some(self.still)).timeout_per_read(Some(self.still)).build().new_agent();
        let size = i["size"].as_f64().unwrap_or(0.) as u64; let there = || there_of(&part); let (t, had, mut cuts, mut idle) = (std::time::Instant::now(), there(), 0, 0);
        while size == 0 || there() != size {
            let before = there(); let Err(e) = self.rest(&agent, &url, &part, size) else { break }; let gone = e.is::<Refused>();
            // Three times in a row without a byte more: the next check goes on from here.
            cuts += 1; idle = if there() > before { 0 } else { idle + 1 }; if gone || idle > 2 { log(&self.dir, &format!("{v} is not loaded: {e} ({} of {size} bytes are here)", there())); return Err(e) }
            std::thread::sleep(Duration::from_millis(self.waits[idle.min(1)]));
        }
        if sum_of(&part).as_deref() != Some(&want) { let _ = std::fs::remove_file(&part); log(&self.dir, &format!("{v} came damaged")); bail!("The downloaded update is damaged. It is loaded again at the next check.") }
        let _ = std::fs::remove_file(&file); std::fs::rename(&part, &file)?; log(&self.dir, &format!("{v} is loaded: {} of {} bytes in {:.0} s, broken off {cuts} times", there_of(&file).saturating_sub(had), there_of(&file), t.elapsed().as_secs_f64())); Ok(file)
    }
    /// Loads what is still missing of `part`, in one go.
    fn rest(&self, agent: &ureq::Agent, url: &str, part: &Path, size: u64) -> Result<()> {
        let mut have = there_of(part); if size > 0 && have > size { std::fs::remove_file(part)?; have = 0; }
        let mut q = agent.get(url); if have > 0 { q = q.header("range", format!("bytes={have}-")); } let mut r = q.call()?; let code = r.status().as_u16();
        let on = code == 206 && r.headers().get("content-range").and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with(&format!("bytes {have}-")));
        if code != 200 && !on { if code == 416 { let _ = std::fs::remove_file(part); } return Err(Refused(code).into()) }
        let mut got = if on { have } else { 0 }; let total = if size > 0 { size } else { got + r.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok()).unwrap_or(0) };
        let mut out = std::fs::OpenOptions::new().create(true).write(true).truncate(!on).open(part)?; if on { use std::io::Seek as _; out.seek(std::io::SeekFrom::End(0))?; }
        let mut body = r.body_mut().with_config().limit(u64::MAX).reader(); let mut told = -1i64; let mut b = vec![0; 1 << 16];
        loop { let n = body.read(&mut b)?; if n == 0 { break } out.write_all(&b[..n])?; got += n as u64; let p = if total > 0 { (got as f64 / total as f64 * 100.).round().min(99.) as i64 } else { 0 }; if p != told { told = p; self.set(json!({ "progress": p })); } }
        if got < total { bail!("The connection broke off.") } Ok(())
    }
    /// The installer runs once this Dispatch is closed and no other installer is at work; see take_over.rs.
    #[cfg(windows)]
    fn launch(&self, again: bool) -> Result<()> {
        let mut i = self.inner.lock().unwrap(); if i.started || i.staged.is_empty() { return Ok(()) }
        let say = ["Dispatch is being updated", "It opens by itself when the update is done.", "The update could not be installed", "Dispatch opens as it was and offers it again."].map(|t| if again { crate::lang::tr(t).to_string() } else { String::new() });
        super::take_over::install(&self.dir, &i.staged, again, &say).map_err(|e| anyhow!("The update could not be started: {e}"))?; i.started = true; Ok(())
    }
    /// Unpacks the new app now, so that what is wrong is said while Dispatch is still open; a small script of its own then waits
    /// until this Dispatch is closed, puts the new app where this one is and, when asked, opens it.
    #[cfg(target_os = "macos")]
    fn launch(&self, again: bool) -> Result<()> {
        let staged = { let i = self.inner.lock().unwrap(); if i.started || i.staged.is_empty() { return Ok(()) } i.staged.clone() };
        let app = bundle_of(&std::env::current_exe()?)?;
        let fresh = unpack(Path::new(&staged), &self.dir.join("unpacked"))?;
        if std::mem::replace(&mut self.inner.lock().unwrap().started, true) { return Ok(()) }
        swap(&app, &fresh, std::process::id(), again).map(|_| ()).inspect_err(|_| self.inner.lock().unwrap().started = false)
    }
    pub fn install(&self) -> bool {
        if !self.enabled { let s = self.status(); if s["ready"] != json!(true) { return false } self.set(json!({ "current": s["available"], "available": "", "ready": false })); return true }
        if self.status()["ready"] != json!(true) { return false }
        if self.staged().is_none() { log(&self.dir, "the loaded update is gone, it is loaded again"); self.set(json!({ "ready": false, "progress": 0, "error": "The downloaded update is gone; an antivirus program may have removed it. Dispatch loads it again." })); if let Some(u) = self.me.upgrade() { std::thread::spawn(move || { u.check(); }); } return false }
        // Dispatch closes only when the update is under way; else it stays and says why.
        if let Err(e) = self.launch(true) { eprintln!("[update] {e}"); self.set(json!({ "error": e.to_string() })); return false } true
    }
    /// Closed with an update waiting: it is installed then, and the next start is the new version.
    pub fn quitting(&self) { if self.enabled && self.status()["ready"] == json!(true) { let _ = self.launch(false); } }
}

/// GitHub has an answer, but not the file: asking again at once would not help.
#[derive(Debug)] struct Refused(u16);
impl std::fmt::Display for Refused { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "Download failed ({}).", self.0) } }
impl std::error::Error for Refused {}
fn there_of(f: &Path) -> u64 { std::fs::metadata(f).map(|m| m.len()).unwrap_or(0) }

/// The app this program runs in. It can only be replaced where it may be written: not from the disk image, nor from the
/// read-only place macOS runs a downloaded app from until it has been moved.
#[cfg(target_os = "macos")]
fn bundle_of(exe: &Path) -> Result<PathBuf> {
    let app = exe.ancestors().nth(3).filter(|a| a.extension().is_some_and(|e| e == "app")).ok_or_else(|| anyhow!("Dispatch does not run from its app, so it cannot update itself."))?;
    let parent = app.parent().ok_or_else(|| anyhow!("Dispatch cannot find its own folder."))?; let probe = parent.join(format!(".dispatch-update-{}", js::hex(4)));
    if app.to_string_lossy().contains("/AppTranslocation/") || std::fs::create_dir(&probe).is_err() { bail!("Move Dispatch to the Applications folder, open it from there and update again.") }
    let _ = std::fs::remove_dir(&probe); Ok(app.into())
}
#[cfg(target_os = "macos")]
fn unpack(zip: &Path, to: &Path) -> Result<PathBuf> {
    let _ = std::fs::remove_dir_all(to); std::fs::create_dir_all(to)?;
    let done = std::process::Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(zip).arg(to).status()?; let app = to.join("Dispatch.app");
    if !done.success() || !app.join("Contents/MacOS/Dispatch").is_file() { bail!("The update could not be unpacked.") }
    Ok(app)
}
/// $1 the running Dispatch, $2 its app, $3 the new one, $4 whether to open it. The old app is kept aside until the new one is in place.
#[cfg(target_os = "macos")]
const SWAP: &str = r#"n=0; while kill -0 "$1" 2>/dev/null; do sleep 0.2; n=$((n+1)); [ $n -gt 600 ] && exit 1; done
old="$2.old"; rm -rf "$old"; mv "$2" "$old" || exit 1
if /usr/bin/ditto "$3" "$2"; then rm -rf "$old" "$3"; else rm -rf "$2"; mv "$old" "$2"; fi
/usr/bin/xattr -dr com.apple.quarantine "$2" 2>/dev/null
[ "$4" = 1 ] && /usr/bin/open "$2"
exit 0"#;
#[cfg(target_os = "macos")]
fn swap(app: &Path, fresh: &Path, pid: u32, again: bool) -> Result<std::process::Child> {
    use std::{os::unix::process::CommandExt as _, process::Stdio};
    let mut c = std::process::Command::new("/bin/sh"); c.args(["-c", SWAP, "dispatch-update"]).arg(pid.to_string()).arg(app).arg(fresh).arg(if again { "1" } else { "0" });
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn().map_err(|e| anyhow!("{e}")) // its own group: it outlives Dispatch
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
            let body = if path.contains(LIST) { use base64::Engine as _; format!("version: {version}\nfiles:\n  - url: {}\n    sha512: {}\n    size: 5\n", kept(version), base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(b"setup"))) } else { "setup".into() };
            let _ = s.write_all(format!("HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", if n <= gone { "404 Not Found" } else { "200 OK" }, body.len()).as_bytes());
        }); (at, asked)
    }
    fn updater(feed: String, dir: &str) -> Arc<Updater> { let dir = std::env::temp_dir().join(format!("dispatch-update-{dir}-{}", js::hex(4))); Arc::new_cyclic(|me| Updater { me: me.clone(), state: Mutex::new(json!({ "current": "0.2.5", "available": "", "ready": false, "checking": false, "error": "" })), inner: Default::default(), notify: Box::new(|_, _| {}), feed, dir, enabled: true, waits: [1, 1], still: Duration::from_millis(400) }) }
    #[test] fn a_release_that_just_changed_does_not_fail_the_check() {
        let (at, asked) = feed(2, "0.2.6"); let u = updater(at, "new"); u.look(); let s = u.status();
        assert_eq!((s["error"].as_str(), s["available"].as_str(), s["ready"].as_bool()), (Some(""), Some("0.2.6"), Some(true)));
        let a = asked.lock().unwrap(); assert_eq!(a.len(), 4); assert_ne!(a[1], a[0], "GitHub's cache must not answer for it"); assert_eq!(a[3], format!("/releases/download/v0.2.6/{}", kept("0.2.6"))); let _ = std::fs::remove_dir_all(&u.dir);
    }
    /// The same feed with a real file of 300 000 bytes, that goes on where it is asked to: an answer gives at most `most` bytes, then the
    /// connection ends, or stays open and gives nothing any more. Returns what was asked for: a path, and from which byte.
    fn shaky(version: &'static str, most: usize, hangs: bool) -> (String, Vec<u8>, Arc<Mutex<Vec<String>>>) {
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect(); let l = TcpListener::bind("127.0.0.1:0").unwrap(); let at = format!("http://{}/releases/latest/download/", l.local_addr().unwrap()); let asked = Arc::new(Mutex::new(vec![])); let (seen, all) = (asked.clone(), data.clone());
        std::thread::spawn(move || for s in l.incoming() { let (seen, all) = (seen.clone(), all.clone()); std::thread::spawn(move || {
            let mut s = s.unwrap(); let mut r = BufReader::new(s.try_clone().unwrap()); let mut first = String::new(); r.read_line(&mut first).unwrap(); let mut from = 0usize;
            loop { let mut h = String::new(); if r.read_line(&mut h).unwrap_or(0) < 3 { break } if let Some(b) = h.to_lowercase().strip_prefix("range: bytes=") { from = b.trim().trim_end_matches('-').parse().unwrap(); } }
            let path = first.split(' ').nth(1).unwrap_or("").to_string();
            if path.contains(LIST) { use base64::Engine as _; let b = format!("version: {version}\nfiles:\n  - url: {}\n    sha512: {}\n    size: {}\n", kept(version), base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(&all)), all.len()); let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len()).as_bytes()); return }
            seen.lock().unwrap().push(format!("{path} {from}")); let rest = &all[from..];
            let _ = s.write_all(format!("HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", if from > 0 { format!("206 Partial Content\r\nContent-Range: bytes {from}-{}/{}", all.len() - 1, all.len()) } else { "200 OK".into() }, rest.len()).as_bytes());
            let _ = s.write_all(&rest[..rest.len().min(most)]); let _ = s.flush(); if hangs && rest.len() > most { std::thread::sleep(Duration::from_secs(20)); }
        }); }); (at, data, asked)
    }
    fn waiting(u: &Updater) -> Vec<u8> { std::fs::read(u.staged().expect("an installer waits")).unwrap() }
    #[test] fn five_versions_behind_is_still_one_download_of_the_newest() {
        let (at, data, asked) = shaky("0.2.10", usize::MAX, false); let u = updater(at, "behind"); u.look(); assert_eq!((u.status()["available"].as_str(), u.status()["ready"].as_bool()), (Some("0.2.10"), Some(true)));
        u.look(); assert_eq!(waiting(&u), data); assert_eq!(*asked.lock().unwrap(), [format!("/releases/download/v0.2.10/{} 0", kept("0.2.10"))], "once, and nothing of the versions in between"); let _ = std::fs::remove_dir_all(&u.dir);
    }
    /// 0.2.6 waited to be installed when 0.2.7 came out: only 0.2.7 may be installed then.
    #[test] fn a_newer_version_takes_the_place_of_one_that_waits() {
        let (at, data, _) = shaky("0.2.7", usize::MAX, false); let u = updater(at, "newer"); std::fs::create_dir_all(&u.dir).unwrap(); let old = u.dir.join(kept("0.2.6")); std::fs::write(&old, "old").unwrap();
        u.inner.lock().unwrap().staged = old.to_string_lossy().into_owned(); u.set(json!({ "available": "0.2.6", "ready": true })); u.look();
        assert_eq!((u.status()["available"].as_str(), u.status()["ready"].as_bool()), (Some("0.2.7"), Some(true))); assert!(u.staged().unwrap().ends_with(&kept("0.2.7")) && !old.exists()); assert_eq!(waiting(&u), data); let _ = std::fs::remove_dir_all(&u.dir);
    }
    #[test] fn a_download_that_breaks_off_goes_on_where_it_stopped() {
        let (at, data, asked) = shaky("0.2.6", 100_000, false); let u = updater(at, "cut"); u.look(); let s = u.status(); assert_eq!((s["error"].as_str(), s["ready"].as_bool()), (Some(""), Some(true))); assert_eq!(waiting(&u), data);
        assert_eq!(asked.lock().unwrap().iter().map(|a| a.rsplit(' ').next().unwrap().to_string()).collect::<Vec<_>>(), ["0", "100000", "200000"]); let l = std::fs::read_to_string(u.dir.join(LOG)).unwrap(); assert!(l.contains("0.2.6 is loaded") && l.contains("broken off 2 times"), "{l}"); let _ = std::fs::remove_dir_all(&u.dir);
    }
    #[test] fn a_download_goes_on_after_dispatch_was_closed_and_a_wrong_piece_is_thrown_away() {
        let (at, data, asked) = shaky("0.2.6", usize::MAX, false); let u = updater(at, "again"); std::fs::create_dir_all(&u.dir).unwrap(); let part = u.dir.join(format!("{}.part", kept("0.2.6")));
        std::fs::write(&part, &data[..120_000]).unwrap(); u.look(); assert_eq!(waiting(&u), data); assert!(asked.lock().unwrap()[0].ends_with(" 120000"));
        std::fs::remove_file(u.staged().unwrap()).unwrap(); std::fs::write(&part, vec![9; 120_000]).unwrap(); u.look(); assert!(u.status()["error"].as_str().unwrap().contains("damaged") && !part.exists()); u.look(); assert_eq!(waiting(&u), data); let _ = std::fs::remove_dir_all(&u.dir);
    }
    /// Before, such a download waited for ever, and no later check could begin.
    #[test] fn a_connection_that_gives_nothing_any_more_is_let_go() {
        let (at, data, asked) = shaky("0.2.6", 110_000, true); let u = updater(at, "still"); let t = std::time::Instant::now(); u.look(); assert_eq!(waiting(&u), data); assert_eq!(asked.lock().unwrap().len(), 3); assert!(t.elapsed().as_secs() < 10, "{:?}", t.elapsed()); let _ = std::fs::remove_dir_all(&u.dir);
    }
    /// Before, the Update button did nothing at all then, until Dispatch was started again.
    #[test] fn an_installer_that_was_taken_away_is_said_and_loaded_again() {
        let (at, data, asked) = shaky("0.2.6", usize::MAX, false); let u = updater(at, "taken"); u.look(); std::fs::remove_file(u.staged().unwrap()).unwrap();
        assert!(!u.install()); assert!(u.status()["error"].as_str().unwrap().contains("antivirus")); let t = std::time::Instant::now(); while u.status()["ready"] != json!(true) { assert!(t.elapsed().as_secs() < 10); std::thread::sleep(Duration::from_millis(20)); }
        assert_eq!(waiting(&u), data); assert_eq!(asked.lock().unwrap().len(), 2); let _ = std::fs::remove_dir_all(&u.dir);
    }
    /// The published release itself, cut at two thirds: cargo test the_real_release -- --ignored
    #[test] #[ignore] fn the_real_release_goes_on_where_it_stopped() {
        let u = updater(FEED.into(), "real"); u.state.lock().unwrap()["current"] = json!("0.0.1"); u.look(); let whole = u.staged().unwrap_or_else(|| panic!("{}", u.status())); let n = there_of(Path::new(&whole));
        let part = format!("{whole}.part"); std::fs::rename(&whole, &part).unwrap(); std::fs::OpenOptions::new().write(true).open(&part).unwrap().set_len(n / 3 * 2).unwrap(); u.look(); assert_eq!(there_of(Path::new(&u.staged().unwrap_or_else(|| panic!("{}", u.status())))), n);
        println!("{}", std::fs::read_to_string(u.dir.join(LOG)).unwrap()); let _ = std::fs::remove_dir_all(&u.dir);
    }
    #[test] fn no_answer_at_all_is_said_and_the_next_check_clears_it() {
        let (at, _) = feed(3, "0.2.5"); let u = updater(at, "gone"); u.look(); assert_eq!(u.status()["error"], "Update check failed (404)."); u.look(); assert_eq!(u.status()["error"], "");
    }
    #[cfg(target_os = "macos")]
    #[test] fn the_new_app_takes_the_place_of_the_old_one() {
        let dir = std::env::temp_dir().join(format!("dispatch update swap {}", js::hex(4))); // spaces in the path, on purpose
        let make = |at: &Path, says: &str| { std::fs::create_dir_all(at.join("Contents/MacOS")).unwrap(); std::fs::write(at.join("Contents/MacOS/Dispatch"), says).unwrap(); };
        let (app, new, zip) = (dir.join("Apps/Dispatch.app"), dir.join("new/Dispatch.app"), dir.join("new.zip")); make(&app, "old"); make(&new, "new");
        assert!(std::process::Command::new("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).arg(&new).arg(&zip).status().unwrap().success());
        assert_eq!(bundle_of(&app.join("Contents/MacOS/Dispatch")).unwrap(), app); assert!(bundle_of(&dir.join("target/release/dispatch-native")).is_err());
        let fresh = unpack(&zip, &dir.join("unpacked")).unwrap();
        let mut old = std::process::Command::new("sleep").arg("0.6").spawn().unwrap(); let mut s = swap(&app, &fresh, old.id(), false).unwrap(); old.wait().unwrap(); assert!(s.wait().unwrap().success());
        assert_eq!(std::fs::read_to_string(app.join("Contents/MacOS/Dispatch")).unwrap(), "new"); assert!(!dir.join("Apps/Dispatch.app.old").exists() && !fresh.exists()); let _ = std::fs::remove_dir_all(&dir);
    }
}
