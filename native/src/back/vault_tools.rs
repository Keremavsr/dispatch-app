//! The work behind the boss's memory_* tools in vault mode: notes, the Last-Session card, outcome records (receipts), recap, tasks,
//! lessons, observations, and the read-only triage and audit reports. Adapted from avenoxai/avenoxbeyin (MIT); no code taken.
use super::{js::{self, cut, len, lit, text, trim, truthy}, vault::{Vault, fold, frontmatter, parse_note, sha256, terms}, vault_capture, vault_context::active_part};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, fs, sync::LazyLock};
macro_rules! re { ($p:expr) => {{ static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).unwrap()); &*R }}; }
pub const LIMITS: [(&str, usize); 2] = [("Last-Session.md", 3000), ("Threads.md", 8000)];
/// Who is asking: the bound project, the session, and for a compaction the file it was suggested for.
#[derive(Default, Clone)] pub struct Ctx { pub project: String, pub session: String, pub expect: Option<Map<String, Value>> }

/// The local day and minute of a moment.
pub fn stamp(ms: i64) -> (String, String) { let z = jiff::Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system()); (z.strftime("%Y-%m-%d").to_string(), z.strftime("%H:%M").to_string()) }
pub fn today() -> String { stamp(js::now()).0 }
pub fn days_ago(n: f64) -> String { stamp(js::now() - (n * 86_400_000.) as i64).0 }
pub fn slug(s: &str) -> String { let f = fold(s); let t = re!(r"[^a-z0-9]+").replace_all(&f, "-"); let t = cut(t.trim_matches('-'), 60); if t.is_empty() { "not".into() } else { t } }
/// JavaScript's Number(): NaN for what is not a number.
pub fn number(v: &Value) -> f64 { match v { Value::Number(n) => n.as_f64().unwrap_or(f64::NAN), Value::Bool(b) => f64::from(u8::from(*b)), Value::Null => 0., Value::String(s) => { let t = trim(s); if t.is_empty() { 0. } else { t.parse().unwrap_or(f64::NAN) } } _ => f64::NAN } }
/// Number(v) || d, held between lo and hi.
pub fn clamp(v: &Value, d: f64, lo: f64, hi: f64) -> f64 { let n = number(v); (if n.is_nan() || n == 0. { d } else { n }).max(lo).min(hi) }
/// A number as JavaScript writes it in JSON.
pub fn jnum(n: f64) -> Value { if n.fract() == 0. && n.abs() < 9e15 { (n as i64).into() } else { n.into() } }
fn s(a: &Value, k: &str) -> String { text(&a[k]) }
fn req(v: &Value, what: &str) -> Result<String> { let t = if v.is_null() { String::new() } else { lit(Some(v)) }; let t = trim(&t); if t.is_empty() { bail!("{what} is required.") } Ok(t.into()) }
pub fn date_in(s: &str) -> String { re!(r"[0-9]{4}-[0-9]{2}-[0-9]{2}").find(s).map(|m| m.as_str().into()).unwrap_or_default() }
fn meta_text(m: &Map<String, Value>, k: &str) -> String { m.get(k).map(text).unwrap_or_default() }
pub fn folder_for(v: &Vault, place: &str, project: &str) -> Result<String> { if place == "global" { return Ok(v.companion.clone()) } if trim(project).is_empty() { bail!("This workspace is not mapped to a vault project yet; use where: global, or map it in Settings > Vault.") } Ok(Vault::project_dir(project)) }
fn merge(a: Value, b: Value) -> Value { let mut o = a.as_object().cloned().unwrap_or_default(); for (k, x) in b.as_object().cloned().unwrap_or_default() { o.insert(k, x); } o.into() }
fn lf(t: &str) -> String { t.replace("\r\n", "\n") }
fn crlf_like(was: &str, t: String) -> String { if was.contains("\r\n") { t.replace('\n', "\r\n") } else { t } }
fn content(v: &Vault, rel: &str) -> Result<Option<String>> { Ok(v.read(rel)?.content) }

