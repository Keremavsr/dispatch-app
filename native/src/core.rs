//! Where the interface gets its data. Calls keep the names the old app used (`files:read`, `send`, ...). A call that is
//! already written in Rust is answered by `native`; every other one goes to the old core over its local bridge, so no
//! feature is missing while the modules move over.
use anyhow::{Result, anyhow};
use futures::channel::mpsc::UnboundedSender;
use serde_json::{Value, json};
use std::{io::{BufRead, BufReader}, path::{Path, PathBuf}, process::{Child, Command}, sync::{Arc, Mutex}, time::Duration};

pub struct Event { pub channel: String, pub value: Value }

/// The folder of the installed app: this program lies there as Dispatch.exe, next to the core.
pub fn installed() -> Option<PathBuf> { let dir = std::env::current_exe().ok()?.parent()?.to_path_buf(); dir.join("DispatchCore.exe").is_file().then_some(dir) }
/// Works on the user's own settings and projects. Every test and the preview run in a home of their own.
pub fn live() -> bool { static L: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("DISPATCH_NATIVE_HOME").is_none() && (installed().is_some() || std::env::var_os("DISPATCH_NATIVE_LIVE").is_some())); *L }
/// The home folder that holds .dispatch.
pub fn home() -> PathBuf {
    if live() { return std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default() }
    std::env::var_os("DISPATCH_NATIVE_HOME").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join(".preview-home"))
}
/// Where the interface keeps small things of its own.
pub fn own_files() -> PathBuf { if live() { home().join(".dispatch") } else { home() } }
/// Whether the work is done on another computer, and the core that knows the way there.
static AWAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static HERE: Mutex<Option<Core>> = Mutex::new(None);
pub fn away() -> bool { AWAY.load(std::sync::atomic::Ordering::Relaxed) }
pub fn set_away(v: &Value) { AWAY.store(!matches!(v["state"].as_str(), None | Some("local")), std::sync::atomic::Ordering::Relaxed); }
/// Asks the core from anywhere. Blocking: call it off the UI thread.
pub fn ask(channel: &str, args: Value) -> Result<Value> { let c = HERE.lock().ok().and_then(|c| c.clone()).ok_or_else(|| anyhow!("The core did not start"))?; c.invoke(channel, args) }
/// A file this computer can open: itself, or a copy when it lies on the other computer. Blocking.
pub fn fetch(kind: &str, file: &Path) -> Result<PathBuf> { if !away() { return Ok(file.into()) } ask("core:fetch", json!([kind, file.to_string_lossy()]))?.as_str().map(PathBuf::from).ok_or_else(|| anyhow!("This file is not available")) }
/// Another Dispatch runs already, so this one only brought it to the front.
pub const OTHER: &str = "Dispatch is already running";

#[derive(Clone)]
pub struct Core { inner: Arc<Inner> }
struct Inner { port: u16, token: String, agent: ureq::Agent, child: Mutex<Option<(Child, Option<win32job::Job>)>> }

