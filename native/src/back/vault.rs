//! The vault: one folder of Markdown notes as the single source of the boss's memory for every project. Adapted from avenoxai/avenoxbeyin
//! (MIT), see THIRD_PARTY_LICENSES.md: no code taken. The notes are the truth; a search index (SQLite FTS5) lives outside the vault and
//! can be thrown away. Edits are checked by SHA-256 with anchors that must match once, Turkish text is folded and lightly stemmed, writes
//! that look like secrets are refused. Folder links inside the vault count only when the vault says it trusts them.
use super::{js::{self, cut, full, lit, or, text, trim, truthy}, memory_graph::{Data, Entity, Lock, Memory, Relation}};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};
use std::{collections::{HashMap, HashSet}, fs, io::ErrorKind, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex, atomic::{AtomicU32, Ordering}}, time::{Duration, Instant, SystemTime}};

pub const COMPANION_FILES: [&str; 6] = ["Core.md", "Kurallar.md", "Kurallar-Detay.md", "Threads.md", "Last-Session.md", "Journal.md"];
pub const PROJECT_FILES: [&str; 6] = ["Core.md", "Kurallar.md", "Kararlar.md", "Olgular.md", "Threads.md", "Last-Session.md"];
const RETIRED: [&str; 12] = ["archived", "retired", "superseded", "deprecated", "obsolete", "replaced", "arsiv", "arşiv", "eski", "emekli", "gecersiz", "geçersiz"];
macro_rules! re { ($p:expr) => {{ static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).unwrap()); &*R }}; }
pub fn sha256(b: &[u8]) -> String { Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect() }
/// Lines as \r?\n ends them.
pub fn lines(t: &str) -> impl Iterator<Item = &str> { let n = t.split('\n').count(); t.split('\n').enumerate().map(move |(i, l)| if i + 1 < n { l.strip_suffix('\r').unwrap_or(l) } else { l }) }

// ── Words: Turkish letters folded, endings cut ──
pub fn fold(s: &str) -> String {
    let t: String = s.chars().map(|c| match c { 'ı' | 'İ' => 'i', 'ş' | 'Ş' => 's', 'ğ' | 'Ğ' => 'g', 'ü' | 'Ü' => 'u', 'ö' | 'Ö' => 'o', 'ç' | 'Ç' => 'c', c => c }).collect(); if t.is_ascii() { return t.to_ascii_lowercase() }
    icu_normalizer::DecomposingNormalizerBorrowed::new_nfd().normalize(&t).chars().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect::<String>().to_lowercase()
}
const SUFFIXES: [&str; 42] = ["lerinden", "larindan", "lerinde", "larinda", "lerini", "larini", "lerin", "larin", "leri", "lari", "ler", "lar", "inin", "unun", "nin", "nun", "inde", "unda", "ndan", "nden", "dan", "den", "tan", "ten", "yla", "yle", "ini", "unu", "da", "de", "ta", "te", "la", "le", "si", "su", "yi", "yu", "in", "un", "i", "u"];
pub fn stem(w: &str) -> &str { if w.len() < 5 || w.bytes().any(|b| b.is_ascii_digit()) { return w } SUFFIXES.iter().chain(&["a", "e"]).find(|s| w.ends_with(**s) && w.len() - s.len() >= 3).map_or(w, |s| &w[..w.len() - s.len()]) }
pub fn terms(t: &str) -> Vec<String> {
    const STOP: [&str; 23] = ["ve", "ile", "bir", "bu", "su", "da", "de", "mi", "ne", "icin", "the", "a", "an", "of", "to", "and", "or", "in", "on", "is", "for", "with", ""];
    fold(t).split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit()).filter(|w| !STOP.contains(w)).map(|w| stem(w).to_string()).collect()
}

// ── Secrets ──
static SECRETS: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| [
    ("private key", r"-----BEGIN [A-Z ]*PRIVATE KEY-----"), ("API key", r"~(sk|rk|pk)-(live-|proj-|ant-)?[A-Za-z0-9_-]{20,}"), ("GitHub token", r"~(ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{30,}|~github_pat_[A-Za-z0-9_]{30,}"), ("Slack token", r"~xox[abprs]-[A-Za-z0-9-]{10,}"),
    ("AWS key", r"~AKIA[0-9A-Z]{16}~"), ("Google API key", r"~AIza[0-9A-Za-z_-]{35}~"), ("JWT", r"~eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}"), ("bearer token", r"~Bearer\s+[A-Za-z0-9._\x7e+/-]{20,}"),
    // Word edges by Unicode here: the plain ones never saw "şifre", which begins with a Turkish letter.
    ("password or token value", r#"(?i)\b(password|passwd|pwd|parola|şifre|sifre|api[_-]?key|secret|token|access[_-]?key)\b\s*[:=]\s*["']?[^\s"'`]{6,}"#),
].into_iter().map(|(n, p)| (n, Regex::new(&p.replace('~', r"(?-u:\b)")).unwrap())).collect());
pub fn secret_count(t: &str) -> usize { SECRETS.iter().map(|(_, r)| r.find_iter(t).count()).sum() }
pub fn mask_secrets(t: &str) -> String { SECRETS.iter().fold(t.to_string(), |s, (_, r)| r.replace_all(&s, "[gizlendi]").into_owned()) }
pub fn find_secret(t: &str) -> Option<&'static str> { SECRETS.iter().find(|(_, r)| r.is_match(t)).map(|x| x.0) }

