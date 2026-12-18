//! Hooks that let Claude Code and Codex sessions opened outside Dispatch use the vault (off until the user installs them). Adapted from
//! avenoxai/avenoxbeyin (MIT): hook entries added to the client's own settings, a backup first, other hooks kept, a clean uninstall; no
//! code taken. The hook command is Dispatch's own CLI (`dispatch beyin hook session-start|stop|session-end`). Files: Claude Code
//! ~/.claude/settings.json (or $CLAUDE_CONFIG_DIR), Codex ~/.codex/hooks.json (or $CODEX_HOME). A file that does not parse is never
//! touched; Codex's config.toml is only read, to say whether its hooks switch is on.
use super::{js, vault::atomic_write};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, fs, path::{Path, PathBuf}, sync::LazyLock};

pub fn events(client: &str) -> &'static [(&'static str, &'static str, u32)] { if client == "codex" { &[("SessionStart", "session-start", 15), ("Stop", "stop", 10)] } else { &[("SessionStart", "session-start", 15), ("Stop", "stop", 10), ("SessionEnd", "session-end", 10)] } }
/// Ours, whatever path the CLI had when it was written.
static OURS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(^|[\s"'/\\])dispatch(\.exe)?["']?\s+beyin\s+hook\s+(session-start|stop|session-end)\b"#).unwrap());
fn ours(h: &Value) -> bool { h["command"].as_str().is_some_and(|c| OURS.is_match(c)) }
pub struct Paths { pub claude: PathBuf, pub codex: PathBuf, pub codex_config: PathBuf }
pub fn paths(home: &Path, env: &dyn Fn(&str) -> Option<String>) -> Paths {
    let claude = env("CLAUDE_CONFIG_DIR").filter(|x| !x.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".claude")); let codex = env("CODEX_HOME").filter(|x| !x.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".codex"));
    Paths { claude: claude.join("settings.json"), codex_config: codex.join("config.toml"), codex: codex.join("hooks.json") }
}
/// The CLI by its full path with forward slashes, which cmd, PowerShell and sh all take, quoted.
pub fn command(bin: &str, event: &str, client: &str) -> Result<String> { let b = bin.replace('\\', "/"); if b.contains(['"', '\r', '\n']) { bail!("The Dispatch CLI path cannot be used in a hook command.") } Ok(format!("\"{b}\" beyin hook {event} --client {client}")) }
pub struct Config { pub text: Option<String>, pub data: Map<String, Value> }
pub fn read_config(f: &Path) -> Result<Config> {
    let text = match fs::read(f) { Ok(b) => Some(String::from_utf8_lossy(&b).into_owned()), Err(e) if e.kind() == std::io::ErrorKind::NotFound => None, Err(e) => return Err(e.into()) }; let Some(t) = text.clone().filter(|t| !js::trim(t).is_empty()) else { return Ok(Config { text, data: Map::new() }) };
    let shown = f.display(); let v: Value = serde_json::from_str(t.trim_start_matches('\u{feff}')).map_err(|_| anyhow!("{shown} is not valid JSON; it was left as it is. Fix it, then try again."))?; let Value::Object(data) = v else { bail!("{shown} does not hold a JSON object; it was left as it is.") };
    if data.get("hooks").is_some_and(|h| !h.is_null() && !h.is_object()) { bail!("\"hooks\" in {shown} is not an object; it was left as it is.") } Ok(Config { text, data })
}
/// What the file had before the install: kept even when it ends up empty.
pub struct Keep { pub hooks: bool, pub events: Vec<String> }
/// The settings without any entry of ours. A group or event goes only when taking ours out emptied it.
pub fn without(data: &Map<String, Value>, keep: Option<&Keep>) -> Map<String, Value> {
    let mut out = data.clone(); let Some(Value::Object(h)) = data.get("hooks") else { return out }; let mut hooks = Map::new();
    for (event, groups) in h {
        let Some(gs) = groups.as_array() else { hooks.insert(event.clone(), groups.clone()); continue }; if !gs.iter().any(|g| g["hooks"].as_array().is_some_and(|l| l.iter().any(ours))) { hooks.insert(event.clone(), groups.clone()); continue }
        let mut kept = vec![]; for g in gs { let Some(inner) = g["hooks"].as_array().filter(|_| g.is_object()) else { kept.push(g.clone()); continue }; let left: Vec<Value> = inner.iter().filter(|x| !ours(x)).cloned().collect(); if left.len() == inner.len() { kept.push(g.clone()) } else if !left.is_empty() { let mut g = g.clone(); g["hooks"] = left.into(); kept.push(g); } }
        if !kept.is_empty() || keep.is_some_and(|k| k.events.contains(event)) { hooks.insert(event.clone(), kept.into()); }
    }
    if !hooks.is_empty() || h.is_empty() || keep.is_some_and(|k| k.hooks) { out.insert("hooks".into(), hooks.into()); } else { out.shift_remove("hooks"); } out
}
pub fn with_ours(data: &Map<String, Value>, client: &str, bin: &str) -> Result<Map<String, Value>> {
    let mut out = without(data, None); let mut hooks = out.get("hooks").and_then(|h| h.as_object().cloned()).unwrap_or_default();
    for (event, name, timeout) in events(client) { let mut l = hooks.get(*event).and_then(|x| x.as_array().cloned()).unwrap_or_default(); l.push(json!({ "hooks": [{ "type": "command", "command": command(bin, name, client)?, "timeout": timeout }] })); hooks.insert((*event).into(), l.into()); }
    out.insert("hooks".into(), hooks.into()); Ok(out)
}
pub fn installed_events(data: &Map<String, Value>) -> Vec<String> { data.get("hooks").and_then(Value::as_object).into_iter().flatten().filter(|(_, gs)| gs.as_array().is_some_and(|l| l.iter().any(|g| g["hooks"].as_array().is_some_and(|x| x.iter().any(ours))))).map(|(e, _)| e.clone()).collect() }
/// Codex runs hooks only with "hooks = true" (or the older "codex_hooks = true") under [features].
pub fn codex_feature(f: &Path) -> bool {
    let Some(t) = js::read_text(f) else { return false }; let mut table = String::new(); static T: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\[\s*([^\]]+?)\s*\]\s*(#.*)?$").unwrap()); static IN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(codex_)?hooks\s*=\s*true\b").unwrap()); static TOP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*features\.(codex_)?hooks\s*=\s*true\b").unwrap());
    for line in super::vault::lines(&t) { if let Some(m) = T.captures(line) { table = m[1].replace(['"', '\''], ""); continue } if table == "features" && IN.is_match(line) { return true } if table.is_empty() && TOP.is_match(line) { return true } } false
}
fn render(data: &Map<String, Value>, like: Option<&str>) -> String { let eol = if like.is_some_and(|l| l.contains("\r\n")) { "\r\n" } else { "\n" }; format!("{}{eol}", serde_json::to_string_pretty(data).unwrap_or_default().replace('\n', eol)) }
fn keep_of(before: Option<&str>) -> Option<Keep> { let v: Value = serde_json::from_str(before?.trim_start_matches('\u{feff}')).ok()?; let o = v.as_object()?; Some(Keep { hooks: o.get("hooks").is_some_and(js::truthy), events: o.get("hooks").and_then(Value::as_object).map(|h| h.keys().cloned().collect()).unwrap_or_default() }) }

