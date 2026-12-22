//! More than one account for Claude Code, Codex and Qoder: each one is a settings folder of its own, kept in ~/.dispatch/accounts.json.
//! The other programs keep one login per computer and switch by signing out and in.
use super::js::{self, put, read_json, read_text, text, trim, truthy};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};
use std::{fs, path::{Path, PathBuf}, time::{Duration, SystemTime}};

pub const PROVIDERS: [&str; 3] = ["claude", "codex", "qoder"];
const MOST: usize = 10;

fn env(k: &str) -> Option<PathBuf> { std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from) }
/// Where a program keeps its login when nobody says otherwise.
pub fn default_dir(provider: &str, home: &Path) -> PathBuf {
    match provider {
        "claude" => env("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude")),
        "codex" => env("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
        "qoder" => home.join(".qoder"),
        _ => PathBuf::new(),
    }
}
fn own_dir(a: &Value) -> Option<String> { (!truthy(&a["isDefault"]) && a["id"] != "default" && truthy(&a["dir"])).then(|| text(&a["dir"])) }
/// The environment that points a program at an account.
pub fn env_for(provider: &str, a: &Value) -> Vec<(&'static str, String)> {
    let key = match provider { "claude" => "CLAUDE_CONFIG_DIR", "codex" => "CODEX_HOME", _ => return vec![] };
    own_dir(a).map(|d| (key, d)).into_iter().collect()
}
/// The flags that do the same for a program without such a variable.
pub fn args_for(provider: &str, a: &Value) -> Vec<String> { if provider == "qoder" { own_dir(a).map(|d| vec!["--config-dir".into(), d]).unwrap_or_default() } else { vec![] } }

/// A folder shared with the first account; where Windows refuses the link, a copy.
fn share(src: &Path, dst: &Path) {
    if !src.is_dir() || dst.exists() { return }
    if let Some(p) = dst.parent() { let _ = fs::create_dir_all(p); }
    if super::js::link_dir(src, dst).is_err() { let _ = fs::remove_dir(dst); let _ = copy_dir(src, dst); }
}
fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)?.flatten() { let to = dst.join(e.file_name()); if e.path().is_dir() { copy_dir(&e.path(), &to)?; } else { fs::copy(e.path(), to)?; } }
    Ok(())
}
fn copy_file(src: &Path, dst: &Path) { if src.is_file() && !dst.exists() { if let Some(p) = dst.parent() { let _ = fs::create_dir_all(p); } let _ = fs::copy(src, dst); } }
/// A new account starts with the settings and skills of the first one, never with its login or its conversations.
pub fn seed(provider: &str, src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    if src.as_os_str().is_empty() || js::full(&src.to_string_lossy()) == js::full(&dst.to_string_lossy()) { return Ok(()) }
    let (files, dirs): (&[&str], &[&str]) = match provider {
        "claude" => (&["settings.json", "settings.local.json", "CLAUDE.md"], &["skills", "agents", "commands"]),
        "codex" => (&["config.toml", "instructions.md", "AGENTS.md"], &["skills"]),
        "qoder" => (&["settings.json"], &["skills", "plugins"]),
        "antigravity" => (&["settings.json"], &["skills"]),
        _ => (&[], &[]),
    };
    for f in files { copy_file(&src.join(f), &dst.join(f)); }
    for d in dirs { share(&src.join(d), &dst.join(d)); }
    Ok(())
}

/// Whether a folder holds a login; None when its files do not tell.
pub fn has_login(provider: &str, dir: &str) -> Option<bool> {
    if dir.is_empty() { return Some(false) }
    let read = |f: &str| read_json(&Path::new(dir).join(f)).unwrap_or_default();
    match provider {
        "claude" => Some(truthy(&super::usage::claude_credentials(dir, false).unwrap_or_default()["claudeAiOauth"]["accessToken"])),
        "codex" => { let a = read("auth.json"); Some(truthy(&a["tokens"]["access_token"]) || truthy(&a["tokens"]["id_token"]) || truthy(&a["OPENAI_API_KEY"])) }
        _ => None,
    }
}
/// E-mail and plan from the program's own files; costs nothing.
pub fn meta(provider: &str, dir: &str) -> (String, String) {
    let none = Default::default(); if dir.is_empty() { return none }
    let read = |f: &str| read_json(&Path::new(dir).join(f)).unwrap_or_default();
    match provider {
        "claude" => (text(&read(".claude.json")["oauthAccount"]["emailAddress"]), text(&super::usage::claude_credentials(dir, false).unwrap_or_default()["claudeAiOauth"]["subscriptionType"])),
        "codex" => {
            use base64::Engine as _;
            let a = read("auth.json"); let Some(part) = a["tokens"]["id_token"].as_str().and_then(|t| t.split('.').nth(1)) else { return none };
            let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(part.trim_end_matches('=').replace('+', "-").replace('/', "_"));
            let Some(c) = bytes.ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { return none };
            (text(js::or(&c["email"], &c["https://api.openai.com/profile"]["email"])), text(&c["https://api.openai.com/auth"]["chatgpt_plan_type"]))
        }
        "antigravity" => {
            static WHO: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"authenticated successfully as (\S+@\S+)").unwrap());
            let t = read_text(&Path::new(dir).join("cli.log")).unwrap_or_default(); (WHO.captures_iter(&t).last().map(|m| m[1].to_string()).unwrap_or_default(), String::new())
        }
        _ => none,
    }
}