pub fn note_create(v: &Vault, a: &Value) -> Result<Value> {
    let p = req(&a["path"], "path")?; let t = if !a["content"].is_null() { lit(Some(&a["content"])) } else { let m = a["meta"].as_object().cloned().unwrap_or_default(); format!("{}{}", if m.is_empty() { String::new() } else { frontmatter(&m) }, s(a, "body")) }; v.create(&p, &t)
}
pub fn note_edit(v: &Vault, a: &Value) -> Result<Value> { let p = req(&a["path"], "path")?; v.edit(&p, a["expected_sha256"].as_str(), &a["edits"], (!a["content"].is_null()).then(|| lit(Some(&a["content"]))).as_deref()) }

/// One card per session at the top of Last-Session.md, rewritten in place; other sessions' cards are never touched.
pub fn session_card(v: &Vault, a: &Value, c: &Ctx) -> Result<Value> {
    let body = req(&a["body"], "body")?; let label = cut(&req(&a["label"], "label")?.replace(['·', '\n'], " "), 60);
    let sid = { let x: String = or_s(&s(a, "session"), &c.session).chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect(); let x = cut(&x, 8); if x.is_empty() { "boss".into() } else { x } };
    let rel = format!("{}/Last-Session.md", folder_for(v, &s(a, "where"), &c.project)?); let (day, time) = stamp(js::now()); let card = format!("## {day} {time} · {label} · {sid}\n{}\n", trim(&body)); v.check_secrets(&body)?;
    v.locked(|| {
        let cur = v.read(&rel)?; let Some(was) = cur.content else { return v.edit_now(&rel, None, &Value::Null, Some(&format!("# Last-Session\n\n{card}"))) }; let t = lf(&was); let lines: Vec<&str> = t.split('\n').collect(); let card_lines: Vec<&str> = card.trim_end().split('\n').collect();
        let mine = lines.iter().position(|l| l.starts_with("## ") && l.trim_end_matches(js::space).ends_with(&format!("· {sid}")));
        let next = match mine {
            Some(m) => { let end = lines.iter().enumerate().position(|(i, l)| i > m && l.starts_with("## ")).unwrap_or(lines.len()); [&lines[..m], &card_lines[..], &[""], &lines[end..]].concat().join("\n") }
            None => match lines.iter().position(|l| l.starts_with("## ")) { None => format!("{}\n\n{card}", t.trim_end_matches(js::space)), Some(f) => [&lines[..f], &card_lines[..], &[""], &lines[f..]].concat().join("\n") },
        };
        let next = crlf_like(&was, next); let out = v.edit_now(&rel, cur.sha256.as_deref(), &Value::Null, Some(&next))?; let size = len(&next);
        Ok(if size > 3000 { merge(out, json!({ "warning": format!("{rel} is {size} characters, over its 3000 limit. Run memory_compact on it.") })) } else { out })
    })
}
fn or_s(a: &str, b: &str) -> String { if a.is_empty() { b.into() } else { a.into() } }

