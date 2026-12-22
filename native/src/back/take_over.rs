//! Between two versions on Windows. An installer needs Dispatch closed, and it silently gives up when another installer is at work.
//! So a copy of this program outside the installed folder does it in order: it waits until the old Dispatch is closed and no other
//! installer runs, installs, and opens Dispatch. The same copy waits when Dispatch is opened in the middle of an update:
//! the old version would be closed by the installer, or be in its way.
use std::{os::windows::process::CommandExt as _, path::{Path, PathBuf}, process::{Child, Command, Stdio}, time::{Duration, Instant}};
use windows::{Win32::{Foundation::{CloseHandle, HANDLE}, System::Threading::{CreateMutexW, OpenMutexW, OpenProcess, PROCESS_SYNCHRONIZE, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject}}, core::HSTRING};

const ARG: &str = "--take-over";
/// What electron-builder's installer holds while it runs: the id it makes out of com.dispatch.desktop.
const INSTALLER: &str = "7bdc7469-bb2d-5735-ba27-06ce1f3b1e25";
/// Held from the moment an update is handed over until it is installed.
const UPDATE: &str = "Local\\DispatchUpdate";
const APART: u32 = 0x0000_0008 | 0x0000_0200; // detached, own group

/// A name other programs can see for as long as this is kept.
struct Held(HANDLE);
impl Held { fn new(name: &str) -> Option<Self> { unsafe { CreateMutexW(None, false, &HSTRING::from(name)) }.ok().map(Self) } }
impl Drop for Held { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }
fn there(name: &str) -> bool { match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &HSTRING::from(name)) } { Ok(h) => { unsafe { let _ = CloseHandle(h); } true } Err(_) => false } }
/// True when none of the names is held any more.
fn free(names: &[&str], most: Duration) -> bool { let t = Instant::now(); while names.iter().any(|n| there(n)) { if t.elapsed() > most { return false } std::thread::sleep(Duration::from_millis(100)); } true }
fn closed(pid: u32, most: Duration) { unsafe { if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) { let _ = WaitForSingleObject(h, most.as_millis() as u32); let _ = CloseHandle(h); } } }

/// This program, copied to where no installer replaces it.
fn copy(dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?; let me = std::env::current_exe()?; let to = dir.join("Dispatch-Update.exe");
    let mark = |f: &Path| std::fs::metadata(f).ok().and_then(|m| Some((m.len(), m.modified().ok()?))); if mark(&me).is_some() && mark(&me) == mark(&to) { return Ok(to) } // made by prepare; Windows copies the time last
    // One that still waits cannot be written over; then this one gets a name of its own.
    if std::fs::copy(&me, &to).is_ok() { return Ok(to) } let to = dir.join(format!("Dispatch-Update-{}.exe", std::process::id())); std::fs::copy(&me, &to)?; Ok(to)
}
fn start(dir: &Path, args: &[String]) -> std::io::Result<Child> { Command::new(copy(dir)?).arg(ARG).args(args).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(APART).spawn() }

