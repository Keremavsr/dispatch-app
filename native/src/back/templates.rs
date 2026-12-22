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

/// Use the same visible list as the boss prompt. A qualified name identifies one
/// scope. Preserve project-first resolution for existing unqualified scripts.
pub fn for_spawn(list: Vec<Value>, reference: &str) -> anyhow::Result<Value> {
    let mut parts = reference.split('+');
    let key = parts.next().unwrap_or_default();
    let (scope,name) = key.split_once(':').unwrap_or(("",key));
    let mut flags = std::collections::HashMap::new();
    for part in parts {
        let (k,v) = if part=="auto-approve" { ("auto-approve","auto") } else {
            part.split_once('=').ok_or_else(|| anyhow::anyhow!("Invalid spawn option"))?
        };
        if k=="routine" && v!="once" {anyhow::bail!("{}",crate::lang::literal("Unknown routine mode"))}
        if !matches!(k,"level"|"kind"|"routine"|"auto-approve"|"apps"|"tools"|"effort"|"provider"|"model"|"account") || v.is_empty() || flags.insert(k,v).is_some() {
            anyhow::bail!("Invalid or duplicate spawn option: {k}")
        }
    }
    let mut t = list.into_iter()
        .filter(|t| t["name"]==name && (scope.is_empty() || t["scope"]==scope))
        .min_by_key(|t| (flags.get("provider").is_some_and(|p| t["provider"]!=*p),
                        flags.get("model").is_some_and(|m| t["model"]!=*m)))
        .ok_or_else(||anyhow::anyhow!("Template {key} not found"))?;
    if let Some(&provider)=flags.get("provider") && t["provider"]!=provider {
        t["provider"]=provider.into();
        for k in ["model","effort","permission"] { t[k]="".into(); }
        if let Some(extra)=t["extra"].as_object_mut() {
            extra.shift_remove("dispatch_approve");
            extra.shift_remove("codex_fast");
            extra.shift_remove("dispatch_account");
        }
    }
    for k in ["model","effort"] { if let Some(&v)=flags.get(k) { t[k]=v.into(); } }
    if let Some(&v)=flags.get("level"){ t["level"]=v.parse::<u8>()?.into(); }
    if let Some(&v)=flags.get("kind"){ t["kind"]=v.into(); }
    for (flag,k) in [("routine","dispatch_routine"),("apps","dispatch_apps"),("tools","dispatch_mcp"),("auto-approve","dispatch_approve"),("account","dispatch_account")] {
        if let Some(&v)=flags.get(flag) { t["extra"][k]=v.into(); }
    }
    Ok(t)
}

#[cfg(test)]
mod spawn_tests {
    use super::*;
    #[test]
    fn resolve_same_name_and_explicit_overrides() {
        let candidates=vec![json!({"name":"test","scope":"project","provider":"claude","model":"a","extra":{"dispatch_approve":"auto"}}),
            json!({"name":"test","scope":"global","provider":"codex","model":"b","extra":{}})];
        assert_eq!(for_spawn(candidates.clone(),"test").unwrap()["model"],"a");
        assert_eq!(for_spawn(candidates.clone(),"test+provider=codex").unwrap()["model"],"b");
        let t=for_spawn(candidates.clone(),"global:test+model=c+tools=ddgs+apps=none+effort=high+auto-approve").unwrap();
        assert_eq!(t["model"],"c");
        assert_eq!(t["extra"],json!({"dispatch_apps":"none","dispatch_mcp":"ddgs","dispatch_approve":"auto"}));
        let t=for_spawn(candidates.clone(),"project:test+provider=codex").unwrap();
        assert_eq!(t["model"],"");
        assert!(t["extra"]["dispatch_approve"].is_null());
        let routed=for_spawn(candidates.clone(),"test+level=2+kind=writing+tools=ddgs").unwrap();
        assert_eq!(routed["level"],2);
        assert_eq!(routed["kind"],"writing");
        assert_eq!(routed["extra"]["dispatch_mcp"],"ddgs");
        assert_eq!(for_spawn(candidates.clone(),"test+routine=once").unwrap()["extra"]["dispatch_routine"],"once");
        assert_eq!(for_spawn(candidates.clone(),"test+account=Second one").unwrap()["extra"]["dispatch_account"],"Second one");
        assert!(for_spawn(candidates.clone(),"test+routine=always").is_err());
        assert!(for_spawn(candidates,"test+invalid=x").is_err());
    }
}
