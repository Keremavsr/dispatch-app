//! The knowledge graph file of Dispatch memory. Ported from the official MCP Memory server (modelcontextprotocol/servers, src/memory),
//! Copyright Anthropic, PBC and MCP contributors; MIT / Apache-2.0, see THIRD_PARTY_LICENSES.md. Kept from it: one JSON line per entity or
//! relation, a lock file between programs, saves through a second file, lines and fields it does not know written back unchanged.
//! Ours, as extra fields other readers ignore: summary, pinned, updatedAt.
use super::js::{self, trim, truthy};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};
use std::{collections::HashSet, fs, io::{self, Write as _}, path::{Path, PathBuf}, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant, SystemTime}};

/// The name of this computer as the lock file writes it.
#[cfg(windows)]
pub fn computer() -> String {
    use windows::{Win32::System::SystemInformation::{ComputerNamePhysicalDnsHostname, GetComputerNameExW}, core::PWSTR};
    let mut b = [0u16; 256]; let mut n = b.len() as u32; if unsafe { GetComputerNameExW(ComputerNamePhysicalDnsHostname, Some(PWSTR(b.as_mut_ptr())), &mut n) }.is_err() { return String::new() } String::from_utf16_lossy(&b[..n as usize])
}
#[cfg(windows)]
pub fn alive(pid: u32) -> bool {
    use windows::Win32::{Foundation::{CloseHandle, ERROR_INVALID_PARAMETER}, System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION}};
    unsafe { match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) { Ok(h) => { let mut c = 0; let ok = GetExitCodeProcess(h, &mut c).is_ok(); let _ = CloseHandle(h); !ok || c == 259 } Err(e) => e.code() != ERROR_INVALID_PARAMETER.to_hresult() } }
}
#[cfg(not(windows))]
pub fn computer() -> String { let mut b = [0u8; 256]; if unsafe { libc::gethostname(b.as_mut_ptr().cast(), b.len()) } != 0 { return String::new() } String::from_utf8_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]).into_owned() }
#[cfg(not(windows))]
pub fn alive(pid: u32) -> bool { unsafe { libc::kill(pid as i32, 0) == 0 || *libc::__error() == libc::EPERM } }
fn age(m: &fs::Metadata) -> Duration { m.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok()).unwrap_or_default() }
fn stale(lock: &Path, old: Duration) -> bool {
    let Ok(m) = fs::metadata(lock) else { return false }; if age(&m) > old { return true }
    let v = js::read_json(lock).unwrap_or_default(); let Some(pid) = v["pid"].as_u64().filter(|p| *p != 0) else { return false }; v["hostname"] == computer() && !alive(pid as u32)
}
/// Held until dropped; refreshed while held, so nobody takes it for a leftover.
pub struct Lock { file: PathBuf, token: String, done: Arc<AtomicBool> }
impl Lock {
    pub fn take(file: &Path, old: Duration, limit: Duration) -> Result<Self> {
        let token = json!({ "pid": std::process::id(), "hostname": computer(), "token": js::hex(16) }).to_string(); let end = Instant::now() + limit; if let Some(d) = file.parent() { fs::create_dir_all(d)?; }
        loop {
            match fs::OpenOptions::new().write(true).create_new(true).open(file) {
                Ok(mut f) => { if let Err(e) = f.write_all(token.as_bytes()) { drop(f); let _ = fs::remove_file(file); return Err(e.into()) } break }
                // Held, being deleted, or looked at by a virus scanner.
                Err(e) if matches!(e.kind(), io::ErrorKind::AlreadyExists | io::ErrorKind::PermissionDenied) || e.raw_os_error() == Some(32) => {}
                Err(e) => return Err(e.into()),
            }
            if stale(file, old) && fs::remove_file(file).is_ok() { continue } if Instant::now() >= end { bail!("Timed out after {} ms waiting for the memory file lock {}", limit.as_millis(), file.display()) }
            std::thread::sleep(Duration::from_millis(10 + u64::from(js::random(1)[0]) / 26));
        }
        let done = Arc::new(AtomicBool::new(false)); let (f, d) = (file.to_path_buf(), done.clone());
        std::thread::spawn(move || { let mut last = Instant::now(); while !d.load(Ordering::Relaxed) { std::thread::sleep(Duration::from_millis(250)); if last.elapsed() > old / 2 && !d.load(Ordering::Relaxed) { last = Instant::now(); if let Ok(x) = fs::OpenOptions::new().write(true).open(&f) { let _ = x.set_modified(SystemTime::now()); } } } });
        Ok(Self { file: file.into(), token, done })
    }
    pub fn normal(file: &Path) -> Result<Self> { Self::take(file, Duration::from_secs(30), Duration::from_secs(60)) }
}
impl Drop for Lock { fn drop(&mut self) { self.done.store(true, Ordering::Relaxed); if js::read_text(&self.file).as_deref() == Some(&self.token) { for _ in 0..10 { if fs::remove_file(&self.file).is_ok() { break } std::thread::sleep(Duration::from_millis(5)); } } } }

