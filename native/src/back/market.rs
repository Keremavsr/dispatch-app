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
    pub fn folder(&self, id: &str) -> PathBuf { self.root.join(id) }
    /// A tool this market installed, not one the user added from a folder of their own.
    pub fn managed(&self, cwd: &str) -> bool { !cwd.is_empty() && js::inside(&js::full(&self.root.to_string_lossy()), &js::full(cwd)) }
    /// PowerShell: clone (or pull) and install.
    pub fn script(&self, t: &Value) -> String {
        let q = |s: &str| format!("'{}'", s.replace('\'', "''")); let g = |k: &str| text(&t[k]); let dir = self.folder(&g("id")).to_string_lossy().into_owned(); let check = "if ($LASTEXITCODE) { exit $LASTEXITCODE }"; let name = g("name");
        // npm.cmd: the npm.ps1 shim is blocked where scripts are not allowed to run.
        let install = g("install"); let install = install.strip_prefix("npm ").map(|r| format!("npm.cmd {r}")).unwrap_or(install);
        ["$ErrorActionPreference = 'Stop'".into(), format!("New-Item -ItemType Directory -Force {} | Out-Null", q(&self.root.to_string_lossy())), format!("if (Test-Path {}) {{ Write-Host 'Updating {name}...'; git -C {} pull --ff-only; {check} }}", q(&js::join(&dir, ".git")), q(&dir)),
            format!("else {{ Write-Host 'Downloading {name}...'; git clone --depth 1 --branch {} {} {}; {check} }}", q(&g("ref")), q(&(g("repo") + ".git")), q(&dir)), format!("Set-Location {}", q(&dir)), format!("Write-Host 'Installing...'; {install}; {check}"), format!("Write-Host '{name} is ready.'")].join("\n")
    }
    /// What is added to the user's tools after it installed.
    pub fn entry(&self, t: &Value) -> Value { let dir = self.folder(&text(&t["id"])).to_string_lossy().into_owned(); json!({ "id": t["id"], "name": t["name"], "command": t["command"], "cwd": dir, "note": text(&t["note"]).replace("{dir}", &dir), "page": t["page"], "keepAlive": t["keepAlive"], "autostart": true, "agents": true }) }
    pub fn remove_folder(&self, id: &str) -> std::io::Result<()> { let d = self.folder(id); if RULES[0].is_match(id) && d.exists() { std::fs::remove_dir_all(d)?; } Ok(()) }
}