/// Receipts in a day file: "## HH:MM · project", a marker with the id and the content's hash, the text, and "Kaynaklar:".
pub fn receipts_in(t: &str, file: &str) -> Vec<Value> {
    let t = lf(t); let mut out = vec![];
    for p in split_sections(&t) {
        let Some(m) = re!(r"^## ([0-9]{2}:[0-9]{2})(?: · ([^\n]*))?\n<!-- receipt:([0-9a-f]+):([0-9a-f]+) -->\n((?s:.*))$").captures(p) else { continue }; let body = trim(&m[5]);
        let refs: Vec<String> = re!(r"(?m)^Kaynaklar: (.*)$").captures(body).map(|r| re!(r"\[\[([^\]]+)\]\]").captures_iter(&r[1]).map(|x| x[1].to_string()).collect()).unwrap_or_default();
        out.push(json!({ "time": &m[1], "project": trim(m.get(2).map_or("", |x| x.as_str())), "id": &m[3], "hash": &m[4], "summary": trim(&re!(r"(?m)\n?Kaynaklar: .*$").replace(body, "")), "refs": refs, "path": file }));
    } out
}
/// Split before every "## " line (LF text).
pub fn split_sections(t: &str) -> Vec<&str> { let mut out = vec![]; let mut from = 0; for (i, _) in t.match_indices('\n') { if t[i + 1..].starts_with("## ") { out.push(&t[from..i]); from = i + 1; } } out.push(&t[from..]); out }
pub fn daily_files(v: &Vault) -> Vec<String> { let mut l: Vec<String> = v.abs("daily").ok().and_then(|d| js::names(std::path::Path::new(&d), ".md")).unwrap_or_default().into_iter().filter(|f| re!(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}\.md$").is_match(f)).collect(); l.sort(); l }
/// The outcome of a piece of work in the day's file. The same event_id with the same text does nothing; with other text it is a conflict.
pub fn receipt(v: &Vault, a: &Value, c: &Ctx) -> Result<Value> {
    let summary = req(&a["summary"], "summary")?; let mut refs: Vec<String> = vec![]; for r in a["refs"].as_array().into_iter().flatten() { let r = lit(Some(r)); if !refs.contains(&r) { refs.push(r); } }
    for r in &refs { if v.read(r)?.content.is_none() { bail!("Reference \"{r}\" is not a note in the vault.") } } v.check_secrets(&summary)?;
    let ev = s(a, "event_id"); let id = cut(&sha256(if ev.is_empty() { format!("{}:{summary}", c.session) } else { ev }.as_bytes()), 16); let hash = cut(&sha256(json!([summary, refs]).to_string().as_bytes()), 12);
    v.locked(|| {
        let files = daily_files(v); for f in &files[files.len().saturating_sub(62)..] { let rel = format!("daily/{f}"); if let Some(hit) = receipts_in(&content(v, &rel)?.unwrap_or_default(), &rel).into_iter().find(|x| x["id"] == json!(id)) { if hit["hash"] == json!(hash) { return Ok(json!({ "status": "unchanged", "path": hit["path"] })) } bail!("Conflict: this event_id was already recorded with other content. Use a new event_id for a new outcome.") } }
        let (day, time) = stamp(js::now()); let rel = format!("daily/{day}.md"); let project = or_s(&s(a, "project"), &c.project).replace('\n', " ");
        let section = format!("## {time}{}\n<!-- receipt:{id}:{hash} -->\n{summary}\n{}", if project.is_empty() { String::new() } else { format!(" · {project}") }, if refs.is_empty() { String::new() } else { format!("Kaynaklar: {}\n", refs.iter().map(|r| format!("[[{}]]", re!(r"(?i)\.md$").replace(r, ""))).collect::<Vec<_>>().join(", ")) });
        let cur = v.read(&rel)?; let out = match cur.content { None => v.edit_now(&rel, None, &Value::Null, Some(&format!("{}# {day}\n\n{section}", frontmatter(json!({ "kind": "daily", "date": day }).as_object().unwrap()))))?, Some(t) => v.edit_now(&rel, cur.sha256.as_deref(), &Value::Null, Some(&format!("{}\n\n{section}", t.trim_end_matches(js::space))))? };
        Ok(merge(out, json!({ "id": id })))
    })
}
/// What was done lately: outcomes of the last days, newest first, and open tasks. Claims of agents, not checked facts.
pub fn recap(v: &Vault, a: &Value) -> Result<Value> {
    let days = clamp(&a["days"], 7., 1., 366.); let from = days_ago(days - 1.); let want = (!s(a, "project").is_empty()).then(|| fold(&s(a, "project"))); let limit = clamp(&a["limit"], 20., 1., 100.) as usize; let mut items = vec![];
    for f in daily_files(v).into_iter().filter(|f| f[..10] >= *from).rev() { let rel = format!("daily/{f}"); for mut r in receipts_in(&content(v, &rel)?.unwrap_or_default(), &rel).into_iter().rev() { if want.as_ref().is_some_and(|w| fold(r["project"].as_str().unwrap_or("")) != *w) { continue } let o = r.as_object_mut().unwrap(); o.shift_remove("id"); o.shift_remove("hash"); items.push(merge(json!({ "day": &f[..10] }), r)); } }
    items.truncate(limit);
    let tasks: Vec<Value> = v.notes()?.into_iter().filter(|n| n.kind == "task" && ["inbox", "active", "waiting", "blocked"].contains(&meta_text(&n.meta, "status").as_str()) && want.as_ref().is_none_or(|w| fold(&n.project) == *w)).take(15)
        .map(|n| { let mut o = json!({ "path": n.path, "title": or_s(&meta_text(&n.meta, "title"), &n.title), "status": n.meta.get("status") }); if truthy(n.meta.get("due_at").unwrap_or(&Value::Null)) { o["due_at"] = n.meta["due_at"].clone(); } o }).collect();
    Ok(json!({ "days": jnum(days), "outcomes": items, "openTasks": tasks, "note": "Outcomes are what agents recorded, not independently verified." }))
}

const TASK_KEYS: [&str; 7] = ["title", "status", "due_at", "project", "owner", "next_action", "review_at"];
const STATUSES: [&str; 6] = ["inbox", "active", "waiting", "blocked", "done", "cancelled"];
fn base36(mut n: u64) -> String { let mut s = vec![]; loop { s.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize]); n /= 36; if n == 0 { break } } s.reverse(); String::from_utf8(s).unwrap() }
pub fn base36_of(n: i64) -> String { base36(n.max(0) as u64) }
/// gorevler/<id>.md with a revision; an update names the revision it read.
pub fn task(v: &Vault, a: &Value, c: &Ctx) -> Result<Value> {
    let bad_status = || anyhow!("status must be one of {}.", STATUSES.join(", "));
    match s(a, "action").as_str() {
        "create" => {
            let title = req(&a["title"], "title")?; let status = or_s(&s(a, "status"), "inbox"); if !STATUSES.contains(&status.as_str()) { return Err(bad_status()) } let id = format!("{}-{}", slug(&title), js::last(&base36_of(js::now()), 4));
            let mut meta = json!({ "id": id, "title": title, "kind": "task", "revision": 1, "status": status, "owner": or_s(&s(a, "owner"), "boss"), "project": or_s(&s(a, "project"), &c.project), "visibility": "internal", "created_at": js::iso(js::now()) }); if truthy(&a["due_at"]) { meta["due_at"] = a["due_at"].clone(); }
            let r = v.create(&format!("gorevler/{id}.md"), &format!("{}# {title}\n\n{}\n", frontmatter(meta.as_object().unwrap()), trim(&s(a, "body"))))?; Ok(merge(r, json!({ "id": id, "revision": 1 })))
        }
        "update" => {
            let n = v.notes()?.into_iter().find(|x| x.kind == "task" && lit(x.meta.get("id")) == lit(Some(&a["id"]))).ok_or_else(|| anyhow!("No task with id \"{}\".", lit(Some(&a["id"]))))?; let cur = v.read(&n.path)?; let t = cur.content.unwrap_or_default(); let p = parse_note(&t);
            let rev = number(p.meta.get("revision").unwrap_or(&Value::Null)); if number(&a["expected_revision"]) != rev { bail!("Conflict: the task is at revision {}, you read {}. Read it again.", lit(p.meta.get("revision")), lit(Some(&a["expected_revision"]))) }
            let changes = a["changes"].as_object().cloned().unwrap_or_default(); for k in changes.keys() { if !TASK_KEYS.contains(&k.as_str()) { bail!("Cannot change \"{k}\" on a task. Allowed: {}.", TASK_KEYS.join(", ")) } } if let Some(st) = changes.get("status").filter(|x| truthy(x)) && !STATUSES.contains(&lit(Some(st)).as_str()) { return Err(bad_status()) }
            let mut next = p.meta.clone(); for (k, x) in changes { next.insert(k, x); } next.insert("revision".into(), jnum(rev + 1.)); next.insert("updated_at".into(), js::iso(js::now()).into());
            let r = v.edit(&n.path, cur.sha256.as_deref(), &Value::Null, Some(&(frontmatter(&next) + p.body)))?; Ok(merge(r, json!({ "id": p.meta.get("id"), "revision": next["revision"] })))
        }
        _ => bail!("action is create or update."),
    }
}
/// knowledge/dersler/ or knowledge/kaliplar/: every other project sees a line about it at start.
fn lesson_basis(a: &Value) -> Result<Value> {
    let mut basis = json!({});
    for key in ["source","condition","revisit","review_at"] {
        let value = s(a,key);
        if value.is_empty() { continue }
        if value.len()>500 || value.chars().any(char::is_control) { bail!("invalid {key}") }
        if key=="review_at" && (value.len()!=10 || date_in(&value)!=value || js::from_iso(&format!("{value}T00:00:00Z")).is_none()) { bail!("invalid review_at") }
        basis[key]=value.into();
    }
    let complete = ["source","condition","revisit"].iter().all(|k| basis[*k].as_str().is_some_and(|v| !v.trim().is_empty()));
    basis["validity"]=match a["validity"].as_str() {
        Some("conflict") => "conflict",
        Some("needs_review") => "needs_review",
        Some("current") if !complete => bail!("current lessons need source, condition and revisit"),
        None | Some("current") => "current",
        _ => bail!("invalid validity")
    }.into();
    Ok(basis)
}

