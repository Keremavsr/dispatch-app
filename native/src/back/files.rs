//! Files of the open project: list, read, write, quick open, search and watching. Every path is relative to the project and is refused
//! when it leads out of it.
use super::{git, js, skip_dirs::{Skipper, is_marker_file}};
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, Ordering}, mpsc}, time::{Duration, Instant, UNIX_EPOCH}};

const MOST: u64 = 5 << 20;
const PATIENCE: Duration = Duration::from_secs(8);
fn norm(p: &str) -> String { p.replace('\\', "/").trim_start_matches('/').into() }
/// The way from one folder to a file in it, or None when it is elsewhere.
fn within(dir: &str, file: &str) -> Option<String> { let (d, f) = (js::full(dir), js::full(file)); if d.to_lowercase() == f.to_lowercase() { return Some(String::new()) } js::inside(&d, &f).then(|| f[d.len()..].trim_start_matches(js::SEP).replace('\\', "/")) }
pub fn resolve(ws: &Path, rel: &str) -> Result<PathBuf> { let w = ws.to_string_lossy(); let f = js::resolve(&w, &norm(rel)); match within(&w, &f) { Some(r) if !r.starts_with("..") => Ok(f.into()), _ => bail!("Path is outside the workspace") } }
fn when(m: &fs::Metadata) -> f64 { m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0., |t| t.as_secs() as f64 * 1000. + f64::from(t.subsec_nanos()) / 1e6) }

/// One folder: folders first, names in the order of the user's language. What .gitignore ignores is marked, not hidden.
pub fn list(ws: &Path, rel: &str) -> Result<Vec<Value>> {
    let dir = resolve(ws, rel)?; let Ok(d) = fs::read_dir(&dir) else { return Ok(vec![]) }; let base = norm(rel); let mut at: Vec<&str> = vec![]; for p in base.split('/').filter(|s| !s.is_empty() && *s != ".") { if p == ".." && at.last().is_some_and(|l| *l != "..") { at.pop(); } else { at.push(p); } }
    let mut all: Vec<(String, bool)> = d.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_dir() || (t.is_symlink() && e.path().is_dir())))).filter(|x| x.0 != ".git" && x.0 != "node_modules").collect();
    let names = all.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join("\0"); let out = git::run(&dir, &["check-ignore", "-z", "--stdin"], Some(names), 32 << 20, PATIENCE).unwrap_or_default(); let ignored: HashSet<&str> = out.split('\0').filter(|s| !s.is_empty()).collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| js::compare_names(&a.0, &b.0)));
    Ok(all.into_iter().map(|(n, dir)| { let p = at.iter().copied().chain([n.as_str()]).collect::<Vec<_>>().join("/"); let mut v = json!({ "name": n, "path": p, "dir": dir }); if ignored.contains(n.as_str()) { v["ignored"] = true.into(); } v }).collect())
}
/// { text, mtime }, { tooLarge, size } or { binary, size }.
pub fn read(ws: &Path, rel: &str) -> Result<Value> {
    let f = resolve(ws, rel)?; let m = fs::metadata(&f)?; if m.len() > MOST { return Ok(json!({ "tooLarge": true, "size": m.len() })) } let b = fs::read(&f)?; if b[..b.len().min(8000)].contains(&0) { return Ok(json!({ "binary": true, "size": m.len() })) }
    Ok(json!({ "text": String::from_utf8_lossy(&b), "mtime": when(&m) }))
}
/// The time of the file after it was written.
pub fn write(ws: &Path, rel: &str, text: &str) -> Result<f64> { let f = resolve(ws, rel)?; if let Some(d) = f.parent() { fs::create_dir_all(d)?; } fs::write(&f, text)?; Ok(when(&fs::metadata(&f)?)) }
/// The file as the last commit has it, for comparing. None: new, or no repository.
pub fn head(ws: &Path, rel: &str) -> Result<Option<String>> { let f = resolve(ws, rel)?.to_string_lossy().into_owned(); for (r, _) in git::repos(ws) { if let Some(p) = within(&r.to_string_lossy(), &f).filter(|p| !p.starts_with("..")) { return Ok(git::run(&r, &["show", &format!("HEAD:{p}")], None, 32 << 20, PATIENCE)) } } Ok(None) }
/// Every file for quick open: what git knows, or a walk without it.
pub fn all(ws: &Path, opts: &Value) -> Vec<String> {
    let mut out = vec![]; for (r, prefix) in git::repos(ws) { if let Some(t) = git::run(&r, &["ls-files", "-co", "--exclude-standard", "-z"], None, 32 << 20, PATIENCE) { out.extend(t.split('\0').filter(|f| !f.is_empty()).map(|f| format!("{prefix}{f}"))); } } if !out.is_empty() { out.truncate(50_000); return out }
    fn walk(dir: &Path, rel: &str, s: &mut Skipper, out: &mut Vec<String>) { if out.len() >= 20_000 { return } for e in fs::read_dir(dir).into_iter().flatten().flatten() { let n = e.file_name().to_string_lossy().into_owned(); let r = if rel.is_empty() { n } else { format!("{rel}/{n}") }; if e.file_type().is_ok_and(|t| t.is_dir()) { if s.reason(&r).is_none() { walk(&e.path(), &r, s, out); } } else { out.push(r); } } }
    walk(ws, "", &mut Skipper::new(ws, opts), &mut out); out
}
/// Lines with the words in them: [{ path, line, col, text }], at most 300.
pub fn search(ws: &Path, query: &str, exact: bool, opts: &Value) -> Vec<Value> {
    if query.is_empty() { return vec![] } let fold = |s: &str| if exact { s.to_string() } else { s.to_lowercase() }; let q = fold(query); let mut out = vec![];
    for rel in all(ws, opts) {
        let Ok(f) = resolve(ws, &rel) else { continue }; if !fs::metadata(&f).is_ok_and(|m| m.is_file() && m.len() <= 1 << 20) { continue } let Ok(b) = fs::read(&f) else { continue }; if b[..b.len().min(4000)].contains(&0) { continue } let text = String::from_utf8_lossy(&b); if !fold(&text).contains(&q) { continue }
        for (i, l) in text.split('\n').enumerate() { let low = fold(l); if let Some(at) = low.find(&q) { out.push(json!({ "path": rel, "line": i + 1, "col": js::len(&low[..at]) + 1, "text": js::cut(l, 240) })); if out.len() >= 300 { return out } } }
    } out
}

