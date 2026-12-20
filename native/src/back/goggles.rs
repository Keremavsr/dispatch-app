//! goggles (github.com/fatihacan1/goggles): the small model Bellyflop uses to find controls in windows that draw their own interface. Not in
//! the installer (about 140 MB): it comes when the user asks for it on the Bellyflop page, into ~/.dispatch/tools/bellyflop/goggles.
//! It runs on ONNX Runtime with DirectML: any DirectX 12 card, or the processor, nothing else to install.
use super::{js, net};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{fs, io::{Read as _, Write as _}, path::{Path, PathBuf}, sync::{Condvar, Mutex, atomic::{AtomicU64, Ordering}, mpsc}, time::Duration};

pub fn dir() -> PathBuf { js::dispatch_home().join("tools").join("bellyflop").join("goggles") }
/// A fixed version, known by its SHA-256. zip: what to take out of it.
pub struct Source { pub part: String, pub size: u64, pub sha256: String, pub files: Vec<String>, pub zip: Vec<String>, pub url: String }
pub fn sources() -> Vec<Source> {
    let l = |a: &[&str]| a.iter().map(|s| s.to_string()).collect();
    vec![Source { part: "model.part".into(), size: 114086593, sha256: "77ccaa723f83b8b5376ffc65567b7765f397117108ec7a82cb29041d4823653e".into(), files: l(&["goggles-r6.onnx"]), zip: vec![], url: "https://huggingface.co/fatihacan1/goggles/resolve/b6c80499e4aadfb8435eaebe37ade46cc0d7bb83/goggles-r6.onnx".into() },
        // A Python wheel is a plain zip that holds exactly the runtime needed: on the mac its one library, which runs
        // the model through CoreML (the Neural Engine and the graphics chip); on Windows the two DLLs of DirectML.
        #[cfg(target_os = "macos")]
        Source { part: "runtime.part".into(), size: 17341922, sha256: "e99a48078baaefa2b50fe5836c319499f71f13f76ed32d0211f39109147a49e0".into(), files: l(&["libonnxruntime.dylib"]), zip: l(&["onnxruntime/capi/libonnxruntime.1.24.4.dylib", "onnxruntime/LICENSE", "onnxruntime/ThirdPartyNotices.txt"]),
            url: "https://files.pythonhosted.org/packages/e9/f0/8a21ec0a97e40abb7d8da1e8b20fb9e1af509cc6d191f6faa75f73622fb2/onnxruntime-1.24.4-cp313-cp313-macosx_14_0_arm64.whl".into() },
        #[cfg(windows)]
        Source { part: "runtime.part".into(), size: 25112253, sha256: "2f1031cb2281e5b27cca9efe0b9399317c7286e4d226f7a79d4ab79bbd94d19e".into(), files: l(&["DirectML.dll", "onnxruntime.dll"]), zip: l(&["onnxruntime/capi/DirectML.dll", "onnxruntime/capi/onnxruntime.dll", "onnxruntime/LICENSE", "onnxruntime/ThirdPartyNotices.txt"]),
            url: "https://files.pythonhosted.org/packages/60/53/2bd2696fac19cf8ca55496a0bcfe431f3aff9579eabbb0e231dc238acf6f/onnxruntime_directml-1.24.4-cp313-cp313-win_amd64.whl".into() }]
}
static RUNNING: Mutex<bool> = Mutex::new(false); static OVER: Condvar = Condvar::new(); static DONE: AtomicU64 = AtomicU64::new(0); static ERROR: Mutex<String> = Mutex::new(String::new());
fn missing(s: &Source) -> bool { s.files.iter().any(|f| !dir().join(f).exists()) }
pub fn status(all: &[Source]) -> Value { json!({ "ready": !all.iter().any(missing), "busy": *RUNNING.lock().unwrap(), "done": DONE.load(Ordering::Relaxed), "total": all.iter().map(|s| s.size).sum::<u64>(), "error": *ERROR.lock().unwrap() }) }