#[test]
fn only_explicit_current_requires_evidence() {
    assert_eq!(lesson_basis(&json!({})).unwrap()["validity"],"current");
    assert!(lesson_basis(&json!({"validity":"current"})).is_err());
    assert_eq!(lesson_basis(&json!({"source":"test","condition":"windows","revisit":"upgrade"})).unwrap()["validity"],"current");
    assert_eq!(lesson_basis(&json!({"validity":"conflict"})).unwrap()["validity"],"conflict");
    assert!(lesson_basis(&json!({"review_at":"invalid"})).is_err());
}

#[test]
fn lesson_keeps_summary_when_body_and_evidence_are_provided() {
    let root = std::env::temp_dir().join(js::uuid());
    std::fs::create_dir_all(&root).unwrap();
    let v = Vault::open(&super::vault::Options {
        root: root.to_string_lossy().into_owned(),
        state_dir: root.join("state"),
        companion: "Main".into(),
        no_secret_filter: false,
        watch: false,
    }).unwrap();
    let args = json!({"title":"Sample", "summary":"Short version", "body":"Longer explanation", "source":"Test"});
    let result = learn(&v, &args, &Ctx::default()).unwrap();
    let note = content(&v, result["path"].as_str().unwrap()).unwrap().unwrap();
    drop(v);
    std::fs::remove_dir_all(root).unwrap();
    let meta = parse_note(&note).meta;
    assert_eq!(meta["summary"], "Short version");
    assert_eq!(meta["source"], "Test");
    assert!(note.contains("Longer explanation"));
}

