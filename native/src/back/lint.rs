//! Python problems in the editor, from Ruff: the one on PATH, or a copy downloaded once into ~/.dispatch/bin. The unsaved text goes
//! in directly, so problems show while typing.
use super::js;
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use crate::back::js::Quiet as _;
use std::{fs, io::{Read as _, Write as _}, path::{Path, PathBuf}, process::{Command, Stdio}, sync::Mutex, time::{Duration, Instant}};
fn quiet(exe: &Path) -> Command { let mut c = Command::new(exe); c.creation_flags(0x0800_0000).stderr(Stdio::null()); c }
fn find(dir: &Path, name: &str) -> Option<PathBuf> { for e in fs::read_dir(dir).ok()?.flatten() { let t = e.file_type().ok()?; if t.is_file() && e.file_name() == name { return Some(e.path()) } if t.is_dir() && let Some(f) = find(&e.path(), name) { return Some(f) } } None }
fn ruff() -> Result<PathBuf> {
    static AT: Mutex<Option<PathBuf>> = Mutex::new(None); let mut at = AT.lock().unwrap(); if let Some(p) = &*at { return Ok(p.clone()) }
    let dir = std::env::var_os("DISPATCH_TEST_HOME").map(PathBuf::from).unwrap_or_else(js::home).join(".dispatch").join("bin"); let name = js::exe("ruff"); let mine = dir.join(&name);
    let p = if mine.exists() { mine } else if quiet(Path::new(&name)).arg("--version").stdout(Stdio::null()).status().is_ok_and(|s| s.success()) { name.clone().into() } else {
        let file = if cfg!(target_os = "macos") { "aarch64-apple-darwin.tar.gz" } else if cfg!(target_arch = "aarch64") { "aarch64-pc-windows-msvc.zip" } else { "x86_64-pc-windows-msvc.zip" }; let a = super::net::get(&format!("https://github.com/astral-sh/ruff/releases/latest/download/ruff-{file}"), &[], Duration::from_secs(120))?; if !a.ok() { bail!("Could not download Ruff ({}).", a.status) }
        let work = std::env::temp_dir().join(format!("dispatch-ruff-{}", js::hex(4))); fs::create_dir_all(&work)?; let done = (|| { let zip = work.join(file); fs::write(&zip, &a.body)?; let tar = if cfg!(windows) { PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32").join("tar.exe") } else { PathBuf::from("/usr/bin/tar") };
            if !quiet(&tar).arg("-xf").arg(&zip).arg("-C").arg(&work).status()?.success() { bail!("The Ruff download could not be opened.") } let f = find(&work, &name).ok_or_else(|| anyhow!("The Ruff download had no program in it."))?; fs::create_dir_all(&dir)?; fs::copy(f, &mine)?; #[cfg(unix)] { use std::os::unix::fs::PermissionsExt as _; fs::set_permissions(&mine, fs::Permissions::from_mode(0o755))?; } Ok(()) })(); let _ = fs::remove_dir_all(&work); done?; mine };
    *at = Some(p.clone()); Ok(p)
}
/// Ruff's own list as the editor wants it. A syntax error has no code, or "invalid-syntax".
pub fn parse(out: &str) -> Vec<Value> {
    let v: Value = serde_json::from_str(out).unwrap_or_default(); v.as_array().into_iter().flatten().map(|d| { let n = |v: &Value, or: i64| v.as_i64().filter(|n| *n != 0).unwrap_or(or); let (l, e) = (&d["location"], &d["end_location"]); let (line, col) = (n(&l["row"], 1), n(&l["column"], 1)); let code = js::text(&d["code"]); let syntax = code.is_empty() || code == "invalid-syntax";
        let message = if syntax { d["message"].clone() } else { format!("{} ({code})", js::lit(d.get("message"))).into() }; let bad = syntax || ["E9", "F82", "F83", "F63", "F7"].iter().any(|p| code.starts_with(p)); json!({ "line": line, "col": col, "endLine": n(&e["row"], line), "endCol": n(&e["column"], col + 1), "message": message, "severity": if bad { "error" } else { "warning" } }) }).collect()
}
/// Problems in one file's current text. Other languages give none.
pub fn lint(ws: &Path, rel: &str, text: &str) -> Result<Vec<Value>> {
    if !matches!(js::ext(rel).as_str(), ".py" | ".pyi") { return Ok(vec![]) } let mut p = quiet(&ruff()?).args(["check", "--output-format", "json", "--exit-zero", "--no-cache", "--stdin-filename", rel, "-"]).current_dir(ws).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let (mut i, mut o) = (p.stdin.take().unwrap(), p.stdout.take().unwrap()); let t = text.to_string(); std::thread::spawn(move || { let _ = i.write_all(t.as_bytes()); }); let read = std::thread::spawn(move || { let mut b = vec![]; let _ = o.read_to_end(&mut b); b });
    let end = Instant::now() + Duration::from_secs(15); while !read.is_finished() { if Instant::now() > end { let _ = p.kill(); let _ = p.wait(); return Ok(vec![]) } std::thread::sleep(Duration::from_millis(5)); } let _ = p.wait(); Ok(parse(&String::from_utf8_lossy(&read.join().unwrap_or_default())))
}
