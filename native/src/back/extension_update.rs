//! Keeps the browser extension up to date with no work for the user. The extension is loaded once from the folder
//! Dispatch ships it in (resources/extension). A Dispatch update replaces that folder; between updates Dispatch checks the
//! latest GitHub release every few hours and writes a newer dispatch-extension.zip into it. The extension notices its build.js changed and
//! reloads itself (extension/background.js), so an extension fix reaches everyone without a Dispatch release.
use super::{net, zip};
use regex::Regex;
use std::{fs, path::{Path, PathBuf}, time::Duration};

const LATEST: &str = "https://github.com/fatihacan1/dispatch-app/releases/latest/download/dispatch-extension.zip";

/// The build named in a build.js (`export const BUILD = '1.0.1';`).
pub fn build_in(text: &str) -> Option<String> { Regex::new(r"BUILD\s*=\s*'([^']+)'").ok()?.captures(text).map(|c| c[1].to_string()) }
fn build_of(dir: &Path) -> Option<String> { build_in(&fs::read_to_string(dir.join("build.js")).ok()?) }

/// Whether build `a` is older than `b` ("0.1.65" < "1.0.0"), compared number by number.
pub fn older(a: &str, b: &str) -> bool { let n = |v: &str| v.split('.').map(|x| x.trim().parse::<u64>().unwrap_or(0)).collect::<Vec<_>>(); n(a) < n(b) }

/// Writes files into the folder; build.js goes last, so the extension only reloads once everything is in place.
fn write_all(dir: &Path, files: &[(String, Vec<u8>)]) -> anyhow::Result<()> {
    fs::create_dir_all(dir)?;
    let mut list: Vec<&(String, Vec<u8>)> = files.iter().filter(|f| zip::safe_name(&f.0)).collect();
    list.sort_by_key(|f| f.0 == "build.js");
    for (name, data) in list { let to = dir.join(name); if let Some(p) = to.parent() { fs::create_dir_all(p)?; } fs::write(to, data)?; }
    Ok(())
}
/// Takes the extension of the latest release when it is newer than the folder's.
fn from_release(dir: &Path) -> anyhow::Result<()> {
    let r = net::get(LATEST, &[], Duration::from_secs(60))?; if !r.ok() { anyhow::bail!("status {}", r.status) }
    let files = zip::read(&r.body, 500, 50 * 1024 * 1024)?;
    let Some(new) = files.iter().find(|f| f.0 == "build.js").and_then(|f| build_in(&String::from_utf8_lossy(&f.1))) else { anyhow::bail!("no build.js") };
    if !files.iter().any(|f| f.0 == "manifest.json") { anyhow::bail!("no manifest.json") }
    if build_of(dir).is_none_or(|have| older(&have, &new)) { write_all(dir, &files)?; }
    Ok(())
}

/// Starts keeping the extension's folder up to date from GitHub: a minute after start, then every six hours.
pub fn start(dir: PathBuf) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(60));
        loop { if let Err(e) = from_release(&dir) { eprintln!("[extension] update check: {e}"); } std::thread::sleep(Duration::from_secs(6 * 3600)); }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::back::js;
    #[test]
    fn newer_builds_replace_older_ones_only() {
        assert!(older("0.1.65", "1.0.0")); assert!(older("1.0.9", "1.0.10")); assert!(!older("1.0.1", "1.0.1")); assert!(!older("1.1.0", "1.0.9"));
        assert_eq!(build_in("export const BUILD = '1.0.1';").as_deref(), Some("1.0.1"));
        let root = std::env::temp_dir().join(js::uuid()); let d = root.join("extension");
        write_all(&d, &[("build.js".into(), b"export const BUILD = '1.0.5';".to_vec()), ("icons/a.png".into(), vec![1]), ("../x".into(), vec![1])]).unwrap();
        assert_eq!(build_of(&d).as_deref(), Some("1.0.5")); assert!(d.join("icons/a.png").exists()); assert!(!root.join("x").exists(), "a name that climbs out of the folder is never written");
        fs::remove_dir_all(root).unwrap();
    }
}
