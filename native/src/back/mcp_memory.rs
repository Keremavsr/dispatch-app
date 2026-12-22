//! `--mcp memory`: the boss's memory tools (stdio, JSON lines). The tool set follows the official MCP Memory server (create_entities,
//! add_observations, ...) with a scope, plus tiered reads: memory_search (L1) and memory_open (L2). In vault mode the same names read and
//! write the Markdown vault, and the vault-only tools come in. Env: DISPATCH_MEMORY_GLOBAL_DIR, DISPATCH_MEMORY_PROJECT_DIR,
//! DISPATCH_MEMORY_LOG, DISPATCH_AGENT, DISPATCH_MEMORY_SESSION.
use super::{js::{self, lit, text, trim}, memory::{Options, Store}, mcp, vault_tools as vt};
use anyhow::{Result, bail};
use serde_json::{Map, Value, json};
use std::{collections::HashSet, io::{BufRead as _, Write as _}, path::PathBuf, sync::Mutex};

/// A tool: its name, what it is for, what it takes, whether it writes, and whether it always waits for the user.
pub struct Tool { pub name: &'static str, pub about: &'static str, pub takes: Value, pub write: Write }
#[derive(Clone, Copy, PartialEq)] pub enum Write { No, Yes, Ask, WhenApplied }
fn st(d: &str) -> Value { json!({ "type": "string", "description": d }) }
fn en(d: &str, e: &[&str]) -> Value { json!({ "type": "string", "description": d, "enum": e }) }
fn sts(d: &str) -> Value { json!({ "type": "array", "items": { "type": "string" }, "description": d }) }
fn int(d: &str, lo: Option<i64>, hi: Option<i64>) -> Value { let mut v = json!({ "type": "integer", "description": d }); if let Some(l) = lo { v["minimum"] = l.into(); } if let Some(h) = hi { v["maximum"] = h.into(); } v }
fn obj(p: Vec<(&str, Value)>, req: &[&str]) -> Value { json!({ "type": "object", "properties": p.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<Map<_, _>>(), "required": req, "additionalProperties": false }) }
const NOTE: &str = "A preview for the user: one or two short, plain sentences in the user's language (the language they write to you in) saying what will be remembered or forgotten and why it helps later. No ids, dates, paths or code. The user sees it in a popup and approves or skips the change.";
fn fresh() -> Value { json!({ "type": "boolean", "description": "true returns facts again even if this session already got them (e.g. after your context was compacted)." }) }
fn scope_read() -> Value { en("project, global, or omit for both (only scopes the user enabled).", &["project", "global", "all"]) }
fn scope_write() -> Value { en("project (default): facts about this workspace. global: facts true in every workspace, such as user preferences.", &["project", "global"]) }
fn entity() -> Value { obj(vec![("name", st("Stable, short identifier, e.g. \"build-system\" or \"user\". Reuse existing names; search first.")), ("entityType", st("Kind of thing: user, preference, decision, convention, component, gotcha, person, tool...")), ("summary", st("One line (under 120 chars) shown in the boss index. Say the most useful thing.")), ("observations", sts("Atomic facts, one per string. Include the reason for decisions.")), ("pinned", json!({ "type": "boolean", "description": "Pinned entities are shown in full at every boss start. Use rarely." }))], &["name", "entityType", "summary", "observations"]) }
fn relation() -> Value { obj(vec![("from", st("Entity name")), ("to", st("Entity name")), ("relationType", st("Active voice, e.g. \"depends on\", \"owned by\", \"replaces\""))], &["from", "to", "relationType"]) }
fn arr(items: Value) -> Value { json!({ "type": "array", "items": items }) }
fn t(name: &'static str, about: &'static str, takes: Value, write: Write) -> Tool { Tool { name, about, takes, write } }