pub fn learn(v: &Vault, a: &Value, c: &Ctx) -> Result<Value> {
    let title = req(&a["title"], "title")?; let kind = if s(a, "kind") == "pattern" { "pattern" } else { "lesson" }; let summary = cut(&req(&a["summary"], "summary")?.replace('\n', " "), 200);
    let rel = format!("knowledge/{}/{}.md", if kind == "pattern" { "kaliplar" } else { "dersler" }, slug(&title)); let project = if a["project"] == json!("") { String::new() } else { or_s(&s(a, "project"), &c.project) };
    let mut meta = json!({ "kind": kind, "summary": summary, "project": project, "created": today(), "visibility": "internal" });
    meta.as_object_mut().unwrap().extend(lesson_basis(a)?.as_object().unwrap().clone()); let body = or_s(&s(a, "body"), &summary); v.create(&rel, &format!("{}# {title}\n\n{}\n", frontmatter(meta.as_object().unwrap()), trim(&body)))
}
/// A reading of the user, written only after they approve it.
pub fn observation(v: &Vault, a: &Value) -> Result<Value> {
    let t = cut(&req(&a["text"], "text")?, 300); let quote = cut(&s(a, "quote"), 500); let kind = s(a, "type"); let kind = if ["tendency", "reaction", "correction"].contains(&kind.as_str()) { kind } else { "tendency".into() }; let id = format!("o-{}", cut(&sha256(format!("{t}{quote}").as_bytes()), 12));
    let meta = json!({ "kind": "inference", "observation": kind, "validity": "current", "approved_at": js::iso(js::now()), "visibility": "internal" });
    v.create(&format!("gozlemler/{id}.md"), &format!("{}# {t}\n\n{}", frontmatter(meta.as_object().unwrap()), if quote.is_empty() { String::new() } else { format!("> {}\n", quote.replace('\n', "\n> ")) }))
}