impl Core {
    pub fn start(home: &Path, project: &Path) -> Result<Self> {
        let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let token: String = { use std::hash::{BuildHasher, Hasher}; (0..3).map(|_| format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish())).collect() };
        std::fs::create_dir_all(home.join(".dispatch"))?; let live = live();
        let mut cmd = match installed() { Some(dir) => Command::new(dir.join("DispatchCore.exe")), None => { let root = Path::new(env!("CARGO_MANIFEST_DIR")); let mut c = Command::new(root.join("../desktop/node_modules/electron/dist/electron.exe")); c.arg(root.join("bridge/host.cjs")); c } };
        for k in ["DISPATCH_AGENT", "MYARMY_AGENT", "MYARMY_HOME", "ELECTRON_RUN_AS_NODE", "DISPATCH_HOME", "DISPATCH_TEST_HOME", "VITE_DEV_SERVER_URL", "DISPATCH_NATIVE_LIVE"] { cmd.env_remove(k); }
        cmd.args(std::env::args_os().skip(1)).env("DISPATCH_TEST_HIDDEN", "1").env("DISPATCH_BRIDGE_PORT", port.to_string()).env("DISPATCH_BRIDGE_TOKEN", &token).env("DISPATCH_PARENT", std::process::id().to_string())
            .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        // Ends the core and every agent it started when this program ends, even after a crash. Not for the real app: there the
        // core sees that the window is gone and quits in order, and an update it started must outlive both.
        let job = if live { cmd.env("DISPATCH_CORE_LIVE", "1").current_dir(home); if let (Some(_), Ok(me)) = (installed(), std::env::current_exe()) { cmd.env("DISPATCH_FRONT", me); } None } else {
            // Its own temporary folder: two previews at once would clean away each other's sample project.
            let temp = home.join("tmp"); std::fs::create_dir_all(&temp)?; std::fs::create_dir_all(project)?;
            cmd.current_dir(project).env("DISPATCH_HOME", home).env("TEMP", &temp).env("TMP", &temp);
            // Real agents with the accounts of this computer, but settings and projects of the preview home (for our own tests).
            if std::env::var_os("DISPATCH_NATIVE_REAL").is_none() { cmd.arg("--demo").env("HOME", home).env("DISPATCH_TEST_HOME", home).env("VITE_DEV_SERVER_URL", "http://127.0.0.1:1"); if std::env::var_os("DISPATCH_TEST_TABS").is_some() { cmd.env("DISPATCH_TEST_TABS", "1"); } }
            let job = win32job::Job::create()?; let mut info = job.query_extended_limit_info()?; info.limit_kill_on_job_close(); job.set_extended_limit_info(&info)?; Some(job)
        };
        let child = cmd.spawn()?; if let Some(job) = &job { use std::os::windows::io::AsRawHandle; job.assign_process(child.as_raw_handle() as isize)?; }
        let agent = ureq::Agent::config_builder().http_status_as_error(false).build().new_agent();
        Ok(Self { inner: Arc::new(Inner { port, token, agent, child: Mutex::new(Some((child, job))) }) })
    }
    /// What the core ended with, when it has.
    fn ended(&self) -> Option<i32> { self.inner.child.lock().unwrap().as_mut().and_then(|(c, _)| c.try_wait().ok().flatten()).map(|s| s.code().unwrap_or(0)) }
    fn url(&self, p: &str) -> String { format!("http://127.0.0.1:{}{}?token={}&client=native", self.inner.port, p, self.inner.token) }
    /// Waits until the old core answers. Blocking: call it off the UI thread.
    pub fn wait(&self) -> Result<()> {
        for _ in 0..1200 { match self.ended() { Some(17) => return Err(anyhow!(OTHER)), Some(c) => return Err(anyhow!("The core stopped while it started (code {c})")), None => {} } if let Ok(r) = self.inner.agent.get(self.url("/ping")).call() && r.status() == 200 { if let Ok(mut c) = HERE.lock() { *c = Some(self.clone()); } if let Ok(v) = self.invoke("remote:state", json!([])) { set_away(&v); } return Ok(()) } std::thread::sleep(Duration::from_millis(50)); }
        Err(anyhow!("The core did not start"))
    }
    pub fn invoke(&self, channel: &str, args: Value) -> Result<Value> {  if live() { crate::shell::allow_front(); }
        if let Some(r) = crate::native::call(channel, &args) { return r }
        self.post("/invoke", channel, args).map(|v| v.get("value").cloned().unwrap_or(Value::Null))
    }
    /// Fire and forget (keystrokes, sizes).
    pub fn send(&self, channel: &str, args: Value) -> Result<()> { self.post("/send", channel, args).map(|_| ()) }
    fn post(&self, p: &str, channel: &str, args: Value) -> Result<Value> {
        let body = self.inner.agent.post(self.url(p)).header("Content-Type", "text/plain").send(json!({ "channel": channel, "args": args }).to_string())?.body_mut().with_config().limit(64 * 1024 * 1024).read_to_string()?;
        let v: Value = serde_json::from_str(&body)?;
        match v.get("error").and_then(Value::as_str) { Some(e) => Err(anyhow!("{e}")), None => Ok(v) }
    }
    /// Reads live events until the receiver is gone. Blocking: give it its own thread.
    pub fn events(&self, tx: UnboundedSender<Event>) {
        while !tx.is_closed() {
            if let Ok(mut r) = self.inner.agent.get(self.url("/events")).call() {
                for line in BufReader::new(r.body_mut().as_reader()).lines() {
                    let Ok(line) = line else { break };
                    let Some(data) = line.strip_prefix("data: ") else { continue };
                    let Ok(mut v) = serde_json::from_str::<Value>(data) else { continue };
                    let channel = v["channel"].as_str().unwrap_or("").to_string();
                    if tx.unbounded_send(Event { channel, value: v["value"].take() }).is_err() { return }
                }
            }
            if self.ended().is_some() { let _ = tx.unbounded_send(Event { channel: "core:gone".into(), value: Value::Null }); return }
            std::thread::sleep(Duration::from_millis(400));
        }
    }
    /// Asks the core to quit: its agents stop in order and their operation is saved.
    pub fn quit(&self) { let _ = self.post("/invoke", "core:quit", json!([])); }
}
