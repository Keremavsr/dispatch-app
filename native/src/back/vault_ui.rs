//! Second brain panel (Brain > Second brain): what the vault holds, a map of its notes, what a session starts with, and
//! the user's own keep / retire decisions. Every write goes through the vault's lock and SHA checks: a note changed on disk
//! since the panel read it is a conflict, never overwritten. Nothing is deleted for good: "archive" moves a note to
//! Arsiv/<its path> (restore moves it back), "trash" uses the system trash.
use super::{js::{self, lit, text, trim}, memory::Store, vault::{self, Vault, fold, hidden_meta, parse_note, sha256}, vault_context as vc, vault_tools as vt};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, fs, path::Path, sync::{LazyLock, Mutex}};

macro_rules! re { ($r:expr) => {{ static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($r).unwrap()); &*R }} }
pub const ARCHIVE: &str = "Arsiv";
pub const FOLDERS: [&str; 8] = ["Ana", "projeler", "knowledge", "daily", "gorevler", "kisiler", "gozlemler", ARCHIVE];
const MAX_FILES: usize = 20000;
const META_KEYS: [&str; 6] = ["kind", "summary", "pinned", "visibility", "validity", "review_at"];
const OFF: &str = "Vault mode is off. Turn it on in Settings > Memory > Vault.";
fn date_of(v: &Value) -> String { re!(r"\d{4}-\d{2}-\d{2}").find(&text(v)).map(|m| m.as_str().into()).unwrap_or_default() }
fn archive_dir(s: &str) -> bool { re!(r"(?i)^(arsiv|arşiv|eski)$").is_match(s) }
pub fn is_archived(rel: &str) -> bool { let segs: Vec<&str> = rel.split('/').collect(); segs[..segs.len() - 1].iter().any(|s| archive_dir(s)) }
fn posix_base(rel: &str, ext: &str) -> String { let b = rel.rsplit('/').next().unwrap_or(rel); b.strip_suffix(ext).unwrap_or(b).into() }
fn real_or(p: &str) -> Option<String> { js::real(p) }

// ── Frontmatter edits that keep the note's own format ─────────────────────
fn yaml_value(v: &Value) -> String {
    match v {
        Value::Bool(_) | Value::Number(_) => js::lit(Some(v)),
        Value::Array(l) => format!("[{}]", l.iter().map(yaml_value).collect::<Vec<_>>().join(", ")),
        _ => { let s = lit(Some(v)); if re!(r"^[\w./ -]*$").is_match(&s) && s.trim() == s && !s.is_empty() && !re!(r"(?i)^(true|false|null|~|-?\d+(\.\d+)?)$").is_match(&s) && !re!(r"^[-?]").is_match(&s) { s } else { serde_json::to_string(&s).unwrap_or_default() } }
    }
}
fn gone(v: &Value) -> bool { v.is_null() || v.as_str() == Some("") }
/// Sets frontmatter keys (null or "" removes one): JSON frontmatter stays JSON, flat YAML keeps the lines it does not change.
pub fn set_meta(t: &str, patch: &Map<String, Value>) -> Result<String> {
    let t = t.strip_prefix('\u{feff}').unwrap_or(t); let eol = if t.contains("\r\n") { "\r\n" } else { "\n" };
    let Some(m) = re!(r"^---\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)").captures(t) else {
        let lines: Vec<String> = patch.iter().filter(|(_, v)| !gone(v)).map(|(k, v)| format!("{k}: {}", yaml_value(v))).collect();
        return Ok(if lines.is_empty() { t.into() } else { format!("---{eol}{}{eol}---{eol}{t}", lines.join(eol)) })
    };
    let rest = &t[m[0].len()..]; let head = &m[1];
    if head.trim().starts_with('{') {
        let mut meta: Map<String, Value> = serde_json::from_str(head).map_err(|_| anyhow!("This note's frontmatter is not valid JSON; fix it in the editor first."))?;
        for (k, v) in patch { if gone(v) { meta.shift_remove(k); } else { meta.insert(k.clone(), v.clone()); } }
        return Ok(format!("---{eol}{}{eol}---{eol}{rest}", js::json_pretty(&Value::Object(meta)).replace('\n', eol)))
    }
    let mut lines: Vec<String> = re!(r"\r?\n").split(head).map(String::from).collect();
    for (k, v) in patch {
        let key = Regex::new(&format!(r"^{}\s*:", regex::escape(k))).unwrap();
        let at = lines.iter().position(|l| key.is_match(l));
        let value = (!gone(v)).then(|| format!("{k}: {}", yaml_value(v)));
        match at {
            Some(at) => { let mut end = at + 1; while end < lines.len() && re!(r"^\s*-\s").is_match(&lines[end]) { end += 1; } lines.splice(at..end, value); }
            None => if let Some(v) = value { lines.push(v); },
        }
    }
    Ok(format!("---{eol}{}{eol}---{eol}{rest}", lines.join(eol)))
}

