//! Saved workflows: named playbooks as Markdown with a few lines of YAML, like agent templates. Project: <workspace>/.dispatch/workflows,
//! global: ~/.dispatch/workflows. The body is free Markdown; the window edits its numbered list "1. [template] instruction" as steps.
use super::{js::{self, lit, read_text, text, trim, truthy}, small::WS, templates};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{fs, path::Path, sync::LazyLock};

/// The folders, project first: (scope, folder).
fn scopes(ws: &str) -> [(&'static str, String); 2] { [("project", js::join(&js::join(ws, ".dispatch"), "workflows")), ("global", js::join(&js::dispatch_home().to_string_lossy(), "workflows"))] }
fn lines(s: &str) -> impl Iterator<Item = &str> { s.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) }
fn indented(l: &str) -> bool { l.starts_with(js::space) && !js::trim(l).is_empty() }

/// The text → { notes, steps: [{ template, instruction }] }. What stands before the first list item is kept as notes.
pub fn parse_steps(body: &str) -> Value {
    static STEP: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("^[{WS}]{{0,3}}([0-9]+)[.)][{WS}]+([^\\r\\n\\u{{2028}}\\u{{2029}}]*)$")).unwrap());
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^\[([^\]]*)\][{WS}]*((?s:.*))$")).unwrap());
    let (mut notes, mut steps): (Vec<&str>, Vec<(String, String)>) = (vec![], vec![]); let mut open = false;
    for l in lines(body) {
        if let Some(m) = STEP.captures(l) { let (t, i) = match TAG.captures(&m[2]) { Some(a) => (trim(&a[1]).to_string(), trim(&a[2]).to_string()), None => (String::new(), trim(&m[2]).to_string()) }; steps.push((t, i)); open = true; }
        else if open { if indented(l) { steps.last_mut().unwrap().1 += &format!("\n{}", trim(l)); } else if !js::trim(l).is_empty() { open = false; notes.push(l); } } else { notes.push(l); }
    }
    json!({ "notes": trim(&notes.join("\n")), "steps": steps.into_iter().map(|(template, instruction)| json!({ "template": template, "instruction": instruction })).collect::<Vec<_>>() })
}

pub fn serialize_steps(steps: &Value, notes: &Value) -> String {
    let items: Vec<String> = steps.as_array().into_iter().flatten().filter(|s| !trim(&text(&s["instruction"])).is_empty() || !trim(&text(&s["template"])).is_empty()).enumerate().map(|(i, s)| {
        let t = trim(&text(&s["template"])).to_string(); let tag = if t.is_empty() { String::new() } else { format!("[{t}] ") }; let ins = text(&s["instruction"]); let mut l = lines(trim(&ins));
        format!("{}. {tag}{}", i + 1, l.next().unwrap_or("")) + &l.map(|x| format!("\n   {}", trim(x))).collect::<String>()
    }).collect();
    [trim(&text(notes)).to_string(), items.join("\n")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n")
}

pub fn serialize(w: &Value) -> String {
    static QUOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r##"(: |#)|^[\[\]{{}}>|*&!%@`'"-]|^[{WS}]|[{WS}]$"##)).unwrap()); let q = |v: &str| if QUOTE.is_match(v) { Value::from(v).to_string() } else { v.to_string() };
    ["---".to_string(), format!("name: {}", q(&lit(w.get("name")))), format!("description: {}", q(&text(&w["description"]))), "---".into(), String::new(), serialize_steps(&w["steps"], &w["notes"]), String::new()].join("\n")
}
fn slug(name: &Value) -> String { templates::slug(&lit(Some(name)), "workflow") }

pub fn list(ws: &str) -> Vec<Value> {
    let (mut out, mut seen) = (vec![], vec![]);
    for (scope, dir) in scopes(ws) { for f in js::names(Path::new(&dir), ".md").unwrap_or_default() {
        let file = js::join(&dir, &f); if seen.contains(&file) { continue } seen.push(file.clone()); let Some(t) = read_text(Path::new(&file)) else { continue }; let (meta, body) = templates::parse(&t); let get = |k: &str| meta.get(k).filter(|v| truthy(v)).cloned();
        let mut o = Map::new(); o.insert("file".into(), file.into()); o.insert("scope".into(), scope.into()); o.insert("name".into(), get("name").unwrap_or_else(|| f.strip_suffix(".md").unwrap_or(&f).into())); o.insert("description".into(), get("description").unwrap_or_else(|| "".into()));
        if let Value::Object(s) = parse_steps(&body) { o.extend(s); } out.push(o.into());
    } } out
}

pub fn save(ws: &str, w: &Value) -> Result<String> {
    if !truthy(&w["name"]) || trim(&lit(Some(&w["name"]))).is_empty() { bail!("Name is required.") }
    let scope = if w["scope"] == "global" { "global" } else { "project" }; let dir = scopes(ws).into_iter().find(|s| s.0 == scope).unwrap().1; fs::create_dir_all(&dir)?;
    let file = js::join(&dir, &(slug(&w["name"]) + ".md")); let old = text(&w["file"]);
    // Windows reads Release.md and release.md as one file: a saved file never counts as another.
    let same = |a: &str, b: &str| js::full(a).to_lowercase() == js::full(b).to_lowercase();
    if Path::new(&file).exists() && !same(&file, &old) { bail!("A {scope} workflow named {} already exists.", slug(&w["name"])) }
    fs::write(&file, serialize(w))?; if !old.is_empty() && !same(&old, &file) { let _ = fs::remove_file(&old); } Ok(file)
}

pub fn remove(file: &str) -> Result<bool> {
    static IT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\\/]workflows[\\/][^\\/]+\.md$").unwrap()); if !IT.is_match(file) { bail!("Not a workflow file.") }
    fs::remove_file(file).map_err(|e| anyhow!("{e}: {file}"))?; Ok(true)
}

/// The names in a template's `workflows: a, b` line.
pub fn mounted_names(template: &Value) -> Vec<String> { text(&template["extra"]["workflows"]).split(',').map(|s| trim(s).to_string()).filter(|s| !s.is_empty()).collect() }
/// One workflow as the agents read it.
pub fn describe(w: &Value) -> String { format!("### {}{}\n{}", lit(w.get("name")), if truthy(&w["description"]) { format!(" - {}", lit(w.get("description"))) } else { String::new() }, serialize_steps(&w["steps"], &w["notes"])) }
/// What is added to an agent's role: the workflows its template mounts, or nothing.
pub fn prompt_for(template: &Value, all: &[Value]) -> String {
    let picked: Vec<String> = mounted_names(template).iter().filter_map(|n| all.iter().find(|w| w["name"] == n.as_str())).map(describe).collect();
    if picked.is_empty() { String::new() } else { format!("\n\n## Workflows you follow\nFollow these step by step when the task matches. A step tagged [name] is done by an agent of that template.\n\n{}\n", picked.join("\n\n")) }
}
/// For the boss: every workflow in full, since the dispatch CLI reads files directly.
pub fn catalogue_for(all: &[Value]) -> String {
    if all.is_empty() { return String::new() }
    format!("\nWorkflows (saved playbooks). To run one, follow its steps with dispatch spawn / dispatch send, using the step's template for each [template] tag; the user can also ask \"Run workflow <name>\":\n{}\n", all.iter().map(describe).collect::<Vec<_>>().join("\n\n"))
}
