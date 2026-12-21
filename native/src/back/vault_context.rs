//! What the boss starts with in vault mode: the main companion folder, the bound project's files and lessons from other projects, each
//! within a budget. Adapted from avenoxai/avenoxbeyin (MIT), companion opening; no code taken. Per-category floors (rules .40, last
//! session .15, threads .12, core .08), only the newest Last-Session card, the active Threads section and the newest Journal entry;
//! rules are deduplicated before budget allocation and clipping. Every clip names the file to read in full.
use super::{claude_imports, js::{self, cut, len, text, trim, truthy}, vault::{Vault, fold, hidden_meta, lines, parse_note}};
use regex::Regex;
use std::{collections::HashSet, fs, sync::LazyLock};
macro_rules! re { ($p:expr) => {{ static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).unwrap()); &*R }}; }
fn weight(kind: &str) -> f64 { match kind { "rules" => 0.40, "card" => 0.15, "threads" => 0.12, "core" => 0.08, "journal" => 0.06, _ => 0.06 } }
pub fn strip(t: &str) -> String { trim(parse_note(t).body).into() }
fn item(l: &str) -> bool { re!(r"^([-*+]|[0-9]+[.)])\s").is_match(l) }
/// A list item with its continuation lines, a heading, or a paragraph line.
pub fn blocks(t: &str) -> Vec<String> { let mut out: Vec<String> = vec![]; for l in lines(t) { match out.last_mut() { Some(b) if re!(r"^\s+\S").is_match(l) && item(b) => { b.push('\n'); b.push_str(l); } _ => out.push(l.into()) } } out }
/// [kapsam: a, b] or [scope: a] on a list item keeps it only in those projects; genel, global, all and herkes count everywhere.
pub fn filter_scoped(t: &str, project: &str) -> String {
    if project.is_empty() { return t.into() } let want = fold(project);
    blocks(t).into_iter().filter(|b| { if !item(b) { return true } let Some(m) = re!(r"(?i)\[(?:kapsam|scope)\s*:\s*([^\]]+)\]").captures(b) else { return true }; m[1].split(',').map(|s| fold(trim(s))).any(|n| n == want || ["genel", "global", "all", "herkes"].contains(&n.as_str())) }).collect::<Vec<_>>().join("\n")
}
/// Split before every line that starts a "## " section.
fn parts(t: &str, crlf: bool) -> Vec<&str> {
    let mut out = vec![]; let mut from = 0; let b = t.as_bytes();
    for (i, _) in t.match_indices('\n') { if t[i + 1..].starts_with("## ") { let end = if crlf && i > 0 && b[i - 1] == b'\r' { i - 1 } else { i }; if end >= from { out.push(&t[from..end]); from = i + 1; } } }
    out.push(&t[from..]); out
}
/// The newest session card: the first "## " section that is not the previous-sessions list.
pub fn top_card(t: &str) -> String { let p = parts(t, true); let card = p.iter().find(|x| x.starts_with("## ") && !re!(r"(?i)^##\s+(Önceki|Onceki|Previous)").is_match(x)); trim(card.copied().unwrap_or(if p.len() == 1 { t } else { "" })).into() }
pub fn active_threads(t: &str) -> String { trim(active_part(t).unwrap_or(t)).into() }
pub fn active_part(t: &str) -> Option<&str> { let m = re!(r"(?i)(^|\n)##\s+(Active|Open|Aktif|Açık|Acik)[^\n]*\n").find(t)?; let rest = &t[m.end()..]; let end = re!(r"\n##\s").find(rest).map_or(rest.len(), |x| x.start()); Some(&rest[..end]) }
pub fn newest_journal(t: &str) -> String {
    let p: Vec<&str> = parts(t, true).into_iter().filter(|x| x.starts_with("## ")).collect(); if p.is_empty() { return trim(t).into() }
    let dated: Vec<(&str, String)> = p.iter().map(|x| (*x, re!(r"^##[^\n]*?([0-9]{4}-[0-9]{2}-[0-9]{2})").captures(x).map(|m| m[1].to_string()).unwrap_or_default())).collect();
    match dated.iter().filter(|d| !d.1.is_empty()).max_by(|a, b| js::compare(&a.1, &b.1).then(std::cmp::Ordering::Greater)) { Some(d) => trim(d.0).into(), None => trim(p[p.len() - 1]).into() }
}
/// To n characters: rules lose their reasons first, then whole blocks from the head and the tail go, with a marker.
pub fn clip(t: &str, n: usize, file: &str, kind: &str) -> String {
    if len(t) <= n { return t.into() } let mut t = t.to_string(); if kind == "rules" { let lean = re!(r"(?i)\s*\*\*(neden|why):\*\*[^\n]*").replace_all(&t, "").into_owned(); if len(&lean) <= n { return lean } t = lean; }
    let marker = |skipped: usize| format!("[clipped: {skipped} characters left out; read {file}]"); let list = blocks(&t); let (mut head, mut tail): (Vec<&str>, Vec<&str>) = (vec![], vec![]);
    let mut room = n as i64 - len(&marker(len(&t))) as i64 - 2; room = room.max(0); let (mut i, mut j) = (0i64, list.len() as i64 - 1); let l = |k: i64| len(&list[k as usize]) as i64;
    if kind == "card" { while i <= j && l(i) + 1 <= room { room -= l(i) + 1; head.push(&list[i as usize]); i += 1; } } else {
        let mut head_room = (room as f64 * 2. / 3.).floor() as i64; while i <= j && l(i) + 1 <= head_room { head_room -= l(i) + 1; room -= l(i) + 1; head.push(&list[i as usize]); i += 1; }
        while j >= i && l(j) + 1 <= room { room -= l(j) + 1; tail.insert(0, &list[j as usize]); j -= 1; }
    }
    let kept = len(&head.iter().chain(&tail).copied().collect::<Vec<_>>().join("\n")); let m = marker(len(&t).saturating_sub(kept)); head.into_iter().chain([m.as_str()]).chain(tail).collect::<Vec<_>>().join("\n")
}
/// Water-filling: each source gets min(its length, weight * t), t chosen so the total fits.
pub fn allocate(items: &[(usize, f64)], budget: usize) -> Vec<usize> {
    if items.iter().map(|x| x.0).sum::<usize>() <= budget { return items.iter().map(|x| x.0).collect() } let (mut lo, mut hi) = (0f64, budget as f64 * 10.); let used = |t: f64| items.iter().map(|x| x.0.min((x.1 * t).floor() as usize)).sum::<usize>();
    for _ in 0..40 { let mid = (lo + hi) / 2.; if used(mid) > budget { hi = mid } else { lo = mid } } items.iter().map(|x| x.0.min((x.1 * lo).floor() as usize)).collect()
}
/// Files Claude Code already loads through CLAUDE.md @imports (four levels deep), as real paths in small letters.
pub fn claude_imports(files: &[String], home: &str) -> HashSet<String> {
    fn visit(f: &str, depth: u8, home: &str, out: &mut HashSet<String>, seen: &mut HashSet<String>) {
        let Some(r) = js::real(f).map(|r| r.to_lowercase()) else { return }; if depth > 4 || !seen.insert(r) { return } let Some(t) = js::read_text(std::path::Path::new(f)) else { return };
        for i in claude_imports::imports(&t, f, home) { if let Some(rp) = js::real(&i.file) { out.insert(rp.to_lowercase()); visit(&i.file, depth + 1, home, out, seen); } }
    } let (mut out, mut seen) = Default::default(); for f in files { visit(f, 0, home, &mut out, &mut seen); } out
}
pub fn lesson(n: &super::vault::Note) -> bool { re!(r"(?i)^(lesson|pattern|ders|kalip|kalıp)$").is_match(&n.kind) || re!(r"(?i)^knowledge/(dersler|kaliplar)/").is_match(&n.path) }
pub struct Opening { pub text: String, pub tokens: usize, pub files: Vec<String>, pub loaded: Vec<String>, pub shown: usize, pub total: usize }
/// The opening text. loaded: real paths in small letters that the provider reads by itself.
pub fn build(v: &Vault, project: &str, budget_tokens: f64, shared_tokens: f64, loaded_by: &HashSet<String>) -> anyhow::Result<Opening> {
    let ana = &v.companion; let proj = (!project.is_empty()).then(|| Vault::project_dir(project));
    let mut srcs = vec![(format!("{ana}/Core.md"), "core"), (format!("{ana}/Kurallar.md"), "rules"), (format!("{ana}/Last-Session.md"), "card"), (format!("{ana}/Threads.md"), "threads"), (format!("{ana}/Journal.md"), "journal")];
    if let Some(p) = &proj { srcs.extend([(format!("{p}/Core.md"), "core"), (format!("{p}/Kurallar.md"), "rules"), (format!("{p}/Last-Session.md"), "card"), (format!("{p}/Threads.md"), "threads")]); }
    let (mut items, mut loaded) = (vec![], vec![]);
    let mut rules = HashSet::new();
    for (rel, kind) in srcs {
        let Ok(file) = v.abs(&rel) else { continue }; let Ok(b) = fs::read(&file) else { continue }; let raw = String::from_utf8_lossy(&b); if hidden_meta(&parse_note(&raw).meta) { continue }
        if loaded_by.contains(&js::real(&file).unwrap_or_else(|| file.clone()).to_lowercase()) { loaded.push(rel); continue }
        let t = match kind { "rules" => distinct_rules(&filter_scoped(&strip(&raw), project), &mut rules), "card" => top_card(&strip(&raw)), "threads" => active_threads(&strip(&raw)), "journal" => newest_journal(&strip(&raw)), _ => strip(&raw) }; if !t.is_empty() { items.push((rel, file, kind, t)); }
    }
    let budget = (budget_tokens * 4.).round().max(0.) as i64;
    let header = format!("\n## Dispatch vault\nVault: {}{}. Below: the opening part of the main notes; memory_search and memory_open read the rest.{}\n", v.root, if project.is_empty() { String::new() } else { format!(" · project: {project}") }, if loaded.is_empty() { String::new() } else { format!(" Already loaded from CLAUDE.md, not repeated: {}.", loaded.join(", ")) });
    let room = (budget - len(&header) as i64 - items.iter().map(|x| len(&x.0) as i64 + 6).sum::<i64>()).max(0) as usize; let sizes = allocate(&items.iter().map(|x| (len(&x.3), weight(x.2))).collect::<Vec<_>>(), room);
    let mut body = String::new(); for (x, s) in items.iter().zip(&sizes) { if *s > 40 || len(&x.3) <= *s { body += &format!("\n### {}\n{}\n", x.0, clip(&x.3, *s, &x.1, x.2)); } else { body += &format!("\n### {}\n[left out for the budget; read {}]\n", x.0, x.1); } }
    let mut text = if items.is_empty() && loaded.is_empty() { String::new() } else { header + &body }; let (mut shown, mut total) = (0, 0);
    if shared_tokens > 0. {
        let today = super::vault_tools::today();
        let list: Vec<_> = v.notes()?.into_iter().filter(|n| lesson(n) && (project.is_empty() || fold(&n.project) != fold(project))).collect(); let pinned = |n: &&super::vault::Note| truthy(n.meta.get("pinned").unwrap_or(&serde_json::Value::Null));
        let mut rest: Vec<_> = list.iter().filter(|n| !pinned(n)).collect(); rest.sort_by(|a, b| js::compare(&b.updated, &a.updated)); let mut lines_ = String::new();
        for n in list.iter().filter(pinned).chain(rest) {
            let kind = if !n.kind.is_empty() { n.kind.clone() } else if n.path.to_lowercase().contains("kaliplar/") { "pattern".into() } else { "lesson".into() }; let mut summary = text_of(n.meta.get("summary"));
            if summary.is_empty() && let Some(t) = v.abs(&n.path).ok().and_then(|f| js::read_text(std::path::Path::new(&f))) { let s = strip(&t); summary = trim(&re!(r"^[-*]\s+").replace(lines(&s).find(|l| !trim(l).is_empty() && !l.starts_with('#')).unwrap_or(""), "")).into(); }
            let from = if !n.project.is_empty() { n.project.clone() } else { Some(text_of(n.meta.get("project"))).filter(|p| !p.is_empty()).unwrap_or_else(|| "global".into()) };
            let review = review_marker(&n.meta, &today);
            let entry = format!("- {review}{} [{kind}, {from}]: {}\n", n.title, cut(&summary, 200)); if (len(&lines_) + len(&entry)) as f64 > shared_tokens * 4. { continue } lines_ += &entry; shown += 1;
        }
        total = list.len(); if total > 0 { let left = total - shown; text += &format!("\n## Lessons from other projects\n{lines_}{}", if left > 0 { format!("{left} more; memory_search finds them.\n") } else { String::new() }); }
    }
    Ok(Opening { tokens: len(&text).div_ceil(4), files: items.into_iter().map(|x| x.0).collect(), loaded, shown, total, text })
}
fn text_of(v: Option<&serde_json::Value>) -> String { v.map(text).unwrap_or_default() }