/// Makes the copy and runs it once for nothing, as soon as an update is there: writing it, and the look an antivirus takes at a new
/// program before its first start, take seconds that would else pass between the click on Update and the end of the old Dispatch.
pub fn prepare(dir: &Path) { if let Ok(mut c) = start(dir, &["0".into(), String::new(), String::new(), String::new(), String::new()]) { let _ = c.wait(); } }
/// Hands the downloaded installer over. It runs once this Dispatch is closed; `again` opens the new one afterwards. `say` is what
/// Windows shows when it takes long (title and text) and when it fails (title and text).
pub fn install(dir: &Path, installer: &str, again: bool, say: &[String; 4]) -> std::io::Result<()> {
    let held = Held::new(UPDATE); let app = if again { std::env::current_exe()?.to_string_lossy().into_owned() } else { String::new() };
    let mut args = vec![std::process::id().to_string(), installer.into(), app]; args.extend(say.iter().cloned()); start(dir, &args)?;
    std::mem::forget(held); Ok(()) // kept until this program ends; the copy holds it by then
}
/// True when Dispatch is being updated right now: this start ends, and Dispatch opens by itself when the update is done.
pub fn wait_instead(dir: &Path, title: &str, body: &str) -> bool {
    if !there(UPDATE) && !there(INSTALLER) { return false }
    let Ok(app) = std::env::current_exe() else { return false };
    let mut args = vec!["0".into(), String::new(), app.to_string_lossy().into_owned(), title.into(), body.into()]; args.extend(std::env::args().skip(1));
    let Ok(mut c) = start(dir, &args) else { return false };
    // An installer that just opened this Dispatch is about to end: then this start goes on.
    if free(&[UPDATE, INSTALLER], Duration::from_millis(1500)) { let _ = c.kill(); return false } true
}
/// `--take-over pid installer app title body [arguments of app]`: the copy's own work. None when this was not asked. With an
/// installer the last two are what is said when it fails.
pub fn run() -> Option<i32> { let a: Vec<String> = std::env::args().skip(1).collect(); if a.first().map(String::as_str) != Some(ARG) || a.len() < 6 { return None } Some(work(&a[1..], UPDATE, INSTALLER)) }
fn work(a: &[String], update: &str, installer: &str) -> i32 {
    let (pid, setup, app) = (a[0].parse().unwrap_or(0), &a[1], &a[2]); let mut code = 0;
    if setup.is_empty() {
        if !a[3].is_empty() { std::thread::sleep(Duration::from_millis(1500)); if there(update) || there(installer) { let _ = note(&a[3], &a[4]); } }
        free(&[update, installer], Duration::from_secs(300));
    } else {
        let held = Held::new(update); let (dir, name) = (Path::new(setup).parent().unwrap_or(Path::new(".")), Path::new(setup).file_name().unwrap_or_default().to_string_lossy()); let mut t = Instant::now();
        let mut log = |what: String| { super::updater::log(dir, &format!("{name}: {what} after {:.1} s", t.elapsed().as_secs_f64())); t = Instant::now(); };
        if pid != 0 { closed(pid, Duration::from_secs(60)); } log("the old Dispatch closed".into());
        if there(installer) { let done = free(&[installer], Duration::from_secs(300)); log(if done { "another installer ended".into() } else { "another installer still runs".into() }); }
        // What stands in its way, such as an antivirus looking at the new files, is often gone a moment later: a second try before giving up.
        let say = |n: usize| if let (Some(title), Some(body)) = (a.get(n), a.get(n + 1)) && !title.is_empty() { let _ = note(title, body); };
        for n in 1..=2 {
            code = setup_run(setup, || if n == 1 { say(3) }); log(format!("installed with answer {code}"));
            if code == 0 && (app.is_empty() || Path::new(app).exists()) { break } code = code.max(1); if n == 1 { std::thread::sleep(Duration::from_secs(2)); } else { say(5); }
        }
        drop(held);
    }
    // Also after an update that failed: the version that is there opens, and offers it again.
    if !app.is_empty() { let mut c = Command::new(app); if setup.is_empty() { c.args(&a[5..]); } c.creation_flags(APART); if let Some(h) = std::env::var_os("USERPROFILE") { c.current_dir(h); } if c.spawn().is_err() { return 1 } }
    code
}
/// Runs the installer to its end; `slow` is called once when that takes longer than a few seconds, so nobody wonders where Dispatch went.
fn setup_run(setup: &str, slow: impl Fn()) -> i32 {
    let Ok(mut c) = Command::new(setup).args(["--updated", "/S"]).creation_flags(APART).spawn() else { return 1 }; let t = Instant::now(); let mut told = false;
    loop { match c.try_wait() { Ok(Some(s)) => return s.code().unwrap_or(1), Err(_) => return 1, _ => {} } if !told && t.elapsed().as_secs() >= 5 { told = true; slow(); } std::thread::sleep(Duration::from_millis(50)); }
}
fn note(title: &str, body: &str) -> windows::core::Result<()> {
    use windows::{Data::Xml::Dom::XmlDocument, UI::Notifications::*}; let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let x = XmlDocument::new()?; x.LoadXml(&HSTRING::from(format!("<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>", safe(title), safe(body))))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from("com.dispatch.desktop"))?.Show(&ToastNotification::CreateToastNotification(&x)?)
}

