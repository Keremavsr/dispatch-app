//! Tool market: a short, hand-picked list of tools from GitHub (Warden, Wolf, Grab ...). The app reads the list on GitHub, so a tool
//! can be added without a release, and falls back to the copy it came with. Nothing outside the list is installed from here.
use super::js::{self, cut, read_json, text, truthy};
use regex::Regex;
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, sync::{LazyLock, Mutex}, time::{Duration, Instant}};
const REMOTE: &str = "https://raw.githubusercontent.com/fatihacan1/dispatch-app/main/native/assets/market-tools.json";
static RULES: LazyLock<[Regex; 6]> = LazyLock::new(|| [r"^[a-z0-9][a-z0-9-]{0,40}$", r"^https://github\.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$", r"^[A-Za-z0-9_./-]{1,80}$", r"^npm (install|ci|run [A-Za-z0-9_:.-]+)$", r"^http://127\.0\.0\.1:[0-9]{2,5}$", r"^(\./market/[A-Za-z0-9_-]+\.(svg|png)|https://raw\.githubusercontent\.com/[A-Za-z0-9_./-]+\.(svg|png))$"].map(|r| Regex::new(r).unwrap()));
/// Only well-formed entries pass: their commands are run, so they are limited to npm install and npm run <script>.
pub fn clean(list: &Value) -> Vec<Value> {
    let [id, repo, git_ref, npm, page, icon] = &*RULES; let mut out: Vec<Value> = vec![];
    for t in list.as_array().into_iter().flatten() {
        let or = |k: &str, d: &str| if truthy(&t[k]) { text(&t[k]) } else { d.into() }; let (i, r, rf, ins, cmd, pg) = (text(&t["id"]), text(&t["repo"]), or("ref", "main"), or("install", "npm install"), text(&t["command"]), text(&t["page"]));
        if !id.is_match(&i) || !repo.is_match(&r) || !git_ref.is_match(&rf) || !npm.is_match(&ins) || !npm.is_match(&cmd) || (!pg.is_empty() && !page.is_match(&pg)) || out.iter().any(|x| x["id"] == i) { continue }
        let ic = text(&t["icon"]); let may: Vec<String> = t["permissions"].as_array().into_iter().flatten().take(8).map(|p| cut(&js::lit(Some(p)), 120)).collect();
        out.push(json!({ "id": i, "name": cut(&or("name", &i), 40), "description": cut(&text(&t["description"]), 300), "icon": if icon.is_match(&ic) { ic } else { String::new() }, "repo": r, "ref": rf, "install": ins, "command": cmd, "page": pg, "keepAlive": truthy(&t["keepAlive"]), "note": cut(&text(&t["note"]), 4000), "permissions": may }));
    } out
}
/// In a tool's .git folder while it installs.
const HALF: &str = "dispatch-unfinished";
pub struct Market { root: PathBuf }
static KNOWN: Mutex<Option<(Instant, Vec<Value>)>> = Mutex::new(None);
impl Market {
    /// global: ~/.dispatch
    pub fn new(global: &Path) -> Self { Self { root: global.join("tools-src") } }
    pub fn bundled() -> Vec<Value> { read_json(&js::shipped("market-tools.json")).map(|v| clean(&v["tools"])).unwrap_or_default() }
    pub fn catalog(&self) -> Vec<Value> {
        if let Some((at, t)) = &*KNOWN.lock().unwrap() && at.elapsed() < Duration::from_secs(600) { return t.clone() }
        let t = super::net::get(REMOTE, &[], Duration::from_secs(4)).ok().filter(|a| a.ok()).and_then(|a| a.json().ok()).map(|v| clean(&v["tools"])).filter(|l| !l.is_empty()).unwrap_or_else(Self::bundled); *KNOWN.lock().unwrap() = Some((Instant::now(), t.clone())); t
    }
    /// The list with its pictures in it, so that a tool shows its own icon before it is installed. One that does not load is asked for again next time.
    pub fn with_pictures(&self) -> Vec<Value> {
        static SEEN: LazyLock<Mutex<std::collections::HashMap<String, String>>> = LazyLock::new(Default::default); let mut l = self.catalog();
        std::thread::scope(|all| for t in &mut l { all.spawn(move || {
            let url = text(&t["icon"]); if !url.starts_with("https://") { return } let seen = SEEN.lock().unwrap().get(&url).cloned();
            t["icon"] = seen.or_else(|| { use base64::Engine as _; let a = super::net::get(&url, &[], Duration::from_secs(4)).ok().filter(|a| a.ok() && a.body.len() <= 256 * 1024)?; let d = format!("data:image/{};base64,{}", if url.ends_with(".svg") { "svg+xml" } else { "png" }, base64::engine::general_purpose::STANDARD.encode(&a.body)); SEEN.lock().unwrap().insert(url, d.clone()); Some(d) }).unwrap_or_default().into();
        }); }); l
    }
    pub fn folder(&self, id: &str) -> PathBuf { self.root.join(id) }
    /// A tool this market installed, not one the user added from a folder of their own.
    pub fn managed(&self, cwd: &str) -> bool { !cwd.is_empty() && js::inside(&js::full(&self.root.to_string_lossy()), &js::full(cwd)) }
    /// Clone (or pull) and install, for PowerShell, and for zsh on a Mac.
    pub fn script(&self, t: &Value) -> String { self.script_for(t, cfg!(windows)) }
    fn script_for(&self, t: &Value, windows: bool) -> String {
        let q = |s: &str| format!("'{}'", s.replace('\'', if windows { "''" } else { r"'\''" })); let g = |k: &str| text(&t[k]); let folder = self.folder(&g("id")).to_string_lossy().into_owned();
        let (dir, root, name, install) = (q(&folder), q(&self.root.to_string_lossy()), q(&g("name")), g("install")); let (git, half) = (q(&js::join(&folder, ".git")), q(&js::join(&js::join(&folder, ".git"), HALF))); let (r, url) = (q(&g("ref")), q(&(g("repo") + ".git")));
        // npm may have rewritten the lock file, and git would not pull over that. The mark HALF stays when a step fails, so the next start tries again.
        if !windows { return ["set -e".into(), format!("mkdir -p {root}"), format!("if [ -d {git} ]; then echo Updating {name}...; touch {half}; git -C {dir} ls-files package-lock.json | while read -r f; do git -C {dir} checkout -q -- \"$f\"; done; git -C {dir} pull --ff-only"),
            format!("else echo Downloading {name}...; git clone --depth 1 --branch {r} {url} {dir}; touch {half}; fi"), format!("cd {dir}"), "echo Installing...".into(), install, format!("rm -f {half}"), format!("echo {name} is ready.")].join("\n") }
        let check = "if ($LASTEXITCODE) { exit $LASTEXITCODE }"; let mark = format!("New-Item -ItemType File -Force {half} | Out-Null");
        // npm.cmd: the npm.ps1 shim is blocked where scripts are not allowed to run.
        let install = install.strip_prefix("npm ").map(|r| format!("npm.cmd {r}")).unwrap_or(install);
        ["$ErrorActionPreference = 'Stop'".into(), format!("New-Item -ItemType Directory -Force {root} | Out-Null"), format!("if (Test-Path {git}) {{ Write-Host 'Updating' {name}; {mark}; git -C {dir} ls-files package-lock.json | ForEach-Object {{ git -C {dir} checkout -q -- $_ }}; git -C {dir} pull --ff-only; {check} }}"),
            format!("else {{ Write-Host 'Downloading' {name}; git clone --depth 1 --branch {r} {url} {dir}; {check}; {mark} }}"), format!("Set-Location {dir}"), format!("Write-Host 'Installing...'; {install}; {check}"), format!("Remove-Item -Force {half}"), format!("Write-Host {name} 'is ready.'")].join("\n")
    }
    /// GitHub has a newer one, or the last update did not finish. Offline: no.
    pub fn behind(&self, t: &Value) -> bool {
        let dir = self.folder(&text(&t["id"])); let ask = |a: &[&str], s: u64| super::git::run(&dir, a, None, 1 << 20, Duration::from_secs(s)).and_then(|o| o.split_whitespace().next().map(String::from));
        if !dir.join(".git").exists() { return false } let Some(there) = ask(&["ls-remote", "origin", &format!("refs/heads/{}", text(&t["ref"]))], 8) else { return false }; dir.join(".git").join(HALF).exists() || ask(&["rev-parse", "HEAD"], 8).is_some_and(|here| here != there)
    }
    /// The same as the Update button, without a window; what it said goes to `log`. An update that hangs is ended.
    pub fn update(&self, t: &Value, log: &Path) -> std::io::Result<bool> {
        use js::Quiet as _; use std::process::{Command, Stdio};
        if let Some(d) = log.parent() { std::fs::create_dir_all(d)?; } let out = std::fs::File::create(log)?; let (shell, flags): (&str, &[&str]) = if cfg!(windows) { ("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command"]) } else { ("/bin/zsh", &["-lc"]) };
        let mut p = Command::new(shell).args(flags).arg(self.script(t)).envs([("GIT_TERMINAL_PROMPT", "0"), ("GCM_INTERACTIVE", "never")]).stdin(Stdio::null()).stdout(out.try_clone()?).stderr(out).creation_flags(0x0800_0000).spawn()?; let end = Instant::now() + Duration::from_secs(300);
        loop { if let Some(s) = p.try_wait()? { return Ok(s.success()) } if Instant::now() > end { js::kill_tree(p.id()); let _ = p.wait(); return Ok(false) } std::thread::sleep(Duration::from_millis(100)); }
    }
    /// What is added to the user's tools after it installed.
    pub fn entry(&self, t: &Value) -> Value { let dir = self.folder(&text(&t["id"])).to_string_lossy().into_owned(); json!({ "id": t["id"], "name": t["name"], "command": t["command"], "cwd": dir, "note": text(&t["note"]).replace("{dir}", &dir), "page": t["page"], "keepAlive": t["keepAlive"], "autostart": true, "agents": true }) }
    pub fn remove_folder(&self, id: &str) -> std::io::Result<()> { let d = self.folder(id); if RULES[0].is_match(id) && d.exists() { std::fs::remove_dir_all(d)?; } Ok(()) }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn git(dir: &Path, a: &[&str]) { assert!(super::super::git::run(dir, a, None, 1 << 20, Duration::from_secs(20)).is_some(), "git {a:?}"); }
    /// A repository stands in for GitHub: behind, updated, and tried again after a failed install.
    #[test]
    fn a_tool_from_the_market_updates_itself() {
        let base = std::env::temp_dir().join(format!("dispatch-market's {}", std::process::id())); let _ = std::fs::remove_dir_all(&base); let hub = base.join("hub.git"); std::fs::create_dir_all(&hub).unwrap();
        let put = |n: &str, script: &str| { std::fs::write(hub.join("package.json"), json!({ "name": "demo", "version": "1.0.0", "scripts": { "postinstall": script } }).to_string()).unwrap(); std::fs::write(hub.join("package-lock.json"), format!("{{\"name\":\"demo\",\"version\":\"{n}\",\"lockfileVersion\":3,\"packages\":{{}}}}\n")).unwrap(); std::fs::write(hub.join("v"), n).unwrap(); git(&hub, &["add", "-A"]); git(&hub, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", n]); };
        git(&hub, &["init", "-q", "-b", "main"]); put("1", "node -v"); let m = Market::new(&base); let t = json!({ "id": "demo", "name": "Demo", "repo": hub.to_string_lossy().trim_end_matches(".git"), "ref": "main", "install": "npm install" }); let log = base.join("log"); let dir = m.folder("demo"); let said = || std::fs::read_to_string(&log).unwrap_or_default();
        assert!(!m.behind(&t), "not installed"); assert!(m.update(&t, &log).unwrap(), "{}", said()); assert!(!m.behind(&t));
        std::fs::write(dir.join("package-lock.json"), "npm was here").unwrap(); put("2", "node -v"); assert!(m.behind(&t)); assert!(m.update(&t, &log).unwrap(), "{}", said()); assert_eq!(std::fs::read_to_string(dir.join("v")).unwrap(), "2"); assert!(!m.behind(&t));
        put("3", "node -e process.exit(1)"); assert!(!m.update(&t, &log).unwrap()); assert!(m.behind(&t), "a failed install is tried again"); put("4", "node -v"); assert!(m.update(&t, &log).unwrap(), "{}", said()); assert!(!m.behind(&t)); let _ = std::fs::remove_dir_all(&base);
    }
    #[test]
    fn a_mac_gets_a_script_of_its_own() { let s = Market::new(Path::new("/u/it's")).script_for(&json!({ "id": "yard", "name": "Yard", "repo": "https://github.com/a/b", "ref": "main", "install": "npm install" }), false); assert!(s.contains("\nnpm install\n") && s.contains(r"it'\''s") && !s.contains("Write-Host") && !s.contains("npm.cmd"), "{s}"); }
}