/// Read-only: notes due for review, stale tasks and threads, companion files over their limits, quick notes still in the inbox.
pub fn triage(v: &Vault, a: &Value) -> Result<Value> {
    let stale_days = { let n = number(&a["stale_days"]); (if n.is_nan() || n == 0. { 14. } else { n }).max(1.) }; let (today, cutoff, notes) = (today(), days_ago(stale_days), v.notes()?);
    let mut review: Vec<(String, String)> = notes.iter().map(|n| (n.path.clone(), date_in(&meta_text(&n.meta, "review_at")))).filter(|x| !x.1.is_empty() && x.1 <= today).collect(); review.sort_by(|a, b| js::compare(&a.1, &b.1)); review.truncate(20);
    let tasks: Vec<Value> = notes.iter().filter(|n| n.kind == "task" && ["active", "waiting", "blocked", "inbox"].contains(&meta_text(&n.meta, "status").as_str())).map(|n| (n, date_in(&or_s(&meta_text(&n.meta, "updated_at"), &meta_text(&n.meta, "created_at"))))).filter(|x| x.1.is_empty() || x.1 < cutoff).take(20).map(|(n, last)| json!({ "path": n.path, "status": n.meta.get("status"), "last": last })).collect();
    let (mut threads, mut oversize) = (vec![], vec![]);
    for dir in std::iter::once(v.companion.clone()).chain(v.projects().iter().map(|p| Vault::project_dir(p))) {
        for (file, limit) in LIMITS { let rel = format!("{dir}/{file}"); if let Some(t) = content(v, &rel)? && len(&t) > limit { oversize.push(json!({ "path": rel, "chars": len(&t), "limit": limit })); } }
        let rel = format!("{dir}/Threads.md"); let Some(t) = content(v, &rel)? else { continue }; let active = active_part(&t).unwrap_or("");
        for topic in active.split("\n### ").enumerate().filter_map(|(i, x)| if i == 0 { x.starts_with("### ").then(|| x.to_string()) } else { Some(format!("### {x}")) }) {
            let mut dates: Vec<&str> = re!(r"[0-9]{4}-[0-9]{2}-[0-9]{2}").find_iter(&topic).map(|m| m.as_str()).collect(); dates.sort(); let last = dates.pop().unwrap_or("");
            if last.is_empty() || last < cutoff.as_str() { threads.push(json!({ "path": rel, "topic": re!(r"^###\s+").replace(topic.split('\n').next().unwrap_or(""), ""), "last": if last.is_empty() { Value::Null } else { last.into() } })); }
        }
    }
    threads.truncate(20); let waiting = vault_capture::pending(v, clamp(&a["inbox_days"], 30., 1., 366.), "", 500)?;
    let inbox: Vec<Value> = waiting.iter().take(20).map(|x| { let mut o = json!({ "path": x["path"], "line": x["line"], "day": x["day"], "time": x["time"] }); if truthy(&x["project"]) { o["project"] = x["project"].clone(); } let t = text(&x["text"]); o["text"] = (if len(&t) > 200 { cut(&t, 200) + "…" } else { t }).into(); o["id"] = x["id"].clone(); o }).collect();
    Ok(json!({ "staleDays": jnum(stale_days), "review": review.into_iter().map(|(p, d)| json!({ "path": p, "review_at": d })).collect::<Vec<_>>(), "staleTasks": tasks, "staleThreads": threads, "oversize": oversize, "inbox": inbox, "inboxTotal": waiting.len(), "note": "Read-only. Dates come from the notes, never from file times. Inbox items are quick notes to sort: move what matters into a note, then tick the line (\"- [ ]\" to \"- [x]\") with memory_note_edit." }))
}
/// Read-only: pairs of notes that say much the same thing (how many word stems the smaller one shares with the other).
pub fn audit(v: &Vault, a: &Value) -> Result<Value> {
    let threshold = clamp(&a["threshold"], 0.6, 0.3, 1.); let min_shared = { let n = number(&a["min_shared"]); (if n.is_nan() || n == 0. { 5. } else { n }).max(2.) };
    let docs: Vec<(String, Vec<String>)> = v.notes()?.into_iter().filter(|n| !n.path.starts_with("daily/")).map(|n| { let t = v.abs(&n.path).ok().and_then(|f| fs::read(f).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default(); let mut seen = HashSet::new(); (n.path, terms(parse_note(&t).body).into_iter().filter(|w| seen.insert(w.clone())).collect::<Vec<String>>()) }).filter(|d| d.1.len() as f64 >= min_shared).collect();
    let (mut order, mut by): (Vec<String>, HashMap<String, Vec<usize>>) = Default::default(); for (i, d) in docs.iter().enumerate() { for t in &d.1 { by.entry(t.clone()).or_insert_with(|| { order.push(t.clone()); vec![] }).push(i); } }
    let (mut keys, mut shared): (Vec<(usize, usize)>, HashMap<(usize, usize), usize>) = Default::default();
    for t in &order { let l = &by[t]; if l.len() > 50 { continue } for x in 0..l.len() { for y in x + 1..l.len() { *shared.entry((l[x], l[y])).or_insert_with(|| { keys.push((l[x], l[y])); 0 }) += 1; } } }
    let mut pairs: Vec<(f64, usize, Value)> = vec![];
    for k in keys { let n = shared[&k]; if (n as f64) < min_shared { continue } let o = n as f64 / docs[k.0].1.len().min(docs[k.1].1.len()) as f64; if o >= threshold { let r = (o * 100.).round() / 100.; pairs.push((r, n, json!({ "a": docs[k.0].0, "b": docs[k.1].0, "overlap": jnum(r), "shared": n }))); } }
    pairs.sort_by(|x, y| y.0.total_cmp(&x.0).then(y.1.cmp(&x.1))); let total = pairs.len(); let limit = clamp(&a["limit"], 20., 1., 100.) as usize;
    Ok(json!({ "threshold": jnum(threshold), "nearDuplicates": pairs.into_iter().take(limit).map(|p| p.2).collect::<Vec<_>>(), "total": total, "note": "Advisory only; nothing is changed. Merge or retire notes yourself, or ask the user." }))
}

/// Which file a compaction is about.
pub fn compact_target(v: &Vault, a: &Value, c: &Ctx) -> Result<String> { Ok(format!("{}/{}", folder_for(v, &s(a, "where"), &c.project)?, if s(a, "file").to_lowercase().contains("thread") { "Threads.md" } else { "Last-Session.md" })) }
struct Plan { public: Value, keep: Vec<String>, moved: Vec<String>, archive: String }
fn compact_plan(cur: &str, rel: &str, name: &str, dir: &str) -> Plan {
    let limit = if name == "Threads.md" { 8000 } else { 3000 }; let t = lf(cur); let none = |p| Plan { public: p, keep: vec![], moved: vec![], archive: String::new() };
    if len(&t) <= limit { return none(json!({ "status": "unchanged", "path": rel, "chars": len(&t), "limit": limit })) }
    let mut keep: Vec<String> = split_sections(&t).into_iter().map(String::from).collect(); let mut moved: Vec<String> = vec![]; let size = |k: &Vec<String>| len(&k.join("\n"));
    let mut i = keep.len() as i64 - 1; while i > 0 && size(&keep) > limit { if re!(r"(?i)^##\s+(Önceki|Onceki|Previous|Kapanan|Kapalı|Kapali|Closed)").is_match(&keep[i as usize]) { moved.insert(0, keep.remove(i as usize)); } i -= 1; }
    if name == "Last-Session.md" { let first = keep.iter().position(|p| p.starts_with("## ")).map_or(-1, |x| x as i64); let mut i = keep.len() as i64 - 1; while i > first && size(&keep) > limit { if keep[i as usize].starts_with("## ") { moved.insert(0, keep.remove(i as usize)); } i -= 1; } }
    let archive = format!("{dir}/Arsiv/{}-{}.md", name.trim_end_matches(".md"), &today()[..7]); let after = size(&keep);
    Plan { public: json!({ "status": "plan", "path": rel, "archive": archive, "moved": moved.iter().map(|p| p.split('\n').next().unwrap_or("")).collect::<Vec<_>>(), "charsBefore": len(&t), "charsAfter": after + 60, "limit": limit, "needsRewrite": after > limit }), keep, moved, archive }
}
/// Old Last-Session cards (and closed Threads topics) go word for word to <folder>/Arsiv/<File>-YYYY-MM.md until the file fits its limit.
/// The newest card and every open thread stay; nothing is summed up or deleted. dry_run (the default) only shows the plan.
pub fn compact(v: &Vault, a: &Value, c: &Ctx) -> Result<Value> {
    let rel = compact_target(v, a, c)?; let name = if rel.ends_with("Threads.md") { "Threads.md" } else { "Last-Session.md" }; let dir = folder_for(v, &s(a, "where"), &c.project)?; let missing = || anyhow!("{rel} does not exist.");
    if a["dry_run"] != json!(false) { let cur = v.read(&rel)?.content.ok_or_else(missing)?; return Ok(compact_plan(&cur, &rel, name, &dir).public) }
    v.locked(|| {
        let cur = v.read(&rel)?; let was = cur.content.clone().ok_or_else(missing)?;
        if let Some(e) = &c.expect { if !e.contains_key(&rel) { bail!("Conflict: this compaction was suggested for {}, not {rel}; nothing was moved. Skip it.", e.keys().cloned().collect::<Vec<_>>().join(", ")) } if e[&rel].as_str() != cur.sha256.as_deref() { bail!("Conflict: {rel} changed after this compaction was suggested; nothing was moved. Skip it and let the boss suggest it again.") } }
        let p = compact_plan(&was, &rel, name, &dir); if p.public["status"] != json!("plan") || p.moved.is_empty() { return Ok(p.public) }
        let pointer = format!("Arşivlenen metin: `{}`", p.archive); let joined = p.keep.join("\n"); let live = format!("{}\n{}", joined.trim_end_matches(js::space), if joined.contains(&pointer) { String::new() } else { format!("\n{pointer}\n") });
        let arc = v.read(&p.archive)?; let had = lf(arc.content.as_deref().unwrap_or("")); let add = trim(&p.moved.iter().filter(|x| !had.contains(trim(x))).cloned().collect::<Vec<_>>().join("\n")).to_string();
        if !add.is_empty() { let body = match &arc.content { Some(t) => format!("{}\n\n{add}\n", t.trim_end_matches(js::space)), None => format!("{}{add}\n", frontmatter(json!({ "visibility": "private", "kind": "archive", "source": rel }).as_object().unwrap())) }; v.edit_now(&p.archive, arc.sha256.as_deref(), &Value::Null, Some(&body))?; }
        let out = v.edit_now(&rel, cur.sha256.as_deref(), &Value::Null, Some(&crlf_like(&was, live)))?; Ok(merge(out, p.public))
    })
}
