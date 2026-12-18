//! Agent templates: Markdown files with a few lines of YAML on top, the way Claude Code writes its subagents.
use super::js::{self, lit, or, read_text, text, trim, truthy};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{fs, path::{Path, PathBuf}, sync::LazyLock};
const OWN: [&str; 6] = ["name", "description", "provider", "model", "effort", "permission"];
pub fn folders(ws: &Path) -> [(&'static str, PathBuf, bool); 5] { [("project", ws.join(".dispatch").join("agents"), false), ("global", js::dispatch_home().join("agents"), false), ("claude", ws.join(".claude").join("agents"), false), ("claude", js::home().join(".claude").join("agents"), false), ("built-in", js::shipped("builtin-agents"), true)] }
/// The lines on top and the prompt under them.
pub fn parse(t: &str) -> (Map<String, Value>, String) {
    static ALL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^---\r?\n((?s:.*?))\r?\n---\r?\n?((?s:.*))$").unwrap()); static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z_][A-Za-z0-9_-]*):[\s\x{FEFF}]*([^\r\n\x{2028}\x{2029}]*)$").unwrap());
    let t = t.strip_prefix('\u{feff}').unwrap_or(t); let mut meta = Map::new(); let Some(m) = ALL.captures(t) else { return (meta, t.into()) };
    for l in m[1].split('\n') { if let Some(k) = LINE.captures(l.strip_suffix('\r').unwrap_or(l)) { let v = k[2].strip_prefix(['"', '\'']).unwrap_or(&k[2]); meta.insert(k[1].into(), v.strip_suffix(['"', '\'']).unwrap_or(v).into()); } }
    let b = &m[2]; (meta, b.strip_prefix("\r\n").or_else(|| b.strip_prefix('\n')).unwrap_or(b).into())
}
pub fn serialize(t: &Value) -> String {
    static QUOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r##"(: |#)|^[\[\]{}>|*&!%@`'"-]|^[\s\x{FEFF}]|[\s\x{FEFF}]$"##).unwrap()); let q = |v: &str| if QUOTE.is_match(v) { Value::from(v).to_string() } else { v.to_string() };
    let mut l = vec!["---".to_string(), format!("name: {}", q(&lit(t.get("name")))), format!("description: {}", q(&text(&t["description"]))), format!("provider: {}", q(&lit(Some(or(&t["provider"], &"claude".into())))))];
    for k in ["model", "effort", "permission"] { if truthy(&t[k]) { l.push(format!("{k}: {}", q(&text(&t[k])))); } }
    for (k, v) in t["extra"].as_object().into_iter().flatten() { if !OWN.contains(&k.as_str()) { l.push(format!("{k}: {}", lit(Some(v)))); } }
    l.extend(["---".into(), String::new(), trim(&text(&t["body"])).into(), String::new()]); l.join("\n")
}
pub fn list(ws: &Path) -> Vec<Value> {
    let mut out = vec![]; let mut seen = std::collections::HashSet::new();
    for (scope, dir, readonly) in folders(ws) { for f in js::names(&dir, ".md").unwrap_or_default() {
        let file = dir.join(&f); if !seen.insert(file.clone()) { continue } let Some(t) = read_text(&file) else { continue }; let (meta, body) = parse(&t); let get = |k: &str, d: &str| meta.get(k).filter(|v| truthy(v)).cloned().unwrap_or_else(|| d.into());
        out.push(json!({ "file": file, "scope": scope, "readonly": readonly, "name": get("name", f.trim_end_matches(".md")), "description": get("description", ""), "provider": get("provider", "claude"), "model": get("model", ""), "effort": get("effort", ""), "permission": get("permission", ""), "extra": meta, "body": body }));
    } } out
}
/// A file name out of a name: small letters, digits, dots and dashes.
pub fn slug(name: &str, none: &str) -> String { static BAD: LazyLock<Regex> = LazyLock::new(|| Regex::new("[^a-z0-9._-]+").unwrap()); let s = trim(name).to_lowercase(); let s = BAD.replace_all(&s, "-"); let s = s.trim_matches('-'); if s.is_empty() { none.into() } else { s.into() } }
/// The file a renamed entry leaves behind. Windows reads Foo.md and foo.md as one file: that one was just written.
pub fn drop_old(old: &Value, new: &Path) { if let Some(o) = old.as_str().filter(|o| !o.is_empty()) && js::full(o).to_lowercase() != js::full(&new.to_string_lossy()).to_lowercase() { let _ = fs::remove_file(o); } }
pub fn save(ws: &Path, t: &Value) -> Result<PathBuf> {
    if !js::filled(&t["name"]) { bail!("Name is required.") }
    let dir = match t["scope"].as_str() { Some("global") => js::dispatch_home().join("agents"), Some("claude") => t["file"].as_str().filter(|f| !f.is_empty()).map(|f| js::dirname(f).into()).unwrap_or_else(|| ws.join(".claude").join("agents")), _ => ws.join(".dispatch").join("agents") };
    fs::create_dir_all(&dir)?; let file = dir.join(slug(&lit(t.get("name")), "agent") + ".md"); fs::write(&file, serialize(t))?; if !text(&t["file"]).contains("builtin-agents") { drop_old(&t["file"], &file); } Ok(file)
}
pub fn remove(file: &str) -> Result<bool> { if file.contains("builtin-agents") { bail!("Built-in templates cannot be deleted.") } fs::remove_file(file).map_err(|e| anyhow!("{e}: {file}"))?; Ok(true) }
