//! The symbol index agents search with `dispatch index search <name>`: tree-sitter reads the project's source files, symbols go
//! into SQLite, and a small server on this computer answers /search. One index per open project, on its own threads; the
//! dispatch CLI finds it through the connection file named in DISPATCH_INDEX_INFO.
use super::{httpd, js, skip_dirs::{self, Skipper}};
use notify::{RecursiveMode, Watcher};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}}, time::{Duration, Instant, UNIX_EPOCH}};

const MAX_FILES: usize = 60000; const MAX_WALK: usize = 400000;
fn language(ext: &str) -> Option<(&'static str, tree_sitter::Language)> {
    Some(match ext {
        ".ts" => ("typescript", tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()), ".tsx" => ("tsx", tree_sitter_typescript::LANGUAGE_TSX.into()),
        ".js" | ".jsx" | ".cjs" | ".mjs" => ("javascript", tree_sitter_javascript::LANGUAGE.into()), ".go" => ("go", tree_sitter_go::LANGUAGE.into()),
        ".py" => ("python", tree_sitter_python::LANGUAGE.into()), ".rs" => ("rust", tree_sitter_rust::LANGUAGE.into()), ".java" => ("java", tree_sitter_java::LANGUAGE.into()),
        ".c" | ".h" => ("c", tree_sitter_c::LANGUAGE.into()), ".cpp" | ".cc" | ".hpp" => ("cpp", tree_sitter_cpp::LANGUAGE.into()), ".cs" => ("c_sharp", tree_sitter_c_sharp::LANGUAGE.into()),
        _ => return None,
    })
}
fn ext_of(rel: &str) -> String { js::ext(rel).to_lowercase() }
fn kind_of(t: &str) -> Option<&'static str> {
    Some(match t { "function_declaration" | "function_definition" | "fn_item" | "arrow_function" => "function", "method_definition" | "method_declaration" => "method", "class_declaration" | "class_definition" | "struct_item" => "class", "type_spec" | "type_alias_declaration" => "type", "interface_declaration" | "trait_item" => "interface", _ => return None })
}
type Sym = (String, String, &'static str, i64, i64, String);
fn symbols(rel: &str, content: &str, lang: tree_sitter::Language) -> Vec<Sym> {
    let mut p = tree_sitter::Parser::new(); if p.set_language(&lang).is_err() { return vec![] } let Some(tree) = p.parse(content, None) else { return vec![] };
    let mut out = vec![]; let src = content.as_bytes();
    fn walk(n: tree_sitter::Node, src: &[u8], content: &str, rel: &str, out: &mut Vec<Sym>) {
        let mut kind = kind_of(n.kind()); let mut name_node = n.child_by_field_name("name");
        if n.kind() == "arrow_function" { match n.parent().filter(|p| p.kind() == "variable_declarator") { Some(p) => name_node = p.child_by_field_name("name"), None => kind = None } }
        if let (Some(k), Some(nn)) = (kind, name_node) && let Ok(name) = nn.utf8_text(src) && name.encode_utf16().count() < 200 {
            let end = n.child_by_field_name("body").map(|b| b.start_byte()).unwrap_or_else(|| n.end_byte().min(n.start_byte() + 240));
            let sig = content.get(n.start_byte()..end).unwrap_or(""); let sig = js::cut(js::trim(&regex::Regex::new(r"\s+").unwrap().replace_all(sig, " ")), 240).to_string();
            out.push((rel.into(), name.into(), k, n.start_position().row as i64 + 1, n.end_position().row as i64 + 1, sig));
        }
        let mut c = n.walk(); for ch in n.named_children(&mut c) { walk(ch, src, content, rel, out); }
    }
    walk(tree.root_node(), src, content, rel, &mut out); out
}

struct Inner { root: PathBuf, db: Mutex<Connection>, skipper: Mutex<Skipper>, closed: AtomicBool, era: AtomicU64, revisions: Mutex<HashMap<String, u64>>, pending: Mutex<HashMap<String, Instant>>, burst: Mutex<(Instant, u32)> }
pub struct CodeIndex { inner: Arc<Inner>, pub info: PathBuf, _watch: Mutex<Option<notify::RecommendedWatcher>> }
impl Inner {
    fn ignored(&self, rel: &str) -> bool { let mut s = self.skipper.lock().unwrap(); s.skip_path(rel) || (!s.path_kept(rel) && s.gitignored(rel)) }
    fn remove(&self, rel: &str) { let db = self.db.lock().unwrap(); let _ = db.execute("DELETE FROM symbols WHERE path=?", [rel]); let _ = db.execute("DELETE FROM files WHERE path=?", [rel]); }
    fn process(&self, rel: &str, initial: bool) {
        if self.closed.load(Ordering::Relaxed) || rel.is_empty() || rel.starts_with("../") { return }
        if self.ignored(rel) { return self.remove(rel) }
        let Some((_, lang)) = language(&ext_of(rel)) else { return }; let file = self.root.join(rel);
        let Ok(info) = fs::symlink_metadata(&file) else { return self.remove(rel) }; if !info.is_file() || info.len() > 1024 * 1024 { return self.remove(rel) }
        let mtime = info.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs_f64() * 1000.).unwrap_or(0.); let size = info.len() as i64;
        let known: Option<(String, Option<f64>, Option<i64>)> = self.db.lock().unwrap().query_row("SELECT hash,mtime_ms,size FROM files WHERE path=?", [rel], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok();
        if initial && known.as_ref().is_some_and(|k| k.1 == Some(mtime) && k.2 == Some(size)) { return }
        let Ok(content) = fs::read_to_string(&file) else { return self.remove(rel) }; if content.contains('\0') { return self.remove(rel) }
        let hash = format!("{:x}", Sha256::digest(content.as_bytes()));
        if let Some(k) = &known && k.0 == hash { if k.1 != Some(mtime) || k.2 != Some(size) { let _ = self.db.lock().unwrap().execute("UPDATE files SET mtime_ms=?,size=? WHERE path=?", params![mtime, size, rel]); } return }
        let rev = self.revisions.lock().unwrap().get(rel).copied(); let syms = symbols(rel, &content, lang);
        if self.closed.load(Ordering::Relaxed) || self.revisions.lock().unwrap().get(rel).copied() != rev { return }
        let mut db = self.db.lock().unwrap(); let Ok(tx) = db.transaction() else { return };
        let _ = tx.execute("DELETE FROM symbols WHERE path=?", [rel]);
        for s in &syms { let _ = tx.execute("INSERT INTO symbols(path,name,kind,start_line,end_line,signature) VALUES(?,?,?,?,?,?)", params![s.0, s.1, s.2, s.3, s.4, s.5]); }
        let _ = tx.execute("INSERT OR REPLACE INTO files(path,hash,mtime_ms,size) VALUES(?,?,?,?)", params![rel, hash, mtime, size]); let _ = tx.commit();
    }
    fn walk_tree(&self) -> Vec<String> {
        let mut out = vec![]; let mut stack = vec![String::new()];
        while let Some(dir) = stack.pop() { if self.closed.load(Ordering::Relaxed) || out.len() > MAX_WALK { break }
            let Ok(r) = fs::read_dir(self.root.join(&dir)) else { continue };
            for e in r.flatten() { let n = e.file_name().to_string_lossy().into_owned(); let rel = if dir.is_empty() { n } else { format!("{dir}/{n}") }; let Ok(t) = e.file_type() else { continue };
                if t.is_dir() { let mut s = self.skipper.lock().unwrap(); if s.reason(&rel).is_none() && (s.path_kept(&rel) || !s.gitignored(&format!("{rel}/"))) { stack.push(rel); } } else if t.is_file() { out.push(rel); } }
        }
        out
    }
    fn scan(self: &Arc<Self>) {
        let era = self.era.fetch_add(1, Ordering::Relaxed) + 1; self.skipper.lock().unwrap().clear();
        let mut queue = vec![]; let mut seen = HashSet::new();
        for rel in self.walk_tree() { if language(&ext_of(&rel)).is_some() && !self.ignored(&rel) { if queue.len() >= MAX_FILES { eprintln!("Code index: {} has more than {MAX_FILES} source files; only the first {MAX_FILES} are indexed.", self.root.display()); break } seen.insert(rel.clone()); queue.push(rel); } }
        let paths: Vec<String> = { let db = self.db.lock().unwrap(); let mut st = db.prepare("SELECT path FROM files").unwrap(); st.query_map([], |r| r.get(0)).map(|m| m.flatten().collect()).unwrap_or_default() };
        for p in paths { if !seen.contains(&p) { self.remove(&p); } }
        let queue = Arc::new(Mutex::new(queue));
        let lanes: Vec<_> = (0..4).map(|_| { let me = self.clone(); let q = queue.clone(); std::thread::spawn(move || loop { if me.closed.load(Ordering::Relaxed) || me.era.load(Ordering::Relaxed) != era { return } let Some(rel) = q.lock().unwrap().pop() else { return }; *me.revisions.lock().unwrap().entry(rel.clone()).or_default() += 1; me.process(&rel, true); }) }).collect();
        for l in lanes { let _ = l.join(); }
    }
    fn heard(self: &Arc<Self>, full: &Path, kind: &notify::EventKind) {
        let Ok(rel) = full.strip_prefix(&self.root) else { return }; let rel = rel.to_string_lossy().replace('\\', "/"); if rel.is_empty() || self.closed.load(Ordering::Relaxed) { return }
        if self.skipper.lock().unwrap().skip_path(&rel) { return }
        { let mut b = self.burst.lock().unwrap(); if b.0.elapsed() > Duration::from_secs(2) { *b = (Instant::now(), 0); } b.1 += 1; if b.1 > 500 { drop(b); return self.rescan_soon(500) } }
        let base = rel.rsplit('/').next().unwrap_or(""); if base == ".gitignore" || skip_dirs::is_marker_file(base) { return self.rescan_soon(500) }
        if language(&ext_of(&rel)).is_some() { return self.schedule(rel) }
        if !matches!(kind, notify::EventKind::Remove(_) | notify::EventKind::Modify(notify::event::ModifyKind::Name(_)) | notify::EventKind::Create(_)) { return }
        if full.is_dir() { return self.rescan_soon(500) }
        if !full.exists() { let pat = format!("{}/%", rel.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")); let any = self.db.lock().unwrap().query_row("SELECT 1 FROM files WHERE path LIKE ? ESCAPE '\\' LIMIT 1", [pat], |_| Ok(())).is_ok(); if any { self.rescan_soon(500) } }
    }
    fn schedule(self: &Arc<Self>, rel: String) {
        *self.revisions.lock().unwrap().entry(rel.clone()).or_default() += 1; let at = Instant::now(); self.pending.lock().unwrap().insert(rel.clone(), at);
        let me = self.clone(); std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(300)); if me.pending.lock().unwrap().get(&rel) != Some(&at) { return } me.pending.lock().unwrap().remove(&rel); me.process(&rel, false); });
    }
    fn rescan_soon(self: &Arc<Self>, ms: u64) { let at = Instant::now(); self.pending.lock().unwrap().insert("\u{0}rescan".into(), at); let me = self.clone(); std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(ms)); if me.pending.lock().unwrap().get("\u{0}rescan") != Some(&at) { return } me.scan(); }); }
}
impl CodeIndex {
    /// Starts indexing `root`; `indexing` is the user's skip/keep setting.
    pub fn start(root: &str, indexing: &Value) -> anyhow::Result<Self> {
        let dir = std::env::temp_dir().join("dispatch-code-index").join(format!("{:x}", Sha256::digest(js::full(root).as_bytes()))); fs::create_dir_all(&dir)?;
        let info = dir.join(format!("connection-{}.json", js::uuid())); let db = Connection::open(dir.join("symbols.sqlite"))?;
        db.execute_batch("PRAGMA busy_timeout=5000; PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS files(path TEXT PRIMARY KEY, hash TEXT NOT NULL, mtime_ms REAL, size INTEGER); CREATE TABLE IF NOT EXISTS symbols(path TEXT NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL, start_line INTEGER NOT NULL, end_line INTEGER NOT NULL, signature TEXT NOT NULL); CREATE INDEX IF NOT EXISTS symbols_name ON symbols(name); CREATE INDEX IF NOT EXISTS symbols_path ON symbols(path);")?;
        let cols: Vec<String> = { let mut st = db.prepare("PRAGMA table_info(files)")?; let c = st.query_map([], |r| r.get::<_, String>(1))?.flatten().collect(); c };
        if !cols.contains(&"mtime_ms".into()) { db.execute_batch("ALTER TABLE files ADD COLUMN mtime_ms REAL")?; } if !cols.contains(&"size".into()) { db.execute_batch("ALTER TABLE files ADD COLUMN size INTEGER")?; }
        let inner = Arc::new(Inner { root: PathBuf::from(root), db: Mutex::new(db), skipper: Mutex::new(Skipper::new(Path::new(root), indexing)), closed: Default::default(), era: Default::default(), revisions: Default::default(), pending: Default::default(), burst: Mutex::new((Instant::now(), 0)) });
        let token = js::hex(24); let (me, t2) = (inner.clone(), token.clone());
        let port = httpd::serve("127.0.0.1:0", 4096, Arc::new(move |req: httpd::Request, _s: &mut std::net::TcpStream| {
            if req.header("authorization") != format!("Bearer {t2}") { return httpd::json(401, &json!({})) }
            if req.method != "GET" || req.path != "/search" { return httpd::json(404, &json!({})) }
            let q = js::cut(js::trim(req.query.get("q").map(String::as_str).unwrap_or("")), 100).to_string(); if q.is_empty() { return httpd::json(400, &json!({ "error": "query required" })) }
            let pat = format!("%{}%", regex::Regex::new(r"[\\%_]").unwrap().replace_all(&q, "\\$0"));
            let db = me.db.lock().unwrap(); let rows: Vec<Value> = db.prepare("SELECT path,name,kind,start_line,end_line,signature FROM symbols WHERE name LIKE ? ESCAPE '\\' ORDER BY CASE WHEN lower(name)=lower(?) THEN 0 ELSE 1 END, path, start_line LIMIT 30").and_then(|mut st| st.query_map(params![pat, q], |r| Ok(json!({ "path": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "kind": r.get::<_, String>(2)?, "start_line": r.get::<_, i64>(3)?, "end_line": r.get::<_, i64>(4)?, "signature": r.get::<_, String>(5)? })))?.collect()).unwrap_or_default();
            httpd::json(200, &json!({ "results": rows }))
        }))?;
        fs::write(&info, json!({ "port": port, "token": token }).to_string())?;
        let me = inner.clone(); let watch = notify::recommended_watcher(move |r: notify::Result<notify::Event>| { if let Ok(ev) = r { for p in &ev.paths { me.heard(p, &ev.kind); } } }).ok();
        let watch = watch.and_then(|mut w| w.watch(Path::new(root), RecursiveMode::Recursive).ok().map(|_| w));
        let me = inner.clone(); std::thread::Builder::new().name("code-index".into()).spawn(move || me.scan())?;
        Ok(Self { inner, info, _watch: Mutex::new(watch) })
    }
    pub fn close(&self) { self.inner.closed.store(true, Ordering::Relaxed); self._watch.lock().unwrap().take(); let _ = fs::remove_file(&self.info); }
}
impl Drop for CodeIndex { fn drop(&mut self) { self.close(); } }