/// One watcher per project tab, so two open projects do not replace each other's.
static WATCHERS: LazyLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = LazyLock::new(Default::default);
pub fn watch(ws: &Path, key: &str, opts: &Value, send: impl Fn(Vec<Value>) + Send + 'static) {
    unwatch(key); if ws.as_os_str().is_empty() { return } let stop = Arc::new(AtomicBool::new(false)); WATCHERS.lock().unwrap().insert(key.into(), stop.clone()); let (ws, mut skip) = (ws.to_path_buf(), Skipper::new(ws, opts));
    std::thread::spawn(move || {
        use notify::{EventKind, RecursiveMode, Watcher as _, event::ModifyKind}; let whole = || vec![json!({ "path": "", "kind": "change" })]; let off = || stop.load(Ordering::Relaxed); let mut first = true;
        while !off() {
            let (tx, rx) = mpsc::channel(); let mut w = match notify::recommended_watcher(tx) { Ok(w) => w, Err(_) => return };
            // The folder is away (renamed, a drive taken out): it is looked for again.
            if !ws.exists() || w.watch(&ws, RecursiveMode::Recursive).is_err() { std::thread::sleep(Duration::from_secs(1)); first = false; continue } if !first { skip.clear(); send(whole()); } first = false;
            let mut pending: Vec<(String, &str)> = vec![]; let (mut due, mut calm): (Option<Instant>, Option<Instant>) = (None, None); let (mut count, mut since) = (0, Instant::now()); let mut looked = Instant::now();
            while !off() {
                let next = [due, calm].into_iter().flatten().min().map_or(Duration::from_millis(500), |t| t.saturating_duration_since(Instant::now())).min(Duration::from_millis(500)); let e = rx.recv_timeout(next); let now = Instant::now();
                if due.is_some_and(|t| now >= t) { due = None; send(std::mem::take(&mut pending).into_iter().map(|(p, k)| json!({ "path": p, "kind": k })).collect()); } if calm.is_some_and(|t| now >= t) { calm = None; send(whole()); }
                if looked.elapsed() > Duration::from_secs(1) { looked = now; if !ws.exists() { break } }
                let e = match e { Ok(Ok(e)) => e, Ok(Err(_)) => { std::thread::sleep(Duration::from_millis(500)); break } Err(mpsc::RecvTimeoutError::Timeout) => continue, Err(_) => break }; if e.need_rescan() { skip.clear(); calm = Some(now + Duration::from_secs(1)); continue }
                let renamed = matches!(e.kind, EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)));
                for p in &e.paths {
                    let Some(rel) = p.strip_prefix(&ws).ok().map(|r| r.to_string_lossy().replace('\\', "/")).filter(|r| !r.is_empty()) else { continue }; let name = rel.rsplit('/').next().unwrap_or(""); if name == ".gitignore" || is_marker_file(name) { skip.clear(); } if skip.skip_path(&rel) { continue }
                    // Switching a branch or unpacking an archive: past 500 in two seconds one refresh at the end says it all.
                    if since.elapsed() > Duration::from_secs(2) { since = now; count = 0; } count += 1; if count > 500 { calm = Some(now + Duration::from_secs(1)); continue }
                    let kind = match fs::metadata(p) { Err(_) => "unlink", Ok(m) if renamed => if m.is_dir() { "addDir" } else { "add" }, Ok(_) => "change" }; match pending.iter_mut().find(|x| x.0 == rel) { Some(x) => x.1 = kind, None => pending.push((rel, kind)) } due = Some(now + Duration::from_millis(120));
                }
            }
        }
    });
}
pub fn unwatch(key: &str) { if let Some(s) = WATCHERS.lock().unwrap().remove(key) { s.store(true, Ordering::Relaxed); } }
pub fn unwatch_all() { for (_, s) in WATCHERS.lock().unwrap().drain() { s.store(true, Ordering::Relaxed); } }
pub fn watching(key: &str) -> bool { WATCHERS.lock().unwrap().contains_key(key) }