fn rollout(dir: &Path, session: &str, depth: u8) -> Option<PathBuf> {
    for e in fs::read_dir(dir).ok()?.flatten() {
        let n = e.file_name().to_string_lossy().into_owned(); let Ok(t) = e.file_type() else { continue };
        if t.is_file() && n.ends_with(".jsonl") && n.contains(session) { return Some(e.path()) }
        if t.is_dir() && depth < 4 && let Some(p) = rollout(&e.path(), session, depth + 1) { return Some(p) }
    }
    None
}
fn changed(f: &Path) -> SystemTime { fs::metadata(f).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH) }
/// The programs keep each conversation under their settings folder. Before an agent starts on another account its conversation is
/// copied there from whichever account has it. True when the target holds it afterwards.
pub fn carry_session(provider: &str, session: &str, cwd: &str, target: &str, sources: &[String]) -> bool {
    if session.is_empty() || target.is_empty() { return false }
    let others = || sources.iter().filter(|d| !d.is_empty() && js::full(d) != js::full(target)).map(Path::new);
    match provider {
        "claude" => {
            let name: String = js::full(cwd).chars().map(|c| if c.is_ascii_alphanumeric() { c.to_string() } else { "-".repeat(c.len_utf16()) }).collect();
            let rel = Path::new("projects").join(name); let file = format!("{session}.jsonl"); let to = Path::new(target).join(&rel).join(&file);
            // The newest copy wins: the account the agent ran on last has the latest turns.
            let mut found: Vec<PathBuf> = others().map(|d| d.join(&rel).join(&file)).filter(|f| f.exists()).collect(); found.sort_by_key(|f| std::cmp::Reverse(changed(f)));
            if let Some(from) = found.first() && (!to.exists() || changed(from) > changed(&to) + Duration::from_secs(1)) {
                if fs::create_dir_all(to.parent().unwrap_or(&to)).is_err() || fs::copy(from, &to).is_err() { return false }
                // What its helpers wrote lies in a folder named after the conversation.
                let side = from.with_extension(""); if side.exists() { let _ = copy_dir(&side, &to.with_extension("")); }
            }
            to.exists()
        }
        "codex" => {
            if rollout(&Path::new(target).join("sessions"), session, 0).is_some() { return true }
            for d in others() { if let Some(hit) = rollout(&d.join("sessions"), session, 0) { let to = Path::new(target).join(hit.strip_prefix(d).unwrap_or(&hit)); return fs::create_dir_all(to.parent().unwrap_or(&to)).is_ok() && fs::copy(&hit, &to).is_ok() } }
            false
        }
        _ => false,
    }
}