pub fn tools(vault: bool) -> Vec<Tool> {
    let mut l = vec![
        t("memory_search", "Search Dispatch memory before planning. Returns ranked entities with their one-line summary and only the observations that match (cheap). Use memory_open for everything about an entity.", obj(vec![("query", st("Keywords")), ("scope", scope_read()), ("limit", json!({ "type": "integer", "minimum": 1, "maximum": 25 })), ("fresh", fresh())], &["query"]), Write::No),
        t("memory_open", "Read entities in full: every observation and the relations that touch them.", obj(vec![("names", sts("Entity names")), ("scope", scope_read()), ("fresh", fresh())], &["names"]), Write::No),
        t("memory_overview", "The index you received at start (names and one-line summaries), refreshed. Use after many changes.", obj(vec![], &[]), Write::No),
        t("create_entities", "Create new entities. Existing names are skipped; use add_observations or update_entity for those.", obj(vec![("entities", arr(entity())), ("scope", scope_write()), ("note", st(NOTE))], &["entities"]), Write::Yes),
        t("add_observations", "Add facts to existing entities. Duplicates are ignored.", obj(vec![("observations", arr(obj(vec![("entityName", st("Entity name")), ("contents", sts("New facts"))], &["entityName", "contents"]))), ("scope", scope_write()), ("note", st(NOTE))], &["observations"]), Write::Yes),
        t("update_entity", "Change an entity's summary, type or pinned flag. To replace a wrong fact, delete_observations then add_observations.", obj(vec![("name", st("Entity name")), ("summary", st("New one-line summary")), ("entityType", st("New type")), ("pinned", json!({ "type": "boolean" })), ("scope", scope_write()), ("note", st(NOTE))], &["name"]), Write::Yes),
        t("create_relations", "Connect entities. Both entities must exist in the same scope.", obj(vec![("relations", arr(relation())), ("scope", scope_write()), ("note", st(NOTE))], &["relations"]), Write::Yes),
        t("delete_observations", "Remove outdated or wrong facts (exact text).", obj(vec![("deletions", arr(obj(vec![("entityName", st("Entity name")), ("observations", sts("Exact facts to remove"))], &["entityName", "observations"]))), ("scope", scope_write()), ("note", st(NOTE))], &["deletions"]), Write::Yes),
        t("delete_entities", "Delete entities and their relations.", obj(vec![("entityNames", sts("Entity names")), ("scope", scope_write()), ("note", st(NOTE))], &["entityNames"]), Write::Yes),
        t("delete_relations", "Delete relations.", obj(vec![("relations", arr(relation())), ("scope", scope_write()), ("note", st(NOTE))], &["relations"]), Write::Yes),
    ];
    if !vault { return l }
    let place = || en("project (default): this workspace's project folder. global: the main companion folder.", &["project", "global"]);
    l[0] = t("memory_search", "Search the vault (every project and the main notes) before planning. Returns note sections: path, heading and the matching lines with line numbers. Use memory_open with a path to read a note.", obj(vec![("query", st("Keywords")), ("scope", en("all (default): the whole vault. project: this project only. global: notes outside projects. projects: other projects only.", &["all", "project", "global", "projects"])), ("project", st("Only this project (folder name under projeler/).")), ("kind", st("Only notes of this kind, e.g. lesson, pattern, decision, task.")), ("limit", json!({ "type": "integer", "minimum": 1, "maximum": 25 })), ("fresh", fresh())], &["query"]), Write::No);
    l[1] = t("memory_open", "Read notes by vault path (returns content and sha256, which memory_note_edit needs), or memory entities by name with their facts and relations.", obj(vec![("names", sts("Vault paths such as projeler/x/Kurallar.md, or entity names")), ("scope", scope_read()), ("fresh", fresh())], &["names"]), Write::No);
    l.extend([
        t("memory_note_create", "Create a new Markdown note in the vault. Never overwrites; for an existing note use memory_note_edit.", obj(vec![("path", st("Vault-relative path ending in .md, e.g. projeler/<project>/Olgular.md or knowledge/kavramlar/<topic>.md")), ("content", st("The whole note text, or use meta + body")), ("meta", json!({ "type": "object", "description": "Frontmatter fields, e.g. {\"kind\": \"decision\", \"summary\": \"...\"}" })), ("body", st("Markdown body when meta is given")), ("note", st(NOTE))], &["path"]), Write::Yes),
        t("memory_note_edit", "Change a note: read it with memory_open first and pass its sha256. Each edit replaces text that must occur exactly once; content replaces the whole note. Fails if the note changed meanwhile.", obj(vec![("path", st("Vault-relative path")), ("expected_sha256", json!({ "type": ["string", "null"], "description": "sha256 from memory_open; null only to create a missing note with content" })), ("edits", arr(obj(vec![("old", st("Exact current text, unique in the note")), ("new", st("Replacement"))], &["old", "new"]))), ("content", st("Whole new text instead of edits")), ("note", st(NOTE))], &["path", "expected_sha256"]), Write::Yes),
        t("memory_session_card", "Write or rewrite your card at the top of Last-Session.md (this project by default). One card per session; other cards stay untouched. Use **Karar:** and **Açık:** lines for decisions and open items.", obj(vec![("label", st("Short topic label")), ("body", st("The card text, a few lines")), ("where", place()), ("note", st(NOTE))], &["label", "body"]), Write::Yes),
        t("memory_receipt", "Record the outcome of a finished piece of work in today's daily note (daily/YYYY-MM-DD.md). Retrying with the same event_id and text does nothing.", obj(vec![("summary", st("What was done and the result, plainly. Optionally a last line \"Öğrenilen: <one sentence>\".")), ("refs", sts("Vault notes this outcome relates to (paths)")), ("event_id", st("A stable id for this outcome, so a retry is not recorded twice")), ("project", st("Project name; default this project")), ("note", st(NOTE))], &["summary"]), Write::Yes),
        t("memory_recap", "What was done lately: recorded outcomes of the last days (newest first) and open tasks. Use it for \"what did we do last week\".", obj(vec![("days", int("Days back including today (default 7)", Some(1), Some(366))), ("project", st("Only this project")), ("limit", int("Most outcomes (default 20)", Some(1), Some(100)))], &[]), Write::No),
        t("memory_task", "Create a task (gorevler/<id>.md) or update one. An update names the revision it read and fails if the task changed since.", obj(vec![("action", en("create or update", &["create", "update"])), ("title", st("Task title (create)")), ("status", en("inbox, active, waiting, blocked, done, cancelled", &["inbox", "active", "waiting", "blocked", "done", "cancelled"])), ("due_at", st("YYYY-MM-DD")), ("project", st("Project name")), ("body", st("Details (create)")), ("id", st("Task id (update)")), ("expected_revision", json!({ "type": "integer", "description": "Revision you read (update)" })), ("changes", json!({ "type": "object", "description": "Fields to change (update): title, status, due_at, project, owner, next_action, review_at" })), ("note", st(NOTE))], &["action"]), Write::Yes),
        t("memory_learn", "Save a lesson learned (kind lesson) or a setup worth reusing (kind pattern) to knowledge/. Every other project starts with a line about it.", obj(vec![("title", st("Short title")), ("kind", en("lesson or pattern", &["lesson", "pattern"])), ("summary", st("One line (under 200 characters) other projects see at start")), ("body", st("The details: what, why, when it applies")), ("source", st("Evidence reference without private content")), ("condition", st("When the lesson applies")), ("revisit", st("Evidence that requires review")), ("validity", en("Evidence status", &["current","conflict","needs_review"])), ("review_at", st("Optional review date YYYY-MM-DD")), ("project", st("Project it came from; default this one")), ("note", st(NOTE))], &["title", "summary"]), Write::Yes),
        t("memory_observation", "Suggest an observation about the user (a tendency, a reaction or a correction) with their exact words. Always waits for the user to approve; never write such readings elsewhere.", obj(vec![("type", en("tendency, reaction or correction", &["tendency", "reaction", "correction"])), ("text", st("The observation in one sentence (under 300 characters)")), ("quote", st("The user's exact words it rests on")), ("note", st(NOTE))], &["text", "quote"]), Write::Ask),
        t("memory_triage", "Read-only report: notes due for review (review_at), stale tasks and threads, Last-Session or Threads files over their size limit, and quick notes still waiting in the inbox (unticked lines under \"Gelen kutusu\" in daily/).", obj(vec![("stale_days", int("Days without a dated update that count as stale (default 14)", Some(1), None)), ("inbox_days", int("How many days back to look for unsorted quick notes (default 30)", Some(1), None))], &[]), Write::No),
        t("memory_audit", "Read-only report: pairs of notes that say much the same thing (near duplicates), for merging or retiring.", obj(vec![("threshold", json!({ "type": "number", "description": "Overlap from 0.3 to 1 (default 0.6)" })), ("limit", int("Most pairs (default 20)", Some(1), Some(100)))], &[]), Write::No),
        t("memory_compact", "Move old Last-Session cards or closed Threads topics verbatim to the folder's Arsiv/ until the file fits its limit (3000 / 8000 characters). dry_run (default true) only shows the plan.", obj(vec![("file", en("Last-Session or Threads", &["Last-Session", "Threads"])), ("where", place()), ("dry_run", json!({ "type": "boolean", "description": "false applies the plan" })), ("note", st(NOTE))], &["file"]), Write::WhenApplied),
    ]);
    l
}

