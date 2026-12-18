//! The boss's memory: two knowledge graphs (project and global), settings, tiered reads and an activity log. L0 is names and one-line
//! summaries in the boss prompt within a token budget, L1 memory_search (only the facts that match), L2 memory_open (everything).
//! Idea from OpenViking's L0/L1/L2 context, no code taken. Vault mode (off by default): one Markdown folder holds the memory of every
//! project (vault.rs, vault_context.rs); with it off everything behaves as before it existed.
use super::{js::{self, len, lit, text, trim, truthy}, memory_graph::{Graph, Lock, Memory}, vault::{self, Vault}, vault_context, vault_tools::{self as vt, Ctx, base36_of}};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{collections::HashSet, fs, io::Write as _, path::{Path, PathBuf}, sync::{Arc, LazyLock}};

pub const SCOPES: [&str; 2] = ["project", "global"];
fn global_defaults() -> Map<String, Value> { json!({ "globalEnabled": true, "autoInject": true, "bossCanWrite": true, "askBeforeSave": true, "budgetTokens": 1200, "disableProviderMemory": true, "vaultEnabled": false, "vaultPath": "", "vaultCompanionDir": "Ana", "vaultBudgetTokens": 3000, "sharedBudgetTokens": 400, "secretFilter": true, "vaultLastManifest": "" }).as_object().unwrap().clone() }
fn project_defaults() -> Map<String, Value> { json!({ "projectEnabled": true, "includeGlobal": true, "vaultProject": "", "instructionBlock": false }).as_object().unwrap().clone() }
pub fn tokens(t: &str) -> usize { len(t).div_ceil(4) }
fn words(s: &str) -> Vec<String> { static W: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}_]+").unwrap()); W.find_iter(&s.to_lowercase()).map(|m| m.as_str().into()).collect() }
fn read_obj(f: &Path) -> Map<String, Value> { match js::read_json(f) { Some(Value::Object(o)) => o, _ => Map::new() } }
fn clamp_tokens(v: &Value) -> Value { let n = vt::number(v); let n = if n.is_nan() { 0. } else { n }; vt::jnum(n.round().clamp(0., 20000.)) }

