//! Provider CLIs: detection, sign-in state, models, and the install / login / logout / update commands.
use super::{accounts, js::{self, lit, text, trim, truthy}};
use anyhow::{Result, bail};
use regex::{Regex, bytes::Regex as Bytes};
use serde_json::{Map, Value, json};
use crate::back::js::Quiet as _;
use std::{collections::{HashMap, HashSet}, fs, io::Read as _, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{LazyLock, Mutex}, time::{Duration, Instant}};

pub struct Provider { pub id: &'static str, pub name: &'static str, pub bin: &'static str, pub pkg: Option<&'static str>, pub update: Option<&'static str>, pub status: Option<&'static [&'static str]>, pub login: &'static [&'static str], pub logout: Option<&'static [&'static str]>, pub models: Option<&'static [&'static str]>, pub install: &'static str, pub uninstall: &'static str, pub known: &'static [&'static str] }
pub const ALL: [Provider; 7] = [
    Provider { id: "claude", name: "Claude Code", bin: "claude", pkg: Some("@anthropic-ai/claude-code"), update: Some("claude update"), status: Some(&["auth", "status", "--json"]), login: &["auth", "login"], logout: Some(&["auth", "logout"]), models: None, install: "irm https://claude.ai/install.ps1 | iex", uninstall: "npm uninstall -g @anthropic-ai/claude-code", known: &["claude-fable-5-2", "claude-mythos-5-2", "claude-mythos-5-1", "claude-opus-5-6", "claude-sonnet-5-6", "claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"] },
    Provider { id: "codex", name: "Codex", bin: "codex", pkg: Some("@openai/codex"), update: Some("npm install -g @openai/codex@latest"), status: Some(&["login", "status"]), login: &["login"], logout: Some(&["logout"]), models: None, install: "npm install -g @openai/codex", uninstall: "npm uninstall -g @openai/codex", known: &["gpt-6.1-terra", "gpt-6.1-sol"] },
    Provider { id: "antigravity", name: "Antigravity", bin: "agy", pkg: None, update: Some("agy update"), status: Some(&["models"]), login: &[], logout: None, models: Some(&["models"]), install: "irm https://antigravity.google/cli/install.ps1 | iex", uninstall: "Remove-Item -Recurse -Force \"$env:LOCALAPPDATA\\agy\"", known: &["default"] },
    Provider { id: "opencode", name: "OpenCode", bin: "opencode", pkg: Some("opencode-ai"), update: Some("npm install -g opencode-ai@latest"), status: Some(&["auth", "list"]), login: &["auth", "login"], logout: Some(&["auth", "logout"]), models: Some(&["models"]), install: "npm install -g opencode-ai", uninstall: "npm uninstall -g opencode-ai", known: &["default"] },
    Provider { id: "qoder", name: "Qoder", bin: "qodercli", pkg: Some("@qoder-ai/qodercli"), update: Some("npm install -g @qoder-ai/qodercli@latest"), status: Some(&["status", "--output", "json"]), login: &["login"], logout: None, models: Some(&["--list-models"]), install: "npm install -g @qoder-ai/qodercli", uninstall: "npm uninstall -g @qoder-ai/qodercli", known: &["default"] },
    Provider { id: "gemini", name: "Gemini CLI", bin: "gemini", pkg: Some("@google/gemini-cli"), update: Some("npm install -g @google/gemini-cli@latest"), status: None, login: &[], logout: None, models: None, install: "npm install -g @google/gemini-cli", uninstall: "npm uninstall -g @google/gemini-cli", known: &["default"] },
    // GitHub Copilot CLI: no status, logout or model list; 'default' passes no --model.
    Provider { id: "copilot", name: "GitHub Copilot", bin: "copilot", pkg: Some("@github/copilot"), update: Some("npm install -g @github/copilot@latest"), status: None, login: &["login"], logout: None, models: None, install: "npm install -g @github/copilot", uninstall: "npm uninstall -g @github/copilot", known: &["default"] },
];
/// Reasoning effort levels each CLI accepts at launch.
pub fn efforts() -> Value { json!({ "claude": ["low", "medium", "high", "xhigh", "max"], "codex": ["minimal", "low", "medium", "high", "xhigh", "max"], "qoder": ["low", "medium", "high"], "copilot": ["minimal", "low", "medium", "high", "xhigh", "max"] }) }
/// Permission / approval modes each CLI accepts at launch ('' leaves the CLI's own setting).
pub fn permissions() -> Value { json!({ "claude": ["acceptEdits", "auto", "plan", "bypassPermissions"], "codex": ["read-only", "workspace-write", "danger-full-access", "never", "bypass"], "antigravity": ["accept-edits", "auto", "plan", "bypass"], "copilot": ["plan", "autopilot", "bypass"] }) }
pub fn find(id: &str) -> Result<&'static Provider> { ALL.iter().find(|p| p.id == id).ok_or_else(|| anyhow::anyhow!("Cannot read properties of undefined (reading 'bin')")) }
macro_rules! re { ($r:expr) => {{ static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($r).unwrap()); &*R }} }
pub fn strip(s: &str) -> String { re!(r"\x1b\[[0-9;?]*[a-zA-Z]").replace_all(s, "").into_owned() }

/// Something a process can be started from: a program and the arguments before the CLI's own (a .cmd needs cmd.exe).
#[derive(Clone, Debug)] pub struct Spec { pub file: String, pub args: Vec<String>, pub env: Option<Map<String, Value>> }
impl Spec { pub fn view(&self) -> Value { let mut o = json!({ "file": self.file, "args": self.args }); if let Some(e) = &self.env { o["env"] = e.clone().into(); } o } pub fn from(v: &Value) -> Self { Self { file: text(&v["file"]), args: v["args"].as_array().into_iter().flatten().map(|x| lit(Some(x))).collect(), env: v["env"].as_object().cloned() } } }
pub type Resolve<'a> = &'a dyn Fn(&str) -> Result<Spec>;
fn env(k: &str) -> String { std::env::var(k).unwrap_or_default() }
/// Dispatch's own tool folder (tools.cjs TOOLS_HOME): RustXNG and DDGS live here.
pub fn tools_home() -> PathBuf { if cfg!(target_os = "macos") { return js::home().join("Library").join("Application Support").join("Dispatch") } std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| js::home().join(".local").join("share")).join("Dispatch") }
/// A CLI name to something that can be started: Windows needs full paths, .cmd/.bat and .ps1 shims need their host.
pub fn resolve_command(cmd: &str) -> Result<Spec> {
    if js::is_absolute(cmd) && Path::new(cmd).exists() { return Ok(Spec { file: cmd.into(), args: vec![], env: None }) }
    // the mac: a program on the PATH (the login shell's, read at start) or in the usual places installers use
    #[cfg(not(windows))] {
        let t = tools_home(); let h = js::home();
        let mut dirs: Vec<PathBuf> = vec![t.join("bin"), t.join("ddgs").join("bin")]; dirs.extend(std::env::split_paths(&env("PATH")));
        dirs.extend([h.join(".local/bin"), h.join(".npm-global/bin"), h.join(".bun/bin"), h.join(".claude/local"), PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin")]);
        if let Some(f) = dirs.iter().filter(|d| !d.as_os_str().is_empty()).map(|d| d.join(cmd)).find(|f| f.is_file()) { return Ok(Spec { file: f.to_string_lossy().into_owned(), args: vec![], env: None }) }
        bail!("\"{cmd}\" was not found. Install it or set its path in Settings.")
    }
    let t = tools_home(); let mut dirs: Vec<String> = vec![js::join(&t.to_string_lossy(), "bin"), js::join(&t.to_string_lossy(), "ddgs\\Scripts")]; dirs.extend(env("PATH").split(';').map(String::from));
    dirs.extend([js::join(&env("LOCALAPPDATA"), "agy\\bin"), js::join(&env("APPDATA"), "npm"), js::join(&env("USERPROFILE"), ".local\\bin")]);
    for d in dirs.iter().filter(|d| !d.is_empty()) { for ext in [".exe", ".cmd", ".bat", ".ps1"] { let full = js::join(d, &format!("{cmd}{ext}")); if !Path::new(&full).exists() { continue }
        return Ok(match ext { ".cmd" | ".bat" => Spec { file: std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into()), args: vec!["/d".into(), "/s".into(), "/c".into(), full], env: None }, ".ps1" => Spec { file: "powershell.exe".into(), args: ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"].iter().map(|x| x.to_string()).chain([full]).collect(), env: None }, _ => Spec { file: full, args: vec![], env: None } }) } }
    bail!("\"{cmd}\" was not found. Install it or set its path in Settings.")
}
pub struct Ran { pub ok: bool, pub code: Value, pub out: String, pub log: Option<String> }
/// The CLI with its own output (both streams, colours taken out); a timeout or a missing program is a failure, not an error.
pub fn run(spec: &Spec, args: &[String], ms: u64, extra: &Map<String, Value>) -> Ran {
    let mut c = Command::new(&spec.file); c.args(&spec.args).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(0x0800_0000); for (k, v) in extra { c.env(k, lit(Some(v))); } c.env("NO_COLOR", "1").env("CI", "1").env("AGY_CLI_DISABLE_AUTO_UPDATE", "true"); // else a mere question makes Antigravity update itself, with a console window on the screen
    let Ok(mut p) = c.spawn() else { return Ran { ok: false, code: "ENOENT".into(), out: String::new(), log: None } };
    let (mut o, mut e) = (p.stdout.take().unwrap(), p.stderr.take().unwrap()); let ro = std::thread::spawn(move || { let mut b = vec![]; let _ = o.read_to_end(&mut b); b }); let re = std::thread::spawn(move || { let mut b = vec![]; let _ = e.read_to_end(&mut b); b });
    let end = Instant::now() + Duration::from_millis(ms); let status = loop { match p.try_wait() { Ok(Some(s)) => break Some(s), Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)), _ => { let _ = p.kill(); let _ = p.wait(); break None } } };
    // A killed CLI may leave a child holding the pipes: its output is not waited for.
    let (so, se) = if status.is_some() { (ro.join().unwrap_or_default(), re.join().unwrap_or_default()) } else { (vec![], vec![]) };
    let out = strip(&String::from_utf8_lossy(&so)) + &strip(&String::from_utf8_lossy(&se)); let code = match status { Some(s) => json!(s.code().unwrap_or(1)), None => Value::Null };
    let ok = status.is_some_and(|s| s.success()); Ran { ok, code: if ok { json!(0) } else if code.is_null() { json!(1) } else { code }, out, log: None }
}

/// Where the cache and the user's own folders are; the real ones unless a test says otherwise.
pub struct Ctx { pub cache: PathBuf, pub home: PathBuf, pub vars: HashMap<String, String> }
impl Ctx {
    pub fn real() -> Self { let home = js::home(); Self { cache: std::env::var("DISPATCH_HOME").map(PathBuf::from).unwrap_or_else(|_| home.clone()).join(".dispatch").join("providers.json"), home, vars: std::env::vars().collect() } }
    fn var(&self, k: &str) -> Option<&str> { self.vars.get(k).map(String::as_str).filter(|x| !x.is_empty()) }
    fn read_cache(&self) -> Map<String, Value> { js::read_json(&self.cache).and_then(|v| v.as_object().cloned()).unwrap_or_default() }
    fn write_cache(&self, c: &Map<String, Value>) { if let Some(d) = self.cache.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(&self.cache, serde_json::to_string_pretty(c).unwrap_or_default()); }
    fn cached(&self, c: &Map<String, Value>, id: &str) -> Option<Vec<Value>> { c.get(id)?.get("models")?.as_array().filter(|l| !l.is_empty()).cloned() }
    pub fn codex_cached_models(&self, dir: Option<&str>) -> Vec<Value> {
        let d = dir.map(PathBuf::from).or_else(|| self.var("CODEX_HOME").map(PathBuf::from)).unwrap_or_else(|| self.home.join(".codex")); let Some(j) = js::read_json(&d.join("models_cache.json")) else { return vec![] };
        let l = if j.is_array() { j.clone() } else { [&j["models"], &j["data"]].into_iter().find(|x| truthy(x)).cloned().unwrap_or(json!([])) }; let Some(l) = l.as_array() else { return vec![] };
        dedupe(l.iter().map(|m| if m.is_string() { m.clone() } else { first(m, &["slug", "id", "name"]) }).filter(truthy).collect())
    }
    /// Claude Code's own /model list, cached per account; the newest catalog of all accounts wins, main models first.
    pub fn claude_catalog_models(&self, dirs: Option<Vec<PathBuf>>) -> Vec<Value> {
        let roots = dirs.unwrap_or_else(|| { let mut r = vec![self.home.join(".claude")]; let base = self.home.join(".dispatch").join("accounts").join("claude"); r.extend(js::names(&base, "").unwrap_or_default().into_iter().map(|d| base.join(d))); r });
        let mut best: Option<(f64, Vec<Value>)> = None;
        for root in roots { let dir = root.join("cache").join("model-catalog"); let Some(files) = js::names(&dir, "-cc.json") else { continue };
            for f in files.into_iter().filter(|f| !f.ends_with(".badges.json")) { let Some(j) = js::read_json(&dir.join(&f)) else { continue }; let at = j["fetchedAt"].as_f64().unwrap_or(0.); if let Some(m) = j["catalog"]["config"]["models"].as_array().filter(|m| !m.is_empty()) && best.as_ref().is_none_or(|b| at > b.0) { best = Some((at, m.clone())); } } }
        let Some((_, models)) = best else { return vec![] }; let id = |m: &Value| m["id"].as_str().filter(|x| x.starts_with("claude-")).map(Value::from);
        models.iter().filter(|m| m["section"] == "main").filter_map(id).chain(models.iter().filter(|m| m["section"] != "main").filter_map(id)).collect()
    }
    pub fn claude_bundle_models(&self, bin: Option<&str>) -> Vec<Value> {
        static CACHE: Mutex<Option<Vec<Value>>> = Mutex::new(None); if bin.is_none() && let Some(c) = CACHE.lock().unwrap().clone() { return c }
        let candidates = match bin { Some(b) => vec![PathBuf::from(b)], None => vec![self.home.join(".local").join("bin").join("claude.exe")] }; let mut found = vec![];
        for p in candidates { if !p.exists() { continue } let Some(real) = js::real(&p.to_string_lossy()) else { continue }; let Ok(b) = fs::read(real) else { continue };
            static R: LazyLock<Bytes> = LazyLock::new(|| Bytes::new(r"(?i-u)claude-(?:fable|mythos|opus|sonnet|haiku)-[a-z0-9-]+").unwrap()); found = filter_claude_models(&R.find_iter(&b).map(|m| Value::from(String::from_utf8_lossy(m.as_bytes()).into_owned())).collect::<Vec<_>>()); if !found.is_empty() { break } }
        if bin.is_none() { *CACHE.lock().unwrap() = Some(found.clone()); } found
    }
    fn codex_email(&self, dir: Option<&str>) -> String {
        let d = dir.map(PathBuf::from).or_else(|| self.var("CODEX_HOME").map(PathBuf::from)).unwrap_or_else(|| self.home.join(".codex")); let Some(a) = js::read_json(&d.join("auth.json")) else { return String::new() };
        let Some(t) = a["tokens"]["id_token"].as_str().filter(|t| !t.is_empty()) else { return String::new() }; let Some(part) = t.split('.').nth(1) else { return String::new() };
        use base64::Engine as _; let Ok(b) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(part.trim_end_matches('=')) else { return String::new() }; let Ok(c) = serde_json::from_slice::<Value>(&b) else { return String::new() };
        let e = first(&c, &["email"]); if truthy(&e) { return lit(Some(&e)) } let e = &c["https://api.openai.com/profile"]["email"]; if truthy(e) { lit(Some(e)) } else { String::new() }
    }
    fn antigravity_email(&self, dir: Option<&str>) -> String {
        let d = dir.map(PathBuf::from).or_else(|| self.var("ANTIGRAVITY_APP_DATA_DIR").map(PathBuf::from)).unwrap_or_else(|| self.home.join(".gemini").join("antigravity-cli"));
        fs::read_to_string(d.join("cli.log")).ok().and_then(|t| re!(r"authenticated successfully as (\S+@\S+)").captures_iter(&t).last().map(|m| m[1].to_string())).unwrap_or_default()
    }
    pub fn parse_auth(&self, p: &Provider, r: &Ran, o: &Opts) -> Value {
        if p.id == "copilot" {
            let get = |k: &str| o.env.get(k).map(|v| lit(Some(v))).filter(|v| !v.is_empty()).or_else(|| self.var(k).map(String::from)); let key = ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"].into_iter().find(|k| get(k).is_some());
            return match key { Some(k) if get(k).unwrap().starts_with("ghp_") => json!({ "auth": "error", "detail": format!("{k} holds a classic token (ghp_), which Copilot CLI does not accept.") }), Some(k) => json!({ "auth": "signed-in", "detail": format!("Token from {k}") }), None => json!({ "auth": "unknown", "detail": "Sign-in state can only be checked inside the CLI. Sign in with copilot login." }) }
        }
        if p.status.is_none() { return json!({ "auth": "unknown", "detail": "Sign-in state can only be checked inside the CLI." }) }
        let out = trim(&r.out).to_string(); let from_brace = || -> Option<Value> { let i = out.find('{').unwrap_or(out.len().saturating_sub(1)); serde_json::from_str::<Value>(&out[i..]).ok() };
        let nullish = |j: &Value, ks: &[&str]| ks.iter().map(|k| &j[*k]).find(|v| !v.is_null()).cloned();
        if p.id == "claude" && let Some(j) = from_brace() { let ok = nullish(&j, &["loggedIn", "logged_in", "authenticated"]).is_some_and(|v| truthy(&v)); let d = [&j["email"], &j["account"]["email"], &j["authMethod"]].into_iter().find(|x| truthy(x)).map(|x| lit(Some(x))).unwrap_or_default(); return json!({ "auth": if ok { "signed-in" } else { "signed-out" }, "detail": d }) }
        if p.id == "codex" { return if re!(r"(?i)logged in").is_match(&out) && !re!(r"(?i)not logged in").is_match(&out) { let e = self.codex_email(o.account_dir.as_deref()); json!({ "auth": "signed-in", "detail": if e.is_empty() { out.split('\n').next().unwrap_or("").to_string() } else { e } }) } else { json!({ "auth": "signed-out", "detail": "" }) } }
        if p.id == "antigravity" {
            if let Some(log) = &r.log { if let Some(m) = re!(r"authenticated successfully as (\S+@\S+)").captures_iter(log).last() { return json!({ "auth": "signed-in", "detail": &m[1] }) } if re!(r"(?i)You are not logged into Antigravity|not logged in").is_match(log) { return json!({ "auth": "signed-out", "detail": "" }) } }
            if !parse_models(p.id, r).is_empty() { return json!({ "auth": "signed-in", "detail": self.antigravity_email(o.account_dir.as_deref()) }) }
            if re!(r"(?i)not (?:logged|signed) in|login required|sign in|authentication required").is_match(&out) { return json!({ "auth": "signed-out", "detail": "" }) } return json!({ "auth": "unknown", "detail": "Could not verify sign-in with agy models." })
        }
        if p.id == "opencode" && re!(r"(?i)database is not empty and has no session table").is_match(&out) { return json!({ "auth": "error", "detail": "OpenCode database needs repair.", "canRepair": true }) }
        if p.id == "opencode" && !r.ok { return json!({ "auth": "error", "detail": "OpenCode status failed. Check the CLI for details." }) }
        if p.id == "opencode" { let n = re!(r"(?i)(\d+)\s+credentials?").captures(&out).and_then(|m| m[1].parse::<f64>().ok()).map(|x| x as i64 as i32).unwrap_or(0); let n = if n != 0 { n as usize } else { re!(r"(?m)^\s*[\x{25cf}\x{2022}\-*]\s+\S").find_iter(&out).count() }; return if n > 0 { json!({ "auth": "signed-in", "detail": format!("{n} credential{}", if n == 1 { "" } else { "s" }) }) } else { json!({ "auth": "signed-out", "detail": "" }) } }
        if p.id == "qoder" { if let Some(j) = from_brace() { let ok = nullish(&j, &["loggedIn", "logged_in", "authenticated"]).map_or_else(|| truthy(&j["user"]) || truthy(&j["account"]), |v| truthy(&v)); let d = [&j["user"]["email"], &j["email"]].into_iter().find(|x| truthy(x)).map(|x| lit(Some(x))).unwrap_or_default(); return json!({ "auth": if ok { "signed-in" } else { "signed-out" }, "detail": d }) }
            return if re!(r"(?i)not logged|login required|sign in").is_match(&out) || !r.ok { json!({ "auth": "signed-out", "detail": "" }) } else { json!({ "auth": "signed-in", "detail": "" }) } }
        json!({ "auth": if r.ok { "signed-in" } else { "signed-out" }, "detail": "" })
    }
    pub fn check(&self, resolve: Resolve, id: &str, o: &Opts) -> Result<Value> {
        let p = find(id)?; let Ok(spec) = resolve(p.bin) else { return Ok(json!({ "id": id, "name": p.name, "installed": false, "auth": "n/a", "version": "", "path": "", "models": p.known })) };
        let v = run(&spec, &["--version".into()], 8000, &o.env); let version = re!(r"\d+\.\d+(\.\d+)?").find(&v.out).map_or("", |m| m.as_str()).to_string();
        let mut status = None; let own = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        if let Some(st) = p.status { if id == "antigravity" { let tmp = std::env::temp_dir().join(format!("dispatch-agy-check-{}-{}.log", std::process::id(), js::now())); let mut a = vec!["--log-file".into(), tmp.to_string_lossy().into_owned()]; a.extend(own(st)); let mut r = run(&spec, &a, 12000, &o.env); r.log = fs::read_to_string(&tmp).ok(); let _ = fs::remove_file(&tmp); status = Some(r); } else { let mut a = o.args.clone().unwrap_or_default(); a.extend(own(st)); status = Some(run(&spec, &a, 12000, &o.env)); } }
        let none = Ran { ok: true, code: json!(0), out: String::new(), log: None }; let a = self.parse_auth(p, status.as_ref().unwrap_or(&none), o);
        let cache = self.read_cache(); let codex = if id == "codex" { self.codex_cached_models(o.account_dir.as_deref()) } else { vec![] };
        let base = self.cached(&cache, id).unwrap_or_else(|| if !codex.is_empty() { codex.clone() } else { known(p) }); let catalog = if id == "claude" { self.claude_catalog_models(None) } else { vec![] };
        let mut models = if !catalog.is_empty() { catalog } else { with_known(p, &if id == "claude" { self.claude_bundle_models(None).into_iter().chain(base).collect() } else { base }) };
        if a["auth"] == "signed-in" && p.models.is_some() { models = self.refresh_models(resolve, id, if id == "antigravity" { status.as_ref() } else { None }, o)?; }
        let mut out = json!({ "id": id, "name": p.name, "installed": true, "version": version, "path": spec.args.last().cloned().filter(|x| !x.is_empty()).unwrap_or(spec.file.clone()) }); for (k, v) in a.as_object().unwrap() { out[k] = v.clone(); }
        out["models"] = models.into(); out["canLogout"] = (p.logout.is_some() || id == "antigravity").into(); Ok(out)
    }
    pub fn refresh_models(&self, resolve: Resolve, id: &str, recorded: Option<&Ran>, o: &Opts) -> Result<Vec<Value>> {
        let p = find(id)?; let mut models = vec![]; if id == "codex" { models = self.codex_cached_models(o.account_dir.as_deref()); } if id == "claude" { let c = self.claude_catalog_models(None); models = if c.is_empty() { with_known(p, &self.claude_bundle_models(None)) } else { c }; }
        if models.is_empty() && let Some(m) = p.models { models = match recorded { Some(r) => parse_models(id, r), None => match resolve(p.bin) { Ok(s) => { let mut a = o.args.clone().unwrap_or_default(); a.extend(m.iter().map(|x| x.to_string())); parse_models(id, &run(&s, &a, 20000, &o.env)) } Err(_) => vec![] } }; }
        if models.is_empty() { models = known(p); } let mut c = self.read_cache(); let mut e = c.get(id).and_then(Value::as_object).cloned().unwrap_or_default(); e.insert("models".into(), models.clone().into()); e.insert("updated".into(), js::iso(js::now()).into()); c.insert(id.into(), e.into()); self.write_cache(&c); Ok(models)
    }
    pub fn all_models(&self) -> Value {
        let c = self.read_cache(); let mut out = Map::new();
        for p in &ALL { let cached = self.cached(&c, p.id).unwrap_or_else(|| { let x = if p.id == "codex" { self.codex_cached_models(None) } else { vec![] }; if x.is_empty() { known(p) } else { x } }); let catalog = if p.id == "claude" { self.claude_catalog_models(None) } else { vec![] };
            out.insert(p.id.into(), (if !catalog.is_empty() { catalog } else { with_known(p, &if p.id == "claude" { self.claude_bundle_models(None).into_iter().chain(cached).collect() } else { cached }) }).into()); }
        out.into()
    }
}
#[derive(Default)] pub struct Opts { pub env: Map<String, Value>, pub args: Option<Vec<String>>, pub account_dir: Option<String>, pub account: Option<Value> }
impl Opts { pub fn from(v: &Value) -> Self { Self { env: v["env"].as_object().cloned().unwrap_or_default(), args: v["args"].as_array().map(|l| l.iter().map(|x| lit(Some(x))).collect()), account_dir: v["accountDir"].as_str().filter(|x| !x.is_empty()).map(String::from), account: v.get("account").filter(|a| truthy(a)).cloned() } } }
fn first(v: &Value, ks: &[&str]) -> Value { ks.iter().map(|k| &v[*k]).find(|x| truthy(x)).cloned().unwrap_or(Value::Null) }
fn dedupe(l: Vec<Value>) -> Vec<Value> { let mut seen = HashSet::new(); l.into_iter().filter(|x| seen.insert(x.to_string())).collect() }
fn known(p: &Provider) -> Vec<Value> { p.known.iter().map(|x| Value::from(*x)).collect() }
/// Models a CLI reported earlier stay, and the known ones are always added.
pub fn with_known(p: &Provider, models: &[Value]) -> Vec<Value> { dedupe(p.known.iter().filter(|m| **m != "default" || models.is_empty()).map(|x| Value::from(*x)).chain(models.iter().cloned()).collect()) }
/// Current-generation Claude model ids (5.x and newer), newest first; dated, -v1 and older ids go.
pub fn filter_claude_models(ids: &[Value]) -> Vec<Value> {
    const FAM: [&str; 5] = ["fable", "mythos", "opus", "sonnet", "haiku"]; let mut seen = HashSet::new(); let mut l = vec![];
    for raw in ids { let id = trim(&lit(Some(raw))).to_lowercase(); let Some(m) = re!(r"^claude-(fable|mythos|opus|sonnet|haiku)-(\d+)-(\d+)$").captures(&id) else { continue }; let (ma, mi): (f64, f64) = (m[2].parse().unwrap_or(0.), m[3].parse().unwrap_or(0.)); if ma < 5. || !seen.insert(id.clone()) { continue } let f = FAM.iter().position(|x| *x == &m[1]).unwrap_or(0); l.push((id, f, ma, mi)); }
    l.sort_by(|a, b| b.2.total_cmp(&a.2).then(b.3.total_cmp(&a.3)).then(a.1.cmp(&b.1))); l.into_iter().map(|x| x.0.into()).collect()
}
pub fn parse_models(id: &str, r: &Ran) -> Vec<Value> {
    if !r.ok { return vec![] } let out = trim(&strip(&r.out)).to_string();
    if let Ok(j) = serde_json::from_str::<Value>(&out) && !j.is_null() { let e = if j.is_array() { j.clone() } else { [&j["models"], &j["data"]].into_iter().find(|x| truthy(x)).cloned().unwrap_or(Value::Null) }; if let Some(l) = e.as_array() { return dedupe(l.iter().map(|m| if m.is_string() { m.clone() } else { first(m, &["id", "slug", "name"]) }).filter(truthy).collect()) } }
    let pick = |l: &str| -> Option<String> { let r = match id { "antigravity" => re!(r"^([A-Za-z0-9_./:-]+)(?:\t| {2,})\S"), "opencode" => re!(r"^([A-Za-z0-9_.-]+/[A-Za-z0-9_./:-]+)$"), "qoder" => re!(r"^(?:[*\x{2022}\x{25cf}]\s*)?([A-Za-z0-9_./:-]+)(?:\s{2,}.*|\s*\(.*\))?$"), _ => return None }; r.captures(l).map(|m| m[1].to_string()) };
    dedupe(re!(r"\r?\n").split(&out).map(|l| trim(l).to_string()).filter_map(|l| pick(&l)).filter(|m| !m.is_empty() && js::len(m) < 80 && !re!(r"(?i)^(name|model|models|default:|warning)$").is_match(m)).map(Value::from).collect())
}
pub fn cmp_ver(a: &str, b: &str) -> f64 { let n = |s: &str| -> Vec<f64> { s.split('.').map(|x| super::vault_tools::number(&x.into())).collect() }; let (x, y) = (n(a), n(b)); for i in 0..3 { let (p, q) = (x.get(i).copied().filter(|v| *v != 0. && !v.is_nan()).unwrap_or(0.), y.get(i).copied().filter(|v| *v != 0. && !v.is_nan()).unwrap_or(0.)); if p != q { return p - q } } 0. }
/// The latest version npm publishes, or "" when unknown.
pub fn latest_version(pkg: &str) -> String { super::net::get(&format!("https://registry.npmjs.org/{}/latest", pkg.replacen('/', "%2f", 1)), &[], Duration::from_secs(8)).ok().filter(|a| a.ok()).and_then(|a| a.json().ok()).map(|j| j["version"].as_str().unwrap_or("").to_string()).unwrap_or_default() }
pub fn update_info(id: &str, installed: &str) -> Result<Value> {
    let p = find(id)?; if installed.is_empty() { return Ok(json!({ "update": "n/a" })) } let Some(pkg) = p.pkg else { return Ok(json!({ "update": if p.update.is_some() { "manual" } else { "n/a" } })) };
    let latest = latest_version(pkg); if latest.is_empty() { return Ok(json!({ "update": "unknown" })) } Ok(json!({ "latest": latest, "update": if cmp_ver(&latest, installed) > 0. { "available" } else { "current" } }))
}
/// npm 11+ runs a package's install script only when allowed; the variable keeps older npm working.
fn allow_scripts(pkg: &str) -> Map<String, Value> { let mut l: Vec<String> = env("npm_config_allow_scripts").split(',').map(|s| trim(s).to_string()).filter(|s| !s.is_empty()).collect(); if !l.iter().any(|x| x == pkg) { l.push(pkg.into()); } let mut m = Map::new(); m.insert("npm_config_allow_scripts".into(), l.join(",").into()); m }
#[cfg(windows)]
fn shell(cmd: &str, env: Option<Map<String, Value>>) -> Spec { Spec { file: "powershell.exe".into(), args: ["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", cmd].iter().map(|x| x.to_string()).collect(), env } }
/// The mac: the user's login shell runs it, so npm, Homebrew and the rest are on the PATH.
#[cfg(not(windows))]
fn shell(cmd: &str, env: Option<Map<String, Value>>) -> Spec { Spec { file: "/bin/zsh".into(), args: vec!["-lc".into(), for_mac(cmd)], env } }
/// An install, update or uninstall line of the table above, for the mac: the vendors' own install.sh instead of their
/// install.ps1, folders where the mac keeps them. npm lines are the same everywhere.
#[cfg(not(windows))]
fn for_mac(cmd: &str) -> String {
    if let Some(c) = re!(r"^irm (https://\S+)\.ps1 \| iex$").captures(cmd) { return format!("curl -fsSL {}.sh | bash", &c[1]) }
    if cmd.contains("$env:LOCALAPPDATA\\agy") { return r#"rm -rf "$HOME/.agy" "$HOME/.local/bin/agy" && echo "Antigravity removed.""#.into() }
    cmd.into()
}
/// A spawn spec for an interactive action run in an in-app terminal.
pub fn action_spec(resolve: Resolve, id: &str, kind: &str, o: &Opts) -> Result<Spec> {
    let p = find(id)?;
    #[cfg(not(windows))]
    if kind == "repair" && id == "opencode" { return Ok(shell(r#"base="${XDG_DATA_HOME:-$HOME/.local/share}"; t="$base/opencode"; if [ -e "$t" ]; then b="$t.backup-$(date +%Y%m%d-%H%M%S)-$RANDOM$RANDOM"; mv "$t" "$b" && echo "Backed up OpenCode data to $b"; else echo "OpenCode data directory not found"; fi"#, None)) }
    #[cfg(not(windows))]
    if kind == "logout" && id == "antigravity" { return Ok(shell(r#"if security delete-generic-password -s "gemini:antigravity" >/dev/null 2>&1; then echo "Signed out of Antigravity."; else echo "No saved Antigravity sign-in found."; fi"#, None)) }
    if kind == "repair" && id == "opencode" { return Ok(shell(r#"$base = if ($env:XDG_DATA_HOME) { $env:XDG_DATA_HOME } else { Join-Path $env:USERPROFILE ".local\share" }; $target = Join-Path $base "opencode"; if (Test-Path -LiteralPath $target) { $backup = "$target.backup-$(Get-Date -Format yyyyMMdd-HHmmss)-$([guid]::NewGuid().ToString("N"))"; Move-Item -LiteralPath $target -Destination $backup -ErrorAction Stop; Write-Host "Backed up OpenCode data to $backup" } else { Write-Host "OpenCode data directory not found" }"#, None)) }
    if kind == "logout" && id == "antigravity" { return Ok(shell(r#"cmdkey /delete:gemini:antigravity; if ($LASTEXITCODE -eq 0) { Write-Host "Signed out of Antigravity." } else { Write-Host "No saved Antigravity sign-in found." }"#, None)) }
    let npm = |c: &str| p.pkg.filter(|_| re!(r"^npm\s+install\b").is_match(c)).map(allow_scripts);
    if kind == "switch" {
        let bin = resolve(p.bin)?;
        let q = |s: &str| if cfg!(windows) { format!("'{}'", s.replace('\'', "''")) } else { format!("'{}'", s.replace('\'', "'\\''")) };
        let call = |a: &[&str]| format!("{}{} {}", if cfg!(windows) { "& " } else { "" }, q(&bin.file), bin.args.iter().map(String::as_str).chain(a.iter().copied()).map(q).collect::<Vec<_>>().join(" "));
        let out = if id == "antigravity" { if cfg!(windows) { "cmdkey /delete:gemini:antigravity | Out-Null".to_string() } else { "security delete-generic-password -s gemini:antigravity >/dev/null 2>&1".to_string() } } else { p.logout.map(call).unwrap_or_default() }; let login = if id == "antigravity" { call(&["login"]) } else { call(p.login) };
        return Ok(shell(&[out, login].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("; "), None))
    }
    if kind == "install" { return Ok(shell(p.install, npm(p.install))) } if kind == "uninstall" { return Ok(shell(p.uninstall, None)) }
    if kind == "update" { let c = p.update.unwrap_or(p.install); return Ok(shell(c, npm(c))) }
    let base = resolve(p.bin)?; let a: &[&str] = match kind { "login" => p.login, "logout" => p.logout.unwrap_or(&[]), _ => &[] };
    let acc = if let Some(a) = &o.args { a.clone() } else { o.account.as_ref().map(|x| accounts::args_for(id, x)).unwrap_or_default() };
    Ok(Spec { file: base.file, args: base.args.into_iter().chain(acc).chain(a.iter().map(|x| x.to_string())).collect(), env: None })
}