/// What the log says a call was about.
fn detail(name: &str, a: &Value) -> String {
    let join = |k: &str, f: &dyn Fn(&Value) -> String, sep: &str| a[k].as_array().into_iter().flatten().map(f).collect::<Vec<_>>().join(sep); let s = |k: &str| text(&a[k]);
    match name {
        "memory_search" => s("query"), "memory_receipt" | "memory_learn" => if s("title").is_empty() { s("summary") } else { s("title") }, "memory_task" => if s("title").is_empty() { s("id") } else { s("title") }, "memory_observation" => s("text"), "memory_session_card" => s("label"),
        n if n.starts_with("memory_note_") || n == "memory_compact" => if s("path").is_empty() { s("file") } else { s("path") }, "memory_open" => join("names", &|x| lit(Some(x)), ", "), "create_entities" => join("entities", &|e| text(&e["name"]), ", "),
        "add_observations" => join("observations", &|o| format!("{}: {}", text(&o["entityName"]), o["contents"].as_array().into_iter().flatten().map(|x| lit(Some(x))).collect::<Vec<_>>().join(" | ")), "; "),
        "delete_observations" => join("deletions", &|o| format!("{}: {}", text(&o["entityName"]), o["observations"].as_array().into_iter().flatten().map(|x| lit(Some(x))).collect::<Vec<_>>().join(" | ")), "; "),
        "delete_entities" => join("entityNames", &|x| lit(Some(x)), ", "), "update_entity" => s("name"), n if n.ends_with("_relations") => join("relations", &|r| format!("{} {} {}", text(&r["from"]), text(&r["relationType"]), text(&r["to"])), "; "), _ => String::new(),
    }
}
/// Required fields the call left out, or (for a write) left as an empty string.
fn missing(schema: &Value, a: &Value, writes: bool) -> Vec<String> {
    schema["required"].as_array().into_iter().flatten().filter_map(|k| { let k = k.as_str()?; let v = a.get(k); let ty: Vec<String> = match &schema["properties"][k]["type"] { Value::Array(l) => l.iter().map(|x| lit(Some(x))).collect(), Value::Null => vec![], x => vec![lit(Some(x))] };
        let gap = match v { None => true, Some(Value::Null) => !ty.iter().any(|t| t == "null"), Some(v) => writes && ty.len() == 1 && ty[0] == "string" && trim(&lit(Some(v))).is_empty() }; gap.then(|| k.to_string()) }).collect()
}

