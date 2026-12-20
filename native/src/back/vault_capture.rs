//! Quick capture and session traces in the vault. Adapted from avenoxai/avenoxbeyin (MIT): "yakala" (drop a thought in now, sort it
//! later) and "chat-trace" (a short, findable record of a session that ran outside the app); no code taken. A capture is one unticked
//! Markdown task line in the day's file under "## Gelen kutusu"; a trace is built from the session transcript without any model.
//! Writers outside the app (the Go CLI, the Claude Code and Codex hooks) never touch the vault: they drop a JSON request into
//! <globalDir>/vault-inbox/, and drain() applies it here through the vault's own lock, secret filter and atomic writes.
use super::{js::{self, cut, len, lit, text, trim}, memory_graph, vault::{Vault, frontmatter, sha256}, vault_tools::{base36_of, clamp, days_ago, stamp}};
use anyhow::{Result, bail};
use regex::Regex;
use serde_json::{Value, json};
use std::{collections::HashSet, fs, path::{Path, PathBuf}, sync::LazyLock};
macro_rules! re { ($p:expr) => {{ static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).unwrap()); &*R }}; }
pub const INBOX_HEADING: &str = "Gelen kutusu";
fn one_line(s: &str) -> String { trim(&s.split(js::space).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ")).into() }
fn clean_project(p: &str) -> String { cut(&one_line(p).replace(['·', '<', '>'], "-"), 80) }
fn hash(s: &str) -> String { sha256(s.as_bytes()) }
/// A moment as new Date() reads it: milliseconds, an ISO text, a day (UTC midnight), or a local time; anything else is now.
pub fn when(at: &Value) -> i64 {
    match at { Value::Number(n) => n.as_f64().map_or_else(js::now, |x| x as i64), Value::String(s) if !s.is_empty() => js::from_iso(s).or_else(|| s.parse::<jiff::civil::Date>().ok().and_then(|d| d.to_zoned(jiff::tz::TimeZone::UTC).ok()).map(|z| z.timestamp().as_millisecond())).or_else(|| s.parse::<jiff::civil::DateTime>().ok().and_then(|d| d.to_zoned(jiff::tz::TimeZone::system()).ok()).map(|z| z.timestamp().as_millisecond())).unwrap_or_else(js::now), _ => js::now() }
}
/// Lines added at the end of the "## <heading>" section, or the section appended. LF text.
pub fn add_to_section(t: &str, heading: &str, add: &[String]) -> String {
    let all: Vec<&str> = t.split('\n').collect(); let Some(at) = all.iter().position(|l| trim(l) == format!("## {heading}")) else { return format!("{}\n\n## {heading}\n\n{}\n", t.trim_end_matches(js::space), add.join("\n")) };
    let end = all.iter().enumerate().position(|(i, l)| i > at && l.starts_with("## ")).unwrap_or(all.len()); let mut last = end - 1; while last > at && trim(all[last]).is_empty() { last -= 1; }
    let mut out: Vec<&str> = all[..=last].to_vec(); if last == at { out.push(""); } out.extend(add.iter().map(String::as_str)); if end < all.len() { out.push(""); } out.extend(&all[end..]); let j = out.join("\n"); format!("{}\n", j.trim_end_matches('\n'))
}
/// fn on the day file's LF text under the vault lock; None leaves it. The file is made with a daily frontmatter when needed.
pub fn edit_day(v: &Vault, day: &str, f: impl FnOnce(&str) -> Result<Option<String>>) -> Result<Value> {
    let rel = format!("daily/{day}.md");
    v.locked(|| {
        let cur = v.read(&rel)?; let Some(was) = cur.content else { let start = format!("{}# {day}\n", frontmatter(json!({ "kind": "daily", "date": day }).as_object().unwrap())); return match f(&start)? { None => Ok(json!({ "status": "unchanged", "path": rel })), Some(n) => v.edit_now(&rel, None, &Value::Null, Some(&n)) } };
        let crlf = was.contains("\r\n"); match f(&was.replace("\r\n", "\n"))? { None => Ok(json!({ "status": "unchanged", "path": rel, "sha256": cur.sha256 })), Some(n) => v.edit_now(&rel, cur.sha256.as_deref(), &Value::Null, Some(&if crlf { n.replace('\n', "\r\n") } else { n })) }
    })
}
fn merge(a: Value, b: Value) -> Value { let mut o = a.as_object().cloned().unwrap_or_default(); for (k, x) in b.as_object().cloned().unwrap_or_default() { o.insert(k, x); } o.into() }
/// "- [ ] HH:MM · <project> · <text> <!-- yakala:<id> -->", more lines indented under it. The same id twice writes once.
pub fn capture(v: &Vault, text_: &str, project: &str, source: &str, at: &Value, id: &str) -> Result<Value> {
    let body = trim(&text_.replace("\r\n", "\n")).to_string(); if body.is_empty() { bail!("The note is empty.") } if len(&body) > 4000 { bail!("The note is {} characters; a quick note holds at most 4000. Write a longer one as a note in the vault.", len(&body)) } v.check_secrets(&body)?;
    let ms = when(at); let (day, time) = stamp(ms); let proj = clean_project(project); let key = if id.is_empty() { cut(&hash(&[source, &js::iso(ms), &proj, &body].join("\n")), 12) } else { id.into() }; let key: String = cut(&key.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect::<String>(), 40);
    let mut it = body.split('\n'); let first = trim(it.next().unwrap_or("")).to_string(); let mut add = vec![format!("- [ ] {time}{} · {first} <!-- yakala:{key} -->", if proj.is_empty() { String::new() } else { format!(" · {proj}") })]; add.extend(it.map(|l| format!("      {l}").trim_end_matches(js::space).to_string()));
    let mark = format!("<!-- yakala:{key} -->"); let out = edit_day(v, &day, |t| Ok((!t.contains(&mark)).then(|| add_to_section(t, INBOX_HEADING, &add))))?; Ok(merge(out, json!({ "id": key, "day": day })))
}
/// Unticked capture lines of the last days, newest first.
pub fn pending(v: &Vault, days: f64, project: &str, limit: usize) -> Result<Vec<Value>> {
    let mut files = super::vault_tools::daily_files(v); files.reverse(); let from = days_ago(days.max(1.) - 1.); let mut out = vec![];
    for f in files { if f[..10] < *from { break } let t = v.read(&format!("daily/{f}"))?.content.unwrap_or_default(); let lines: Vec<&str> = super::vault::lines(&t).collect();
        for (i, l) in lines.iter().enumerate() {
            let Some(m) = re!(r"^- \[ \] ([0-9]{2}:[0-9]{2})(?: · (.*?))? · (.*) <!-- yakala:([A-Za-z0-9_-]+) -->\s*$").captures(l) else { continue }; let p = m.get(2).map_or("", |x| x.as_str()); if !project.is_empty() && p.to_lowercase() != project.to_lowercase() { continue }
            let mut more = vec![m[3].to_string()]; for x in &lines[i + 1..] { if !x.starts_with("      ") { break } more.push(x[6..].into()); }
            out.push(json!({ "path": format!("daily/{f}"), "line": i + 1, "day": &f[..10], "time": &m[1], "project": p, "text": more.join("\n"), "id": &m[4] }));
        }
    } out.truncate(limit.clamp(1, 500)); Ok(out)
}
/// Ticks a capture line ("sorted"), or unticks it; the text stays.
pub fn settle(v: &Vault, rel: &str, id: &str, done: bool) -> Result<Value> {
    if !re!(r"^daily/[0-9]{4}-[0-9]{2}-[0-9]{2}\.md$").is_match(rel) { bail!("Give the path of a daily note, like daily/2026-12-12.md.") } let key: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect(); if key.is_empty() { bail!("Give the id of the note.") }
    let (from, to) = if done { (' ', 'x') } else { ('x', ' ') }; let mark = format!("<!-- yakala:{key} -->");
    edit_day(v, &rel[6..16], |t| {
        let mut lines: Vec<String> = t.split('\n').map(String::from).collect(); let hit = |l: &str, c: char| l.starts_with(&format!("- [{c}] ")) && l.contains(&mark);
        let Some(i) = lines.iter().position(|l| hit(l, from) && re!(r"<!-- yakala:[A-Za-z0-9_-]+ -->\s*$").is_match(l) && l.trim_end().ends_with(&mark)) else { if lines.iter().any(|l| hit(l, to)) { return Ok(None) } bail!("That note is not in the file any more.") };
        lines[i] = format!("- [{to}] {}", &lines[i][6..]); Ok(Some(lines.join("\n")))
    })
}

/// What a transcript says about its session without any model: prompts typed, the first one, edited files, first and last time.
pub struct Summary { pub prompts: usize, pub first: String, pub files: Vec<String>, pub start: String, pub end: String, pub skip: bool }
fn human(t: &str) -> bool { let s = trim(t); !s.is_empty() && !re!(r"^<(command-|local-command|system-reminder|user-prompt-submit-hook|bash-)").is_match(s) && !s.starts_with("Caveat: ") }
fn text_of(c: &Value) -> String { match c { Value::String(s) => s.clone(), Value::Array(a) => a.iter().filter(|p| p["type"] == "text").map(|p| lit(Some(&p["text"]))).collect::<Vec<_>>().join("\n"), _ => String::new() } }
pub fn summarize(client: &str, file: &str) -> Summary {
    let mut o = Summary { prompts: 0, first: String::new(), files: vec![], start: String::new(), end: String::new(), skip: false }; let Ok(m) = fs::metadata(file) else { return o }; if !m.is_file() || m.len() > 64 << 20 { return o } let Some(raw) = js::read_text(Path::new(file)) else { return o };
    let (mut files, mut seen) = (vec![], HashSet::new()); let mut add = |f: String| if seen.insert(f.clone()) { files.push(f) };
    for line in raw.split('\n') {
        if trim(line).is_empty() { continue } let Ok(e) = serde_json::from_str::<Value>(line) else { continue }; if !e.is_object() { continue } let ts = text(&e["timestamp"]); if !ts.is_empty() { if o.start.is_empty() { o.start = ts.clone(); } o.end = ts; }
        if client == "codex" {
            let p = &e["payload"]; if e["type"] == "session_meta" && (text(&p["originator"]).to_lowercase().contains("exec") || text(&p["source"]).eq_ignore_ascii_case("exec")) { o.skip = true; }
            if e["type"] == "event_msg" && p["type"] == "user_message" && human(&text(&p["message"])) { o.prompts += 1; if o.first.is_empty() { o.first = lit(Some(&p["message"])); } }
            if e["type"] == "response_item" && text(&p["type"]).ends_with("call") { let s = format!("{}\n{}", text(&p["arguments"]), text(&p["input"])).replace("\\n", "\n"); for m in re!(r"(?m)^\*\*\* (?:Add|Update|Delete) File: (.+)$").captures_iter(&s) { add(trim(&m[1]).into()); } }
            continue;
        }
        if js::truthy(&e["isSidechain"]) || js::truthy(&e["isMeta"]) { continue } let msg = &e["message"];
        if e["type"] == "user" && msg["role"] == "user" { if msg["content"].as_array().is_some_and(|a| a.iter().any(|p| p["type"] == "tool_result")) { continue } let t = text_of(&msg["content"]); if human(&t) { o.prompts += 1; if o.first.is_empty() { o.first = t; } } }
        else if e["type"] == "assistant" && let Some(a) = msg["content"].as_array() { for p in a { if p["type"] == "tool_use" && ["Edit", "Write", "MultiEdit", "NotebookEdit"].contains(&p["name"].as_str().unwrap_or("")) { let f = js::or(&p["input"]["file_path"], &p["input"]["notebook_path"]); if js::truthy(f) { add(lit(Some(f))); } } } }
    } o.files = files; o
}
fn rel_to(cwd: &str, f: &str) -> String { let r = if !cwd.is_empty() && js::is_absolute(f) { relative(cwd, f) } else { f.into() }; (if r.is_empty() || r.starts_with("..") || js::is_absolute(&r) { f.to_string() } else { r }).replace('\\', "/") }
/// path.relative.
pub fn relative(from: &str, to: &str) -> String {
    let (a, b) = (js::full(from), js::full(to)); let (pa, pb): (Vec<&str>, Vec<&str>) = (a.split(js::SEP).filter(|x| !x.is_empty()).collect(), b.split(js::SEP).filter(|x| !x.is_empty()).collect()); if pa.first().map(|x| x.to_lowercase()) != pb.first().map(|x| x.to_lowercase()) { return b }
    let n = pa.iter().zip(&pb).take_while(|(x, y)| x.to_lowercase() == y.to_lowercase()).count(); let mut out: Vec<&str> = vec![".."; pa.len() - n]; out.extend(&pb[n..]); out.join(&js::SEP.to_string())
}
/// Writes (or rewrites in place) the trace of one session in the day file where it started; each session has its own marker.
pub fn trace(v: &Vault, client: &str, session: &str, transcript: &str, cwd: &str, project: &str, at: &Value) -> Result<Value> {
    let c = if client == "codex" { "codex" } else { "claude" }; let name = if c == "codex" { "Codex" } else { "Claude Code" }; if trim(session).is_empty() { bail!("No session id.") }
    let s = if transcript.is_empty() { Summary { prompts: 0, first: String::new(), files: vec![], start: String::new(), end: String::new(), skip: false } } else { summarize(c, transcript) };
    if s.skip { return Ok(json!({ "status": "skipped", "reason": "not an interactive session" })) } if s.prompts == 0 { return Ok(json!({ "status": "skipped", "reason": "no prompt typed yet" })) }
    let start = when(&if s.start.is_empty() { at.clone() } else { s.start.clone().into() }); let (day, t0) = stamp(start); let end = if s.end.is_empty() { when(at) } else { when(&s.end.clone().into()) };
    let marker = format!("<!-- oturum:{c}:{} -->", cut(&hash(session), 12)); let proj = clean_project(project); let folder = if cwd.is_empty() { String::new() } else { Path::new(cwd).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default() };
    let first = cut(&v.mask(&one_line(&s.first)), 160); let shown: Vec<String> = s.files.iter().take(10).map(|f| v.mask(&rel_to(cwd, f)).replace('`', "'")).collect();
    let mut block = vec![format!("## {t0} · {} · {name} oturumu", [proj.as_str(), folder.as_str(), "oturum"].into_iter().find(|x| !x.is_empty()).unwrap()), marker.clone()];
    if !folder.is_empty() { block.push(format!("- Klasör: {}", v.mask(&one_line(cwd)))); } block.push(format!("- Süre: {t0}–{}, {} istem", stamp(end).1, s.prompts)); block.push(format!("- İlk istem: \"{first}{}\"", if len(&one_line(&s.first)) > 160 { "…" } else { "" }));
    if !shown.is_empty() { block.push(format!("- Düzenlenen: {}{}", shown.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", "), if s.files.len() > 10 { format!(" (+{})", s.files.len() - 10) } else { String::new() })); }
    let out = edit_day(v, &day, |t| {
        let lines: Vec<&str> = t.split('\n').collect(); let at = lines.iter().position(|l| trim(l) == marker);
        let Some(at) = at.filter(|a| *a >= 1 && lines[a - 1].starts_with("## ")) else { return Ok(Some(format!("{}\n\n{}\n", t.trim_end_matches(js::space), block.join("\n")))) };
        let end = lines.iter().enumerate().position(|(i, l)| i > at && l.starts_with("## ")).unwrap_or(lines.len()); let mut n: Vec<&str> = lines[..at - 1].to_vec(); n.extend(block.iter().map(String::as_str)); if end < lines.len() { n.push(""); } n.extend(&lines[end..]);
        let next = format!("{}\n", n.join("\n").trim_end_matches('\n')); Ok((next != t).then_some(next))
    })?; Ok(merge(out, json!({ "day": day })))
}

// ── The inbox of requests from the CLI and the hooks ──
pub fn inbox_dir(global: &Path) -> PathBuf { global.join("vault-inbox") }
fn write_json(f: &Path, v: &Value) -> Result<()> { if let Some(d) = f.parent() { fs::create_dir_all(d)?; } let tmp = PathBuf::from(format!("{}.{}.tmp", f.display(), js::hex(4))); fs::write(&tmp, serde_json::to_string_pretty(v)?)?; fs::rename(&tmp, f)?; Ok(()) }
/// "<name>.<order>-<taken>-<random>.<pid>.claimed": the request's age, when its owner took it, and which process that is.
pub fn claim_name(base: &str, order: i64, pid: u32, taken: i64) -> String { format!("{base}.{}-{}-{}.{pid}.claimed", base36_of(order), base36_of(taken), js::hex(4)) }
pub struct Claim { pub base: String, pub start: i64, pub taken: i64, pub pid: u32 }
fn b36(s: &str) -> i64 { i64::from_str_radix(s, 36).unwrap_or(0) }
pub fn claim_info(f: &str) -> Option<Claim> {
    if let Some(m) = re!(r"^(.*)\.([0-9a-z]+)-([0-9a-z]+)-([0-9a-f]{8})\.([0-9]+)\.claimed$").captures(f) { return Some(Claim { base: m[1].into(), start: b36(&m[2]), taken: b36(&m[3]), pid: m[5].parse().unwrap_or(0) }) }
    if let Some(m) = re!(r"^(.*)\.([0-9a-z]+)-([0-9a-f]{8})\.([0-9]+)\.claimed$").captures(f) { return Some(Claim { base: m[1].into(), start: b36(&m[2]), taken: b36(&m[2]), pid: m[4].parse().unwrap_or(0) }) }
    re!(r"^(.*)\.([0-9a-z]+)([0-9a-f]{8})\.claimed$").captures(f).map(|m| Claim { base: m[1].into(), start: b36(&m[2]), taken: 0, pid: 0 })
}
fn owner_alive(pid: u32) -> bool { pid != 0 && (pid == std::process::id() || memory_graph::alive(pid)) }
/// A claim is free when its owner is gone, or took it more than an hour ago (a process id used again).
pub fn claim_free(c: &Claim) -> bool { !owner_alive(c.pid) || js::now() - c.taken > 3_600_000 }
fn safe_id(s: &str, n: usize) -> String { cut(&s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect::<String>(), n) }
pub fn apply_request(v: &Vault, r: &Value, id: &str) -> Result<Value> {
    match r["kind"].as_str() { Some("capture") => { let src = text(&r["source"]); capture(v, &lit(Some(&r["text"])), &text(&r["project"]), if src.is_empty() { "cli" } else { &src }, &r["at"], id) }, Some("trace") => trace(v, &text(&r["client"]), &text(&r["session"]), &text(&r["transcript"]), &text(&r["cwd"]), &text(&r["project"]), &r["at"]), _ => bail!("Unknown request kind \"{}\".", lit(Some(&r["kind"]))) }
}
/// Applies every waiting request. A request is claimed first (renamed), so a newer version written meanwhile is a new file this run never
/// touches. Applied: removed. Refused for good: moved to rejected/. A passing failure (the lock is busy): given back under owner 0.
pub fn drain(global: &Path, vault: impl FnOnce() -> Option<std::sync::Arc<Vault>>, apply: &dyn Fn(&Vault, &Value, &str) -> Result<Value>) -> Result<Value> {
    let dir = inbox_dir(global); let Some(all) = js::names(&dir, "") else { return Ok(json!({ "done": 0, "rejected": 0, "waiting": 0 })) };
    for f in &all { if f.ends_with(".result.json") || f.ends_with(".tmp") { let p = dir.join(f); if fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_millis() > 600_000) { let _ = fs::remove_file(p); } } }
    let mut fresh: Vec<&String> = all.iter().filter(|f| f.ends_with(".json") && !f.ends_with(".result.json") && !f.starts_with('.')).collect(); fresh.sort();
    let mut stale: Vec<(&String, Claim)> = all.iter().filter_map(|f| claim_info(f).filter(claim_free).map(|c| (f, c))).collect(); stale.sort_by_key(|x| x.1.start);
    if fresh.is_empty() && stale.is_empty() { return Ok(json!({ "done": 0, "rejected": 0, "waiting": 0 })) } let Some(v) = vault() else { return Ok(json!({ "done": 0, "rejected": 0, "waiting": fresh.len() + stale.len() })) };
    let mut claimed = vec![];
    for f in stale.iter().map(|x| x.0).chain(fresh) { let (base, start) = match claim_info(f) { Some(c) => (c.base, c.start), None => (f.trim_end_matches(".json").to_string(), js::now()) }; let mine = dir.join(claim_name(&base, start, std::process::id(), js::now())); if fs::rename(dir.join(f), &mine).is_ok() { claimed.push((format!("{base}.json"), mine, start)); } }
    let (mut done, mut rejected, mut waiting) = (0, 0, 0);
    for (name, file, start) in claimed {
        let req: Option<Value> = match fs::read(&file) { Err(_) => continue, Ok(b) => serde_json::from_str(String::from_utf8_lossy(&b).trim_start_matches('\u{feff}')).ok() };
        let id = safe_id(&req.as_ref().map(|r| text(&r["id"])).filter(|x| !x.is_empty()).unwrap_or_else(|| name.trim_end_matches(".json").into()), 64); let wait = req.as_ref().is_some_and(|r| js::truthy(&r["wait"]));
        let answer = |r: Value| if wait { let _ = write_json(&dir.join(format!("{id}.result.json")), &r); };
        let r = match &req { Some(r) if r.is_object() => apply(&v, r, &id), _ => Err(anyhow::anyhow!("The request is not valid JSON.")) };
        match r {
            Ok(r) => { let _ = fs::remove_file(&file); answer(merge(json!({ "ok": true }), r)); done += 1; }
            Err(e) => {
                let msg = v.mask(&e.to_string());
                if re!(r"(?i)Timed out|EBUSY|EPERM|EACCES|ENOENT.*lock").is_match(&msg) { let _ = fs::rename(&file, dir.join(claim_name(name.trim_end_matches(".json"), start, 0, js::now()))); waiting += 1; continue }
                let mut kept = req.clone().filter(Value::is_object).unwrap_or(json!({})); if !kept["text"].is_null() { kept["text"] = v.mask(&lit(Some(&kept["text"]))).into(); } else if let Some(o) = kept.as_object_mut() { o.shift_remove("text"); } kept["error"] = msg.clone().into(); kept["rejectedAt"] = js::iso(js::now()).into();
                let to = dir.join("rejected").join(file.file_name().unwrap().to_string_lossy().trim_end_matches(".claimed").to_string() + ".json"); if write_json(&to, &kept).is_ok() { let _ = fs::remove_file(&file); } answer(json!({ "ok": false, "error": msg })); rejected += 1;
            }
        }
    } Ok(json!({ "done": done, "rejected": rejected, "waiting": waiting }))
}
/// Requests still waiting and the refused ones, newest first.
pub fn inbox(global: &Path) -> Value {
    let dir = inbox_dir(global); let list = |sub: &str| js::names(&dir.join(sub), ".json").unwrap_or_default().into_iter().filter(|f| !f.ends_with(".result.json")).collect::<Vec<_>>();
    let mut rejected: Vec<Value> = list("rejected").into_iter().filter_map(|f| { let r = js::read_json(&dir.join("rejected").join(&f))?; let mut o = json!({ "file": f }); if let Some(k) = r.get("kind") { o["kind"] = k.clone(); } o["text"] = (if js::truthy(&r["text"]) { cut(&lit(Some(&r["text"])), 200) } else { String::new() }).into(); o["project"] = js::or(&r["project"], &"".into()).clone(); for (k, from) in [("error", "error"), ("at", "rejectedAt")] { if let Some(x) = r.get(from) { o[k] = x.clone(); } } Some(o) }).collect();
    rejected.sort_by(|a, b| js::compare(&lit(Some(&b["at"])), &lit(Some(&a["at"])))); let claims = js::names(&dir, ".claimed").map_or(0, |l| l.len()); json!({ "waiting": list("").len() + claims, "rejected": rejected })
}
pub fn dismiss(global: &Path, file: &str) -> Result<bool> { let name = Path::new(file).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default(); if !re!(r"^[A-Za-z0-9_.-]+\.json$").is_match(&name) { bail!("Not a request file.") } match fs::remove_file(inbox_dir(global).join("rejected").join(name)) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()), _ => Ok(true) } }
pub fn enqueue(global: &Path, req: &Value) -> Result<String> { let id = safe_id(&if js::truthy(&req["id"]) { lit(Some(&req["id"])) } else { format!("{}-{}", base36_of(js::now()), js::hex(4)) }, usize::MAX); let mut r = req.clone(); r["id"] = id.clone().into(); write_json(&inbox_dir(global).join(format!("{id}.json")), &r)?; Ok(id) }
/// For the triage report.
pub fn pending_days(a: &Value) -> f64 { clamp(a, 30., 1., 366.) }
