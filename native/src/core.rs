//! Where the interface gets its data. Calls keep the names the old app used (`files:read`, `send`, ...); the core runs in
//! this program (back::app), with an engine per project tab.
use anyhow::{Result, anyhow};
use futures::channel::mpsc::UnboundedSender;
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, sync::{Arc, Mutex}, time::Duration};

pub struct Event { pub channel: String, pub value: Value }

/// The folder of the installed app: this program lies there as Dispatch.exe, next to resources\bin.
pub fn installed() -> Option<PathBuf> { let dir = std::env::current_exe().ok()?.parent()?.to_path_buf(); shipped(&dir).join("bin").join(CLI).is_file().then_some(dir) }
/// The files that come with the program in this folder: next to it, or in Contents/Resources of the mac bundle.
fn shipped(dir: &Path) -> PathBuf { if cfg!(target_os = "macos") { dir.join("..").join("Resources") } else { dir.join("resources") } }
const CLI: &str = if cfg!(windows) { "dispatch.exe" } else { "dispatch" };
/// Works on the user's own settings and projects. Every test and the preview run in a home of their own.
pub fn live() -> bool { static L: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("DISPATCH_NATIVE_HOME").is_none() && (installed().is_some() || std::env::var_os("DISPATCH_NATIVE_LIVE").is_some())); *L }
/// The home folder that holds .dispatch.
pub fn home() -> PathBuf {
    if live() { return std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default() }
    std::env::var_os("DISPATCH_NATIVE_HOME").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join(".preview-home"))
}
/// Where the interface keeps small things of its own.
pub fn own_files() -> PathBuf { if live() { home().join(".dispatch") } else { home() } }
/// Whether the work is done on another computer, and the core that knows the way there.
static AWAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static HERE: Mutex<Option<Core>> = Mutex::new(None);
pub fn away() -> bool { AWAY.load(std::sync::atomic::Ordering::Relaxed) }
pub fn set_away(v: &Value) { AWAY.store(!matches!(v["state"].as_str(), None | Some("local")), std::sync::atomic::Ordering::Relaxed); }
/// The project in front. Unknown while the tab changes: then the old core answers, which always knows.
static PROJECT: Mutex<Option<PathBuf>> = Mutex::new(None);
pub fn project() -> Option<PathBuf> { PROJECT.lock().ok()?.clone() }
pub fn set_project(p: Option<&Path>) { if let Ok(mut x) = PROJECT.lock() { *x = p.map(Into::into); } }
/// Asks the core from anywhere. Blocking: call it off the UI thread.
pub fn ask(channel: &str, args: Value) -> Result<Value> { let c = HERE.lock().ok().and_then(|c| c.clone()).ok_or_else(|| anyhow!("The core did not start"))?; c.invoke(channel, args) }
/// A file this computer can open: itself, or a copy when it lies on the other computer. Blocking.
pub fn fetch(kind: &str, file: &Path) -> Result<PathBuf> { if !away() { return Ok(file.into()) } ask("core:fetch", json!([kind, file.to_string_lossy()]))?.as_str().map(PathBuf::from).ok_or_else(|| anyhow!("This file is not available")) }
/// The Documents folder, also when it was moved (OneDrive).
#[cfg(windows)]
pub fn documents() -> Option<PathBuf> { use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath}}; unsafe { let p = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None).ok()?; let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s.map(PathBuf::from) } }
#[cfg(not(windows))]
pub fn documents() -> Option<PathBuf> { std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents")) }
/// Another Dispatch runs already, so this one only brought it to the front.
pub const OTHER: &str = "Dispatch is already running";

#[derive(Clone)]
pub struct Core { inner: Arc<Inner> }
struct Inner { app: Mutex<Option<Arc<crate::back::app::App>>>, tx: Mutex<Option<UnboundedSender<Event>>>, early: Mutex<Vec<Event>>, gone: std::sync::atomic::AtomicBool }

/// The pipe a second start hands its arguments over.
#[cfg(windows)]
const PIPE: &str = r"\\.\pipe\dispatch-window";
/// Another Dispatch window is there: it gets this start's arguments and comes to the front.
#[cfg(windows)]
pub fn hand_over() { use std::io::Write as _; if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(PIPE) { let _ = f.write_all(serde_json::to_string(&std::env::args().skip(1).collect::<Vec<_>>()).unwrap_or_default().as_bytes()); } }
#[cfg(windows)]
fn listen_pipe(app: std::sync::Weak<crate::back::app::App>) {
    use windows::{Win32::{Storage::FileSystem::*, System::Pipes::*, Foundation::*}, core::HSTRING};
    std::thread::spawn(move || loop {
        let h = unsafe { CreateNamedPipeW(&HSTRING::from(PIPE), PIPE_ACCESS_INBOUND, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT, PIPE_UNLIMITED_INSTANCES, 0, 65536, 0, None) };
        if h.is_invalid() { return }
        let _ = unsafe { ConnectNamedPipe(h, None) }; let mut all = vec![]; let mut buf = [0u8; 4096];
        loop { let mut n = 0u32; if unsafe { ReadFile(h, Some(&mut buf), Some(&mut n), None) }.is_err() || n == 0 { break } all.extend_from_slice(&buf[..n as usize]); }
        unsafe { let _ = DisconnectNamedPipe(h); let _ = CloseHandle(h); }
        let argv: Vec<String> = serde_json::from_slice(&all).unwrap_or_default(); let Some(a) = app.upgrade() else { return }; let mut full = vec![String::new()]; full.extend(argv); a.second(&full);
    });
}

/// On the mac the way in is a socket next to the settings.
#[cfg(not(windows))]
fn socket() -> PathBuf { own_files().join("window.sock") }
#[cfg(not(windows))]
pub fn hand_over() { use std::io::Write as _; if let Ok(mut f) = std::os::unix::net::UnixStream::connect(socket()) { let _ = f.write_all(serde_json::to_string(&std::env::args().skip(1).collect::<Vec<_>>()).unwrap_or_default().as_bytes()); } }
#[cfg(not(windows))]
fn listen_pipe(app: std::sync::Weak<crate::back::app::App>) {
    use std::io::Read as _;
    // Only the first Dispatch gets here, so a socket that is still there was left by one that ended.
    let _ = std::fs::remove_file(socket()); let Ok(l) = std::os::unix::net::UnixListener::bind(socket()) else { return };
    std::thread::spawn(move || for c in l.incoming() {
        let Ok(mut c) = c else { continue }; let mut all = vec![]; let _ = c.read_to_end(&mut all);
        let argv: Vec<String> = serde_json::from_slice(&all).unwrap_or_default(); let Some(a) = app.upgrade() else { return }; let mut full = vec![String::new()]; full.extend(argv); a.second(&full);
    });
}

impl Core {
    /// One that nobody answers, for tests.
    #[cfg(test)] pub fn nobody() -> Self { Self { inner: Arc::new(Inner { app: Mutex::new(None), tx: Mutex::new(None), early: Mutex::new(vec![]), gone: Default::default() }) } }
    /// Starts the core in this program: the engines of the project tabs and what they share.
    pub fn start(home: &Path, project: &Path) -> Result<Self> {
        std::fs::create_dir_all(home.join(".dispatch"))?; let live = live();
        // Started from inside an agent or a Claude Code session: their variables would point Dispatch elsewhere.
        for k in ["DISPATCH_AGENT", "MYARMY_AGENT", "MYARMY_HOME", "DISPATCH_INDEX_INFO", "AGENT_BROWSER_CONFIG", "CLAUDECODE", "CLAUDE_PID", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_SESSION_ATTENDED", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_SSE_PORT", "ELECTRON_RUN_AS_NODE"] { unsafe { std::env::remove_var(k) } }
        let mut demo = std::env::args().any(|a| a == "--demo");
        if live { unsafe { std::env::remove_var("DISPATCH_HOME"); std::env::remove_var("DISPATCH_TEST_HOME"); } let _ = std::env::set_current_dir(home); }
        else {
            // Its own temporary folder: two previews at once would clean away each other's sample project.
            let temp = home.join("tmp"); std::fs::create_dir_all(&temp)?; std::fs::create_dir_all(project)?; std::env::set_current_dir(project)?;
            unsafe { std::env::set_var("DISPATCH_HOME", home); std::env::set_var("TEMP", &temp); std::env::set_var("TMP", &temp); std::env::set_var("DISPATCH_TEST_HIDDEN", "1"); }
            // Real agents with the accounts of this computer, but settings and projects of the preview home (for our own tests).
            if std::env::var_os("DISPATCH_NATIVE_REAL").is_none() { demo = true; unsafe { std::env::set_var("HOME", home); std::env::set_var("USERPROFILE", home); std::env::set_var("DISPATCH_TEST_HOME", home); } }
        }
        let bin_dir = match installed() { Some(d) => shipped(&d).join("bin"), None => Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("desktop").join("resources").join("bin") };
        let opts = crate::back::engine::Opts { demo, bin: Some(bin_dir.join(CLI)).filter(|b| b.exists()), packaged: installed().is_some(), test_home: std::env::var_os("DISPATCH_TEST_HOME").map(PathBuf::from), demo_script: std::env::var_os("DISPATCH_DEMO_SCRIPT").map(PathBuf::from) };
        let inner = Arc::new(Inner { app: Mutex::new(None), tx: Mutex::new(None), early: Mutex::new(vec![]), gone: Default::default() });
        let weak = Arc::downgrade(&inner);
        let emit: Box<crate::back::app::Emit> = Box::new(move |channel, value| { let Some(i) = weak.upgrade() else { return }; if channel == "core:quit" { let i2 = i.clone(); std::thread::spawn(move || Core { inner: i2 }.quit()); return } Core { inner: i }.tell(channel, value); });
        let app = crate::back::app::App::start(emit, opts, bin_dir);
        if live && installed().is_some() { listen_pipe(Arc::downgrade(&app)); }
        *inner.app.lock().unwrap() = Some(app);
        Ok(Self { inner })
    }
    fn tell(&self, channel: &str, value: Value) {
        let e = Event { channel: channel.into(), value };
        match self.inner.tx.lock().unwrap().as_ref() { Some(t) => { let _ = t.unbounded_send(e); } None => self.inner.early.lock().unwrap().push(e) }
    }
    fn app(&self) -> Result<Arc<crate::back::app::App>> { self.inner.app.lock().unwrap().clone().ok_or_else(|| anyhow!("The core did not start")) }
    /// Ready once a tab is open; also says whether the work is done on another computer.
    pub fn wait(&self) -> Result<()> {
        let app = self.app()?; if app.active().is_none() { return Err(anyhow!("The core did not start")) }
        if let Ok(mut c) = HERE.lock() { *c = Some(self.clone()); } if let Ok(v) = self.invoke("remote:state", json!([])) { set_away(&v); } Ok(())
    }
    pub fn invoke(&self, channel: &str, args: Value) -> Result<Value> { if live() { crate::shell::allow_front(); }
        if let Some(r) = crate::native::call(channel, &args) { return r }
        self.app()?.invoke(channel, args)
    }
    /// Fire and forget (keystrokes, sizes).
    pub fn send(&self, channel: &str, args: Value) -> Result<()> { self.app()?.send(channel, args); Ok(()) }
    /// Passes live events on until the receiver is gone. Blocking: give it its own thread.
    pub fn events(&self, tx: UnboundedSender<Event>) {
        { let mut t = self.inner.tx.lock().unwrap(); for e in self.inner.early.lock().unwrap().drain(..) { let _ = tx.unbounded_send(e); } *t = Some(tx.clone()); }
        while !tx.is_closed() && !self.inner.gone.load(std::sync::atomic::Ordering::Relaxed) { std::thread::sleep(Duration::from_millis(400)); }
    }
    /// Quits: the agents stop in order and their operation is saved, then the window closes.
    pub fn quit(&self) {
        if self.inner.gone.swap(true, std::sync::atomic::Ordering::Relaxed) { return }
        if let Some(a) = self.inner.app.lock().unwrap().take() { a.quit(); }
        if let Some(t) = self.inner.tx.lock().unwrap().as_ref() { let _ = t.unbounded_send(Event { channel: "core:gone".into(), value: Value::Null }); }
    }
}