// ── Links between notes ────────────────────────────────────────────────────
pub fn links_in(body: &str) -> (Vec<String>, Vec<String>) {
    let wiki = re!(r"\[\[([^\]|#\n]+)(?:#[^\]|\n]*)?(?:\|[^\]\n]*)?\]\]").captures_iter(body).map(|m| trim(&m[1]).to_string()).collect();
    let ticked = re!(r"(?i)`([^`\n]*/[^`\n]*\.md)`").captures_iter(body).map(|m| trim(&m[1]).to_string());
    let linked = re!(r"(?i)\]\(<?([^)>\n]*/[^)>\n]*\.md)>?\)").captures_iter(body).map(|m| { let r = trim(&m[1]).to_string(); js::decode_uri(&r).unwrap_or(r) });
    let blank = re!(r"`[^`\n]*`").replace_all(body, " ");
    let bare: Vec<String> = re!(r#"(?im)(?:^|[\s(\["'])((?:[\w.\-ğüşıöçĞÜŞİÖÇ]+/)+[\w.\-ğüşıöçĞÜŞİÖÇ]+\.md)\b"#).captures_iter(&blank).map(|m| m[1].to_string()).collect();
    let mut paths: Vec<String> = vec![]; for p in ticked.chain(linked).chain(bare) { if !paths.contains(&p) { paths.push(p); } }
    (wiki, paths)
}
pub fn scopes_in(body: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for m in re!(r"(?i)\[(?:kapsam|scope)\s*:\s*([^\]]+)\]").captures_iter(body) { for s in m[1].split(',') { let s = trim(s).to_string(); if !s.is_empty() && !out.contains(&s) { out.push(s); } } }
    out
}

#[derive(Clone)] struct Entry { v: Value, wiki: Vec<String>, paths: Vec<String>, supersedes: Vec<String>, id: String, name: String, title: String }
static CACHE: LazyLock<Mutex<HashMap<String, (String, Entry)>>> = LazyLock::new(Default::default);

/// The panel, on this tab's memory store. `trash` sends a file to the system trash; `reveal` shows it in Explorer.
pub struct Ui<'a> { pub memory: Option<Store>, pub workspace: String, pub home: String, pub trash: &'a dyn Fn(&str) -> bool }

fn mtime_ms(m: &fs::Metadata, f: fn(&fs::Metadata) -> std::io::Result<std::time::SystemTime>) -> f64 { f(m).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0., |d| d.as_secs_f64() * 1000.) }
fn first_title(meta: &Map<String, Value>, body: &str, rel: &str) -> String {
    let g = |k: &str| meta.get(k).filter(|v| js::truthy(v)).map(|v| text(v));
    trim(&g("name").or_else(|| g("title")).or_else(|| re!(r"(?m)^#\s+(.+)$").captures(body).map(|c| c[1].to_string())).unwrap_or_else(|| posix_base(rel, ".md"))).into()
}