#[cfg(test)]
mod tests {
    use super::{*, super::js};
    /// The case of 0.2.9: one installer is still at work when the next update is started, and the old Dispatch is still closing.
    #[test] fn an_update_waits_for_the_old_dispatch_and_for_another_installer_and_then_opens_dispatch() {
        let id = js::hex(4); let dir = std::env::temp_dir().join(format!("dispatch take over {id}")); std::fs::create_dir_all(&dir).unwrap(); let (update, other) = (format!("Local\\DispatchUpdateTest{id}"), format!("DispatchSetupTest{id}"));
        let log = dir.join("log.txt"); let script = |name: &str| { let f = dir.join(name); std::fs::write(&f, format!("@echo {name} %*>>\"%~dp0log.txt\"\r\n")).unwrap(); f.to_string_lossy().into_owned() }; let (setup, app) = (script("setup.cmd"), script("app.cmd"));
        let mut old = Command::new("ping").args(["-n", "2", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap(); let first = Held::new(&other).unwrap();
        let go = |a: Vec<String>| { let (u, o) = (update.clone(), other.clone()); std::thread::spawn(move || work(&a, &u, &o)) };
        let a = go(vec![old.id().to_string(), setup, app.clone(), String::new(), String::new()]);
        let t = Instant::now(); while !there(&update) { assert!(t.elapsed().as_secs() < 5); std::thread::sleep(Duration::from_millis(10)); }
        let b = go(vec!["0".into(), String::new(), app, String::new(), String::new(), "x.dispatch".into()]); // opened meanwhile
        old.wait().unwrap(); std::thread::sleep(Duration::from_millis(500)); assert!(!log.exists(), "nothing may start while the other installer runs");
        drop(first); assert_eq!((a.join().unwrap(), b.join().unwrap()), (0, 0));
        let t = Instant::now(); let lines = loop { let s = std::fs::read_to_string(&log).unwrap_or_default(); let l: Vec<String> = s.lines().map(|l| l.trim().to_string()).collect(); if l.len() >= 3 || t.elapsed().as_secs() > 10 { break l } std::thread::sleep(Duration::from_millis(50)); };
        assert_eq!(lines.len(), 3, "{lines:?}"); assert_eq!(lines[0], "setup.cmd --updated /S"); assert!(lines[1..].iter().any(|l| l == "app.cmd") && lines[1..].iter().any(|l| l.contains("x.dispatch")), "{lines:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// Something is in the installer's way: it is tried a second time, and Dispatch opens again whatever comes of it.
    #[test] fn an_installer_that_fails_is_tried_again_and_dispatch_opens_anyway() {
        for (first_only, want) in [(true, 0), (false, 3)] {
            let id = js::hex(4); let dir = std::env::temp_dir().join(format!("dispatch take over {id}")); std::fs::create_dir_all(&dir).unwrap(); let (setup, app) = (dir.join("setup.cmd"), dir.join("app.cmd"));
            std::fs::write(&setup, format!("@echo setup>>\"%~dp0log.txt\"\r\n@if exist \"%~dp0second\" exit /b {}\r\n@echo x>\"%~dp0second\"\r\n@exit /b 3\r\n", if first_only { 0 } else { 3 })).unwrap(); std::fs::write(&app, "@echo app %*>>\"%~dp0log.txt\"\r\n").unwrap(); let p = |f: &Path| f.to_string_lossy().into_owned();
            let a = vec!["0".into(), p(&setup), p(&app), String::new(), String::new(), String::new(), String::new()]; assert_eq!(work(&a, &format!("Local\\DispatchUpdateTest{id}"), &format!("DispatchSetupTest{id}")), want);
            let t = Instant::now(); let lines = loop { let l: Vec<String> = std::fs::read_to_string(dir.join("log.txt")).unwrap_or_default().lines().map(|l| l.trim().to_string()).collect(); if l.len() >= 3 || t.elapsed().as_secs() > 10 { break l } std::thread::sleep(Duration::from_millis(50)); }; assert_eq!(lines, ["setup", "setup", "app"]);
            let said = std::fs::read_to_string(dir.join(super::super::updater::LOG)).unwrap(); assert!(said.contains("the old Dispatch closed") && said.contains("answer 3") && said.contains(&format!("answer {want}")), "{said}"); let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