// ── Markdown: frontmatter (JSON or flat YAML) and sections ──
fn unquote(v: &str) -> Value {
    let s = trim(v); if s.len() > 1 && s.starts_with('"') && s.ends_with('"') { return serde_json::from_str(s).unwrap_or_else(|_| s[1..s.len() - 1].into()) } if s.len() > 1 && s.starts_with('\'') && s.ends_with('\'') { return s[1..s.len() - 1].replace("''", "'").into() }
    if s == "true" || s == "false" { return (s == "true").into() } if re!(r"^-?[0-9]+(\.[0-9]+)?$").is_match(s) { let n: f64 = s.parse().unwrap_or(0.); return if n.fract() == 0. && n.abs() < 9e15 { (n as i64).into() } else { n.into() } } s.into()
}
pub fn parse_yaml(raw: &str) -> Map<String, Value> {
    let mut out = Map::new(); let mut list: Option<String> = None;
    for line in lines(raw) {
        let t = trim(line); if t.is_empty() || t.starts_with('#') { continue }
        if let (Some(m), Some(k)) = (re!(r"^\s*-\s+(.*)$").captures(line), &list) { let v = unquote(&m[1]); match out.get_mut(k) { Some(Value::Array(a)) => a.push(v), _ => { out.insert(k.clone(), json!([v])); } } continue }
        let Some(m) = re!(r"^([^\s:#][^:]*):(?:\s+(.*))?$").captures(line) else { continue }; let key = trim(&m[1]).to_string(); let v = re!(r"\s+#.*$").replace(m.get(2).map_or("", |v| v.as_str()), "").into_owned(); let v = trim(&v); list = None;
        if v.is_empty() { out.insert(key.clone(), Value::Null); list = Some(key); continue }
        let v = match v.strip_prefix('[').and_then(|x| x.strip_suffix(']')) { Some(x) => x.split(',').map(trim).filter(|x| !x.is_empty()).map(unquote).collect(), None => unquote(v) }; out.insert(key, v);
    } out
}
pub struct Parsed<'a> { pub meta: Map<String, Value>, pub body: &'a str, pub body_line: usize }
pub fn parse_note(t: &str) -> Parsed<'_> {
    let t = t.strip_prefix('\u{feff}').unwrap_or(t); let Some(m) = re!(r"^---\r?\n((?s:.*?))\r?\n---[ \t]*(?:\r?\n|$)").captures(t) else { return Parsed { meta: Map::new(), body: t, body_line: 1 } };
    let meta = if trim(&m[1]).starts_with('{') { match serde_json::from_str(&m[1]) { Ok(Value::Object(o)) => o, _ => Map::new() } } else { parse_yaml(&m[1]) }; Parsed { meta, body: &t[m[0].len()..], body_line: m[0].matches('\n').count() + 1 + usize::from(!m[0].ends_with('\n')) }
}
pub fn frontmatter(meta: &Map<String, Value>) -> String { format!("---\n{}\n---\n", serde_json::to_string_pretty(meta).unwrap_or_default()) }
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)] pub struct Line { pub n: usize, pub text: String }
#[derive(Serialize, Clone, Debug)] pub struct Section { pub heading: String, pub line: usize, pub lines: Vec<Line> }
/// Split at headings, not inside code fences; what comes before the first belongs to the title.
pub fn sections(t: &str, title: &str) -> Vec<Section> {
    let p = parse_note(t); let mut out = vec![]; let mut cur = Section { heading: title.into(), line: p.body_line, lines: vec![] }; let mut fence = false;
    for (i, l) in lines(p.body).enumerate() {
        let n = p.body_line + i; let s = trim(l); if s.starts_with("```") || s.starts_with("~~~") { fence = !fence; }
        if let Some(h) = (!fence).then(|| re!(r"^#{1,6}\s+(.+?)\s*#*\s*$").captures(l)).flatten() { let old = std::mem::replace(&mut cur, Section { heading: h[1].into(), line: n, lines: vec![] }); if !old.lines.is_empty() { out.push(old); } } else if !s.is_empty() { cur.lines.push(Line { n, text: s.into() }); }
    } if !cur.lines.is_empty() { out.push(cur); } out
}

// ── Files and their bounds ──
fn beside(f: &Path) -> PathBuf { f.with_file_name(format!(".{}.{}.tmp", f.file_name().unwrap_or_default().to_string_lossy(), js::hex(6))) }
pub fn atomic_write(f: &Path, t: &str) -> Result<()> { if let Some(d) = f.parent() { fs::create_dir_all(d)?; } let tmp = beside(f); let r = fs::write(&tmp, t).and_then(|_| fs::rename(&tmp, f)); if r.is_err() { let _ = fs::remove_file(&tmp); } Ok(r?) }
/// Fails with AlreadyExists instead of replacing a file: a hard link of the finished one, or a plain exclusive write where links are not possible.
pub fn create_exclusive(f: &Path, t: &str) -> std::io::Result<()> {
    if let Some(d) = f.parent() { fs::create_dir_all(d)?; } let tmp = beside(f); fs::write(&tmp, t)?; let r = match fs::hard_link(&tmp, f) { Err(e) if e.kind() != ErrorKind::AlreadyExists => fs::OpenOptions::new().write(true).create_new(true).open(f).and_then(|mut x| std::io::Write::write_all(&mut x, t.as_bytes())), r => r }; let _ = fs::remove_file(&tmp); r
}
fn skip_dir(n: &str) -> bool { n.starts_with('.') || ["arsiv", "arşiv", "eski", "node_modules"].contains(&n.to_lowercase().as_str()) }
fn skip_file(n: &str) -> bool { let l = n.to_lowercase(); !l.ends_with(".md") || n.starts_with('.') || l.contains("-oncesi-") || l.contains(".bak") }
fn exists(p: &str) -> bool { fs::symlink_metadata(p).is_ok() }
/// A folder follows the file system's own rule: the same entry answers with every letter's capitals flipped only when they do not count.
pub fn case_insensitive(dir: &str) -> bool {
    static KNOWN: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Default::default); if let Some(k) = KNOWN.lock().unwrap().get(dir) { return *k } let Some(real) = js::real(dir) else { return true };
    let flip: String = real.chars().map(|c| if c.is_ascii_lowercase() { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() }).collect(); let ci = flip == real || js::real(&flip).is_some_and(|f| f == real); KNOWN.lock().unwrap().insert(dir.into(), ci); ci
}
fn same(a: &str, b: &str, ci: bool) -> bool { if ci { a.to_lowercase() == b.to_lowercase() } else { a == b } }
pub fn under(p: &str, dir: &str) -> bool { let ci = case_insensitive(dir); let low = |s: &str| if ci { s.to_lowercase() } else { s.into() }; let (a, b) = (low(p), low(dir.trim_end_matches(['\\', '/']))); a.strip_prefix(&b).is_some_and(|r| r.is_empty() || r.starts_with('\\')) }
/// Folder links the vault trusts to lead outside it: written by the migration for a folder a repository tracks.
pub const LINKS_FILE: &str = ".dispatch-vault.json";
pub fn read_links(root: &str) -> Map<String, Value> { match js::read_json(&Path::new(root).join(LINKS_FILE)).map(|mut v| v["links"].take()) { Some(Value::Object(o)) => o, _ => Map::new() } }
fn at(root: &str, rel: &str) -> String { js::resolve(root, rel) }
/// The real folders a vault may read: itself, and the targets of trusted links that still point there.
pub fn trusted_roots(root: &str) -> Vec<String> { let mut out = vec![js::real(root).unwrap_or_else(|| root.into())]; for (rel, to) in read_links(root) { if let (Some(a), Some(t)) = (js::real(&js::join(root, &rel)), to.as_str().and_then(js::real)) && same(&a, &t, case_insensitive(&t)) { out.push(t); } } out }
/// Every note's path in the vault. A folder link is followed once, and only into the roots given.
pub fn walk(root: &str, roots: &[String]) -> Vec<String> {
    fn visit(dir: &str, rel: &str, depth: u8, ok: &dyn Fn(&str) -> bool, seen: &mut HashSet<String>, out: &mut Vec<String>) {
        let Some(real) = js::real(dir).filter(|r| ok(r)) else { return }; if depth > 12 || !seen.insert(real.to_lowercase()) { return }
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned(); let (abs, r) = (js::join(dir, &n), if rel.is_empty() { n.clone() } else { format!("{rel}/{n}") }); let Ok(mut t) = e.file_type() else { continue };
            if t.is_symlink() { if !js::real(&abs).is_some_and(|r| ok(&r)) { continue } match fs::metadata(&abs) { Ok(m) => t = m.file_type(), Err(_) => continue } } if t.is_dir() { if !skip_dir(&n) { visit(&abs, &r, depth + 1, ok, seen, out); } } else if t.is_file() && !skip_file(&n) { out.push(r); }
        }
    } let mut out = vec![]; visit(root, "", 0, &|r| roots.iter().any(|x| under(r, x)), &mut HashSet::new(), &mut out); out
}
/// Size and both times a change moves, as the index keeps them.
#[cfg(windows)]
fn raw_sig(f: &str) -> Option<(String, f64)> {
    use std::os::windows::{fs::OpenOptionsExt as _, io::AsRawHandle as _}; use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::{FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandleEx}};
    let h = fs::OpenOptions::new().access_mode(0x80).custom_flags(0x0200_0000).open(f).ok()?; let size = h.metadata().ok()?.len(); let mut b = FILE_BASIC_INFO::default(); unsafe { GetFileInformationByHandleEx(HANDLE(h.as_raw_handle()), FileBasicInfo, (&raw mut b).cast(), size_of::<FILE_BASIC_INFO>() as u32) }.ok()?;
    let ms = |t: i64| { let t = t - 116_444_736_000_000_000; (t.div_euclid(10_000_000) * 1000) as f64 + (t.rem_euclid(10_000_000) * 100) as f64 / 1e6 }; let (m, c) = (ms(b.LastWriteTime), ms(b.ChangeTime)); Some((format!("{size}:{m}:{c}"), m))
}
#[cfg(not(windows))]
fn raw_sig(f: &str) -> Option<(String, f64)> {
    use std::os::unix::fs::MetadataExt as _; let m = fs::metadata(f).ok()?; let ms = |s: i64, n: i64| (s * 1000) as f64 + n as f64 / 1e6;
    let (w, c) = (ms(m.mtime(), m.mtime_nsec()), ms(m.ctime(), m.ctime_nsec())); Some((format!("{}:{w}:{c}", m.len()), w))
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Note { pub path: String, pub title: String, pub project: String, pub kind: String, pub meta: Map<String, Value>, pub updated: String }
fn first<'a>(m: &'a Map<String, Value>, keys: &[&str]) -> &'a Value { keys.iter().filter_map(|k| m.get(*k)).find(|v| truthy(v)).unwrap_or(&Value::Null) }
fn base_name(p: &str) -> &str { p.rsplit('/').next().unwrap_or(p) }
fn no_md(p: &str) -> &str { let n = p.len().saturating_sub(3); if p.is_char_boundary(n) && p[n..].eq_ignore_ascii_case(".md") { &p[..n] } else { p } }
fn is_md(p: &str) -> bool { no_md(p).len() < p.len() }
fn title_of(t: &str) -> Option<String> { re!(r"(?m)^#\s+([^\r\n]+)\r?$").captures(t).map(|m| m[1].to_string()) }
fn info_for(rel: &str, t: &str) -> Note {
    let meta = parse_note(t).meta; let title = title_of(t).unwrap_or_else(|| base_name(rel).strip_suffix(".md").unwrap_or(base_name(rel)).into()); let name = text(first(&meta, &["name"]));
    Note { path: rel.into(), title: trim(if name.is_empty() { &title } else { &name }).into(), project: re!(r"(?i)^projeler/([^/]+)/").captures(rel).map(|m| m[1].to_string()).unwrap_or_else(|| text(first(&meta, &["project"]))), kind: text(first(&meta, &["kind", "type"])), updated: text(first(&meta, &["updated_at", "updated", "modified", "created"])), meta }
}
/// Out of search and the prompt: private, untrusted, rejected, retired.
pub fn hidden_meta(m: &Map<String, Value>) -> bool { let w = |k: &str| text(m.get(k).unwrap_or(&Value::Null)).to_lowercase(); w("visibility") == "private" || text(first(m, &["trust", "kind"])).eq_ignore_ascii_case("untrusted") || w("validity") == "rejected" || RETIRED.contains(&w("status").as_str()) }
fn hidden_set(l: &[Note]) -> HashSet<String> {
    let (mut out, mut ids, mut names): (HashSet<String>, HashMap<String, &str>, HashMap<String, Option<&str>>) = Default::default(); for n in l { let id = text(first(&n.meta, &["id"])); if !id.is_empty() { ids.insert(id, &n.path); } names.entry(base_name(&n.path).to_lowercase()).and_modify(|x| *x = None).or_insert(Some(&n.path)); }
    for n in l {
        if hidden_meta(&n.meta) { out.insert(n.path.clone()); } let s = n.meta.get("supersedes").cloned().unwrap_or_default();
        for s in match s { Value::Array(a) => a, v if truthy(&v) => vec![v], _ => vec![] } { let v = lit(Some(&s)); let v = v.strip_prefix("[[").unwrap_or(&v); let v = v.strip_suffix("]]").unwrap_or(v); let to = ids.get(v).copied().or_else(|| if l.iter().any(|x| x.path == v) { Some(v) } else { names.get(&base_name(v).to_lowercase()).copied().flatten() }); if let Some(to) = to.filter(|t| *t != n.path) { out.insert(to.into()); } }
    } out
}