fn fetch(s: &Source) -> Result<PathBuf> {
    const AWAY: &str = "Could not reach the download. Check the connection and try again."; let file = dir().join(&s.part); let (status, mut body) = net::stream(&s.url, Duration::from_secs(60)).map_err(|_| anyhow!(AWAY))?; if !(200..300).contains(&status) { bail!("The download answered {status}.") }
    let (tx, rx) = mpsc::sync_channel::<std::io::Result<Vec<u8>>>(8); std::thread::spawn(move || loop { let mut b = vec![0u8; 1 << 16]; let r = body.read(&mut b).map(|n| { b.truncate(n); b }); let end = !matches!(&r, Ok(b) if !b.is_empty()); if tx.send(r).is_err() || end { break } });
    let (mut out, mut sum) = (fs::File::create(&file)?, Sha256::new());
    loop { match rx.recv_timeout(Duration::from_secs(60)) { Ok(Ok(b)) if b.is_empty() => break, Ok(Ok(b)) => { sum.update(&b); DONE.fetch_add(b.len() as u64, Ordering::Relaxed); out.write_all(&b)?; } Ok(Err(_)) => bail!(AWAY), Err(_) => bail!("The download stopped. Check the connection and try again.") } }
    out.flush()?; drop(out); if sum.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() != s.sha256 { bail!("A downloaded file was not the expected one and was thrown away. Try again.") } Ok(file)
}
fn unpack(file: &Path, names: &[String]) -> Result<()> {
    // The tar that comes with Windows reads zip files; named in full so a tar from Git is not picked up.
    use super::js::Quiet as _; let tmp = dir().join(format!("unpack-{}", js::hex(4))); fs::create_dir_all(&tmp)?; let tar = if cfg!(windows) { PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).join("System32").join("tar.exe") } else { PathBuf::from("/usr/bin/tar") };
    let work = || -> Result<()> {
        let o = std::process::Command::new(&tar).arg("-xf").arg(file).arg("-C").arg(&tmp).args(names).creation_flags(0x0800_0000).output()?; if !o.status.success() { bail!("Could not unpack the runtime: {}", String::from_utf8_lossy(&o.stderr)) }
        // One that is there may be in use.
        // the mac library carries its version in its name; Bellyflop loads it as libonnxruntime.dylib
        for n in names { let base = n.rsplit('/').next().unwrap_or(n); let base = if base.starts_with("libonnxruntime.") && base.ends_with(".dylib") { "libonnxruntime.dylib" } else { base }; let to = dir().join(base); if !to.exists() { fs::rename(tmp.join(n), to)?; } } Ok(())
    }; let r = work(); let _ = fs::remove_dir_all(&tmp); r
}
/// Downloads what is missing. One download at a time; asking again while it runs waits for the same one.
pub fn ensure(all: &[Source]) -> Result<()> {
    let told = || { let e = ERROR.lock().unwrap().clone(); if e.is_empty() { Ok(()) } else { Err(anyhow!(e)) } }; { let mut r = RUNNING.lock().unwrap(); if *r { while *r { r = OVER.wait(r).unwrap(); } return told() } ERROR.lock().unwrap().clear(); sweep(); if !all.iter().any(missing) { return Ok(()) } *r = true; }
    let todo: Vec<&Source> = all.iter().filter(|s| missing(s)).collect(); DONE.store(all.iter().filter(|s| !missing(s)).map(|s| s.size).sum(), Ordering::Relaxed);
    let work = || -> Result<()> { fs::create_dir_all(dir())?; for s in todo { let f = fetch(s)?; if s.zip.is_empty() { fs::rename(f, dir().join(&s.files[0]))?; } else { unpack(&f, &s.zip)?; } } Ok(()) };
    if let Err(e) = work() { *ERROR.lock().unwrap() = e.to_string(); } for s in all { let _ = fs::remove_file(dir().join(&s.part)); } *RUNNING.lock().unwrap() = false; OVER.notify_all(); told()
}
/// An agent at work may have the runtime loaded: Windows does not delete such a file but lets it be renamed, so it is put aside and
/// deleted later.
pub fn remove(all: &[Source]) -> Result<()> {
    if *RUNNING.lock().unwrap() { bail!("goggles is still downloading.") } ERROR.lock().unwrap().clear(); DONE.store(0, Ordering::Relaxed);
    for s in all { for f in s.files.iter().map(String::as_str).chain(s.zip.iter().map(|z| z.rsplit('/').next().unwrap_or(z))) { let f = dir().join(f); if f.exists() { let mut to = f.clone().into_os_string(); to.push(format!(".{}.old", js::now())); fs::rename(&f, to)?; } } } sweep(); Ok(())
}
fn sweep() { for n in js::names(&dir(), ".old").unwrap_or_default() { let _ = fs::remove_file(dir().join(n)); } }
