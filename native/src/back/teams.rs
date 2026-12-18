//! Saved teams: a boss and a fixed set of members, started together with one click. JSON in <project>/.dispatch/teams or
//! ~/.dispatch/teams. Members keep a copy of their template, so a global team also works where those templates are missing.
use super::{js::{self, lit, or, put, read_json, text, trim, truthy}, templates::{drop_old, slug}};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};
use std::{fs, path::{Path, PathBuf}};
fn folders(ws: &Path) -> [(&'static str, PathBuf); 2] { [("project", ws.join(".dispatch").join("teams")), ("global", js::dispatch_home().join("teams"))] }
pub fn list(ws: &Path) -> Vec<Value> {
    let mut out = vec![]; let mut seen: Vec<String> = vec![];
    for (scope, dir) in folders(ws) { let k = js::full(&dir.to_string_lossy()).to_lowercase(); if seen.contains(&k) { continue } seen.push(k);
        for f in js::names(&dir, ".json").unwrap_or_default() { let file = dir.join(f); let Some(v) = read_json(&file) else { continue }; let mut o = v.as_object().cloned().unwrap_or_default(); o.insert("file".into(), json!(file)); o.insert("scope".into(), scope.into()); out.push(o.into()); } } out
}
/// What a team keeps of a template.
pub fn pick(t: Option<&Value>) -> Option<Value> {
    let t = t.filter(|t| truthy(t))?; let mut o = Map::new(); put(&mut o, "name", t.get("name").cloned()); let s = |k: &str| Some(if truthy(&t[k]) { t[k].clone() } else { "".into() });
    put(&mut o, "description", s("description")); put(&mut o, "provider", t.get("provider").cloned()); for k in ["model", "effort", "permission"] { put(&mut o, k, s(k)); } put(&mut o, "extra", Some(if truthy(&t["extra"]) { t["extra"].clone() } else { json!({}) })); put(&mut o, "body", s("body")); Some(o.into())
}
fn boss(t: &Value) -> bool { t["extra"]["role"] == "boss" }
fn live<'a>(all: &'a [Value], name: Option<&Value>, lead: bool) -> Option<&'a Value> { all.iter().find(|t| t.get("name") == name && boss(t) == lead) }
fn valid(n: &str) -> bool { let b = n.as_bytes(); (1..=31).contains(&b.len()) && b[0].is_ascii_lowercase() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-') }
pub fn save(ws: &Path, team: &Value, templates: &[Value]) -> Result<PathBuf> {
    if !js::filled(&team["name"]) { bail!("Team name is required.") } let b = &team["boss"]; if !truthy(&b["template"]) { bail!("Choose a boss for this team.") } let mut seen: Vec<String> = vec![]; let mut members = vec![];
    for m in team["members"].as_array().into_iter().flatten() {
        let name = trim(&text(&m["name"])).to_lowercase(); if !valid(&name) || name == "boss" || name == "you" { bail!("\"{}\" is not a valid agent name (lowercase letters, digits and dashes).", lit(m.get("name"))) } if seen.contains(&name) { bail!("Two members are named {name}.") }
        let tpl = live(templates, m.get("template"), false); if tpl.is_none() && !truthy(&m["snapshot"]) { bail!("Template {} was not found.", lit(m.get("template"))) }
        let mut o = Map::new(); o.insert("name".into(), name.clone().into()); put(&mut o, "template", m.get("template").cloned()); put(&mut o, "snapshot", pick(tpl).or_else(|| m.get("snapshot").cloned())); members.push(Value::from(o)); seen.push(name);
    }
    let word = |k: &str| if truthy(&b[k]) { b[k].clone() } else { "".into() }; let mut lead = Map::new(); for (k, v) in [("template", Some(b["template"].clone())), ("provider", Some(word("provider"))), ("model", Some(word("model"))), ("notes", Some(text(&b["notes"]).into())), ("snapshot", pick(live(templates, b.get("template"), true)).or_else(|| b.get("snapshot").cloned()))] { put(&mut lead, k, v); }
    let name = trim(&lit(team.get("name"))).to_string(); let data = json!({ "name": name, "description": text(&team["description"]), "boss": lead, "members": members });
    let [(_, project), (_, global)] = folders(ws); let dir = if team["scope"] == "project" { project } else { global }; fs::create_dir_all(&dir)?; let file = dir.join(slug(&name, "team") + ".json"); fs::write(&file, serde_json::to_string_pretty(&data)?)?; drop_old(&team["file"], &file); Ok(file)
}
pub fn remove(ws: &Path, file: &str) -> Result<bool> { if !folders(ws).iter().any(|(_, d)| js::inside(&js::full(&d.to_string_lossy()), &js::full(file))) { bail!("Not a team file.") } fs::remove_file(file)?; Ok(true) }
/// The live template of that name wins; the saved copy covers folders where it does not exist.
pub fn resolve(team: &Value, templates: &[Value]) -> Result<Value> {
    let tb = &team["boss"]; let b = live(templates, tb.get("template"), true).or_else(|| tb.get("snapshot").filter(|s| truthy(s))).ok_or_else(|| anyhow!("Boss template {} was not found.", lit(tb.get("template"))))?;
    let members: Vec<(Value, &Value)> = team["members"].as_array().into_iter().flatten().filter_map(|m| Some((m["name"].clone(), live(templates, m.get("template"), false).or_else(|| m.get("snapshot").filter(|s| truthy(s)))?))).collect();
    let roster: Vec<String> = members.iter().map(|(n, t)| format!("- {}: {} ({}{})", lit(Some(n)), lit(Some(or(&t["description"], &t["name"]))), lit(t.get("provider")), if truthy(&t["model"]) { format!(", {}", text(&t["model"])) } else { String::new() })).collect();
    let notes = if truthy(&tb["notes"]) { format!("### Notes for this team\n{}", text(&tb["notes"])) } else { String::new() };
    let section = [format!("## Your team: {}", lit(team.get("name"))), text(&team["description"]), "These agents are already on board and report to you. Give them work with `dispatch send --to <name>`; enlist more only when the team cannot cover a task.".into(), roster.join("\n"), notes].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n");
    let mut o = b.as_object().cloned().unwrap_or_default(); let other = truthy(&tb["provider"]) && tb["provider"] != b["provider"]; let model = if other || truthy(&tb["model"]) { tb.get("model") } else { b.get("model") }.cloned(); put(&mut o, "provider", if truthy(&tb["provider"]) { Some(tb["provider"].clone()) } else { b.get("provider").cloned() }); put(&mut o, "model", model);
    put(&mut o, "body", Some(format!("{}\n\n{section}", lit(b.get("body"))).into())); let mut extra = b["extra"].as_object().cloned().unwrap_or_default(); extra.insert("role".into(), "boss".into()); put(&mut o, "extra", Some(extra.into()));
    Ok(json!({ "boss": o, "members": members.iter().map(|(n, t)| json!({ "name": n, "template": t })).collect::<Vec<_>>() }))
}