// ── The index ──
struct Index(Connection);
pub struct Put { info: Note, raw: String, sig: String, secs: Vec<Section> }
#[derive(Default)] pub struct Scan { puts: Vec<Put>, drops: Vec<String> }
struct Hit { path: String, heading: String, lines: Vec<Line>, score: f64 }
impl Index {
    fn open(file: &Path) -> rusqlite::Result<Self> { if let Some(d) = file.parent() { let _ = fs::create_dir_all(d); } Self::made(Connection::open(file)?) }
    fn made(c: Connection) -> rusqlite::Result<Self> { c.execute_batch("PRAGMA busy_timeout=5000; PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS notes(path TEXT PRIMARY KEY, sig TEXT, info TEXT); CREATE VIRTUAL TABLE IF NOT EXISTS sec USING fts5(path UNINDEXED, heading UNINDEXED, line UNINDEXED, body UNINDEXED, terms)")?; Ok(Self(c)) }
    fn sigs(&self) -> Result<HashMap<String, String>> { let mut q = self.0.prepare_cached("SELECT path, sig FROM notes")?; let r = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?; Ok(r.collect::<rusqlite::Result<_>>()?) }
    fn notes(&self) -> Result<Vec<Note>> { let mut q = self.0.prepare_cached("SELECT info FROM notes")?; let r = q.query_map([], |r| r.get::<_, String>(0))?; let mut l = vec![]; for s in r { l.push(serde_json::from_str(&s?)?); } Ok(l) }
    /// still: whether the file is as the scan saw it, so an older scan never replaces what a newer one stored.
    fn apply(&mut self, s: &Scan, still: impl Fn(&str, Option<&str>) -> bool) -> Result<usize> {
        if s.puts.is_empty() && s.drops.is_empty() { return Ok(0) } let t = self.0.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?; let mut n = 0;
        for p in &s.drops { if still(p, None) { t.execute("DELETE FROM notes WHERE path = ?", [p])?; t.execute("DELETE FROM sec WHERE path = ?", [p])?; n += 1; } }
        for e in &s.puts { let p = &e.info.path; if !still(p, Some(&e.raw)) { continue } t.execute("DELETE FROM sec WHERE path = ?", [p])?; t.execute("INSERT OR REPLACE INTO notes(path, sig, info) VALUES (?, ?, ?)", params![p, e.sig, serde_json::to_string(&e.info)?])?;
            let mut q = t.prepare_cached("INSERT INTO sec(path, heading, line, body, terms) VALUES (?, ?, ?, ?, ?)")?; for s in &e.secs { let words: Vec<String> = terms(&s.heading).into_iter().chain(s.lines.iter().flat_map(|l| terms(&l.text))).collect(); q.execute(params![p, s.heading, s.line as i64, serde_json::to_string(&s.lines)?, words.join(" ")])?; } n += 1; }
        t.commit()?; Ok(n)
    }
    /// allowed narrows the notes before ranking, so a big project never crowds out the one asked for.
    fn query(&self, ts: &[String], n: usize, allowed: Option<&[&str]>) -> Result<Vec<Hit>> {
        if ts.is_empty() || allowed.is_some_and(<[_]>::is_empty) { return Ok(vec![]) } let mut seen = HashSet::new(); let words = ts.iter().filter(|t| seen.insert(*t)).map(|t| format!("\"{t}\"")).collect::<Vec<_>>().join(" OR ");
        let row = |r: &rusqlite::Row| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, f64>(3)?)); let ask = |more: &str| format!("SELECT path, heading, body, bm25(sec) AS score FROM sec WHERE sec MATCH ?1 {more} ORDER BY score LIMIT ?2");
        let l: Vec<_> = match allowed { Some(a) => self.0.prepare_cached(&ask("AND path IN (SELECT value FROM json_each(?3))"))?.query_map(params![words, n as i64, serde_json::to_string(a)?], row)?.collect::<rusqlite::Result<_>>()?, None => self.0.prepare_cached(&ask(""))?.query_map(params![words, n as i64], row)?.collect::<rusqlite::Result<_>>()? };
        l.into_iter().map(|(path, heading, body, s)| Ok(Hit { path, heading, lines: serde_json::from_str(&body)?, score: -s })).collect()
    }
}

