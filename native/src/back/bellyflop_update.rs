//! Bellyflop updates on its own. Its releases are tagged bellyflop-vX.Y.Z and carry bellyflop.exe; Dispatch ships one copy with
//! bellyflop.version next to it. A newer one goes to ~/.dispatch/tools/bellyflop and is used from the next start (Windows locks a
//! running exe), so a fix in the tool needs no release of the app.
use super::{js, net};
use anyhow::{Result, bail};
use serde_json::json;
use std::{fs, path::{Path, PathBuf}, time::Duration};

/// The program's file name, and the asset of a bellyflop-vX.Y.Z release that carries it for this computer.
pub const EXE: &str = if cfg!(windows) { "bellyflop.exe" } else { "bellyflop" };
pub const ASSET: &str = if cfg!(windows) { "bellyflop.exe" } else { "bellyflop-mac-arm64" };
pub const RELEASES: &str = "https://api.github.com/repos/fatihacan1/dispatch-app/releases?per_page=30";
fn dir() -> PathBuf { js::dispatch_home().join("tools").join("bellyflop") }
fn parse(v: &str) -> [u64; 3] { let v = v.strip_prefix("bellyflop-v").or_else(|| v.strip_prefix('v')).unwrap_or(v); let mut n = v.split('.').map(|p| js::trim(p).parse().unwrap_or(0)); [(); 3].map(|_| n.next().unwrap_or(0)) }
pub fn newer(a: &str, b: &str) -> bool { parse(a) > parse(b) }
pub fn bundled_version(bin: &Path) -> String { js::read_text(&bin.join("bellyflop.version")).map(|t| js::trim(&t).into()).unwrap_or_else(|| "0.0.0".into()) }
/// The downloaded one: its version and file.
pub fn installed() -> Option<(String, PathBuf)> { let s = js::read_json(&dir().join("current.json"))?; let f = dir().join(s["file"].as_str()?); f.exists().then(|| (js::text(&s["version"]), f)) }
/// The exe to run: the downloaded one when it is newer than ours.
pub fn pick(bin: &Path, name: &str) -> Option<PathBuf> { let ours = Some(bin.join(name)).filter(|f| !bin.as_os_str().is_empty() && f.exists()); match installed() { Some((v, f)) if ours.is_none() || newer(&v, &bundled_version(bin)) => Some(f), _ => ours } }
/// Looks for a newer release and downloads it. Its version, or None when there is nothing new.
pub fn check(bin: &Path, releases: &str) -> Result<Option<String>> {
    let r = net::get(releases, &[("accept", "application/vnd.github+json")], Duration::from_secs(15))?; if !r.ok() { bail!("Bellyflop update check failed ({}).", r.status) } let mut best: Option<([u64; 3], String)> = None;
    for rel in r.json()?.as_array().into_iter().flatten() {
        let tag = rel["tag_name"].as_str().unwrap_or(""); let Some(v) = tag.strip_prefix("bellyflop-v") else { continue }; let p: Vec<&str> = v.split('.').collect(); if p.len() != 3 || p.iter().any(|x| x.is_empty() || !x.bytes().all(|c| c.is_ascii_digit())) || js::truthy(&rel["draft"]) { continue }
        if let Some(a) = rel["assets"].as_array().into_iter().flatten().find(|a| a["name"] == ASSET) && best.as_ref().is_none_or(|b| parse(tag) > b.0) { best = Some((parse(tag), js::text(&a["browser_download_url"]))); }
    }
    let Some((v, url)) = best else { return Ok(None) }; let version = v.map(|n| n.to_string()).join("."); if !newer(&version, &installed().map(|i| i.0).filter(|v| !v.is_empty()).unwrap_or_else(|| bundled_version(bin))) { return Ok(None) }
    let d = net::get(&url, &[], Duration::from_secs(120))?; if !d.ok() { bail!("Bellyflop download failed ({}).", d.status) } if d.body.len() < 100_000 || !(d.body.starts_with(b"MZ") || d.body.starts_with(&[0xCF, 0xFA, 0xED, 0xFE])) { bail!("The downloaded Bellyflop is not a program.") }
    let name = format!("bellyflop-{version}{}", if cfg!(windows) { ".exe" } else { "" }); js::write_over(&dir().join(&name), &d.body)?;
    #[cfg(unix)] { use std::os::unix::fs::PermissionsExt as _; let _ = fs::set_permissions(dir().join(&name), fs::Permissions::from_mode(0o755)); } js::write_over(&dir().join("current.json"), json!({ "version": version, "file": name }).to_string().as_bytes())?;
    // Old ones may still be running.
    for f in js::names(&dir(), if cfg!(windows) { ".exe" } else { "" }).unwrap_or_default() { if f.starts_with("bellyflop-") && f != name { let _ = fs::remove_file(dir().join(f)); } } Ok(Some(version))
}