/// Facts this session already got are not sent again unless fresh.
pub struct Server { pub store: Store, agent: String, seen: Mutex<HashSet<String>>, list: Vec<Tool> }
impl Server {
    pub fn new(store: Store, agent: &str) -> Self { let list = tools(store.vault.is_some()); Self { store, agent: agent.into(), seen: Default::default(), list } }
    fn key(a: &str, b: &str, o: &str) -> String { format!("{a}\0{b}\0{o}") }
    fn unseen_search(&self, l: Value, fresh: bool) -> Value {
        let mut seen = self.seen.lock().unwrap();
        l.as_array().cloned().unwrap_or_default().into_iter().map(|mut r| { let field = if r.get("lines").is_some() { "lines" } else { "observations" }; let where_ = if truthy_s(&r["path"]) { text(&r["path"]) } else { text(&r["scope"]) }; let name = if field == "lines" { text(&r["heading"]) } else { text(&r["name"]) };
            let all: Vec<Value> = r[field].as_array().cloned().unwrap_or_default(); let keep: Vec<Value> = if fresh { all.clone() } else { all.iter().filter(|o| !seen.contains(&Self::key(&where_, &name, &lit(Some(o))))).cloned().collect() }; for o in &keep { seen.insert(Self::key(&where_, &name, &lit(Some(o)))); }
            let skipped = all.len() - keep.len(); r[field] = keep.into(); if skipped > 0 { r["alreadyGiven"] = skipped.into(); } r }).collect()
    }
    fn unseen_open(&self, mut out: Value, fresh: bool) -> Value {
        let mut seen = self.seen.lock().unwrap(); let mut any = false;
        let ents: Vec<Value> = out["entities"].as_array().cloned().unwrap_or_default().into_iter().map(|mut e| { let (s, n) = (text(&e["scope"]), text(&e["name"])); let all: Vec<Value> = e["observations"].as_array().cloned().unwrap_or_default(); let keep: Vec<Value> = if fresh { all.clone() } else { all.iter().filter(|o| !seen.contains(&Self::key(&s, &n, &lit(Some(o))))).cloned().collect() }; for o in &all { seen.insert(Self::key(&s, &n, &lit(Some(o)))); } if keep.len() != all.len() { any = true; e["alreadyGiven"] = (all.len() - keep.len()).into(); e["observations"] = keep.into(); } e }).collect();
        out["entities"] = ents.into(); if any { out["note"] = "alreadyGiven counts facts you already received earlier in this session; pass fresh: true to get them again.".into(); } out
    }
    fn run(&self, name: &str, a: &Value) -> Result<Value> {
        let m = &self.store; let v = m.vault.as_ref(); let names: Vec<String> = a["names"].as_array().into_iter().flatten().map(|x| lit(Some(x))).collect(); let fresh = a["fresh"] == json!(true); let ctx = || vt::Ctx { project: m.vault_project(), session: m.session.clone(), expect: None };
        Ok(match name {
            "memory_search" => self.unseen_search(m.search(&lit(Some(&a["query"])), &a["scope"], &a["limit"], &text(&a["project"]), &text(&a["kind"]))?, fresh),
            "memory_open" => self.unseen_open(m.open(&names, &a["scope"])?, fresh),
            "memory_overview" => { let t = text(&m.overview(None, &HashSet::new())?["text"]); (if t.is_empty() { "Memory is empty.".into() } else { t }).into() }
            "create_entities" => { let created = m.writable(&a["scope"])?.create_entities(a["entities"].as_array().map_or(&[][..], |x| x))?; let skipped: Vec<String> = a["entities"].as_array().into_iter().flatten().map(|e| text(&e["name"])).filter(|n| !created.as_array().unwrap().contains(&json!(n))).collect(); json!({ "created": created, "skipped": skipped }) }
            "memory_recap" => vt::recap(v.unwrap(), a)?, "memory_triage" => vt::triage(v.unwrap(), a)?, "memory_audit" => vt::audit(v.unwrap(), a)?,
            "memory_compact" if a["dry_run"] != json!(false) => vt::compact(v.unwrap(), a, &ctx())?,
            n => m.apply(n, a, None)?,
        })
    }
    /// One tools/call: checked, then done, or turned into a suggestion when the user wants to approve writes.
    pub fn call(&self, name: &str, a: &Value) -> Value {
        let tool = self.list.iter().find(|t| t.name == name); let writes = tool.is_some_and(|t| match t.write { Write::No => false, Write::WhenApplied => a["dry_run"] == json!(false), _ => true });
        let mut base = Map::new(); base.insert("by".into(), self.agent.clone().into()); base.insert("tool".into(), name.into()); base.insert("scope".into(), js::or(&a["scope"], &(if writes { "project" } else { "all" }).into()).clone()); base.insert("detail".into(), js::cut(&detail(name, a), 400).into());
        let done = |r: Result<String>| match r { Ok(t) => json!({ "content": [mcp::text(t)] }), Err(e) => json!({ "content": [mcp::text(e.to_string())], "isError": true }) };
        let r: Result<String> = (|| {
            let Some(tool) = tool else { bail!("Unknown tool {name}") }; let gaps = missing(&tool.takes, a, writes); if !gaps.is_empty() { bail!("{name} needs {}. Nothing was saved or suggested; call it again with {} filled in.", gaps.join(", "), if gaps.len() > 1 { "these fields" } else { "this field" }) }
            if writes && tool.write != Write::Ask && self.store.quiet_routine() && !self.store.important(name, a) {
                let note = if truthy_s(&a["note"]) { text(&a["note"]) } else { detail(name, a) }; if let Some(out) = self.store.write_quiet(name, a, &note, &self.agent)? {
                let t = match &out { Value::String(s) => s.clone(), v => v.to_string() }; let mut e = base.clone(); e.insert("ok".into(), true.into()); e.insert("tokens".into(), super::memory::tokens(&t).into()); self.store.record(e); return Ok(t) }
            }
            if writes && (js::truthy(&self.store.settings()["askBeforeSave"]) || tool.write == Write::Ask) {
                let note = if truthy_s(&a["note"]) { text(&a["note"]) } else { detail(name, a) }; let c = self.store.propose(name, a, &note, &self.agent)?; let mut e = base.clone(); e.insert("tool".into(), "proposed".into()); e.insert("detail".into(), js::cut(&text(&c["note"]), 400).into()); e.insert("ok".into(), true.into()); self.store.record(e);
                return Ok(if c["duplicate"] == json!(true) { "The same change is already waiting for the user; do not propose it again." } else { "Not saved yet: the user sees this as a suggestion and decides. Do not repeat it or tell them to approve; carry on with your task." }.into())
            }
            let out = self.run(name, a)?; let t = match &out { Value::String(s) => s.clone(), v => v.to_string() }; let mut e = base.clone(); e.insert("ok".into(), true.into()); e.insert("tokens".into(), super::memory::tokens(&t).into());
            if let Some(n) = out.as_array().map(|l| l.len()).or_else(|| out["entities"].as_array().map(|l| l.len())) { e.insert("results".into(), n.into()); } self.store.record(e); Ok(t)
        })();
        if let Err(e) = &r { let mut x = base; x.insert("ok".into(), false.into()); x.insert("error".into(), e.to_string().into()); self.store.record(x); } done(r)
    }
    pub fn answer(&self, m: &Value) -> Option<Value> {
        let id = m.get("id"); let ok = |r: Value| { let mut o = json!({ "jsonrpc": "2.0" }); if let Some(i) = id { o["id"] = i.clone(); } o["result"] = r; Some(o) };
        match m["method"].as_str().unwrap_or("") {
            "initialize" => ok(json!({ "protocolVersion": js::or(&m["params"]["protocolVersion"], &"2025-06-18".into()), "capabilities": { "tools": {} }, "serverInfo": { "name": "dispatch-memory", "version": "1.0.0" } })),
            "tools/list" => ok(json!({ "tools": self.list.iter().map(|t| json!({ "name": t.name, "description": t.about, "inputSchema": t.takes })).collect::<Vec<_>>() })),
            "tools/call" => ok(self.call(m["params"]["name"].as_str().unwrap_or(""), js::or(&m["params"]["arguments"], &json!({})))), "ping" => ok(json!({})),
            _ => id.map(|i| json!({ "jsonrpc": "2.0", "id": i, "error": { "code": -32601, "message": "Method not found" } })),
        }
    }
}
fn truthy_s(v: &Value) -> bool { js::truthy(v) }
pub fn from_env() -> Result<Server> {
    let env = |k: &str| std::env::var(k).ok().filter(|x| !x.is_empty()); let store = Store::new(Options { global_dir: env("DISPATCH_MEMORY_GLOBAL_DIR").map(PathBuf::from).unwrap_or_else(|| js::home().join(".dispatch")), project_dir: env("DISPATCH_MEMORY_PROJECT_DIR").map(PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap_or_default().join(".dispatch")), log: env("DISPATCH_MEMORY_LOG").map(PathBuf::from), watch_vault: true, session: String::new() })?;
    Ok(Server::new(store, &env("DISPATCH_AGENT").unwrap_or_else(|| "boss".into())))
}
/// Serves until the CLI closes the line, one call at a time.
pub fn serve() -> i32 {
    let s = match from_env() { Ok(s) => s, Err(e) => { eprintln!("{e}"); return 1 } }; let mut out = std::io::stdout();
    for l in std::io::stdin().lock().split(b'\n').map_while(Result::ok) { let Ok(m) = serde_json::from_slice::<Value>(&l) else { continue }; if let Some(r) = s.answer(&m) { let _ = writeln!(out, "{r}"); let _ = out.flush(); } } 0
}