impl Ui<'_> {
    fn store(&self) -> Result<&Store> { self.memory.as_ref().ok_or_else(|| anyhow!("Memory is not available")) }
    fn vault(&self) -> Result<&std::sync::Arc<Vault>> { self.store()?.vault.as_ref().ok_or_else(|| anyhow!(OFF)) }
    fn state_file(&self) -> Result<std::path::PathBuf> { Ok(self.vault()?.state.join("second-brain.json")) }
    fn read_state(&self) -> Value { self.state_file().ok().and_then(|f| js::read_json(&f)).filter(Value::is_object).unwrap_or_else(|| json!({})) }

    fn walk_all(root: &str) -> Vec<String> {
        let roots: Vec<String> = vault::trusted_roots(root); let ok = |real: &str| roots.iter().any(|r| vault::under(real, r));
        let ci = vault::case_insensitive(root); let key = |r: &str| if ci { r.to_lowercase() } else { r.to_string() };
        let mut out = vec![]; let mut seen = HashSet::new();
        fn visit(dir: &str, rel: &str, depth: u32, ok: &dyn Fn(&str) -> bool, key: &dyn Fn(&str) -> String, seen: &mut HashSet<String>, out: &mut Vec<String>) {
            let Some(real) = real_or(dir) else { return }; if !ok(&real) || seen.contains(&key(&real)) || depth > 12 || out.len() >= MAX_FILES { return }
            seen.insert(key(&real));
            let Ok(rd) = fs::read_dir(dir) else { return };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned(); if name.starts_with('.') || name == "node_modules" { continue }
                let abs = js::join(dir, &name); let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
                let Ok(ft) = e.file_type() else { continue }; let (mut is_dir, mut is_file) = (ft.is_dir(), ft.is_file());
                if ft.is_symlink() { let Some(rp) = real_or(&abs) else { continue }; if !ok(&rp) { continue } match fs::metadata(&abs) { Ok(m) => { is_dir = m.is_dir(); is_file = m.is_file(); } Err(_) => continue } }
                if is_dir { visit(&abs, &r, depth + 1, ok, key, seen, out); }
                else if is_file && name.to_lowercase().ends_with(".md") && !name.to_lowercase().contains(".bak") { out.push(r); }
            }
        }
        visit(root, "", 0, &ok, &key, &mut seen, &mut out); out
    }
    fn entry_for(root: &str, rel: &str) -> Option<Entry> {
        let file = rel.split('/').fold(root.to_string(), |p, x| js::join(&p, x));
        let st = fs::metadata(&file).ok()?; let mt = mtime_ms(&st, |m| m.modified());
        #[cfg(windows)] let ct = { use std::os::windows::fs::MetadataExt as _; st.creation_time() as f64 }; #[cfg(not(windows))] let ct = 0.;
        let sig = format!("{}:{mt}:{ct}", st.len());
        if let Some((s, e)) = CACHE.lock().unwrap().get(rel) && *s == sig { return Some(e.clone()) }
        let buf = fs::read(&file).ok()?; let t = String::from_utf8_lossy(&buf).into_owned();
        let p = parse_note(&t); let (meta, body) = (p.meta, p.body);
        let title = first_title(&meta, body, rel);
        let first_line = body.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).find(|l| !l.trim().is_empty() && !l.starts_with('#') && !re!(r"^[-*]\s*$").is_match(l)).unwrap_or("");
        let first_line = trim(&re!(r"^[-*>]\s+").replace(first_line, "")).to_string();
        let segs: Vec<&str> = rel.split('/').collect(); let archived = is_archived(rel);
        let g = |k: &str| meta.get(k).cloned().unwrap_or(Value::Null);
        let project = re!(r"(?i)^(?:Arsiv/)?projeler/([^/]+)/").captures(rel).map(|c| c[1].to_string()).unwrap_or_else(|| lit(Some(&g("project"))));
        let summary = { let s = trim(&lit(Some(&g("summary")))).to_string(); if s.is_empty() { first_line.chars().take(200).collect() } else { s } };
        let upd = [g("updated_at"), g("updated"), g("modified"), g("created"), g("date")].into_iter().find(|v| js::truthy(v)).map(|v| date_of(&v)).filter(|d| !d.is_empty()).unwrap_or_else(|| js::iso(mt as i64)[..10].to_string());
        let supersedes: Vec<String> = match g("supersedes") { Value::Null => vec![], Value::Array(l) => l.iter().map(|x| lit(Some(x))).collect(), v => vec![lit(Some(&v))] };
        let (wiki, paths) = links_in(body); let pinned = matches!(g("pinned"), Value::Bool(true)) || g("pinned").as_str() == Some("true");
        let id = if g("id").is_null() { String::new() } else { lit(Some(&g("id"))) }; let name = if js::truthy(&g("name")) { lit(Some(&g("name"))) } else { String::new() };
        let kind = { let k = g("kind"); if js::truthy(&k) { lit(Some(&k)) } else { let t = g("type"); if js::truthy(&t) { lit(Some(&t)) } else { String::new() } } };
        let v = json!({ "path": rel, "sha256": sha256(&buf), "title": title, "kind": kind, "summary": summary, "project": project, "folder": if segs.len() > 1 { segs[0] } else { "" },
            "pinned": pinned, "visibility": if js::truthy(&g("visibility")) { lit(Some(&g("visibility"))) } else { String::new() }, "validity": if js::truthy(&g("validity")) { lit(Some(&g("validity"))) } else { String::new() },
            "review_at": date_of(&g("review_at")), "updated": upd, "mtime": mt, "size": st.len(), "archived": archived, "hidden": hidden_meta(&meta), "scopes": scopes_in(body) });
        let e = Entry { v, wiki, paths, supersedes, id, name, title };
        CACHE.lock().unwrap().insert(rel.into(), (sig, e.clone())); Some(e)
    }
    fn edges_for(list: &[Entry]) -> Vec<Value> {
        let path_of = |e: &Entry| text(&e.v["path"]);
        let mut by_path: HashMap<String, String> = HashMap::new(); let mut by_base: HashMap<String, Option<String>> = HashMap::new(); let mut by_key: HashMap<String, Option<String>> = HashMap::new();
        let add = |m: &mut HashMap<String, Option<String>>, k: &str, p: &str| { let key = fold(k); if key.is_empty() { return } match m.get(&key) { None => { m.insert(key, Some(p.into())); } Some(Some(x)) if x != p => { m.insert(key, None); } _ => {} } };
        for n in list { let p = path_of(n); by_path.insert(p.to_lowercase(), p.clone()); add(&mut by_base, &posix_base(&p, ".md"), &p); if !n.id.is_empty() { add(&mut by_key, &n.id, &p); } if !n.name.is_empty() { add(&mut by_key, &n.name, &p); } add(&mut by_key, &n.title, &p); }
        let values: Vec<String> = by_path.values().cloned().collect();
        let resolve = |raw: &str, from: &str| -> Option<String> {
            let t = re!(r"^\[\[|\]\]$").replace_all(raw, "").replace('\\', "/"); let t = re!(r"^\.?/").replace(&t, "").into_owned();
            if let Some(d) = by_path.get(&t.to_lowercase()).or_else(|| by_path.get(&format!("{t}.md").to_lowercase())) { return Some(d.clone()) }
            if t.contains('/') {
                let dir = from.rsplit_once('/').map_or("", |x| x.0); let rel = js::posix_normalize(&if dir.is_empty() { t.clone() } else { format!("{dir}/{t}") });
                if let Some(h) = by_path.get(&rel.to_lowercase()).or_else(|| by_path.get(&format!("{rel}.md").to_lowercase())) { return Some(h.clone()) }
                let tl = t.to_lowercase(); let tail: Vec<&String> = values.iter().filter(|p| { let p = p.to_lowercase(); p.ends_with(&format!("/{tl}")) || p.ends_with(&format!("/{tl}.md")) }).collect();
                if tail.len() == 1 { return Some(tail[0].clone()) }
            }
            by_base.get(&fold(&posix_base(&t, ".md"))).cloned().flatten().or_else(|| by_key.get(&fold(&t)).cloned().flatten())
        };
        let mut out = vec![]; let mut seen = HashSet::new();
        let mut push = |from: &str, to: Option<String>, ty: &str| { let Some(to) = to else { return }; if to == from { return } if !seen.insert(format!("{from}>{to}>{ty}")) { return } out.push(json!({ "from": from, "to": to, "type": ty })); };
        for n in list { let p = path_of(n); for w in &n.wiki { push(&p, resolve(w, &p), "link"); } for x in &n.paths { push(&p, resolve(x, &p), "mention"); } for s in &n.supersedes { push(&p, resolve(s, &p), "supersedes"); } }
        out
    }

    pub fn list(&self) -> Value {
        let m = match self.store() { Ok(m) => m, Err(e) => return json!({ "enabled": false, "error": e.to_string() }) };
        let Some(v) = m.vault.as_ref() else { return json!({ "enabled": false, "vaultPath": text(&m.settings()["vaultPath"]) }) };
        if !Path::new(&v.root).exists() { return json!({ "enabled": true, "missing": true, "root": v.root, "notes": [], "edges": [], "projects": [], "tree": [] }) }
        let rels = Self::walk_all(&v.root); let live: HashSet<&String> = rels.iter().collect();
        CACHE.lock().unwrap().retain(|k, _| live.contains(k));
        let notes: Vec<Entry> = rels.iter().filter_map(|r| Self::entry_for(&v.root, r)).collect();
        let edges = Self::edges_for(&notes);
        let mut tree: std::collections::BTreeMap<String, usize> = Default::default(); let mut order: Vec<String> = vec![];
        for n in &notes { let p = text(&n.v["path"]); let segs: Vec<&str> = p.split('/').collect(); for i in 1..segs.len() { let k = segs[..i].join("/"); if !tree.contains_key(&k) { order.push(k.clone()); } *tree.entry(k).or_default() += 1; } }
        order.sort_by(|a, b| js::compare(a, b));
        let state = self.read_state();
        json!({ "enabled": true, "root": v.root, "companionDir": v.companion, "store": "sqlite", "project": m.vault_project(), "projects": v.projects(), "folders": FOLDERS,
            "notes": notes.iter().map(|n| n.v.clone()).collect::<Vec<_>>(), "edges": edges, "tree": order.iter().map(|d| json!({ "dir": d, "count": tree[d] })).collect::<Vec<_>>(),
            "dismissed": if state["dismissed"].is_array() { state["dismissed"].clone() } else { json!([]) } })
    }
    pub fn search(&self, q: &str) -> Result<Value> {
        let v = self.vault()?; let r = v.search(q, &vault::Search { limit: 25, ..Default::default() })?;
        Ok(r.into_iter().map(|x| json!({ "path": x["path"], "heading": x["heading"], "lines": x["lines"] })).collect())
    }
    pub fn read(&self, rel: &str) -> Result<Value> {
        let r = self.vault()?.read(rel)?; let Some(c) = r.content else { bail!("\"{rel}\" is not in the vault any more.") };
        let p = parse_note(&c); let hidden = hidden_meta(&p.meta);
        Ok(json!({ "path": r.path, "sha256": r.sha256, "content": c, "meta": p.meta, "body": p.body, "scopes": scopes_in(p.body), "archived": is_archived(&r.path), "hidden": hidden }))
    }
    /// One edit inside an already held lock: the same checks as the vault's own edit.
    fn tx_edit(v: &Vault, rel: &str, expected: &str, content: &str) -> Result<Value> { v.check_secrets(content)?; v.edit_now(rel, Some(expected), &Value::Null, Some(content)) }
    pub fn save(&self, a: &Value) -> Result<Value> {
        let v = self.vault()?; let rel = text(&a["path"]); let expected = text(&a["sha256"]);
        if expected.is_empty() { bail!("Read the note before saving it.") }
        let mut clean = Map::new(); for (k, x) in a["patch"].as_object().into_iter().flatten() { if !META_KEYS.contains(&k.as_str()) { bail!("\"{k}\" cannot be set here.") } clean.insert(k.clone(), x.clone()); }
        v.locked(|| {
            let cur = v.read(&rel)?; let Some(c) = cur.content else { bail!("Conflict: \"{rel}\" is not in the vault any more.") };
            if cur.sha256.as_deref() != Some(&expected) { bail!("Conflict: \"{rel}\" changed on disk since you opened it. Reload it; your text was not saved.") }
            let mut next = c.clone();
            if !a["body"].is_null() { let old_len = parse_note(&next).body.len(); let eol = if next.contains("\r\n") { "\r\n" } else { "\n" }; next = format!("{}{}", &next[..next.len() - old_len], re!(r"\r?\n").replace_all(&lit(Some(&a["body"])), eol)); }
            if !clean.is_empty() { next = set_meta(&next, &clean)?; }
            Self::tx_edit(v, &rel, &expected, &next)
        })
    }

    /// Moves a note inside the vault and never replaces anything: a hard link (or an exclusive copy) at the new name,
    /// the source checked once more against the sha256 it was read with, then the old name removed.
    fn move_now(v: &Vault, from: &str, to: &str, expected: Option<&str>) -> Result<String> {
        let src = v.abs(from)?; let dest = v.guard(&v.abs(to)?, to)?;
        let taken = || anyhow!("\"{to}\" already exists in the vault; nothing was moved.");
        if Path::new(&dest).exists() { return Err(taken()) }
        if let Some(d) = Path::new(&dest).parent() { fs::create_dir_all(d)?; } v.guard(&dest, to)?;
        let mut copied = false;
        if let Err(e) = fs::hard_link(&src, &dest) {
            if e.kind() == std::io::ErrorKind::AlreadyExists { return Err(taken()) }
            match fs::OpenOptions::new().write(true).create_new(true).open(&dest) {
                Ok(mut f) => { let b = fs::read(&src)?; use std::io::Write as _; f.write_all(&b)?; copied = true; }
                Err(c) if c.kind() == std::io::ErrorKind::AlreadyExists => return Err(taken()),
                Err(c) => return Err(c.into()),
            }
        }
        if let Some(exp) = expected {
            let now = fs::read(&src).ok().map(|b| sha256(&b)); let there = if copied { fs::read(&dest).ok().map(|b| sha256(&b)) } else { now.clone() };
            if now.as_deref() != Some(exp) || there.as_deref() != Some(exp) { let _ = fs::remove_file(&dest); bail!("Conflict: \"{from}\" changed on disk while it was being moved; nothing was moved.") }
        }
        fs::remove_file(&src)?; v.touched(&src); v.touched(&dest); Ok(to.into())
    }
    fn record_file() -> String { format!("{ARCHIVE}/.dispatch-arsiv.json") }
    fn read_record(v: &Vault) -> Value { v.abs(&Self::record_file()).ok().and_then(|f| js::read_json(Path::new(&f))).filter(|r| r["entries"].is_object()).unwrap_or_else(|| json!({ "version": 1, "entries": {} })) }
    fn write_record(v: &Vault, rec: &Value) -> Result<()> { let r = Self::record_file(); let f = v.guard(&v.abs(&r)?, &r)?; if let Some(d) = Path::new(&f).parent() { fs::create_dir_all(d)?; } vault::atomic_write(Path::new(&f), &(js::json_pretty(rec) + "\n")) }
    fn archive_target(v: &Vault, rel: &str) -> Result<String> {
        let to = format!("{ARCHIVE}/{rel}");
        Ok(if Path::new(&v.abs(&to)?).exists() { re!(r"(?i)\.md$").replace(&to, format!("-{}.md", js::hex(3)).as_str()).into_owned() } else { to })
    }
    fn restore_target(v: &Vault, rel: &str) -> Result<String> {
        let kept = Self::read_record(v)["entries"][rel].as_str().map(String::from);
        if let Some(k) = kept && !is_archived(&k) { return Ok(k) }
        let segs: Vec<&str> = rel.split('/').collect(); let Some(i) = segs.iter().enumerate().position(|(k, s)| k < segs.len() - 1 && archive_dir(s)) else { bail!("\"{rel}\" is not in an archive folder.") };
        let rest = &segs[i + 1..];
        if rest.len() == 2 && rest[0].eq_ignore_ascii_case("silinen") { return Ok(format!("geri-alinan/{}", re!(r"^\d{4}-\d{2}-\d{2}-").replace(rest[1], ""))) }
        Ok(segs[..i].iter().chain(rest).copied().collect::<Vec<_>>().join("/"))
    }
    fn archive_now(v: &Vault, rel: &str, expected: Option<&str>) -> Result<String> {
        let to = Self::move_now(v, rel, &Self::archive_target(v, rel)?, expected)?;
        let r = (|| { let mut rec = Self::read_record(v); rec["entries"][&to] = rel.into(); Self::write_record(v, &rec) })();
        if let Err(e) = r {
            if let Err(back) = Self::move_now(v, &to, rel, expected) { bail!("The archive record could not be written ({e}), and the note could not be moved back from \"{to}\" ({back}).") }
            bail!("The archive record could not be written, so \"{rel}\" stays where it was: {e}")
        }
        Ok(to)
    }
    fn restore_now(v: &Vault, rel: &str, expected: Option<&str>) -> Result<String> {
        let to = Self::move_now(v, rel, &Self::restore_target(v, rel)?, expected)?;
        let mut rec = Self::read_record(v); if let Some(o) = rec["entries"].as_object_mut() && o.shift_remove(rel).is_some() { let _ = Self::write_record(v, &rec); }
        Ok(to)
    }
    fn act_now(v: &Vault, action: &str, rel: &str, expected: Option<&str>) -> Result<Value> {
        let cur = v.read(rel)?; let Some(c) = cur.content else { bail!("\"{rel}\" is not in the vault any more.") }; let sha = cur.sha256.unwrap_or_default();
        if let Some(e) = expected && !e.is_empty() && sha != e { bail!("Conflict: \"{rel}\" changed on disk since the panel read it. Reload and try again.") }
        let patch = match action { "pin" => Some(json!({ "pinned": true })), "unpin" => Some(json!({ "pinned": null })), "private" => Some(json!({ "visibility": "private" })), "internal" => Some(json!({ "visibility": "internal" })), "lesson" => Some(json!({ "kind": "lesson" })), _ => None };
        if let Some(p) = patch {
            if action == "lesson" && is_archived(rel) { bail!("\"{rel}\" is archived; restore it before sharing it as a lesson.") }
            let r = Self::tx_edit(v, rel, &sha, &set_meta(&c, p.as_object().unwrap())?)?; return Ok(json!({ "path": rel, "status": r["status"] }))
        }
        match action {
            "archive" => { if is_archived(rel) { return Ok(json!({ "path": rel, "status": "unchanged" })) } Ok(json!({ "path": Self::archive_now(v, rel, Some(&sha))?, "from": rel, "status": "archived" })) }
            "restore" => Ok(json!({ "path": Self::restore_now(v, rel, Some(&sha))?, "from": rel, "status": "restored" })),
            _ => bail!("Unknown action \"{action}\"."),
        }
    }
    fn unique_paths(a: &Value) -> Vec<String> { let mut l: Vec<String> = vec![]; let items = match &a["paths"] { Value::Array(x) => x.clone(), Value::Null => vec![], x => vec![x.clone()] }; for p in items { let p = lit(Some(&p)); if !l.contains(&p) { l.push(p); } } l }
    pub fn bulk(&self, a: &Value) -> Result<Value> {
        let v = self.vault()?; let list = Self::unique_paths(a); if list.is_empty() { return Ok(json!({ "done": [], "failed": [] })) }
        let action = text(&a["action"]);
        v.locked(|| { let (mut done, mut failed) = (vec![], vec![]); for rel in &list { match Self::act_now(v, &action, rel, a["sha"][rel].as_str()) { Ok(x) => done.push(x), Err(e) => failed.push(json!({ "path": rel, "error": e.to_string() })) } } Ok(json!({ "done": done, "failed": failed })) })
    }
    pub fn trash(&self, a: &Value) -> Result<Value> {
        let v = self.vault()?; let list = Self::unique_paths(a);
        v.locked(|| {
            let (mut done, mut failed) = (vec![], vec![]);
            for rel in &list {
                let r = (|| -> Result<()> {
                    let file = v.guard(&v.note_path(rel)?, rel)?; if !Path::new(&file).exists() { bail!("It is not in the vault any more.") }
                    let Some(want) = a["sha"][rel].as_str().filter(|s| !s.is_empty()) else { bail!("Open or list the note first: nothing goes to the trash without the version you saw.") };
                    if sha256(&fs::read(&file)?) != want { bail!("Conflict: \"{rel}\" changed on disk since the panel read it; it was not moved to the trash.") }
                    if !(self.trash)(&file) { bail!("The note could not be moved to the trash.") } v.touched(&file); Ok(())
                })();
                match r { Ok(()) => done.push(json!(rel)), Err(e) => failed.push(json!({ "path": rel, "error": e.to_string() })) }
            }
            Ok(json!({ "done": done, "failed": failed }))
        })
    }
    pub fn merge(&self, a: &Value) -> Result<Value> {
        let v = self.vault()?; let (keep, drop) = (text(&a["keep"]), text(&a["drop"]));
        if keep.is_empty() || drop.is_empty() { bail!("Choose two different notes to merge.") }
        v.locked(|| {
            let (ka, kb) = (real_or(&v.note_path(&keep)?), real_or(&v.note_path(&drop)?)); let (Some(ka), Some(kb)) = (ka, kb) else { bail!("One of the notes is not in the vault any more.") };
            let ci = vault::case_insensitive(&js::dirname(&ka)); let mut same = if ci { ka.to_lowercase() == kb.to_lowercase() } else { ka == kb };
            if !same && let (Ok(x), Ok(y)) = (fs::metadata(&ka), fs::metadata(&kb)) { #[cfg(windows)] { use std::os::windows::fs::MetadataExt as _; same = x.file_size() == y.file_size() && x.last_write_time() == y.last_write_time() && x.creation_time() == y.creation_time(); } #[cfg(not(windows))] { use std::os::unix::fs::MetadataExt as _; same = x.len() == y.len() && (x.mtime(), x.mtime_nsec()) == (y.mtime(), y.mtime_nsec()) && x.ino() == y.ino() && x.dev() == y.dev(); } }
            if same { bail!("These are the same note; choose two different notes to merge.") }
            let (ra, rb) = (v.read(&keep)?, v.read(&drop)?); let (Some(ac), Some(bc)) = (ra.content.clone(), rb.content.clone()) else { bail!("One of the notes is not in the vault any more.") };
            let (ash, bsh) = (ra.sha256.clone().unwrap_or_default(), rb.sha256.clone().unwrap_or_default());
            if (js::truthy(&a["keepSha"]) && ash != text(&a["keepSha"])) || (js::truthy(&a["dropSha"]) && bsh != text(&a["dropSha"])) { bail!("Conflict: a note changed on disk since the panel read it. Reload and try again.") }
            let p = parse_note(&bc); let title = first_title(&p.meta, p.body, &drop);
            let eol = if ac.contains("\r\n") { "\r\n" } else { "\n" }; let mark = format!("(merged from {})", rb.path); let id = format!("<!-- dispatch-merge {} -->", &bsh[..16.min(bsh.len())]);
            let body_text = trim(&re!(r"^\s*#\s+.+\r?\n").replace(p.body, "")).to_string();
            let next = (!ac.contains(&id)).then(|| format!("{}{eol}{eol}## {title} {mark}{eol}{id}{eol}{eol}{}{eol}", ac.trim_end(), re!(r"\r?\n").replace_all(&body_text, eol)));
            let archived = Self::archive_now(v, &rb.path, Some(&bsh))?;
            if let Some(n) = next && let Err(e) = Self::tx_edit(v, &ra.path, &ash, &n) {
                if Self::move_now(v, &archived, &rb.path, Some(&bsh)).is_ok() { let mut rec = Self::read_record(v); if let Some(o) = rec["entries"].as_object_mut() { o.shift_remove(&archived); } let _ = Self::write_record(v, &rec); }
                return Err(e)
            }
            Ok(json!({ "status": "merged", "keep": ra.path, "archived": archived }))
        })
    }

    /// What a session of a project starts with, and for every file that could be in it, how much of it is.
    pub fn context(&self, a: &Value) -> Result<Value> {
        let m = self.store()?; let v = self.vault()?; let s = m.settings(); let proj = trim(&text(&a["project"])).to_string();
        let mut claude_files = vec![js::join(&js::join(&self.home, ".claude"), "CLAUDE.md")];
        if !self.workspace.is_empty() && fold(&proj) == fold(&m.vault_project()) { claude_files.push(js::join(&self.workspace, "CLAUDE.md")); claude_files.push(js::join(&self.workspace, "CLAUDE.local.md")); }
        let loaded_by = if self.home.is_empty() { HashSet::new() } else { vc::claude_imports(&claude_files, &self.home) };
        let num = |k: &str| s[k].as_f64().unwrap_or(f64::NAN);
        let o = vc::build(v, &proj, num("vaultBudgetTokens"), num("sharedBudgetTokens"), &loaded_by)?;
        let ana = v.companion.clone(); let dir = (!proj.is_empty()).then(|| Vault::project_dir(&proj));
        let mut cand: Vec<(String, &str)> = [("Core.md", "core"), ("Kurallar.md", "rules"), ("Last-Session.md", "newest card"), ("Threads.md", "active threads"), ("Journal.md", "newest entry")].iter().map(|(f, p)| (format!("{ana}/{f}"), *p)).collect();
        if let Some(d) = &dir { cand.extend([("Core.md", "core"), ("Kurallar.md", "rules"), ("Last-Session.md", "newest card"), ("Threads.md", "active threads")].iter().map(|(f, p)| (format!("{d}/{f}"), *p))); }
        let t = &o.text; let lessons_at = t.find("\n## Lessons from other projects\n");
        let mut starts: Vec<(String, usize)> = cand.iter().filter_map(|(rel, _)| t.find(&format!("\n### {rel}\n")).map(|i| (rel.clone(), i))).collect(); starts.sort_by_key(|x| x.1);
        let mut chunks: HashMap<String, String> = HashMap::new();
        for (k, (rel, i)) in starts.iter().enumerate() { let from = i + format!("\n### {rel}\n").len(); let to = if k + 1 < starts.len() { starts[k + 1].1 } else { match lessons_at { Some(l) if l > *i => l, _ => t.len() } }; chunks.insert(rel.clone(), trim(t.get(from..to.max(from)).unwrap_or("")).into()); }
        let files: Vec<Value> = cand.iter().map(|(rel, part)| {
            let Some(raw) = v.abs(rel).ok().and_then(|f| fs::read_to_string(f).ok()) else { return json!({ "path": rel, "part": part, "status": "missing", "chars": 0 }) };
            let p = parse_note(&raw); let size = js::len(p.body);
            if hidden_meta(&p.meta) { return json!({ "path": rel, "part": part, "status": "private", "chars": 0, "size": size }) }
            if o.loaded.contains(rel) { return json!({ "path": rel, "part": part, "status": "claude", "chars": 0, "size": size }) }
            let Some(text) = chunks.get(rel) else { return json!({ "path": rel, "part": part, "status": "empty", "chars": 0, "size": size }) };
            if text.starts_with("[left out for the budget") { return json!({ "path": rel, "part": part, "status": "left-out", "chars": 0, "size": size }) }
            let clipped = re!(r"\[clipped: (\d+) characters left out").captures(text).map(|c| c[1].parse::<i64>().unwrap_or(0));
            json!({ "path": rel, "part": part, "status": if clipped.is_some() { "clipped" } else { "full" }, "chars": js::len(text), "size": size, "cut": clipped.unwrap_or(0) })
        }).collect();
        let lesson_part = t.split("\n## Lessons from other projects\n").nth(1).unwrap_or("");
        let shown: HashSet<String> = re!(r"(?m)^- (.+?) \[").captures_iter(lesson_part).map(|c| c[1].to_string()).collect();
        let lessons: Vec<Value> = v.notes()?.iter().filter(|n| vc::lesson(n)).map(|n| json!({ "path": n.path, "title": n.title, "project": n.project, "pinned": js::truthy(n.meta.get("pinned").unwrap_or(&Value::Null)), "shown": shown.contains(&n.title), "own": !proj.is_empty() && fold(&n.project) == fold(&proj) })).collect();
        Ok(json!({ "project": proj, "text": o.text, "tokens": o.tokens, "budgetTokens": s["vaultBudgetTokens"], "sharedBudgetTokens": s["sharedBudgetTokens"], "files": files, "lessons": lessons, "shared": o.shown, "autoInject": s["autoInject"] != json!(false) }))
    }
    pub fn audit(&self) -> Result<Value> {
        let v = self.vault()?; let state = self.read_state(); let dismissed: HashSet<String> = state["dismissed"].as_array().into_iter().flatten().map(|x| lit(Some(x))).collect();
        let a = vt::audit(v, &json!({ "limit": 60 }))?; let t = vt::triage(v, &json!({}))?;
        let keyed = |l: &Value, f: &dyn Fn(&Value) -> String| -> Vec<Value> { l.as_array().into_iter().flatten().filter_map(|x| { let k = f(x); if dismissed.contains(&k) { return None } let mut y = x.clone(); y["key"] = k.into(); Some(y) }).collect() };
        Ok(json!({
            "duplicates": keyed(&a["nearDuplicates"], &|p| { let mut ab = [text(&p["a"]), text(&p["b"])]; ab.sort(); format!("dup|{}|{}", ab[0], ab[1]) }),
            "review": keyed(&t["review"], &|r| format!("review|{}|{}", text(&r["path"]), text(&r["review_at"]))),
            "staleTasks": keyed(&t["staleTasks"], &|r| format!("task|{}|{}", text(&r["path"]), text(&r["last"]))),
            "staleThreads": keyed(&t["staleThreads"], &|r| format!("thread|{}|{}", text(&r["path"]), text(&r["topic"]))),
            "oversize": t["oversize"], "staleDays": t["staleDays"], "threshold": a["threshold"],
        }))
    }
    pub fn dismiss(&self, a: &Value) -> Result<Value> {
        self.vault()?; let mut s = self.read_state(); let mut set: Vec<String> = s["dismissed"].as_array().into_iter().flatten().map(|x| lit(Some(x))).collect();
        let key = lit(Some(&a["key"])); if js::truthy(&a["undo"]) { set.retain(|k| *k != key); } else if !set.contains(&key) { set.push(key); }
        let n = set.len(); let keep: Vec<String> = set.into_iter().rev().take(2000).collect::<Vec<_>>().into_iter().rev().collect(); s["dismissed"] = json!(keep);
        let f = self.state_file()?; if let Some(d) = f.parent() { fs::create_dir_all(d)?; } fs::write(&f, js::json_pretty(&s))?;
        Ok(json!({ "dismissed": n }))
    }
    pub fn abs_path(&self, rel: &str) -> Result<String> { let v = self.vault()?; v.guard(&v.abs(rel)?, rel) }
}