pub struct Store { pub global_dir: PathBuf, pub project_dir: PathBuf, log: Option<PathBuf>, pub vault: Option<Arc<Vault>>, pub session: String, here: PathBuf, files: [PathBuf; 2], settings_files: [PathBuf; 2], pub candidates_file: PathBuf }
pub struct Options { pub global_dir: PathBuf, pub project_dir: PathBuf, pub log: Option<PathBuf>, pub watch_vault: bool, pub session: String }
impl Store {
    pub fn new(o: Options) -> Result<Self> {
        let files = [o.project_dir.join("memory").join("project.jsonl"), o.global_dir.join("memory").join("global.jsonl")]; let settings_files = [o.project_dir.join("memory-project.json"), o.global_dir.join("memory-global.json")];
        let mut s = Self { here: o.project_dir.parent().map(Path::to_path_buf).unwrap_or_default(), candidates_file: o.project_dir.join("memory-candidates.json"), global_dir: o.global_dir, project_dir: o.project_dir, log: o.log.filter(|l| !l.as_os_str().is_empty()), vault: None, session: String::new(), files, settings_files };
        let first = s.settings(); s.session = if o.session.is_empty() { std::env::var("DISPATCH_MEMORY_SESSION").ok().filter(|x| !x.is_empty()).unwrap_or_else(|| js::hex(4)) } else { o.session };
        // Read once per store: the boss's memory server lives for one session.
        if truthy(&first["vaultEnabled"]) && truthy(&first["vaultPath"]) { s.vault = Some(vault::open(&vault::Options { root: text(&first["vaultPath"]), state_dir: s.global_dir.clone(), companion: { let c = text(&first["vaultCompanionDir"]); if c.is_empty() { "Ana".into() } else { c } }, no_secret_filter: first["secretFilter"] == json!(false), watch: o.watch_vault })?); }
        Ok(s)
    }
    pub fn settings(&self) -> Value { let mut m = global_defaults(); m.extend(read_obj(&self.settings_files[1])); m.extend(project_defaults()); m.extend(read_obj(&self.settings_files[0])); m.into() }
    pub fn save_settings(&self, patch: &Value) -> Result<Value> {
        let mut next = self.settings(); for (k, v) in patch.as_object().into_iter().flatten() { next[k] = v.clone(); } for k in ["budgetTokens", "vaultBudgetTokens", "sharedBudgetTokens"] { next[k] = clamp_tokens(&next[k]); }
        next["vaultPath"] = trim(&text(&next["vaultPath"])).into(); next["vaultCompanionDir"] = { let c = trim(&text(&next["vaultCompanionDir"])).to_string(); if c.is_empty() { "Ana".into() } else { c.into() } }; next["vaultProject"] = trim(&text(&next["vaultProject"])).into();
        for (f, keys) in [(&self.settings_files[1], global_defaults()), (&self.settings_files[0], project_defaults())] { let pick: Map<String, Value> = keys.keys().map(|k| (k.clone(), next.get(k).cloned().unwrap_or(Value::Null))).collect(); if let Some(d) = f.parent() { fs::create_dir_all(d)?; } fs::write(f, serde_json::to_string_pretty(&pick)?)?; }
        Ok(next)
    }
    /// A workspace has project memory in a vault only when it is mapped to a vault project.
    pub fn vault_project(&self) -> String { trim(&text(&self.settings()["vaultProject"])).into() }
    fn unmapped() -> anyhow::Error { anyhow!("This workspace is not mapped to a vault project yet. Map it in Dispatch: Settings > Vault > This workspace in the vault.") }
    pub fn graph_of(&self, scope: &str) -> Result<Box<dyn Memory>> {
        let g = scope == "global"; Ok(match &self.vault { Some(v) => Box::new(v.graph(&if g { v.companion.clone() } else { let p = self.vault_project(); if p.is_empty() { return Err(Self::unmapped()) } Vault::project_dir(&p) })), None => Box::new(Graph::new(&self.files[usize::from(g)])) })
    }
    pub fn enabled(&self, scope: &str) -> bool { let s = self.settings(); if scope == "project" { truthy(&s["projectEnabled"]) && (self.vault.is_none() || !self.vault_project().is_empty()) } else { truthy(&s["globalEnabled"]) && truthy(&s["includeGlobal"]) } }
    pub fn active(&self) -> Vec<&'static str> { SCOPES.into_iter().filter(|s| self.enabled(s)).collect() }
    pub fn scopes_for(&self, scope: &Value) -> Result<Vec<&'static str>> {
        let s = match scope { Value::Null => "", Value::String(s) => s.as_str(), v => return Err(anyhow!("Unknown memory scope \"{}\". Use project or global.", lit(Some(v)))) };
        if s.is_empty() || s == "all" { return Ok(self.active()) } let Some(s) = SCOPES.into_iter().find(|x| *x == s) else { bail!("Unknown memory scope \"{s}\". Use project or global.") };
        if s == "project" && self.vault.is_some() && self.vault_project().is_empty() { return Err(Self::unmapped()) } if !self.enabled(s) { bail!("{s} memory is turned off in Dispatch settings.") } Ok(vec![s])
    }
    fn can_write(&self) -> Result<()> { if !truthy(&self.settings()["bossCanWrite"]) { bail!("Memory is read-only: the user turned off \"Boss can write\" in Dispatch settings.") } Ok(()) }
    pub fn writable(&self, scope: &Value) -> Result<Box<dyn Memory>> { let s = self.scopes_for(&if scope.is_null() { "project".into() } else { scope.clone() })?[0]; self.can_write()?; self.graph_of(s) }
    /// In vault mode nothing that looks like a secret reaches the log, not even a refused write.
    pub fn record(&self, mut entry: Map<String, Value>) {
        let Some(log) = &self.log else { return }; if let Some(v) = &self.vault { for k in ["detail", "error"] { if let Some(x) = entry.get(k).filter(|x| !x.is_null()) { let m = v.mask(&lit(Some(x))); entry.insert(k.into(), m.into()); } } }
        let mut line = Map::new(); line.insert("t".into(), js::iso(js::now()).into()); for (k, x) in entry { line.insert(k, x); } if let Some(d) = log.parent() { let _ = fs::create_dir_all(d); } if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(log) { let _ = writeln!(f, "{}", Value::Object(line)); }
    }
    pub fn activity(&self, limit: usize) -> Vec<Value> { let Some(t) = self.log.as_ref().and_then(|l| js::read_text(l)) else { return vec![] }; let l: Vec<&str> = t.split('\n').filter(|x| !x.is_empty()).collect(); l[l.len().saturating_sub(limit)..].iter().filter_map(|x| serde_json::from_str(x).ok()).rev().collect() }

    // ── Suggestions: with askBeforeSave on, a boss write waits here until the user approves it ──
    fn read_candidates(&self) -> Vec<Value> { js::read_json(&self.candidates_file).and_then(|v| v["items"].as_array().cloned()).unwrap_or_default() }
    fn with_candidates<T>(&self, f: impl FnOnce(&mut Vec<Value>) -> Result<T>) -> Result<T> {
        let mut lock = self.candidates_file.as_os_str().to_owned(); lock.push(".lock"); let _held = Lock::normal(Path::new(&lock))?; let mut items = self.read_candidates(); let out = f(&mut items)?;
        let tmp = PathBuf::from(format!("{}.{}.tmp", self.candidates_file.display(), std::process::id())); if let Some(d) = tmp.parent() { fs::create_dir_all(d)?; } fs::write(&tmp, serde_json::to_string_pretty(&json!({ "items": items }))?)?; fs::rename(&tmp, &self.candidates_file)?; Ok(out)
    }
    pub fn candidates(&self) -> Vec<Value> { self.read_candidates().into_iter().filter(|c| c["status"] == "pending").collect() }
    fn ctx(&self, c: Option<&Value>) -> Ctx { Ctx { project: self.vault_project(), session: c.map(|c| text(&c["session"])).filter(|s| !s.is_empty()).unwrap_or_else(|| self.session.clone()), expect: c.and_then(|c| c["pre"].as_object().cloned()) } }
    fn vault_write(tool: &str) -> bool { ["memory_note_create", "memory_note_edit", "memory_session_card", "memory_receipt", "memory_task", "memory_learn", "memory_observation", "memory_compact"].contains(&tool) }
    fn entity_write(tool: &str) -> bool { ["create_entities", "add_observations", "update_entity", "create_relations", "delete_observations", "delete_entities", "delete_relations"].contains(&tool) }
    /// Which vault and project a suggestion was made in; approving it anywhere else is refused.
    fn pin(&self) -> Option<Value> { self.vault.as_ref().map(|v| json!({ "vault": v.real_root().to_lowercase(), "project": self.vault_project() })) }
    /// c: the suggestion being approved, None for a direct write.
    pub fn apply(&self, tool: &str, a: &Value, c: Option<&Value>) -> Result<Value> {
        if let Some(c) = c.filter(|c| self.vault.is_some() || truthy(&c["pin"])) { let now = self.pin(); if !truthy(&c["pin"]) || now.as_ref().is_none_or(|n| n["vault"] != c["pin"]["vault"] || n["project"] != c["pin"]["project"]) { bail!("The vault folder or this workspace's vault project changed after this suggestion; nothing was written. Skip it.") } if tool == "memory_compact" && !truthy(&c["pre"]) { bail!("This compaction suggestion does not say which file it was made for; nothing was moved. Skip it.") } }
        if let Some(v) = self.vault.as_ref().filter(|_| Self::vault_write(tool)) {
            self.can_write()?; let x = self.ctx(c);
            return match tool { "memory_note_create" => vt::note_create(v, a), "memory_note_edit" => vt::note_edit(v, a), "memory_session_card" => vt::session_card(v, a, &x), "memory_receipt" => vt::receipt(v, a, &x), "memory_task" => vt::task(v, a, &x), "memory_learn" => vt::learn(v, a, &x), "memory_observation" => vt::observation(v, a), _ => { let mut a = a.clone(); a["dry_run"] = false.into(); vt::compact(v, &a, &x) } };
        }
        if !Self::entity_write(tool) { bail!("Unknown memory write {tool}") } let g = self.writable(&a["scope"])?; let list = |k: &str| a[k].as_array().cloned().unwrap_or_default();
        match tool { "create_entities" => g.create_entities(&list("entities")), "add_observations" => g.add_observations(&list("observations")), "update_entity" => g.update_entity(&text(&a["name"]), a), "create_relations" => g.create_relations(&list("relations")), "delete_observations" => g.delete_observations(&list("deletions")), "delete_entities" => g.delete_entities(&list("entityNames").iter().map(|x| lit(Some(x))).collect::<Vec<_>>()), _ => g.delete_relations(&list("relations")) }
    }
    pub fn propose(&self, tool: &str, args: &Value, note: &str, by: &str) -> Result<Value> {
        let vw = self.vault.is_some() && Self::vault_write(tool); if !vw && !Self::entity_write(tool) { bail!("Unknown memory write {tool}") } if vw { self.can_write()?; } else { self.writable(&args["scope"])?; }
        if let Some(v) = &self.vault { v.check_secrets(&args.to_string())?; v.check_secrets(note)?; } let mut clean = args.clone(); if let Some(o) = clean.as_object_mut() { o.shift_remove("note"); } let key = json!([tool, clean]);
        // computed outside the lock: compaction must archive exactly the text the user was shown
        let pre = if tool == "memory_compact" && let Some(v) = &self.vault { let r = v.read(&vt::compact_target(v, &clean, &self.ctx(None))?)?; Some(json!({ r.path: r.sha256 })) } else { None };
        self.with_candidates(|items| {
            if let Some(same) = items.iter().find(|c| c["status"] == "pending" && json!([c["tool"], c["args"]]) == key) { let mut s = same.clone(); s["duplicate"] = true.into(); return Ok(s) }
            if trim(note).is_empty() { bail!("Give a note: one or two plain sentences telling the user what will be remembered and why it helps later.") }
            if items.iter().any(|c| c["status"] == "rejected" && json!([c["tool"], c["args"]]) == key) { bail!("The user already skipped this exact suggestion. Do not propose it again.") }
            let waiting = items.iter().filter(|c| c["status"] == "pending").count(); if waiting >= 3 { bail!("{waiting} memory suggestions already wait for the user. Do not add more until they decide; fold anything important into one later write.") }
            let id = format!("{}{}", base36_of(js::now()), js::random(4).iter().map(|b| b"0123456789abcdefghijklmnopqrstuvwxyz"[*b as usize % 36] as char).collect::<String>());
            let mut c = json!({ "id": id, "t": js::iso(js::now()), "by": by, "tool": tool, "scope": js::or(&clean["scope"], &"project".into()), "note": js::cut(trim(note), 300), "args": clean, "status": "pending" });
            if self.vault.is_some() { c["session"] = self.session.clone().into(); c["pin"] = self.pin().unwrap_or_default(); if let Some(p) = &pre { c["pre"] = p.clone(); } }
            items.push(c.clone()); let decided: Vec<String> = items.iter().filter(|x| x["status"] != "pending").map(|x| text(&x["id"])).collect(); if decided.len() > 50 { let gone: HashSet<&String> = decided[..decided.len() - 50].iter().collect(); items.retain(|x| x["status"] == "pending" || !gone.contains(&text(&x["id"]))); } Ok(c)
        })
    }
    /// approve: the write is made, then marked; a failed write stays pending and the error goes to the caller.
    pub fn resolve(&self, id: &str, approve: bool) -> Result<Value> {
        self.with_candidates(|items| {
            let c = items.iter_mut().find(|x| x["id"] == json!(id) && x["status"] == "pending").ok_or_else(|| anyhow!("This suggestion was already handled."))?; let note = js::cut(&text(&c["note"]), 400);
            let mut e = Map::new(); if approve { self.apply(&text(&c["tool"]), &c["args"].clone(), Some(&c.clone()))?; e.insert("by".into(), format!("{} (you approved)", text(&c["by"])).into()); e.insert("tool".into(), c["tool"].clone()); } else { e.insert("by".into(), "you".into()); e.insert("tool".into(), "rejected".into()); }
            e.insert("scope".into(), c["scope"].clone()); e.insert("detail".into(), note.into()); e.insert("ok".into(), true.into()); self.record(e);
            c["status"] = if approve { "saved" } else { "rejected" }.into(); c["decidedAt"] = js::iso(js::now()).into(); Ok(c.clone())
        })
    }

    // ── Reads ──
    /// An unmapped workspace in vault mode simply has no project entries.
    pub fn graph(&self, scope: &str) -> Result<Value> { if scope == "project" && self.vault.is_some() && self.vault_project().is_empty() { return Ok(json!({ "entities": [], "relations": [] })) } self.graph_of(scope)?.read() }
    /// Read straight from the file for the boss prompt.
    pub fn entities_sync(&self, scope: &str) -> Vec<Value> {
        let Some(t) = js::read_text(&self.files[usize::from(scope == "global")]) else { return vec![] };
        t.split('\n').filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|r| r["type"] == "entity" && r["name"].is_string() && r["observations"].is_array())
            .map(|r| json!({ "name": r["name"], "entityType": if r["entityType"].is_null() { String::new() } else { lit(Some(&r["entityType"])) }, "observations": r["observations"].as_array().unwrap().iter().map(|o| lit(Some(o))).collect::<Vec<_>>(), "summary": js::or(&r["summary"], &"".into()), "pinned": truthy(&r["pinned"]), "updatedAt": js::or(&r["updatedAt"], &"".into()), "scope": scope })).collect()
    }
    pub fn all(&self) -> Vec<Value> { self.active().into_iter().flat_map(|s| self.entities_sync(s)).collect() }
    /// L0: pinned entities with all their facts, then one line each, newest first. In vault mode the vault's opening text.
    pub fn overview(&self, budget: Option<f64>, loaded: &HashSet<String>) -> Result<Value> {
        let s = self.settings();
        if let Some(v) = &self.vault { let o = vault_context::build(v, &self.vault_project(), vt::number(&s["vaultBudgetTokens"]), vt::number(&s["sharedBudgetTokens"]), loaded)?; return Ok(json!({ "text": o.text, "shown": o.files.len(), "total": o.files.len() + o.loaded.len(), "tokens": o.tokens, "shared": { "shown": o.shown, "total": o.total }, "loaded": o.loaded })) }
        let budget = budget.unwrap_or_else(|| vt::number(&s["budgetTokens"])); let items = self.all(); if items.is_empty() { return Ok(json!({ "text": "", "shown": 0, "total": 0, "tokens": 0 })) }
        let tag = |e: &Value| format!("{}{}", text(&e["entityType"]), if e["scope"] == "global" { ", global" } else { "" }); let facts = |e: &Value| e["observations"].as_array().unwrap().iter().map(|o| lit(Some(o))).collect::<Vec<_>>();
        let line = |e: &Value| { let f = facts(e); format!("- {} [{}]: {}{}\n", text(&e["name"]), tag(e), [text(&e["summary"]), f.first().cloned().unwrap_or_default()].into_iter().find(|x| !x.is_empty()).unwrap_or_default(), if f.len() > 1 { format!(" ({} facts)", f.len()) } else { String::new() }) };
        let full = |e: &Value| format!("- {} [{}] (pinned){}\n{}\n", text(&e["name"]), tag(e), if text(&e["summary"]).is_empty() { String::new() } else { format!(": {}", text(&e["summary"])) }, facts(e).iter().map(|o| format!("  - {o}")).collect::<Vec<_>>().join("\n"));
        let mut rest: Vec<&Value> = items.iter().filter(|e| e["pinned"] != true).collect(); rest.sort_by(|a, b| js::compare(&text(&b["updatedAt"]), &text(&a["updatedAt"]))); let (mut body, mut shown) = (String::new(), 0);
        for e in items.iter().filter(|e| e["pinned"] == true).chain(rest) { let entry = if e["pinned"] == true { full(e) } else { line(e) }; if tokens(&(body.clone() + &entry)) as f64 > budget { continue } body += &entry; shown += 1; }
        let left = items.len() - shown; let t = format!("\n## Dispatch memory\n{body}{}", if left > 0 { format!("{left} more entries not listed; memory_search finds them.\n") } else { String::new() }); Ok(json!({ "text": t, "shown": shown, "total": items.len(), "tokens": tokens(&t) }))
    }
    /// L1: BM25 over name, type, summary and facts; only the facts that match come back.
    pub fn search(&self, query: &str, scope: &Value, limit: &Value, project: &str, kind: &str) -> Result<Value> {
        if self.vault.is_some() { return self.vault_search(query, scope, limit, project, kind) } let mut terms: Vec<String> = vec![]; for w in words(query) { if !terms.contains(&w) { terms.push(w); } }
        let mut docs = vec![]; for s in self.scopes_for(scope)? { for e in self.graph(s)?["entities"].as_array().cloned().unwrap_or_default() { let mut all = vec![text(&e["name"]), text(&e["entityType"]), text(&e["summary"])]; all.extend(e["observations"].as_array().into_iter().flatten().map(|o| lit(Some(o)))); let w = words(&all.join(" ")); docs.push((e, s, w)); } }
        if terms.is_empty() { return Ok(json!([])) } let avg = docs.iter().map(|d| d.2.len()).sum::<usize>() as f64 / docs.len().max(1) as f64; let df: Vec<usize> = terms.iter().map(|t| docs.iter().filter(|d| d.2.contains(t)).count()).collect(); let n = docs.len() as f64;
        let mut scored: Vec<(f64, usize)> = docs.iter().enumerate().map(|(i, d)| { let mut score = 0.; for (t, df) in terms.iter().zip(&df) { let tf = d.2.iter().filter(|w| *w == t).count() as f64; if tf == 0. { continue } let idf = (1. + (n - *df as f64 + 0.5) / (*df as f64 + 0.5)).ln(); score += idf * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * d.2.len() as f64 / if avg == 0. { 1. } else { avg })); } if words(&text(&d.0["name"])).iter().any(|w| terms.contains(w)) { score *= 1.5; } (score, i) }).filter(|x| x.0 > 0.).collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0)); scored.truncate(vt::clamp(limit, 6., 1., 25.) as usize);
        Ok(scored.into_iter().map(|(_, i)| { let (e, s, _) = &docs[i]; let mut hits: Vec<(String, usize)> = e["observations"].as_array().into_iter().flatten().map(|o| lit(Some(o))).map(|o| { let k = words(&o).iter().filter(|w| terms.contains(w)).count(); (o, k) }).filter(|x| x.1 > 0).collect(); hits.sort_by(|a, b| b.1.cmp(&a.1)); json!({ "name": e["name"], "scope": s, "entityType": e["entityType"], "summary": e["summary"], "observations": hits.into_iter().take(3).map(|x| x.0).collect::<Vec<_>>(), "totalObservations": e["observations"].as_array().map_or(0, |a| a.len()) }) }).collect())
    }
    /// Every note of the vault; project narrows to the bound project, global to notes outside projects.
    fn vault_search(&self, query: &str, scope: &Value, limit: &Value, project: &str, kind: &str) -> Result<Value> {
        let v = self.vault.as_ref().unwrap(); let sc: Vec<&str> = if scope == "projects" { vec!["projects"] } else { self.scopes_for(scope)? }; let mine = self.vault_project().to_lowercase();
        let label = |p: &str| if p.is_empty() { "global" } else if p.to_lowercase() == mine { "project" } else { "projects" }; let allowed: Vec<&str> = if scope == "projects" { vec!["projects"] } else if sc.len() == 1 { sc.clone() } else { [&sc[..], &["projects"]].concat() };
        let n = vt::clamp(limit, 6., 1., 25.) as usize; let only = |x: &vault::Note| allowed.contains(&label(&x.project)); let bound = if project.is_empty() && sc.len() == 1 && sc[0] == "project" { self.vault_project() } else { project.to_string() };
        let hits = v.search(query, &vault::Search { project: &bound, kind, limit: n, filter: if project.is_empty() { Some(&only) } else { None } })?;
        Ok(hits.into_iter().map(|mut h| { let l = label(h["project"].as_str().unwrap_or("")); h["scope"] = l.into(); h }).collect())
    }
    /// L2: whole entities and every relation touching them. In vault mode a note path gives the note and its sha256.
    pub fn open(&self, names: &[String], scope: &Value) -> Result<Value> {
        let is_path = |n: &str| n.contains(['/', '\\']) || n.to_lowercase().ends_with(".md"); let mut out = json!({ "entities": [], "relations": [] }); let mut names = names.to_vec();
        if let Some(v) = &self.vault { let paths: Vec<&String> = names.iter().filter(|n| is_path(n)).collect(); if !paths.is_empty() { out["notes"] = paths.iter().map(|p| v.read(p).map(|r| r.value())).collect::<Result<Vec<_>>>()?.into(); } names.retain(|n| !is_path(n)); if names.is_empty() { return Ok(out) } }
        for s in self.scopes_for(scope)? {
            let g = self.graph(s)?; let found: Vec<&Value> = g["entities"].as_array().into_iter().flatten().filter(|e| names.contains(&text(&e["name"]))).collect(); let set: HashSet<String> = found.iter().map(|e| text(&e["name"])).collect();
            for e in found { let mut e = e.clone(); e["scope"] = s.into(); out["entities"].as_array_mut().unwrap().push(e); }
            for r in g["relations"].as_array().into_iter().flatten().filter(|r| set.contains(&text(&r["from"])) || set.contains(&text(&r["to"]))) { let mut r = r.clone(); r["scope"] = s.into(); out["relations"].as_array_mut().unwrap().push(r); }
        } Ok(out)
    }
    /// The memory part of the boss prompt. provider claude: the vault files CLAUDE.md already @imports are not repeated.
    pub fn prompt_text(&self, provider: &str, home: &str) -> Result<String> {
        let s = self.settings(); let ask = if truthy(&s["askBeforeSave"]) { " Memory writes are suggestions: the user sees each one in a popup and approves or skips it, so give every write a short note in the language the user writes in and save only what is worth asking about." } else { "" }; let ro = if truthy(&s["bossCanWrite"]) { "" } else { ", read-only" };
        let Some(v) = &self.vault else { return Ok(format!("{}\nDispatch memory is on ({}{ro}). Use the memory_* tools from the dispatch_memory server for all long-term memory, never your own built-in memory or memory files.{ask}", if truthy(&s["autoInject"]) { text(&self.overview(None, &HashSet::new())?["text"]) } else { String::new() }, self.active().join(" + "))) };
        let loaded = if provider == "claude" { vault_context::claude_imports(&[js::join(home, ".claude\\CLAUDE.md"), js::join(&self.here.to_string_lossy(), "CLAUDE.md"), js::join(&self.here.to_string_lossy(), "CLAUDE.local.md")], home) } else { HashSet::new() }; let p = self.vault_project();
        Ok(format!("{}\nDispatch memory is on: one Markdown vault for every project ({}; {}{ro}). Use the memory_* tools from the dispatch_memory server for all long-term memory, never your own built-in memory or memory files. memory_search searches the whole vault (scope project for this project only), memory_open reads notes by path with their sha256, memory_note_edit changes a note against that sha256. Rules for one project go in that project's Kurallar.md, tagged [kapsam: <project>] if they sit in {}/Kurallar.md. Record a lesson learned or a setup worth reusing with memory_learn: every other project sees it. At the end of meaningful work, update your Last-Session card with memory_session_card, then record the outcome with memory_receipt. Never write passwords, tokens or keys into memory.{ask}",
            if truthy(&s["autoInject"]) { text(&self.overview(None, &loaded)?["text"]) } else { String::new() }, v.root, if p.is_empty() { "this workspace is not mapped to a vault project, so only the main notes and other projects apply".to_string() } else { format!("this workspace is project \"{p}\"") }, v.companion))
    }
}