pub struct Accounts { global: PathBuf, home: PathBuf }
fn known(provider: &str) -> Result<()> { if PROVIDERS.contains(&provider) { Ok(()) } else { bail!("Provider {provider} does not support multiple accounts.") } }
fn label(v: &Value) -> String { js::cut(trim(&text(v)), 40) }
impl Accounts {
    /// global: ~/.dispatch
    pub fn new(global: &Path, home: &Path) -> Self { Self { global: global.into(), home: home.into() } }
    fn write(&self, all: &[Value]) -> Result<()> { js::write_json(&self.global.join("accounts.json"), &json!(all)) }
    /// Every provider has a Default; exactly one account of each is active.
    fn all(&self) -> Vec<Value> {
        let raw = match read_json(&self.global.join("accounts.json")) { Some(Value::Array(a)) => a, _ => vec![] }; let mut out = vec![];
        for p in PROVIDERS {
            let dir = json!(default_dir(p, &self.home)); let mine: Vec<&Value> = raw.iter().filter(|a| a["provider"] == p && a["id"].as_str().is_some_and(|i| !i.is_empty())).collect();
            let first = match mine.iter().find(|a| a["id"] == "default") {
                None => json!({ "provider": p, "id": "default", "label": "Default", "dir": dir, "active": false, "isDefault": true }),
                Some(d) => { let mut d = (*d).clone(); let l = js::lit(Some(js::or(&d["label"], &"Default".into()))); d["provider"] = p.into(); d["id"] = "default".into(); d["label"] = l.into(); d["dir"] = dir; d["isDefault"] = true.into(); d }
            };
            let mut group = vec![first];
            for a in mine.iter().filter(|a| a["id"] != "default" && a["dir"].as_str().is_some_and(|d| !d.is_empty())).take(MOST - 1) {
                let word = |k: &str| a[k].as_str().unwrap_or("");
                // One that never finished its login cannot be the active one.
                let active = truthy(&a["active"]) && has_login(p, word("dir")) != Some(false);
                group.push(json!({ "provider": p, "id": a["id"], "label": js::cut(&js::lit(Some(js::or(&a["label"], &"Account".into()))), 40), "dir": a["dir"], "active": active, "email": word("email"), "plan": word("plan") }));
            }
            if !group.iter().any(|a| truthy(&a["active"])) { group[0]["active"] = true.into(); }
            let mut seen = false; for a in &mut group { if truthy(&a["active"]) && !seen { seen = true; } else { a["active"] = false.into(); } }
            out.extend(group);
        }
        out
    }
    fn enrich(a: &Value) -> Value {
        let (email, plan) = meta(a["provider"].as_str().unwrap_or(""), a["dir"].as_str().unwrap_or("")); let mut o: Map<String, Value> = a.as_object().cloned().unwrap_or_default();
        for (k, v) in [("email", email), ("plan", plan)] { let v = if v.is_empty() { if truthy(&a[k]) { a[k].clone() } else { "".into() } } else { v.into() }; put(&mut o, k, Some(v)); }
        put(&mut o, "signedIn", Some(Self::usable(a).into())); o.into()
    }
    pub fn list(&self, provider: Option<&str>) -> Vec<Value> { self.all().iter().filter(|a| provider.is_none_or(|p| p.is_empty() || a["provider"] == p)).map(Self::enrich).collect() }
    pub fn active(&self, provider: &str) -> Option<Value> { if known(provider).is_err() { return None } self.list(Some(provider)).into_iter().find(|a| truthy(&a["active"])) }
    pub fn get(&self, provider: &str, id: &str) -> Option<Value> { if known(provider).is_err() { return None } self.list(Some(provider)).into_iter().find(|a| a["id"] == id) }
    /// The first account signs in by itself; one that was added needs a finished login.
    fn usable(a: &Value) -> bool { a["id"] == "default" || has_login(a["provider"].as_str().unwrap_or(""), a["dir"].as_str().unwrap_or("")) != Some(false) }
    /// The accounts an agent can start on; empty when there is nothing to choose.
    pub fn choices(&self, provider: &str) -> Vec<Value> { let l: Vec<Value> = self.list(Some(provider)).into_iter().filter(|a| truthy(&a["signedIn"])).collect(); if known(provider).is_ok() && l.len() > 1 { l } else { vec![] } }
    /// The account someone names: its id, its name or its e-mail.
    pub fn find(&self, provider: &str, word: &str) -> Result<Value> {
        known(provider)?; let all = self.list(Some(provider)); let w = trim(word).to_lowercase();
        let hits = |k: &str| all.iter().filter(|a| a[k].as_str().is_some_and(|v| v.to_lowercase() == w)).collect::<Vec<_>>();
        let hit = ["id", "label", "email"].iter().map(|k| hits(k)).find(|h| !h.is_empty()).unwrap_or_default();
        let ids = || all.iter().map(|a| format!("{} ({})", text(&a["label"]), text(&a["id"]))).collect::<Vec<_>>().join(", ");
        match hit.as_slice() {
            [a] if !truthy(&a["signedIn"]) => bail!("{} is not signed in yet. Finish its login first.", text(&a["label"])),
            [a] => Ok((*a).clone()),
            [] => bail!("No {provider} account is called \"{}\". Accounts: {}", trim(word), ids()),
            _ => bail!("More than one {provider} account is called \"{}\"; use the id. Accounts: {}", trim(word), ids()),
        }
    }
    fn at(all: &[Value], provider: &str, id: &str) -> Result<usize> { all.iter().position(|a| a["provider"] == provider && a["id"] == id).ok_or_else(|| anyhow!("Account not found.")) }
    /// Stays inactive until its login succeeds.
    pub fn add(&self, provider: &str, name: &Value) -> Result<Value> {
        known(provider)?; let mut all = self.all(); let n = all.iter().filter(|a| a["provider"] == provider).count(); if n >= MOST { bail!("Maximum of {MOST} accounts per provider reached.") }
        let l = label(name); let id = format!("acc-{}", js::hex(4)); let dir = self.global.join("accounts").join(provider).join(&id); seed(provider, &default_dir(provider, &self.home), &dir)?;
        let made = json!({ "provider": provider, "id": id, "label": if l.is_empty() { format!("Account {}", n + 1) } else { l }, "dir": dir, "active": false, "email": "", "plan": "" });
        all.push(made.clone()); self.write(&all)?; Ok(Self::enrich(&made))
    }
    pub fn activate(&self, provider: &str, id: &str) -> Result<Value> {
        known(provider)?; let mut all = self.all(); let i = Self::at(&all, provider, id)?;
        if id != "default" && has_login(provider, all[i]["dir"].as_str().unwrap_or("")) == Some(false) { bail!("{} is not signed in yet. Finish its login first.", text(&all[i]["label"])) }
        for a in &mut all { if a["provider"] == provider { a["active"] = (a["id"] == id).into(); } }
        self.write(&all)?; Ok(Self::enrich(&all[i]))
    }
    pub fn rename(&self, provider: &str, id: &str, name: &Value) -> Result<Vec<Value>> {
        known(provider)?; let l = label(name); if l.is_empty() { bail!("Account name cannot be empty.") }
        let mut all = self.all(); let i = Self::at(&all, provider, id)?; all[i]["label"] = l.into(); self.write(&all)?; Ok(self.list(Some(provider)))
    }
    pub fn remove(&self, provider: &str, id: &str) -> Result<Vec<Value>> {
        known(provider)?; if id == "default" { bail!("Default account cannot be removed.") }
        let mut all = self.all(); let i = Self::at(&all, provider, id)?; let gone = all.remove(i);
        if truthy(&gone["active"]) && let Ok(d) = Self::at(&all, provider, "default") { all[d]["active"] = true.into(); }
        self.write(&all)?;
        // Only a folder made here goes; links inside it (the shared skills) are cut, never followed.
        let dir = js::full(gone["dir"].as_str().unwrap_or("")); let ours = js::full(&self.global.join("accounts").to_string_lossy()) + "\\"; if dir.starts_with(&ours) { let _ = fs::remove_dir_all(dir); }
        Ok(self.list(Some(provider)))
    }
    pub fn update_meta(&self, provider: &str, id: &str, new: &Value) -> Result<()> {
        if known(provider).is_err() { return Ok(()) } let mut all = self.all(); let Ok(i) = Self::at(&all, provider, id) else { return Ok(()) }; let mut any = false;
        for k in ["email", "plan"] { if new[k].as_str().is_some_and(|v| !v.is_empty()) && all[i][k] != new[k] { all[i][k] = new[k].clone(); any = true; } }
        if any { self.write(&all)?; } Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_account_is_found_by_name_and_a_wrong_one_is_refused() {
        let root = std::env::temp_dir().join(format!("dispatch-acc-{}", js::hex(6))); let (global, home) = (root.join("g"), root.join("h"));
        let dir = |n: &str, login: bool| { let d = root.join(n); fs::create_dir_all(&d).unwrap(); if login { fs::write(d.join("auth.json"), r#"{"tokens":{"access_token":"x"}}"#).unwrap(); } d };
        fs::create_dir_all(&global).unwrap();
        js::write_json(&global.join("accounts.json"), &json!([{ "provider": "codex", "id": "default", "label": "Main", "active": true }, { "provider": "codex", "id": "acc-1", "label": "Second", "dir": dir("one", true) }, { "provider": "codex", "id": "acc-2", "label": "New", "dir": dir("two", false) }])).unwrap();
        let a = Accounts::new(&global, &home);
        assert_eq!(a.find("codex", " second ").unwrap()["id"], "acc-1"); assert_eq!(a.find("codex", "acc-1").unwrap()["id"], "acc-1");
        assert!(a.find("codex", "nobody").unwrap_err().to_string().contains("Second")); assert!(a.find("codex", "New").is_err()); assert!(a.find("copilot", "x").is_err());
        assert_eq!(a.choices("codex").len(), 2); assert!(a.choices("claude").is_empty()); assert_eq!(a.active("codex").unwrap()["id"], "default");
        let _ = fs::remove_dir_all(root);
    }
}