pub struct Entity { pub name: String, pub kind: String, pub facts: Vec<String>, pub more: Map<String, Value> }
pub struct Relation { pub from: String, pub to: String, pub kind: String, pub more: Map<String, Value> }
#[derive(Default)]
pub struct Data { pub entities: Vec<Entity>, pub relations: Vec<Relation>, unreadable: Vec<String> }
fn texts(v: &Value) -> Option<Vec<String>> { v.as_array()?.iter().map(|x| x.as_str().map(String::from)).collect() }
fn word(v: &Value, k: &str) -> String { js::lit(v.get(k)) }
fn once(l: Vec<String>) -> Vec<String> { let mut seen = HashSet::new(); l.into_iter().filter(|x| seen.insert(x.clone())).collect() }
fn relation(r: &Value) -> (String, String, String) { (word(r, "from"), word(r, "to"), word(r, "relationType")) }
impl Entity {
    /// Our own fields from a change, and the time of it.
    fn touch(&mut self, new: &Value) { for k in ["summary", "pinned", "updatedAt"] { if let Some(v) = new.get(k) { self.more.insert(k.into(), v.clone()); } } self.more.insert("updatedAt".into(), js::iso(js::now()).into()); }
    pub fn view(&self) -> Value { let g = |k: &str| self.more.get(k).filter(|v| truthy(v)).cloned(); json!({ "name": self.name, "entityType": self.kind, "observations": self.facts, "summary": g("summary").unwrap_or_else(|| "".into()), "pinned": g("pinned").is_some(), "updatedAt": g("updatedAt").unwrap_or_else(|| "".into()) }) }
}
impl Data {
    fn find(&mut self, name: &str) -> Result<&mut Entity> { self.entities.iter_mut().find(|e| e.name == name).ok_or_else(|| anyhow!("Entity with name {name} not found")) }
    pub fn view(&self) -> Value { json!({ "entities": self.entities.iter().map(Entity::view).collect::<Vec<_>>(), "relations": self.relations.iter().map(|r| json!({ "from": r.from, "to": r.to, "relationType": r.kind })).collect::<Vec<_>>() }) }
}
/// Where entities are kept: one file, or notes in a vault. Every change is one step under a lock.
pub trait Memory {
    fn load(&self) -> Result<Data>;
    fn change(&self, f: &mut dyn FnMut(&mut Data) -> Result<Value>) -> Result<Value>;
    fn create_entities(&self, new: &[Value]) -> Result<Value> {
        self.change(&mut |d| { let mut names = vec![]; for e in new { let name = word(e, "name"); if d.entities.iter().any(|x| x.name == name) { continue } let mut x = Entity { name: name.clone(), kind: word(e, "entityType"), facts: once(texts(&e["observations"]).unwrap_or_default()), more: Map::new() }; x.touch(e); d.entities.push(x); names.push(name); } Ok(json!(names)) })
    }
    fn create_relations(&self, new: &[Value]) -> Result<Value> {
        self.change(&mut |d| {
            for r in new { let (a, b, _) = relation(r); d.find(&a)?; d.find(&b)?; } let mut out = vec![];
            for r in new { let (from, to, kind) = relation(r); if d.relations.iter().any(|x| x.from == from && x.to == to && x.kind == kind) { continue } out.push(json!({ "from": from, "to": to, "relationType": kind })); d.relations.push(Relation { from, to, kind, more: Map::new() }); } Ok(json!(out))
        })
    }
    fn add_observations(&self, new: &[Value]) -> Result<Value> {
        self.change(&mut |d| Ok(json!(new.iter().map(|o| { let name = word(o, "entityName"); let e = d.find(&name)?; let added: Vec<String> = once(texts(&o["contents"]).unwrap_or_default()).into_iter().filter(|c| !e.facts.contains(c)).collect(); e.facts.extend(added.clone()); e.touch(&Value::Null); Ok(json!({ "entityName": name, "addedObservations": added })) }).collect::<Result<Vec<_>>>()?)))
    }
    /// Summary, type, pinned or the facts of one entity.
    fn update_entity(&self, name: &str, new: &Value) -> Result<Value> {
        self.change(&mut |d| { let e = d.find(name)?; if let Some(t) = new["entityType"].as_str().map(trim).filter(|t| !t.is_empty()) { e.kind = t.into(); } if let Some(l) = texts(&new["observations"]) { e.facts = once(l.into_iter().filter(|x| !x.is_empty()).collect()); } e.touch(new); Ok(e.view()) })
    }
    fn delete_entities(&self, names: &[String]) -> Result<Value> {
        self.change(&mut |d| { let (gone, none): (Vec<&String>, Vec<&String>) = names.iter().partition(|n| d.entities.iter().any(|e| e.name == **n)); let r = json!({ "deleted": gone, "notFound": none }); d.entities.retain(|e| !names.contains(&e.name)); d.relations.retain(|r| !names.contains(&r.from) && !names.contains(&r.to)); Ok(r) })
    }
    fn delete_observations(&self, list: &[Value]) -> Result<Value> {
        self.change(&mut |d| { let (mut n, mut missing) = (0, vec![]); for x in list { let name = word(x, "entityName"); let Ok(e) = d.find(&name) else { missing.push(name); continue }; let bad = texts(&x["observations"]).unwrap_or_default(); let before = e.facts.len(); e.facts.retain(|f| !bad.contains(f)); if e.facts.len() != before { n += before - e.facts.len(); e.touch(&Value::Null); } } Ok(json!({ "deletedCount": n, "missingEntities": missing })) })
    }
    fn delete_relations(&self, list: &[Value]) -> Result<Value> { self.change(&mut |d| { let bad: Vec<_> = list.iter().map(relation).collect(); let before = d.relations.len(); d.relations.retain(|r| !bad.iter().any(|b| r.from == b.0 && r.to == b.1 && r.kind == b.2)); Ok(json!({ "deletedCount": before - d.relations.len() })) }) }
    fn read(&self) -> Result<Value> { Ok(self.load()?.view()) }
}
pub struct Graph { file: PathBuf }
impl Graph {
    pub fn new(file: &Path) -> Self { Self { file: file.into() } }
    fn save(&self, d: &Data) -> Result<()> {
        let with = |mut v: Value, more: &Map<String, Value>| { if let Some(o) = v.as_object_mut() { for (k, x) in more { o.insert(k.clone(), x.clone()); } } v.to_string() };
        let mut l: Vec<String> = d.entities.iter().map(|e| with(json!({ "type": "entity", "name": e.name, "entityType": e.kind, "observations": e.facts }), &e.more)).collect();
        l.extend(d.relations.iter().map(|r| with(json!({ "type": "relation", "from": r.from, "to": r.to, "relationType": r.kind }), &r.more))); l.extend(d.unreadable.iter().cloned()); js::write_over(&self.file, (l.join("\n") + "\n").as_bytes())
    }
}
impl Memory for Graph {
    fn load(&self) -> Result<Data> {
        let text = match fs::read(&self.file) { Ok(b) => String::from_utf8_lossy(&b).into_owned(), Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Data::default()), Err(e) => return Err(e.into()) }; let mut d = Data::default();
        for line in text.split('\n').filter(|l| !trim(l).is_empty()) {
            let item: Value = serde_json::from_str(line).unwrap_or_default(); let s = |k: &str| item[k].as_str().map(String::from); let rest = |known: [&str; 4]| item.as_object().map(|o| o.iter().filter(|(k, _)| !known.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect::<Map<_, _>>()).unwrap_or_default();
            match item["type"].as_str() {
                Some("entity") => if let (Some(name), Some(kind), Some(facts)) = (s("name"), s("entityType"), texts(&item["observations"])) { d.entities.push(Entity { name, kind, facts, more: rest(["type", "name", "entityType", "observations"]) }); continue },
                Some("relation") => if let (Some(from), Some(to), Some(kind)) = (s("from"), s("to"), s("relationType")) { d.relations.push(Relation { from, to, kind, more: rest(["type", "from", "to", "relationType"]) }); continue },
                _ => {}
            }
            d.unreadable.push(line.into());
        }
        Ok(d)
    }
    /// One change at a time, also between programs.
    fn change(&self, f: &mut dyn FnMut(&mut Data) -> Result<Value>) -> Result<Value> { let mut lock = self.file.as_os_str().to_owned(); lock.push(".lock"); let _held = Lock::normal(Path::new(&lock))?; let mut d = self.load()?; let r = f(&mut d)?; self.save(&d)?; Ok(r) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn graph() -> (PathBuf, PathBuf) { let d = std::env::temp_dir().join(format!("dispatch memory {}", js::hex(4))); fs::create_dir_all(&d).unwrap(); let f = d.join("m.jsonl"); (d, f) }
    /// The boss, the window and other programs write the same file: no fact may get lost.
    #[test] fn many_writers_lose_nothing() {
        let (d, f) = graph(); Graph::new(&f).create_entities(&[json!({ "name": "user", "entityType": "user", "observations": [] })]).unwrap();
        let l: Vec<_> = (0..8).map(|w| { let f = f.clone(); std::thread::spawn(move || for i in 0..5 { Graph::new(&f).add_observations(&[json!({ "entityName": "user", "contents": [format!("yazar {w} söz {i}")] })]).unwrap(); }) }).collect(); for t in l { t.join().unwrap(); }
        assert_eq!(Graph::new(&f).load().unwrap().entities[0].facts.len(), 40); assert!(!d.join("m.jsonl.lock").exists()); let _ = fs::remove_dir_all(&d);
    }
    #[test] fn a_line_nobody_can_read_and_fields_of_a_newer_version_stay() {
        let (d, f) = graph(); fs::write(&f, "{\"type\":\"entity\",\"name\":\"a\",\"entityType\":\"t\",\"observations\":[\"x\"],\"later\":7}\n{broken\n").unwrap(); let g = Graph::new(&f);
        g.add_observations(&[json!({ "entityName": "a", "contents": ["y", "x"] })]).unwrap(); let t = fs::read_to_string(&f).unwrap(); assert!(t.contains("{broken") && t.contains("\"later\":7") && t.contains(r#"["x","y"]"#), "{t}");
        assert!(g.add_observations(&[json!({ "entityName": "nobody", "contents": ["z"] })]).is_err()); assert_eq!(fs::read_to_string(&f).unwrap(), t, "a change that fails writes nothing"); let _ = fs::remove_dir_all(&d);
    }
    /// A program that was ended while it wrote leaves its lock behind; that must not hold up the others for half a minute.
    #[test] fn the_lock_of_a_program_that_is_gone_is_taken_over() {
        let (d, f) = graph(); let mut c = std::process::Command::new(if cfg!(windows) { "whoami" } else { "true" }).stdout(std::process::Stdio::null()).spawn().unwrap(); let pid = c.id(); c.wait().unwrap(); drop(c);
        fs::write(d.join("m.jsonl.lock"), json!({ "pid": pid, "hostname": computer(), "token": "x" }).to_string()).unwrap(); let t = Instant::now(); Graph::new(&f).create_entities(&[json!({ "name": "a", "entityType": "t", "observations": [] })]).unwrap(); assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed()); let _ = fs::remove_dir_all(&d);
    }
}