// Only remove identical top-level bullets under identical headings. Preserve
// scoped differences, continuations, order, and verbatim code examples.
fn distinct_rules(t:&str, seen:&mut std::collections::HashSet<(String,String)>)->String {
    if t.contains("```") || t.contains("~~~") {return t.to_owned()}
    let mut headings=Vec::<(usize,String)>::new();
    blocks(t).into_iter().filter(|b|{
        let depth=b.bytes().take_while(|c| *c==b'#').count();
        if depth>0 {headings.retain(|(d,_)|*d<depth);headings.push((depth,b.clone()));}
        !b.starts_with("- ") || seen.insert((headings.iter().map(|(_,h)|h.as_str()).collect::<Vec<_>>().join("\n"),b.clone()))
    }).collect::<Vec<_>>().join("\n")
}
#[test]
fn rule_scope_keeps_distinct_exceptions(){
    let mut seen=std::collections::HashSet::new();
    let t="## Work\n- permission required\n  including test";
    let large=format!("## Long\n- {}","important ".repeat(80));
    let clipped=clip(&distinct_rules(&large,&mut seen),120,"rules.md","rules");
    assert!(clipped.contains("[clipped:") && len(&clipped)<=120);
    assert_eq!(distinct_rules(t,&mut seen),t);
    assert_eq!(distinct_rules(t,&mut seen),"## Work");
    assert_eq!(distinct_rules("## Work\n- permission required",&mut seen),"## Work\n- permission required");
    assert!(distinct_rules("## Other\n- permission required",&mut seen).contains("required"));
}
fn review_marker(meta: &serde_json::Map<String,serde_json::Value>, today: &str) -> &'static str {
    let validity = text_of(meta.get("validity")).to_lowercase();
    let date = text_of(meta.get("review_at"));
    let due = super::vault_tools::date_in(&date);
    if matches!(validity.as_str(),"conflict" | "conflicted" | "disputed" | "contradicted") {
        "[Conflict: resolve before applying] "
    } else if matches!(validity.as_str(),"stale" | "expired" | "outdated" | "superseded" | "needs_review")
        || (!date.is_empty() && (due.is_empty() || due.as_str() <= today)) {
        "[Verify before applying] "
    } else { "" }
}

#[test]
fn lessons_warn_before_reusing_disputed_or_due_notes() {
    for (meta, expected) in [
        (serde_json::json!({}), ""),
        (serde_json::json!({"review_at":"2027-01-01"}), ""),
        (serde_json::json!({"pinned":true,"review_at":"2026-12-21"}), "[Verify"),
        (serde_json::json!({"validity":"expired"}), "[Verify"),
        (serde_json::json!({"validity":"conflict","review_at":"2027-01-01"}), "[Conflict"),
    ] {
        let marker=review_marker(meta.as_object().unwrap(),"2026-12-21");
        if expected.is_empty(){assert_eq!(marker,"")}else{assert!(marker.starts_with(expected))}
    }
}