#[derive(Clone, Default)]
pub struct Options { pub root: String, pub state_dir: PathBuf, pub companion: String, pub no_secret_filter: bool, pub watch: bool }
#[derive(Default)] struct Seen { dirty: HashSet<String>, dirs: HashSet<String>, all: bool, last: Option<Instant> }
pub struct Vault { pub root: String, pub state: PathBuf, pub companion: String, filter: bool, watch: bool, lock_file: PathBuf, index: Mutex<Index>, seen: Arc<Mutex<Seen>>, watchers: Mutex<Vec<notify::RecommendedWatcher>>, pub walks: AtomicU32 }
#[derive(Default)] pub struct Search<'a> { pub project: &'a str, pub kind: &'a str, pub limit: usize, pub filter: Option<&'a dyn Fn(&Note) -> bool> }
/// A note as it is on disk; content and sha256 are None when it is not there.
pub struct Read { pub path: String, pub content: Option<String>, pub sha256: Option<String> }
impl Read { pub fn value(&self) -> Value { json!({ "path": self.path, "exists": self.content.is_some(), "content": self.content, "sha256": self.sha256 }) } }
/// One file a write changed: its text before (None: it was not there) and the SHA-256 it left.
#[derive(Clone, Debug)] pub struct Step { pub path: String, pub before: Option<String>, pub after: String }
/// A write on trial met something only the user may decide. Nothing of that file was written.
#[derive(Debug)] pub struct Ask; impl std::fmt::Display for Ask { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("This change needs the user's approval.") } } impl std::error::Error for Ask {}
/// While a write is on trial: whether text that disappears needs the user (not where words only move, or a card replaces the last one).
#[derive(Clone, Copy)] pub struct Trial { pub losses: bool }
thread_local! { static TRACE: std::cell::RefCell<Option<Vec<Step>>> = const { std::cell::RefCell::new(None) }; static TRIAL: std::cell::Cell<Option<Trial>> = const { std::cell::Cell::new(None) }; }
/// Whether text was taken out rather than added or reworded: most words of the changed lines are gone and clearly less stands in their place.
fn loses(before: &str, after: &str) -> bool {
    fn count(t: &str) -> HashMap<&str, i32> { let mut m = HashMap::new(); for l in t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("updated")) { *m.entry(l).or_insert(0) += 1; } m }
    let (a, b) = (count(before), count(after)); let words = |x: &HashMap<&str, i32>, y: &HashMap<&str, i32>| { let mut w: HashMap<String, i32> = HashMap::new(); for (l, n) in x { let more = n - y.get(l).unwrap_or(&0); if more > 0 { for s in l.split_whitespace() { *w.entry(s.into()).or_insert(0) += more; } } } w };
    let (gone, new) = (words(&a, &b), words(&b, &a)); let sum = |m: &HashMap<String, i32>| m.values().sum::<i32>(); let lost: i32 = gone.iter().map(|(w, n)| (n - new.get(w).unwrap_or(&0)).max(0)).sum(); lost * 2 > sum(&gone) && sum(&new) * 10 < sum(&gone) * 7
}
static OPENED: LazyLock<Mutex<HashMap<String, Arc<Vault>>>> = LazyLock::new(Default::default);
/// One open vault per folder and settings.
pub fn open(o: &Options) -> Result<Arc<Vault>> { let key = format!("{}\n{}\n{}\n{}\n{}", full(&o.root), o.state_dir.display(), o.companion, o.no_secret_filter, o.watch); if let Some(v) = OPENED.lock().unwrap().get(&key) { return Ok(v.clone()) } let v = Arc::new(Vault::open(o)?); OPENED.lock().unwrap().insert(key, v.clone()); Ok(v) }
pub fn close_all() { OPENED.lock().unwrap().clear(); }
impl Vault {
    pub fn open(o: &Options) -> Result<Self> {
        if o.root.is_empty() { bail!("No vault folder set.") } let root = full(&o.root);
        // By the real path, so two ways to the same folder share the index and the lock.
        let real = js::real(&root).unwrap_or_else(|| root.clone()); let state = o.state_dir.join("vault").join(&sha256(if case_insensitive(&root) { real.to_lowercase() } else { real.clone() }.as_bytes())[..12]);
        let index = Index::open(&state.join("index.sqlite")).or_else(|_| Index::made(Connection::open_in_memory()?))?;
        Ok(Self { state, companion: if o.companion.is_empty() { "Ana".into() } else { o.companion.clone() }, filter: !o.no_secret_filter, watch: o.watch, lock_file: Path::new(&real).join(".dispatch").join("write.lock"), index: Mutex::new(index), seen: Arc::new(Mutex::new(Seen { all: true, ..Default::default() })), watchers: Default::default(), walks: 0.into(), root })
    }
    pub fn real_root(&self) -> String { js::real(&self.root).unwrap_or_else(|| self.root.clone()) }
    fn note_step(&self, f: &str, before: Option<&[u8]>, after: &str) { TRACE.with_borrow_mut(|t| if let Some(l) = t { let (path, after) = (self.rel_of(f), sha256(after.as_bytes())); match l.iter_mut().find(|s| s.path == path) { Some(s) => s.after = after, None => l.push(Step { path, before: before.map(|b| String::from_utf8_lossy(b).into_owned()), after }) } }) }
    /// What f wrote to the vault on this thread, so it can be put back later. It stops with Ask before the first file only the user may change.
    pub fn traced<T>(&self, trial: Trial, f: impl FnOnce() -> Result<T>) -> (Result<T>, Vec<Step>) { TRACE.set(Some(vec![])); TRIAL.set(Some(trial)); let r = f(); TRIAL.set(None); (r, TRACE.take().unwrap_or_default()) }
    /// Right before a file is written, by where it really lies and the text that would really land there. The main folder (all but its session
    /// card, threads and journal), readings of the user, text that disappears, and a note whose old text holds a secret (undo would copy it).
    fn may(&self, f: &str, before: Option<&[u8]>, after: &str) -> Result<()> {
        let Some(t) = TRIAL.get() else { return Ok(()) };
        // The deepest part that exists, links followed, and the rest as it is written.
        let real = |p: &str| { let p = p.replace('/', "\\"); let mut at = p.as_str(); loop { if let Some(r) = js::real(at) { break format!("{}{}", r.trim_end_matches('\\'), &p[at.len()..]) } match at.rsplit_once('\\') { Some((d, _)) => at = d, None => break p.clone() } }.split('\\').filter(|s| *s != ".").collect::<Vec<_>>().join("\\").to_lowercase() };
        let under = |dir: &str| real(f).strip_prefix(&format!("{}\\", real(&js::join(&self.root, dir)))).map(String::from); let words = self.rel_of(f).to_lowercase(); let words: Vec<&str> = words.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
        let inside = under(&self.companion).or_else(|| (words.len() > 1 && words[0] == self.companion.to_lowercase()).then(|| words[1..].join("\\")));
        if inside.is_some_and(|r| !["last-session.md", "threads.md", "journal.md"].contains(&r.as_str())) || words.first() == Some(&"gozlemler") || under("gozlemler").is_some() { bail!(Ask) }
        let of_user = |t: &str| { let m = parse_note(t).meta; ["inference", "user"].contains(&m.get("kind").map(text).unwrap_or_default().to_lowercase().as_str()) }; if of_user(after) { bail!(Ask) }
        // Text that is not UTF-8 could not be put back as it was.
        if let Some(b) = before { let Ok(b) = std::str::from_utf8(b) else { bail!(Ask) }; if of_user(b) || self.check_secrets(b).is_err() || t.losses && loses(b, after) { bail!(Ask) } } Ok(())
    }
    /// Undoes a traced write. All or nothing: a note that changed since is a conflict. A note the write made goes to the vault's archive,
    /// or away when the write itself did not go through (never: nobody asked for that note yet).
    pub fn put_back(&self, steps: &[Step], never: bool) -> Result<()> {
        self.locked(|| {
            let mut now = vec![]; for s in steps { let f = self.note_path(&s.path)?; let b = fs::read(&f).ok().filter(|b| sha256(b) == s.after).ok_or_else(|| anyhow!("The note changed after this, so it cannot be undone on its own. Undo the later change first, or edit the note."))?; now.push((f, b)); }
            let mut done: Vec<&(String, Vec<u8>)> = vec![]; let r = (|| -> Result<()> { for (s, n) in steps.iter().zip(&now).rev() { let (f, b) = n; if fs::read(f).ok().as_ref() != Some(b) { bail!("The note changed after this, so it cannot be undone on its own. Undo the later change first, or edit the note.") } match &s.before { Some(t) => { self.backup(f, b)?; atomic_write(Path::new(f), t)?; self.touched(f); } None if never => { fs::remove_file(f)?; self.touched(f); } None => self.retire(&s.path)? } done.push(n); } Ok(()) })();
            // One of them did not work: the others go back to how they were, so it can be tried again.
            if r.is_err() { for (f, b) in done { let _ = atomic_write(Path::new(f), &String::from_utf8_lossy(b)); self.touched(f); } } r
        })
    }
    pub fn check_secrets(&self, t: &str) -> Result<()> { if self.filter && let Some(hit) = find_secret(t) { bail!("Refused: the text looks like it contains a {hit}. Never write passwords, tokens or keys into memory.") } Ok(()) }
    /// On the text that would land on disk; what the note already had does not count again.
    pub fn secrets_added(&self, next: &str, before: &str) -> Result<()> { if self.filter && secret_count(next) > secret_count(before) { self.check_secrets(next)?; } Ok(()) }
    pub fn mask(&self, t: &str) -> String { if self.filter { mask_secrets(t) } else { t.into() } }
    /// A path inside the vault, like projeler/<name>/Notlar.md, to the file. First the words, then where it really leads.
    pub fn abs(&self, rel: &str) -> Result<String> {
        let c = rel.replace('\\', "/"); let mut c = c.as_str(); while let Some(r) = c.strip_prefix("./") { c = r.trim_start_matches('/'); } let drive = c.as_bytes().get(1) == Some(&b':') && c.as_bytes()[0].is_ascii_alphabetic();
        if trim(c).is_empty() || c.contains('\0') || c.starts_with('/') || drive || c.split('/').any(|s| s == "..") { bail!("Path \"{rel}\" is not a vault path. Give a path inside the vault, like projeler/<name>/Notlar.md.") } self.guard(&at(&self.root, c), rel)
    }
    /// The one boundary check, right before anything touches the disk: under the vault by its words, and its real target (the deepest part
    /// that exists, links followed) in the vault's real folder or a trusted link's.
    pub fn guard(&self, p: &str, shown: &str) -> Result<String> {
        let p = full(p); if !under(&p, &self.root) { bail!("Path \"{shown}\" is outside the vault.") } let ci = case_insensitive(&self.root); let (mut probe, mut tail) = (p.clone(), vec![]);
        while !exists(&probe) && !same(&probe, &self.root, ci) { let up = js::dirname(&probe); if up == probe { break } tail.insert(0, probe[up.len()..].trim_start_matches(js::SEP).to_string()); probe = up; }
        let real = js::real(&probe).or_else(|| same(&probe, &self.root, ci).then(|| self.root.clone())).map(|r| tail.iter().fold(r, |r, t| js::join(&r, t))); if !real.is_some_and(|r| trusted_roots(&self.root).iter().any(|x| under(&r, x))) { bail!("Path \"{shown}\" leads outside the vault through a folder link the vault does not trust.") } Ok(p)
    }
    pub fn note_path(&self, rel: &str) -> Result<String> { if !is_md(rel) { bail!("Notes are Markdown files: the path must end in .md.") } self.abs(rel) }
    pub fn rel_of(&self, f: &str) -> String { f.get(self.root.len()..).unwrap_or(f).trim_start_matches(js::SEP).replace('\\', "/") }
    fn reachable(&self, rel: &str) -> bool { self.abs(rel).is_ok() }
    fn sig_now(&self, rel: &str) -> Option<String> { raw_sig(&at(&self.root, rel)).map(|s| s.0) }
    fn entry(&self, rel: &str) -> Option<Put> {
        if !self.reachable(rel) { return None } let f = at(&self.root, rel); let (raw, changed) = raw_sig(&f)?; let t = js::read_text(Path::new(&f))?; let info = info_for(rel, &t); let secs = sections(&t, &info.title);
        // Changed in the last two seconds: its time may not have settled, so it is read again next time.
        Some(Put { sig: if js::now() as f64 - changed < 2000. { format!("fresh:{raw}") } else { raw.clone() }, raw, info, secs })
    }
    /// Everything that changed since the index was written.
    pub fn scan(&self) -> Result<Scan> {
        self.walks.fetch_add(1, Ordering::Relaxed); let old = self.index.lock().unwrap().sigs()?; let mut s = Scan::default(); let now: HashSet<String> = walk(&self.root, &trusted_roots(&self.root)).into_iter().collect();
        let mut l: Vec<&String> = now.iter().collect(); l.sort(); for rel in l { if let Some(raw) = self.sig_now(rel) && old.get(rel) != Some(&raw) && let Some(e) = self.entry(rel) { s.puts.push(e); } } s.drops = old.into_keys().filter(|p| !now.contains(p)).collect(); Ok(s)
    }
    /// The same for a few files and folders the watcher spoke of.
    fn scan_only(&self, mut only: HashSet<String>, dirs: HashSet<String>) -> Result<Scan> {
        let old = self.index.lock().unwrap().sigs()?; let mut s = Scan::default(); let roots = trusted_roots(&self.root);
        for d in dirs {
            let d = d.trim_end_matches('/'); let prefix = format!("{d}/"); let dir = at(&self.root, d); let found: HashSet<String> = if Path::new(&dir).exists() && self.reachable(&format!("{d}/x.md")) && !d.split('/').any(skip_dir) { walk(&dir, &roots).into_iter().map(|r| prefix.clone() + &r).collect() } else { Default::default() };
            only.extend(old.keys().filter(|p| p.starts_with(&prefix) && !found.contains(*p)).cloned()); only.extend(found);
        }
        for rel in only {
            let mut parts: Vec<&str> = rel.split('/').collect(); let name = parts.pop().unwrap_or(""); let raw = self.sig_now(&rel);
            // Gone, skipped, or leading outside the trusted folders now: it leaves the index.
            if raw.is_none() || skip_file(name) || parts.iter().any(|p| skip_dir(p)) || !self.reachable(&rel) { if old.contains_key(&rel) { s.drops.push(rel); } continue } if old.get(&rel) != raw.as_ref() && let Some(e) = self.entry(&rel) { s.puts.push(e); }
        } Ok(s)
    }
    pub fn commit(&self, s: &Scan) -> Result<usize> { self.index.lock().unwrap().apply(s, |rel, raw| match raw { None => self.sig_now(rel).is_none() || !self.reachable(rel), Some(r) => self.reachable(rel) && self.sig_now(rel).as_deref() == Some(r) }) }
    fn start_watch(&self) {
        let mut w = self.watchers.lock().unwrap(); if !self.watch || !w.is_empty() { return } use notify::{RecursiveMode, Watcher as _};
        let mut add = |dir: String, prefix: String| {
            let (seen, base) = (self.seen.clone(), PathBuf::from(&dir)); let made = notify::recommended_watcher(move |e: notify::Result<notify::Event>| { let mut s = seen.lock().unwrap(); let Ok(e) = e else { s.all = true; return }; if e.need_rescan() { s.all = true; }
                for p in e.paths { let Ok(r) = p.strip_prefix(&base) else { continue }; let r = r.to_string_lossy().replace('\\', "/"); if r.is_empty() { continue } let r = if prefix.is_empty() { r } else { format!("{prefix}/{r}") }; if is_md(&r) { s.dirty.insert(r); } else if !r.split('/').any(|x| x.starts_with('.')) { s.dirs.insert(r); } } });
            match made.and_then(|mut x| x.watch(Path::new(&dir), RecursiveMode::Recursive).map(|_| x)) { Ok(x) => w.push(x), Err(_) => self.seen.lock().unwrap().all = true }
        };
        add(self.root.clone(), String::new()); let roots = trusted_roots(&self.root); for rel in read_links(&self.root).keys() { if let Some(t) = js::real(&js::join(&self.root, rel)).filter(|t| roots.iter().any(|r| under(t, r))) { add(t, rel.clone()); } }
    }
    /// Brings the index up to date: with the watcher on only what it reported, and everything every 30 seconds. How many notes changed.
    pub fn sync(&self) -> Result<usize> {
        if !Path::new(&self.root).exists() { return Ok(0) } self.start_watch(); let watched = !self.watchers.lock().unwrap().is_empty();
        let part = { let mut s = self.seen.lock().unwrap(); let (f, d) = (std::mem::take(&mut s.dirty), std::mem::take(&mut s.dirs)); if watched && !s.all && s.last.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) { Some((f, d)) } else { s.all = false; s.last = Some(Instant::now()); None } };
        match part { None => self.commit(&self.scan()?), Some((mut f, d)) => { f.extend(self.index.lock().unwrap().sigs()?.into_iter().filter(|s| s.1.starts_with("fresh:")).map(|s| s.0)); if f.is_empty() && d.is_empty() { Ok(0) } else { self.commit(&self.scan_only(f, d)?) } } }
    }
    pub fn touched(&self, f: &str) { let r = self.rel_of(f); self.seen.lock().unwrap().dirty.insert(r); }
    /// The best sections, each with its heading and up to three matching lines.
    pub fn search(&self, query: &str, o: &Search) -> Result<Vec<Value>> {
        self.sync()?; let ts = terms(query); if ts.is_empty() { return Ok(vec![]) } let index = self.index.lock().unwrap(); let list = index.notes()?; let hidden = hidden_set(&list); let (project, kind) = (fold(o.project), fold(o.kind));
        let ok: Vec<&str> = list.iter().filter(|n| !hidden.contains(&n.path) && (project.is_empty() || fold(&n.project) == project) && (kind.is_empty() || fold(&n.kind) == kind) && o.filter.is_none_or(|f| f(n))).map(|n| n.path.as_str()).collect(); let n = if o.limit == 0 { 8 } else { o.limit.min(25) };
        let mut rows = index.query(&ts, (n * 20).max(200), (ok.len() != list.len()).then_some(&ok[..]))?; drop(index); let info: HashMap<&str, &Note> = list.iter().map(|n| (n.path.as_str(), n)).collect(); rows.retain(|r| info.contains_key(r.path.as_str())); let hit = |t: &str| terms(t).iter().any(|w| ts.contains(w));
        for r in &mut rows { if hit(&r.heading) || hit(&info[r.path.as_str()].title) { r.score *= 1.5; } } rows.sort_by(|a, b| b.score.total_cmp(&a.score)); rows.truncate(n);
        Ok(rows.into_iter().map(|r| {
            let note = info[r.path.as_str()]; let mut l: Vec<(&Line, usize)> = r.lines.iter().map(|l| (l, terms(&l.text).iter().filter(|t| ts.contains(t)).count())).filter(|x| x.1 > 0).collect(); l.sort_by(|a, b| b.1.cmp(&a.1)); l.truncate(3); l.sort_by_key(|x| x.0.n);
            let mut o = json!({ "path": r.path, "title": note.title, "heading": r.heading }); if !note.project.is_empty() { o["project"] = note.project.as_str().into(); } if !note.kind.is_empty() { o["kind"] = note.kind.as_str().into(); } o["lines"] = l.iter().map(|x| format!("L{}: {}", x.0.n, cut(&x.0.text, 300))).collect(); o
        }).collect())
    }
    pub fn notes(&self) -> Result<Vec<Note>> { self.sync()?; let l = self.index.lock().unwrap().notes()?; let h = hidden_set(&l); Ok(l.into_iter().filter(|n| !h.contains(&n.path)).collect()) }
    pub fn read(&self, rel: &str) -> Result<Read> { let f = self.abs(rel)?; let path = self.rel_of(&f); match fs::read(&f) { Ok(b) => Ok(Read { path, sha256: Some(sha256(&b)), content: Some(String::from_utf8_lossy(&b).into_owned()) }), Err(e) if e.kind() == ErrorKind::NotFound => Ok(Read { path, content: None, sha256: None }), Err(e) => Err(e.into()) } }
    fn backup(&self, f: &str, old: &[u8]) -> Result<()> {
        let d = self.state.join("backups"); fs::create_dir_all(&d)?; fs::write(d.join(format!("{}-{}", js::iso(js::now()).replace([':', '.'], "-"), self.rel_of(f).replace(['/', ':'], "__"))), old)?; let mut l = js::names(&d, "").unwrap_or_default(); l.sort(); for x in &l[..l.len().saturating_sub(200)] { let _ = fs::remove_file(d.join(x)); } Ok(())
    }
    /// Every write to the vault takes this one lock, kept in the vault itself, so every program that writes it waits for the same file.
    pub fn locked<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> { let _held = Lock::normal(&self.lock_file)?; f() }
    /// Under the lock already held: a new note, never over another one.
    pub fn create_now(&self, rel: &str, t: &str) -> Result<Value> { let f = self.note_path(rel)?; let there = || anyhow!("\"{}\" already exists. Read it with memory_open and change it with memory_note_edit.", self.rel_of(&f)); if Path::new(&f).exists() { return Err(there()) } self.may(&f, None, t)?; create_exclusive(Path::new(&f), t).map_err(|e| if e.kind() == ErrorKind::AlreadyExists { there() } else { e.into() })?; self.note_step(&f, None, t); self.touched(&f); Ok(json!({ "status": "created", "path": self.rel_of(&f), "sha256": sha256(t.as_bytes()) })) }
    /// content, or meta (as JSON frontmatter) and body.
    pub fn create(&self, rel: &str, t: &str) -> Result<Value> { self.note_path(rel)?; self.check_secrets(t)?; self.locked(|| self.create_now(rel, t)) }
    /// Checked by the SHA-256 of what was read; each edit's old text must occur exactly once. content replaces the whole note, or makes it.
    pub fn edit_now(&self, rel: &str, expected: Option<&str>, edits: &Value, content: Option<&str>) -> Result<Value> {
        let f = self.note_path(rel)?; let path = self.rel_of(&f); let said = |s: &str, t: &str| json!({ "status": s, "path": path, "sha256": sha256(t.as_bytes()) });
        let old = match fs::read(&f) { Ok(b) => b, Err(e) if e.kind() == ErrorKind::NotFound => { if expected.is_some_and(|e| !e.is_empty()) { bail!("Conflict: \"{path}\" does not exist any more.") } let c = content.ok_or_else(|| anyhow!("The note does not exist: give content to create it."))?; self.check_secrets(c)?; self.may(&f, None, c)?; create_exclusive(Path::new(&f), c)?; self.note_step(&f, None, c); self.touched(&f); return Ok(said("created", c)) } Err(e) => return Err(e.into()) };
        if expected != Some(&sha256(&old)) { bail!("Conflict: \"{path}\" changed since you read it. Read it again with memory_open and retry.") } let before = String::from_utf8_lossy(&old).into_owned(); let mut t = before.clone();
        match content {
            Some(c) => t = c.into(),
            None => {
                let l = edits.as_array().filter(|l| !l.is_empty()).ok_or_else(|| anyhow!("Give edits ([{{old, new}}]) or content."))?; let crlf = t.contains("\r\n"); let word = |v: &Value| { let s = if v.is_null() { String::new() } else { lit(Some(v)) }; if crlf { s.replace("\r\n", "\n").replace('\n', "\r\n") } else { s } };
                for e in l { let (o, n) = (word(&e["old"]), word(&e["new"])); match if o.is_empty() { 0 } else { t.matches(&*o).count() } { 1 => t = t.replacen(&*o, &n, 1), 0 => bail!("Conflict: the anchor \"{}\" was not found.", cut(&o, 60)), c => bail!("Conflict: the anchor \"{}\" occurs {c} times; give a longer one.", cut(&o, 60)) } }
            }
        }
        if t == before { return Ok(json!({ "status": "unchanged", "path": path, "sha256": sha256(&old) })) } self.secrets_added(&t, &before)?;
        // Once more right before the write: another program (Obsidian) may have saved meanwhile.
        if fs::read(&f).ok().as_ref() != Some(&old) { bail!("Conflict: \"{path}\" changed on disk while it was being saved. Read it again with memory_open and retry.") } self.may(&f, Some(&old), &t)?; self.backup(&f, &old)?; atomic_write(Path::new(&f), &t)?; self.note_step(&f, Some(&old), &t); self.touched(&f); Ok(said("written", &t))
    }
    pub fn edit(&self, rel: &str, expected: Option<&str>, edits: &Value, content: Option<&str>) -> Result<Value> { self.note_path(rel)?; if let Some(c) = content { self.check_secrets(c)?; } for e in edits.as_array().into_iter().flatten() { self.check_secrets(&text(&e["new"]))?; } self.locked(|| self.edit_now(rel, expected, edits, content)) }
    /// Into the vault's archive instead of deleting it.
    pub fn retire(&self, rel: &str) -> Result<()> {
        if TRIAL.get().is_some() { bail!(Ask) }
        let f = self.abs(rel)?; let name = format!("{}-{}", cut(&js::iso(js::now()), 10), base_name(rel)); let dir = js::join(&self.root, "Arsiv\\silinen"); let mut to = js::join(&dir, &name); to = self.guard(&to, &to)?; if exists(&to) { to = js::join(&dir, &format!("{}-{}.md", no_md(&name), js::hex(3))); to = self.guard(&to, &to)?; }
        fs::create_dir_all(&dir)?; self.guard(&to, &to)?; fs::rename(&f, &to)?; self.touched(&f); Ok(())
    }
    pub fn projects(&self) -> Vec<String> { let mut l: Vec<String> = fs::read_dir(js::join(&self.root, "projeler")).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink())).map(|e| e.file_name().to_string_lossy().into_owned()).collect(); l.sort(); l }
    pub fn project_dir(name: &str) -> String { format!("projeler/{}", trim(&safe(name))) }
    pub fn graph(self: &Arc<Self>, dir: &str) -> Notes { Notes { vault: self.clone(), dir: dir.into() } }
}
fn safe(n: &str) -> String { n.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c < ' ' { '-' } else { c }).collect() }