/// Installs and takes out the hooks; a record of what each install found lets an uninstall give back exactly the file that was there.
pub struct Hooks { pub home: PathBuf, pub env: HashMap<String, String>, pub bin: String, pub state_dir: PathBuf, pub now: Box<dyn Fn() -> i64 + Send + Sync> }
fn stamp(ms: i64) -> String { jiff::Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system()).strftime("%Y%m%d-%H%M%S").to_string() }
fn read_raw(f: &Path) -> Result<Option<String>> { match fs::read(f) { Ok(b) => Ok(Some(String::from_utf8_lossy(&b).into_owned())), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None), Err(e) => Err(e.into()) } }
fn target_of(f: &Path) -> PathBuf { js::real(&f.to_string_lossy()).map(PathBuf::from).unwrap_or_else(|| f.into()) }
impl Hooks {
    pub fn files(&self) -> Paths { let env = self.env.clone(); paths(&self.home, &move |k| env.get(k).cloned()) }
    fn state_file(&self) -> PathBuf { self.state_dir.join("vault-hooks-state.json") }
    fn read_state(&self) -> Map<String, Value> { js::read_json(&self.state_file()).and_then(|v| v.as_object().cloned()).unwrap_or_default() }
    fn save_state(&self, s: &Map<String, Value>) -> Result<()> { atomic_write(&self.state_file(), &serde_json::to_string_pretty(s)?) }
    fn file_of(&self, c: &str) -> PathBuf { let f = self.files(); if c == "codex" { f.codex } else { f.claude } }
    pub fn status(&self) -> Value {
        let f = self.files(); let mut out = Map::new();
        for c in ["claude", "codex"] { let file = self.file_of(c); let (ev, err) = match read_config(&file) { Ok(x) => (installed_events(&x.data), None), Err(e) => (vec![], Some(e.to_string())) }; let mut o = json!({ "file": file, "installed": !ev.is_empty(), "events": ev }); if let Some(e) = err { o["error"] = e.into(); } out.insert(c.into(), o); }
        out["codex"]["hooksFeature"] = codex_feature(&f.codex_config).into(); out["codex"]["config"] = json!(f.codex_config); out.into()
    }
    fn backup_of(&self, target: &Path, t: &str) -> Result<PathBuf> { let base = format!("{}.dispatch-yedek-{}", target.display(), stamp((self.now)())); let mut b = PathBuf::from(&base); let mut n = 2; while b.exists() { b = PathBuf::from(format!("{base}-{n}")); n += 1; } fs::write(&b, t)?; Ok(b) }
    /// Every file is read and checked before any is written. No clients means both; one name or a list.
    fn load(&self, clients: &Value) -> Result<Vec<(String, PathBuf, Config)>> { let all: Vec<String> = if !js::truthy(clients) { vec!["claude".into(), "codex".into()] } else if let Some(l) = clients.as_array() { l.iter().map(|x| js::lit(Some(x))).collect() } else { vec![js::lit(Some(clients))] }; let list: Vec<&String> = all.iter().filter(|c| *c == "claude" || *c == "codex").collect(); if list.is_empty() { bail!("Choose claude, codex or both.") } list.into_iter().map(|c| { let f = self.file_of(c); Ok((c.clone(), f.clone(), read_config(&f)?)) }).collect() }
    /// A record left pending by a run that stopped halfway is settled by looking at its file.
    fn settle(&self, mut st: Map<String, Value>) -> Result<Map<String, Value>> {
        let mut changed = false;
        for c in st.keys().cloned().collect::<Vec<_>>() { let rec = st[&c].clone(); if !js::truthy(&rec["pending"]) { continue } let Ok(cur) = read_raw(&target_of(Path::new(&js::text(&rec["file"])))) else { continue };
            if cur.as_deref() != rec["after"].as_str() && (if js::truthy(&rec["existed"]) { cur.as_deref() == rec["before"].as_str() } else { cur.is_none() }) { st.shift_remove(&c); } else if let Some(o) = st[&c].as_object_mut() { o.shift_remove("pending"); } changed = true; }
        if changed { self.save_state(&st)?; } Ok(st)
    }
    pub fn install(&self, clients: &Value) -> Result<Value> {
        let b = &self.bin; if b.is_empty() || !js::is_absolute(b) || !Path::new(b).exists() { bail!("The Dispatch command line tool (dispatch) was not found next to the app, so the hooks would not run.") }
        let mut st = self.settle(self.read_state())?; let mut done = Map::new(); let mut written: Vec<(String, PathBuf, Option<String>, String, Option<Value>)> = vec![];
        let r: Result<()> = (|| {
            for (c, file, cfg) in self.load(clients)? {
                let next = render(&with_ours(&cfg.data, &c, b)?, cfg.text.as_deref()); if cfg.text.as_deref() == Some(&next) { done.insert(c, json!({ "file": file, "changed": false })); continue } let rec = st.get(&c).cloned();
                let base = match &rec { Some(r) if r["file"] == json!(file) && cfg.text.as_deref() == r["after"].as_str() => json!({ "existed": r["existed"], "before": r["before"] }), _ if !installed_events(&cfg.data).is_empty() => json!({ "existed": true, "before": render(&without(&cfg.data, None), cfg.text.as_deref()) }), _ => json!({ "existed": cfg.text.is_some(), "before": cfg.text }) };
                let target = target_of(&file); st.insert(c.clone(), json!({ "file": file, "existed": base["existed"], "before": base["before"], "after": next, "pending": true })); self.save_state(&st)?; written.push((c.clone(), target.clone(), cfg.text.clone(), next.clone(), rec));
                let backup = match &cfg.text { Some(t) => Some(self.backup_of(&target, t)?), None => None }; atomic_write(&target, &next)?; if let Some(o) = st[&c].as_object_mut() { o.shift_remove("pending"); } self.save_state(&st)?; done.insert(c, json!({ "file": file, "changed": true, "backup": backup }));
            } Ok(())
        })();
        if let Err(e) = r {
            // A half install is undone without overwriting the user: our exact bytes go back, a file changed since loses only our entries.
            for (c, target, was, next, prev) in written.into_iter().rev() {
                let ok: Result<()> = (|| { let cur = read_raw(&target)?; let restore = |st: &mut Map<String, Value>| match &prev { Some(p) => { st.insert(c.clone(), p.clone()); } None => { st.shift_remove(&c); } };
                    if cur.as_deref() == Some(&next) { match &was { None => fs::remove_file(&target)?, Some(t) => atomic_write(&target, t)? } restore(&mut st); } else if cur == was { restore(&mut st); }
                    else if let Some(cur) = cur { let data: Value = serde_json::from_str(cur.trim_start_matches('\u{feff}'))?; if let Some(d) = data.as_object().filter(|d| !installed_events(d).is_empty()) { self.backup_of(&target, &cur)?; atomic_write(&target, &render(&without(d, keep_of(was.as_deref()).as_ref()), Some(&cur)))?; } st.shift_remove(&c); } else { st.shift_remove(&c); } Ok(()) })();
                if ok.is_err() && let Some(o) = st.get_mut(&c).and_then(Value::as_object_mut) { o.shift_remove("pending"); }
            }
            let _ = self.save_state(&st); bail!("Nothing was installed (every changed file was put back): {e}")
        }
        done.insert("status".into(), self.status()); Ok(done.into())
    }
    /// Untouched since the install: the old bytes come back, or the file goes. Edited since: only our entries go, after a copy.
    pub fn uninstall(&self, clients: &Value) -> Result<Value> {
        let mut st = self.settle(self.read_state())?; let mut done = Map::new();
        for (c, file, cfg) in self.load(clients)? {
            let rec = st.get(&c).filter(|r| r["file"] == json!(file)).cloned(); let target = target_of(&file);
            if let (Some(r), Some(t)) = (&rec, &cfg.text) && r["after"].as_str() == Some(t) { if js::truthy(&r["existed"]) { atomic_write(&target, &js::text(&r["before"]))?; } else { fs::remove_file(&target)?; } done.insert(c.clone(), json!({ "file": file, "changed": true, "backup": null, "restored": if js::truthy(&r["existed"]) { "previous file" } else { "no file" } })); }
            else if let Some(t) = cfg.text.as_ref().filter(|_| !installed_events(&cfg.data).is_empty()) { let keep = rec.as_ref().and_then(|r| keep_of(r["before"].as_str())); let backup = self.backup_of(&target, t)?; atomic_write(&target, &render(&without(&cfg.data, keep.as_ref()), Some(t)))?; done.insert(c.clone(), json!({ "file": file, "changed": true, "backup": backup, "restored": "our entries removed" })); }
            else { done.insert(c.clone(), json!({ "file": file, "changed": false })); }
            if st.contains_key(&c) { st.shift_remove(&c); self.save_state(&st)?; }
        }
        done.insert("status".into(), self.status()); Ok(done.into())
    }
}
