//! .dispatch packs: share a trained workspace (or a single agent) as one file. A pack is a ZIP with dispatch.json (manifest)
//! at the root: agents/, teams/, skills/<name>/, memory/project.jsonl (and global.jsonl when shared), settings/*.json and
//! optionally outputs/. Never included: operations, chats, logs, trust, the code index, provider logins or keys.
use super::{js, memory_graph::Lock, skills::{self, Skills}, teams, templates, zip};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}, time::Duration};

pub const FORMAT: &str = "dispatch-pack"; pub const VERSION: i64 = 1; pub const EXT: &str = "dispatch";
const SKIP: [&str; 4] = [".git", "node_modules", "__pycache__", ".venv"];
const SETTINGS: [&str; 4] = ["boss-providers.json", "boss-visible-templates.json", "memory-project.json", "schedules.json"];
const MAX_OUTPUTS: u64 = 200 * 1024 * 1024;
fn script(f: &str) -> bool { Regex::new(r"(?i)\.(sh|ps1|py|js|mjs|cjs|ts|bat|cmd|exe|vbs)$").unwrap().is_match(f) }
fn s(v: &Value) -> String { js::text(v) }
pub fn slug(t: &str) -> String { let l = t.to_lowercase(); let x = Regex::new(r"[^a-z0-9._-]+").unwrap().replace_all(&l, "-"); let x = x.trim_matches('-'); let x: String = x.chars().take(64).collect(); if x.is_empty() { "item".into() } else { x } }
fn id(parts: &[&str]) -> String { super::lsp_servers::sha1(parts.join("\0").as_bytes())[..16].to_string() }
fn files(dir: &Path, rel: &str, out: &mut Vec<String>) {
    let Ok(r) = fs::read_dir(dir) else { return }; let mut l: Vec<_> = r.flatten().collect(); l.sort_by_key(|e| e.file_name());
    for e in l { let n = e.file_name().to_string_lossy().into_owned(); if SKIP.contains(&n.as_str()) { continue } let r = if rel.is_empty() { n.clone() } else { format!("{rel}/{n}") }; let Ok(t) = e.file_type() else { continue }; if t.is_dir() { files(&dir.join(&n), &r, out) } else if t.is_file() { out.push(r) } }
}
fn list_files(dir: &Path) -> Vec<String> { let mut o = vec![]; files(dir, "", &mut o); o }
fn graph_stats(text: &str) -> (i64, i64) { let (mut e, mut r) = (0, 0); for l in text.split('\n') { if js::trim(l).is_empty() { continue } if let Ok(v) = serde_json::from_str::<Value>(l) { if v["type"] == "entity" { e += 1 } else if v["type"] == "relation" { r += 1 } } } (e, r) }
fn stats(text: &str) -> Value { let (e, r) = graph_stats(text); json!({ "entities": e, "relations": r }) }
fn base_noext(f: &str, ext: &str) -> String { let b = Path::new(f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(); b.strip_suffix(ext).map(String::from).unwrap_or(b) }

pub struct Args { pub workspace: String, pub global_dir: String, pub claude_home: String }
/// Everything in this workspace (and the user's global Dispatch folder) that can go into a pack.
pub fn inventory(a: &Args) -> Value {
    let ws = Path::new(&a.workspace); let dot = ws.join(".dispatch");
    let agents: Vec<Value> = templates::list(ws).into_iter().filter(|t| !js::truthy(&t["readonly"])).map(|t| {
        let scope = if t["scope"] == "claude" { if js::full(&s(&t["file"])).starts_with(&js::full(&a.workspace)) { "claude-project".into() } else { "claude-user".into() } } else { s(&t["scope"]) };
        json!({ "id": id(&["agent", &s(&t["file"])]), "name": t["name"], "description": t["description"], "provider": t["provider"], "model": t["model"], "role": s(&t["extra"]["role"]), "scope": scope, "file": t["file"] })
    }).collect();
    let agent_id = |name: &Value, boss: bool| agents.iter().find(|x| x["name"] == *name && (x["role"] == "boss") == boss).map(|x| s(&x["id"]));
    let teams: Vec<Value> = teams::list(ws).into_iter().map(|t| { let mut uses: Vec<String> = vec![]; for u in std::iter::once(agent_id(&t["boss"]["template"], true)).chain(t["members"].as_array().into_iter().flatten().map(|m| agent_id(&m["template"], false))).flatten() { if !uses.contains(&u) { uses.push(u); } }
        json!({ "id": id(&["team", &s(&t["file"])]), "name": t["name"], "description": s(&t["description"]), "scope": t["scope"], "members": t["members"].as_array().map_or(0, Vec::len), "file": t["file"], "uses": uses }) }).collect();
    let store = Skills::new(&a.global_dir, &dot.to_string_lossy(), Default::default()); let mut sk: Vec<Value> = vec![];
    for x in store.list() { sk.push(json!({ "id": id(&["skill", &s(&x["dir"])]), "name": x["name"], "description": x["description"], "scope": format!("dispatch-{}", s(&x["scope"])), "enabled": x["enabled"], "dir": x["dir"] })); }
    for x in skills::claude_skills(&a.claude_home, Some(&a.workspace), None, None) { if x["kind"] != "plugin" { sk.push(json!({ "id": id(&["skill", &s(&x["dir"])]), "name": slug(&s(&x["folder"])), "description": x["description"], "scope": format!("claude-{}", s(&x["kind"])), "enabled": true, "dir": x["dir"] })); } }
    for x in sk.iter_mut() { let f = list_files(Path::new(&s(&x["dir"]))); x["files"] = f.len().into(); x["scripts"] = f.iter().filter(|y| script(y)).count().into(); }
    let mem = |f: PathBuf| { let t = js::read_text(&f).unwrap_or_default(); let mut v = stats(&t); v["file"] = f.to_string_lossy().into_owned().into(); v };
    let memory = json!({ "project": mem(dot.join("memory").join("project.jsonl")), "global": mem(Path::new(&a.global_dir).join("memory").join("global.jsonl")) });
    let settings: Vec<&str> = SETTINGS.iter().copied().filter(|f| dot.join(f).exists()).collect();
    let out_dir = dot.join("outputs"); let outs: Vec<String> = list_files(&out_dir).into_iter().filter(|f| !f.rsplit('/').next().unwrap_or("").starts_with('.')).collect();
    let bytes: u64 = outs.iter().map(|f| fs::metadata(out_dir.join(f)).map(|m| m.len()).unwrap_or(0)).sum();
    json!({ "workspace": a.workspace, "name": ws.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), "agents": agents, "teams": teams, "skills": sk, "memory": memory, "settings": settings, "outputs": { "files": outs.len(), "bytes": bytes } })
}
fn picked(list: &Value, ids: &Value) -> Vec<Value> { let ids: Vec<&Value> = ids.as_array().map(|l| l.iter().collect()).unwrap_or_default(); list.as_array().into_iter().flatten().filter(|x| ids.contains(&&x["id"])).cloned().collect() }
/// Builds a pack. selection: { agents, teams, skills: ids, memory: ['project','global'], settings, outputs }.
pub fn build(a: &Args, selection: &Value, meta: &Value, app_version: &str) -> Result<(Vec<u8>, Value)> {
    let inv = inventory(a); let mut entries: Vec<(String, Vec<u8>)> = vec![]; let mut used = HashSet::new();
    let mut unique = |dir: &str, base: &str, ext: &str| { let mut n = format!("{dir}/{base}{ext}"); let mut i = 2; while used.contains(&n) { n = format!("{dir}/{base}-{i}{ext}"); i += 1; } used.insert(n.clone()); n };
    let name = js::cut(js::trim(&if js::truthy(&meta["name"]) { js::lit(meta.get("name")) } else { s(&inv["name"]) }), 120).to_string();
    let mut c = json!({ "agents": [], "teams": [], "skills": [], "memory": {}, "settings": [] });
    for x in picked(&inv["agents"], &selection["agents"]) { let p = unique("agents", &slug(&base_noext(&s(&x["file"]), ".md")), ".md"); entries.push((p.clone(), fs::read(s(&x["file"]))?)); let scope = if s(&x["scope"]).starts_with("claude") { "project".into() } else { s(&x["scope"]) }; c["agents"].as_array_mut().unwrap().push(json!({ "path": p, "name": x["name"], "description": x["description"], "provider": x["provider"], "model": x["model"], "role": x["role"], "scope": scope })); }
    for x in picked(&inv["teams"], &selection["teams"]) { let p = unique("teams", &slug(&base_noext(&s(&x["file"]), ".json")), ".json"); entries.push((p.clone(), fs::read(s(&x["file"]))?)); c["teams"].as_array_mut().unwrap().push(json!({ "path": p, "name": x["name"], "description": x["description"], "members": x["members"], "scope": x["scope"] })); }
    for x in picked(&inv["skills"], &selection["skills"]) {
        let p = unique("skills", &slug(&s(&x["name"])), ""); let dir = PathBuf::from(s(&x["dir"])); let l = list_files(&dir);
        for f in &l { entries.push((format!("{p}/{f}"), fs::read(dir.join(f))?)); }
        c["skills"].as_array_mut().unwrap().push(json!({ "path": p, "name": slug(&s(&x["name"])), "description": x["description"], "files": l.len(), "scripts": l.iter().filter(|y| script(y)).count(), "enabled": x["enabled"] }));
    }
    let mem_sel: Vec<String> = selection["memory"].as_array().into_iter().flatten().map(|x| js::lit(Some(x))).collect();
    for scope in ["project", "global"] { if !mem_sel.iter().any(|x| x == scope) { continue } let t = js::read_text(Path::new(&s(&inv["memory"][scope]["file"]))).unwrap_or_default(); if js::trim(&t).is_empty() { continue } let p = format!("memory/{scope}.jsonl"); entries.push((p.clone(), t.clone().into_bytes())); let mut v = stats(&t); v["path"] = p.into(); c["memory"][scope] = v; }
    if js::truthy(&selection["settings"]) { for f in inv["settings"].as_array().into_iter().flatten() { let f = s(f); entries.push((format!("settings/{f}"), fs::read(Path::new(&a.workspace).join(".dispatch").join(&f))?)); c["settings"].as_array_mut().unwrap().push(format!("settings/{f}").into()); } }
    if js::truthy(&selection["outputs"]) && inv["outputs"]["files"].as_u64().unwrap_or(0) > 0 {
        let bytes = inv["outputs"]["bytes"].as_u64().unwrap_or(0); if bytes > MAX_OUTPUTS { bail!("Outputs are {} MB; packs take up to {} MB of outputs. Move big files out of .dispatch/outputs or export without outputs.", (bytes as f64 / 1048576.).round(), MAX_OUTPUTS / 1048576) }
        let od = Path::new(&a.workspace).join(".dispatch").join("outputs"); let l: Vec<String> = list_files(&od).into_iter().filter(|f| !f.rsplit('/').next().unwrap_or("").starts_with('.')).collect();
        for f in &l { entries.push((format!("outputs/{f}"), fs::read(od.join(f))?)); } c["outputs"] = json!({ "files": l.len(), "bytes": bytes });
    }
    let n = |k: &str| c[k].as_array().map_or(0, Vec::len); let mem_n = c["memory"].as_object().map_or(0, Map::len);
    if n("agents") == 0 && n("teams") == 0 && n("skills") == 0 && mem_n == 0 && n("settings") == 0 && c["outputs"]["files"].as_u64().unwrap_or(0) == 0 { bail!("Choose at least one thing to export.") }
    let kind = if n("agents") == 1 && n("teams") == 0 && n("skills") == 0 && mem_n == 0 { "agent" } else { "workspace" };
    let manifest = json!({ "format": FORMAT, "version": VERSION, "name": name, "description": js::cut(js::trim(&js::text(&meta["description"])), 4000), "author": js::cut(js::trim(&js::text(&meta["author"])), 120), "created": js::iso(js::now()), "app": app_version, "contents": c, "kind": kind });
    entries.insert(0, ("README.md".into(), readme(&manifest).into_bytes())); entries.insert(0, ("dispatch.json".into(), serde_json::to_string_pretty(&manifest)?.into_bytes()));
    Ok((zip::write(&entries)?, manifest))
}
fn readme(m: &Value) -> String {
    let c = &m["contents"]; let mut l = vec![format!("# {}", s(&m["name"])), String::new(), s(&m["description"]), String::new(), format!("A Dispatch pack{}, made {}. Open it with Dispatch to import.", if js::truthy(&m["author"]) { format!(" by {}", s(&m["author"])) } else { String::new() }, &s(&m["created"])[..10]), String::new()];
    let arr = |k: &str| c[k].as_array().cloned().unwrap_or_default();
    if !arr("agents").is_empty() { l.push("## Agents".into()); for a in arr("agents") { l.push(format!("- **{}** ({}{}): {}", s(&a["name"]), s(&a["provider"]), if js::truthy(&a["model"]) { format!(", {}", s(&a["model"])) } else { String::new() }, s(&a["description"]))); } l.push(String::new()); }
    if !arr("teams").is_empty() { l.push("## Teams".into()); for t in arr("teams") { l.push(format!("- **{}**: {} ({} members)", s(&t["name"]), s(&t["description"]), js::lit(t.get("members")))); } l.push(String::new()); }
    if !arr("skills").is_empty() { l.push("## Skills".into()); for x in arr("skills") { l.push(format!("- **{}**: {}", s(&x["name"]), s(&x["description"]))); } l.push(String::new()); }
    if let Some(mem) = c["memory"].as_object().filter(|m| !m.is_empty()) { l.push("## Boss memory".into()); for (k, v) in mem { l.push(format!("- {k}: {} entries, {} links", js::lit(v.get("entities")), js::lit(v.get("relations")))); } l.push(String::new()); }
    l.join("\n")
}
pub struct Pack { pub manifest: Value, pub entries: Vec<(String, Vec<u8>)>, by_name: HashMap<String, usize> }
impl Pack { fn get(&self, n: &str) -> Option<&[u8]> { self.by_name.get(n).map(|i| self.entries[*i].1.as_slice()) } }
/// Reads a pack; what it holds is checked against its manifest.
pub fn open(buffer: &[u8]) -> Result<Pack> {
    let entries = zip::read(buffer, 5000, 300 * 1024 * 1024)?; let by_name: HashMap<String, usize> = entries.iter().enumerate().map(|(i, e)| (e.0.clone(), i)).collect();
    let mut manifest: Value = by_name.get("dispatch.json").and_then(|i| serde_json::from_slice(&entries[*i].1).ok()).ok_or_else(|| anyhow!("This file is not a Dispatch pack (dispatch.json is missing)."))?;
    if manifest["format"] != FORMAT { bail!("This file is not a Dispatch pack.") } if manifest["version"].as_f64().unwrap_or(0.) > VERSION as f64 { bail!("This pack was made by a newer Dispatch. Update Dispatch to open it.") }
    let mut c = json!({ "agents": [], "teams": [], "skills": [], "memory": {}, "settings": [] }); if let Some(o) = manifest["contents"].as_object() { for (k, v) in o { c[k] = v.clone(); } }
    let has = |p: &Value| zip::safe_name(&s(p)) && by_name.contains_key(&s(p));
    c["agents"] = c["agents"].as_array().cloned().unwrap_or_default().into_iter().filter(|a| has(&a["path"])).collect();
    c["teams"] = c["teams"].as_array().cloned().unwrap_or_default().into_iter().filter(|a| has(&a["path"])).collect();
    let skill_md = Regex::new(r"(?i)/skill\.md$").unwrap();
    c["skills"] = c["skills"].as_array().cloned().unwrap_or_default().into_iter().filter(|x| zip::safe_name(&s(&x["path"])) && entries.iter().any(|e| e.0.starts_with(&format!("{}/", s(&x["path"]))) && skill_md.is_match(&e.0))).collect();
    if let Some(m) = c["memory"].as_object_mut() { m.retain(|k, v| ["project", "global"].contains(&k.as_str()) && by_name.contains_key(&s(&v["path"]))); }
    c["settings"] = c["settings"].as_array().cloned().unwrap_or_default().into_iter().filter(|p| by_name.contains_key(&s(p)) && SETTINGS.contains(&s(p).rsplit('/').next().unwrap_or(""))).collect();
    let outs: Vec<&(String, Vec<u8>)> = entries.iter().filter(|e| e.0.starts_with("outputs/")).collect();
    c["outputs"] = if outs.is_empty() { Value::Null } else { json!({ "files": outs.len(), "bytes": outs.iter().map(|e| e.1.len()).sum::<usize>() }) };
    manifest["contents"] = c; Ok(Pack { manifest, entries, by_name })
}
/// What already exists in the target, so the user can see what an import would replace.
pub fn describe(p: &Pack, a: &Args) -> Value {
    let c = &p.manifest["contents"]; let ws = Path::new(&a.workspace);
    let tn: HashSet<String> = templates::list(ws).iter().map(|t| s(&t["name"])).collect(); let tm: HashSet<String> = teams::list(ws).iter().map(|t| s(&t["name"])).collect();
    let sn: HashSet<String> = Skills::new(&a.global_dir, &ws.join(".dispatch").to_string_lossy(), Default::default()).list().iter().map(|x| s(&x["name"])).collect();
    let mark = |k: &str, set: &HashSet<String>| c[k].as_array().into_iter().flatten().map(|x| { let mut y = x.clone(); y["exists"] = set.contains(&s(&x["name"])).into(); y }).collect::<Vec<_>>();
    let mut warnings: Vec<&str> = vec![];
    if c["skills"].as_array().into_iter().flatten().any(|x| x["scripts"].as_f64().unwrap_or(0.) > 0.) { warnings.push("Some skills include scripts that agents may run. Import only packs from people you trust."); }
    if c["agents"].as_array().is_some_and(|l| !l.is_empty()) || c["teams"].as_array().is_some_and(|l| !l.is_empty()) { warnings.push("Agent prompts decide what agents do in your workspace. Read them before you start an operation."); }
    json!({ "manifest": p.manifest, "agents": mark("agents", &tn), "teams": mark("teams", &tm), "skills": mark("skills", &sn), "memory": c["memory"], "settings": c["settings"], "outputs": c["outputs"], "warnings": warnings })
}
/// Merges memory JSONL into the target graph: entities by name (observations unioned), relations deduplicated.
pub fn merge_memory(file: &Path, text: &str) -> Result<(i64, i64)> {
    if let Some(d) = file.parent() { fs::create_dir_all(d)?; }
    let _lock = Lock::take(&PathBuf::from(format!("{}.lock", file.display())), Duration::from_secs(30), Duration::from_secs(60))?;
    let lines: Vec<String> = js::read_text(file).unwrap_or_default().split('\n').filter(|l| !js::trim(l).is_empty()).map(String::from).collect();
    let mut records: Vec<Result<Value, String>> = lines.iter().map(|l| serde_json::from_str::<Value>(l).map_err(|_| l.clone())).collect();
    let mut entities: HashMap<String, usize> = HashMap::new(); let mut relations: HashSet<String> = HashSet::new();
    let rel_key = |r: &Value| format!("{}\0{}\0{}", js::lit(r.get("from")), js::lit(r.get("relationType")), js::lit(r.get("to")));
    for (i, r) in records.iter().enumerate() { if let Ok(r) = r { if r["type"] == "entity" { entities.insert(s(&r["name"]), i); } else if r["type"] == "relation" { relations.insert(rel_key(r)); } } }
    let (mut added, mut merged) = (0, 0);
    for line in text.split('\n') {
        let Ok(r) = serde_json::from_str::<Value>(line) else { continue };
        if r["type"] == "entity" && r["name"].is_string() {
            let obs: Vec<Value> = r["observations"].as_array().map(|l| l.iter().filter(|o| o.is_string()).cloned().collect()).unwrap_or_default();
            match entities.get(&s(&r["name"])) {
                None => { let mut rec = r.clone(); rec["observations"] = obs.into(); if !js::truthy(&rec["updatedAt"]) { rec["updatedAt"] = js::iso(js::now()).into(); } entities.insert(s(&r["name"]), records.len()); records.push(Ok(rec)); added += 1; }
                Some(i) => { let Ok(have) = records[*i].as_mut() else { continue }; let mut list: Vec<Value> = have["observations"].as_array().cloned().unwrap_or_default(); let before = list.len(); for o in obs { if !list.contains(&o) { list.push(o); } } have["observations"] = list.clone().into(); if !js::truthy(&have["summary"]) && js::truthy(&r["summary"]) { have["summary"] = r["summary"].clone(); } if list.len() != before { merged += 1; } }
            }
        } else if r["type"] == "relation" && js::truthy(&r["from"]) && js::truthy(&r["to"]) && js::truthy(&r["relationType"]) && !relations.contains(&rel_key(&r)) { relations.insert(rel_key(&r)); records.push(Ok(json!({ "type": "relation", "from": r["from"], "to": r["to"], "relationType": r["relationType"] }))); }
    }
    let tmp = PathBuf::from(format!("{}.{}.{}.tmp", file.display(), std::process::id(), js::now()));
    fs::write(&tmp, records.iter().map(|r| match r { Ok(v) => v.to_string(), Err(l) => l.clone() }).collect::<Vec<_>>().join("\n") + "\n")?; fs::rename(&tmp, file)?;
    Ok((added, merged))
}
/// Applies a pack. choice: { agents, teams, skills: paths, memory: { project, global }, settings, outputs, scope, replace }.
pub fn apply(p: &Pack, workspace: &str, global_dir: &str, choice: &Value) -> Result<Value> {
    let c = &p.manifest["contents"]; let scope = if choice["scope"] == "global" { "global" } else { "project" }; let replace = js::truthy(&choice["replace"]);
    let ws = Path::new(workspace); let dot = ws.join(".dispatch"); let base = if scope == "global" { PathBuf::from(global_dir) } else { dot.clone() };
    let mut done = json!({ "agents": 0, "teams": 0, "skills": 0, "memory": 0, "settings": 0, "skipped": [] });
    let want = |k: &str, pick: &Value| -> Vec<Value> { c[k].as_array().into_iter().flatten().filter(|x| pick.as_array().is_none_or(|l| l.contains(&x["path"]))).cloned().collect() };
    let write = |f: &Path, d: &[u8]| -> Result<()> { if let Some(x) = f.parent() { fs::create_dir_all(x)?; } fs::write(f, d)?; Ok(()) };
    let inc = |d: &mut Value, k: &str, n: i64| { d[k] = (d[k].as_i64().unwrap_or(0) + n).into(); };
    let skip = |d: &mut Value, t: String| d["skipped"].as_array_mut().unwrap().push(t.into());
    let mine: Vec<Value> = templates::list(ws).into_iter().filter(|t| !js::truthy(&t["readonly"])).collect();
    for a in want("agents", &choice["agents"]) {
        if templates::list(ws).iter().any(|t| t["name"] == a["name"]) && !replace { skip(&mut done, format!("agent {}", s(&a["name"]))); continue }
        if let Some(same) = mine.iter().find(|t| t["name"] == a["name"] && t["scope"] == scope) { let _ = fs::remove_file(s(&same["file"])); }
        write(&base.join("agents").join(s(&a["path"]).rsplit('/').next().unwrap_or("")), p.get(&s(&a["path"])).unwrap_or(&[]))?; inc(&mut done, "agents", 1);
    }
    let have_teams = teams::list(ws);
    for t in want("teams", &choice["teams"]) { if have_teams.iter().any(|x| x["name"] == t["name"]) && !replace { skip(&mut done, format!("team {}", s(&t["name"]))); continue } write(&base.join("teams").join(s(&t["path"]).rsplit('/').next().unwrap_or("")), p.get(&s(&t["path"])).unwrap_or(&[]))?; inc(&mut done, "teams", 1); }
    let store = Skills::new(global_dir, &dot.to_string_lossy(), Default::default()); let have_skills: HashSet<String> = store.list().iter().map(|x| s(&x["name"])).collect();
    let sk = want("skills", &choice["skills"]);
    if !sk.is_empty() {
        let root = PathBuf::from(store.ensure_plugin(scope)?); let mut sources = js::read_json(&root.join("sources.json")).filter(Value::is_object).unwrap_or(json!({}));
        for x in sk {
            let name = slug(&s(&x["name"])); if have_skills.contains(&name) && !replace { skip(&mut done, format!("skill {name}")); continue }
            let target = root.join(if x["enabled"] == json!(false) { "disabled" } else { "skills" }).join(&name);
            for d in ["skills", "disabled"] { let _ = fs::remove_dir_all(root.join(d).join(&name)); }
            let pre = format!("{}/", s(&x["path"])); for e in &p.entries { if let Some(rest) = e.0.strip_prefix(&pre) { let mut f = target.clone(); for part in rest.split('/') { f = f.join(part); } write(&f, &e.1)?; } }
            sources[&name] = json!({ "kind": "pack", "pack": p.manifest["name"], "author": s(&p.manifest["author"]), "installedAt": js::iso(js::now()) }); inc(&mut done, "skills", 1);
        }
        fs::write(root.join("sources.json"), serde_json::to_string_pretty(&sources)?)?;
    }
    for (from, info) in c["memory"].as_object().cloned().unwrap_or_default() {
        let to = if choice["memory"].is_object() { s(&choice["memory"][&from]) } else if from == "project" { "project".into() } else { String::new() }; if to.is_empty() { continue }
        let file = if to == "global" { Path::new(global_dir).join("memory").join("global.jsonl") } else { dot.join("memory").join("project.jsonl") };
        let (a, m) = merge_memory(&file, &String::from_utf8_lossy(p.get(&s(&info["path"])).unwrap_or(&[])))?; inc(&mut done, "memory", a + m);
    }
    if !c["outputs"].is_null() && choice["outputs"] != json!(false) { for e in &p.entries { let Some(rest) = e.0.strip_prefix("outputs/") else { continue }; let mut f = dot.join("outputs"); for part in rest.split('/') { f = f.join(part); } if f.exists() && !replace { continue } write(&f, &e.1)?; inc(&mut done, "outputs", 1); } }
    if js::truthy(&choice["settings"]) { for x in c["settings"].as_array().cloned().unwrap_or_default() {
        let n = s(&x).rsplit('/').next().unwrap_or("").to_string(); let f = dot.join(&n);
        if n == "schedules.json" {
            let theirs: Value = serde_json::from_slice(p.get(&s(&x)).unwrap_or(&[])).unwrap_or(json!([])); let mut mine = js::read_json(&f).and_then(|v| v.as_array().cloned()).unwrap_or_default(); let ids: HashSet<String> = mine.iter().map(|m| s(&m["id"])).collect();
            let added: Vec<Value> = theirs.as_array().into_iter().flatten().filter(|t| js::truthy(&t["id"]) && js::truthy(&t["task"]) && !ids.contains(&s(&t["id"]))).map(|t| { let mut t = t.clone(); t["status"] = "paused".into(); t["runs"] = 0.into(); t["last"] = 0.into(); t["lastNote"] = format!("Imported from {}", s(&p.manifest["name"])).into(); t }).collect();
            done["schedules"] = added.len().into(); mine.extend(added); write(&f, serde_json::to_string_pretty(&mine)?.as_bytes())?; continue
        }
        if f.exists() && !replace { skip(&mut done, format!("setting {n}")); continue } write(&f, p.get(&s(&x)).unwrap_or(&[]))?; inc(&mut done, "settings", 1);
    } }
    Ok(done)
}