// ── Entities as notes: <dir>/hafiza/<name>.md, so the same graph tools work on a vault ──
/// One note per entity: frontmatter (name, kind, summary, pinned, updated_at), its facts as a list, its relations as "- <type> [[<to>]]"
/// under "## İlişkiler". Other words in the note are kept (_meta, _prose, _tail).
pub fn parse_entity(t: &str, base: &str) -> (Entity, Vec<Relation>) {
    let p = parse_note(t); let name = text(first(&p.meta, &["name"])); let name = if name.is_empty() { title_of(p.body).unwrap_or_else(|| base.into()) } else { name }; let name = trim(&name).to_string(); let (mut facts, mut prose, mut rels, mut tail, mut part) = (vec![], Vec::<&str>::new(), vec![], Vec::<&str>::new(), 0);
    for l in lines(p.body) {
        if part == 0 && facts.is_empty() && prose.is_empty() && re!(r"^#\s+").is_match(l) { continue } if re!(r"(?i)^##\s+(İlişkiler|Iliskiler|Relations)\s*$").is_match(l) { part = 1; continue } if re!(r"^##\s+").is_match(l) { part = 2; } let full = !trim(l).is_empty();
        match part {
            0 => if let Some(m) = re!(r"^[-*]\s+(.*\S)\s*$").captures(l) { facts.push(m[1].to_string()); } else if full { prose.push(l); },
            1 => if let Some(m) = re!(r"^[-*]\s+(.+?)\s+\[\[([^\]|]+)(?:\|[^\]]*)?\]\]\s*$").captures(l) { rels.push(Relation { from: name.clone(), kind: m[1].into(), to: trim(&m[2]).into(), more: Map::new() }); } else if full { tail.push(l); },
            _ => tail.push(l),
        }
    }
    let kind = text(first(&p.meta, &["kind", "entityType"])); let mut rest = p.meta.clone(); for k in ["name", "kind", "entityType", "summary", "pinned", "updated_at", "updatedAt"] { rest.shift_remove(k); }
    let more = json!({ "summary": text(first(&p.meta, &["summary"])), "pinned": truthy(first(&p.meta, &["pinned"])), "updatedAt": text(first(&p.meta, &["updated_at", "updatedAt"])), "_meta": rest, "_prose": prose, "_tail": trim(&tail.join("\n")) });
    (Entity { name, kind: if kind.is_empty() { "note".into() } else { kind }, facts, more: more.as_object().cloned().unwrap_or_default() }, rels)
}
pub fn render_entity(e: &Entity, rels: &[&Relation]) -> String {
    let g = |k: &str| e.more.get(k).unwrap_or(&Value::Null); let mut m = g("_meta").as_object().cloned().unwrap_or_default(); let when = text(g("updatedAt")); for (k, v) in [("name", json!(e.name)), ("kind", json!(e.kind)), ("summary", or(g("summary"), &"".into()).clone()), ("pinned", truthy(g("pinned")).into()), ("updated_at", if when.is_empty() { js::iso(js::now()) } else { when }.into())] { m.insert(k.into(), v); }
    if !m.get("visibility").is_some_and(truthy) { m.insert("visibility".into(), "internal".into()); } let mut o = format!("{}# {}\n\n", frontmatter(&m), e.name); let prose: Vec<&str> = g("_prose").as_array().into_iter().flatten().filter_map(Value::as_str).collect(); if !prose.is_empty() { o += &(prose.join("\n") + "\n\n"); }
    for f in &e.facts { o += &format!("- {f}\n"); } if !rels.is_empty() { o += "\n## İlişkiler\n\n"; for r in rels { o += &format!("- {} [[{}]]\n", r.kind, r.to); } } let tail = text(g("_tail")); if !tail.is_empty() { o += &format!("\n{tail}\n"); } o
}
pub struct Notes { pub vault: Arc<Vault>, pub dir: String }
struct Loaded { file: String, sha: String, state: String }
fn state_of(e: &Entity, rels: &[&Relation]) -> String { json!([e.name, e.kind, e.facts, e.more, rels.iter().map(|r| [&r.kind, &r.to]).collect::<Vec<_>>()]).to_string() }
fn rels_of<'a>(all: &'a [Relation], name: &str) -> Vec<&'a Relation> { all.iter().filter(|r| r.from == name).collect() }
impl Notes {
    fn folder(&self) -> Result<String> { self.vault.abs(&format!("{}/hafiza", self.dir)) }
    fn load_all(&self) -> Result<(Data, HashMap<String, Loaded>)> {
        let (mut d, mut loaded) = (Data::default(), HashMap::new()); let mut l = self.folder().ok().and_then(|f| js::names(Path::new(&f), "")).unwrap_or_default(); l.retain(|f| is_md(f) && !f.starts_with('.')); l.sort();
        for f in l {
            // A link out of the vault is not read.
            let Ok(file) = self.vault.abs(&format!("{}/hafiza/{f}", self.dir)) else { continue }; let b = fs::read(&file)?; let (e, rels) = parse_entity(&String::from_utf8_lossy(&b), no_md(&f)); if loaded.contains_key(&e.name) { continue }
            loaded.insert(e.name.clone(), Loaded { file, sha: sha256(&b), state: state_of(&e, &rels.iter().collect::<Vec<_>>()) }); d.entities.push(e); d.relations.extend(rels);
        } Ok((d, loaded))
    }
    fn save(&self, d: &Data, was: &HashMap<String, Loaded>) -> Result<()> {
        let v = &self.vault; let (mut old, mut new) = (vec![], vec![]);
        for e in &d.entities {
            let rels = rels_of(&d.relations, &e.name); let w = was.get(&e.name); if w.is_some_and(|w| w.state == state_of(e, &rels)) { continue } let t = render_entity(e, &rels);
            match w { Some(w) => { v.secrets_added(&t, &js::read_text(Path::new(&v.guard(&w.file, &w.file)?)).unwrap_or_default())?; old.push((w, t)); } None => { v.check_secrets(&t)?; new.push((&e.name, t)); } }
        }
        // Changed by hand since it was read: a conflict, not overwritten.
        for (w, _) in &old { if fs::read(&w.file).ok().map(|b| sha256(&b)).as_ref() != Some(&w.sha) { bail!("Conflict: \"{}\" changed on disk since it was read. Try again.", v.rel_of(&w.file)) } } for (w, t) in &old { let was = fs::read(&w.file).ok(); v.may(&w.file, was.as_deref(), t)?; atomic_write(Path::new(&v.guard(&w.file, &w.file)?), t)?; v.note_step(&w.file, was.as_deref(), t); v.touched(&w.file); }
        if !new.is_empty() {
            // A name no other note in the folder has, whatever its capitals, and never over another file.
            let dir = self.folder()?; let mut taken: HashSet<String> = js::names(Path::new(&dir), "").unwrap_or_default().iter().map(|f| f.to_lowercase()).collect();
            for (name, t) in new { let s = safe(name); let base = cut(s.trim_end_matches(['.', ' ']), 120); let base = if base.is_empty() { "entity" } else { &base }; for i in 1.. {
                let f = if i == 1 { format!("{base}.md") } else { format!("{base}-{i}.md") }; if !taken.insert(f.to_lowercase()) { continue } let to = js::join(&dir, &f); v.may(&to, None, &t)?; match create_exclusive(Path::new(&v.guard(&to, &to)?), &t) { Ok(()) => { v.note_step(&to, None, &t); v.touched(&to); break } Err(e) if e.kind() == ErrorKind::AlreadyExists => {} Err(e) => return Err(e.into()) }
            } }
        }
        let kept: HashSet<&String> = d.entities.iter().map(|e| &e.name).collect(); let mut gone: Vec<&Loaded> = was.iter().filter(|w| !kept.contains(w.0)).map(|w| w.1).collect(); gone.sort_by(|a, b| a.file.cmp(&b.file)); for w in gone { v.retire(&v.rel_of(&w.file))?; } Ok(())
    }
}
impl Memory for Notes {
    fn load(&self) -> Result<Data> { Ok(self.load_all()?.0) }
    fn change(&self, f: &mut dyn FnMut(&mut Data) -> Result<Value>) -> Result<Value> { self.vault.locked(|| { let (mut d, was) = self.load_all()?; let r = f(&mut d)?; self.save(&d, &was)?; Ok(r) }) }
}
/// Whether a file was changed within the last while, for whoever waits for a note to settle.
pub fn changed_within(f: &Path, d: Duration) -> bool { fs::metadata(f).and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|x| x < d)) }
