//! Vault sync between computers through git (vault mode only, off by default). One run: commit what changed here, fetch, merge, push.
//! The remote is the user's own setting (vault-sync.json), added as the git remote "dispatch"; other remotes are never touched. Every
//! blob that would be committed or sent passes the vault's secret filter (lines the user allowed by hash pass). A conflict keeps both
//! versions: this computer's stays at the path, the other one goes next to it as "<name>.cakisma-<time>.<ext>". Folder links inside the
//! vault are never carried (git would follow a junction into another repository). Line endings are kept byte for byte.
use super::{js::{self, lit, trim}, memory_graph::Lock, vault::{atomic_write, case_insensitive, find_secret}, vault_tools::number};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};
use std::{collections::{HashMap, HashSet}, fs, io::{Read as _, Write as _}, os::windows::process::CommandExt as _, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{LazyLock, Mutex}, time::{Duration, Instant}};

pub const REMOTE: &str = "dispatch";
const START: &str = "# dispatch-vault-sync:start"; const END: &str = "# dispatch-vault-sync:end";
const IGNORE: [&str; 9] = [".dispatch/", ".obsidian/workspace*.json", ".obsidian/cache", ".trash/", "*.tmp", ".*.tmp", ".DS_Store", "Thumbs.db", "desktop.ini"];
/// Append-style files keep both computers' new lines; archives are compared byte for byte.
const ATTRIBUTES: [&str; 5] = ["**/Last-Session.md merge=union", "**/Journal.md merge=union", "**/Kararlar.md merge=union", "daily/*.md merge=union", "**/Arsiv/** -text"];
const MAX_SCAN: u64 = 32 * 1024 * 1024; const BATCH_BYTES: u64 = 64 * 1024 * 1024;
const UNREADABLE: &str = "content that cannot be checked (not UTF-8 text)";
macro_rules! re { ($r:expr) => {{ static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($r).unwrap()); &*R }} }
pub fn line_hash(rel: &str, t: &str) -> String { Sha256::digest(format!("{rel}\n{}", trim(t)).as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect() }

fn settings_file(g: &Path) -> PathBuf { g.join("vault-sync.json") }
fn status_file(g: &Path) -> PathBuf { g.join("vault-sync-status.json") }
fn read_obj(f: &Path) -> Map<String, Value> { js::read_json(f).and_then(|v| v.as_object().cloned()).unwrap_or_default() }
pub fn settings(g: &Path) -> Map<String, Value> {
    let mut s = json!({ "enabled": false, "remote": "", "branch": "main", "auto": false, "intervalMinutes": 15, "allowSecrets": [] }).as_object().cloned().unwrap(); for (k, v) in read_obj(&settings_file(g)) { s.insert(k, v); }
    let a = s["allowSecrets"].as_array().map(|l| l.iter().map(|x| Value::from(lit(Some(x)))).collect()).unwrap_or_default(); s.insert("allowSecrets".into(), Value::Array(a)); s
}
fn allowed(s: &Map<String, Value>) -> HashSet<String> { s["allowSecrets"].as_array().into_iter().flatten().map(|x| lit(Some(x))).collect() }
/// An https/ssh/git URL, user@host:path, or a local path. Credentials in the URL are refused: git keeps them in plain text.
pub fn check_remote(u: &Value) -> Result<String> {
    let u = if js::truthy(u) { lit(Some(u)) } else { String::new() }; let u = trim(&u).to_string(); if u.is_empty() { return Ok(u) }
    if u.starts_with('-') || u.contains(['\0', '\r', '\n']) { bail!("That is not a git remote address.") }
    if re!(r"(?i)^[a-z][a-z0-9+.-]*://[^/@\s]*:[^/@\s]*@").is_match(&u) || find_secret(&u).is_some() { bail!("The address holds a password or token. Use an address without it; git asks the system credential store.") } Ok(u)
}
pub fn save_settings(g: &Path, p: &Value) -> Result<Map<String, Value>> {
    let mut n = settings(g); let has = |k: &str| p.get(k).is_some();
    if has("enabled") { n.insert("enabled".into(), js::truthy(&p["enabled"]).into()); } if has("auto") { n.insert("auto".into(), js::truthy(&p["auto"]).into()); } if has("remote") { n.insert("remote".into(), check_remote(&p["remote"])?.into()); }
    if has("branch") { let b = if js::truthy(&p["branch"]) { lit(Some(&p["branch"])) } else { "main".into() }; let b = trim(&b).to_string(); if !re!(r"^[A-Za-z0-9_][A-Za-z0-9_./-]{0,99}$").is_match(&b) || b.contains("..") || b.ends_with(".lock") { bail!("Not a valid branch name.") } n.insert("branch".into(), b.into()); }
    if has("intervalMinutes") { let x = number(&p["intervalMinutes"]); let x = if x.is_nan() || x == 0. { 15. } else { (x + 0.5).floor() }; n.insert("intervalMinutes".into(), json!(x.clamp(5., 1440.) as i64)); }
    if let Some(l) = p["allowSecrets"].as_array() { let mut seen = HashSet::new(); n.insert("allowSecrets".into(), l.iter().map(|x| lit(Some(x))).filter(|h| re!(r"^[0-9a-f]{16}$").is_match(h) && seen.insert(h.clone())).collect::<Vec<_>>().into()); }
    atomic_write(&settings_file(g), &serde_json::to_string_pretty(&n)?)?; Ok(n)
}

// ── git ──
pub struct Out { pub code: i32, pub stdout: Vec<u8>, pub stderr: String }
impl Out { fn text(&self) -> String { String::from_utf8_lossy(&self.stdout).into_owned() } }
fn tail(s: &str, n: usize) -> String { let l: Vec<&str> = trim(s).split('\n').collect(); l[l.len().saturating_sub(n)..].join(" ") }
/// git in root, without prompts; a failure is an error unless allow_fail (a timeout or a missing git always is).
pub fn git(root: &Path, args: &[&str], input: Option<Vec<u8>>, allow_fail: bool) -> Result<Out> {
    let what = args.iter().find(|a| !a.starts_with('-')).copied().unwrap_or(""); let fail = |m: String| anyhow!("git {what}: {}", tail(&m, 3));
    let mut c = Command::new("git"); c.args(["-c", "core.quotepath=false", "-c", "color.ui=false"]).args(args).current_dir(root).envs([("GIT_TERMINAL_PROMPT", "0"), ("LC_ALL", "C"), ("LANG", "C")]).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(0x0800_0000);
    let mut p = c.spawn().map_err(|e| fail(e.to_string()))?; if let (Some(t), Some(mut i)) = (input, p.stdin.take()) { std::thread::spawn(move || { let _ = i.write_all(&t); }); }
    let (mut o, mut e) = (p.stdout.take().unwrap(), p.stderr.take().unwrap()); let ro = std::thread::spawn(move || { let mut b = vec![]; let _ = o.read_to_end(&mut b); b }); let re = std::thread::spawn(move || { let mut b = vec![]; let _ = e.read_to_end(&mut b); b });
    let end = Instant::now() + Duration::from_secs(120); let status = loop { if let Some(s) = p.try_wait()? { break s } if Instant::now() > end { let _ = p.kill(); let _ = p.wait(); return Err(fail("Command timed out".into())) } std::thread::sleep(Duration::from_millis(5)); };
    let out = Out { code: status.code().unwrap_or(1), stdout: ro.join().unwrap_or_default(), stderr: String::from_utf8_lossy(&re.join().unwrap_or_default()).into_owned() };
    if out.code != 0 && !allow_fail { return Err(fail(if out.stderr.is_empty() { format!("Command failed: git {}", args.join(" ")) } else { out.stderr })) } Ok(out)
}
fn g(r: &Path, args: &[&str]) -> Result<String> { Ok(git(r, args, None, false)?.text()) }
fn z(s: &str) -> Vec<String> { s.split('\0').filter(|x| !x.is_empty()).map(String::from).collect() }
fn exists(p: &Path) -> bool { fs::symlink_metadata(p).is_ok() }
fn at(r: &Path, rel: &str) -> PathBuf { rel.split('/').fold(r.to_path_buf(), |p, x| p.join(x)) }
pub fn git_available() -> bool { git(&std::env::temp_dir(), &["--version"], None, false).is_ok() }

/// Replaces Dispatch's block between the markers and keeps every other line the user wrote.
pub fn managed_block(f: &Path, lines: &[String]) -> Result<bool> {
    let cur = js::read_text(f).unwrap_or_default(); let eol = if cur.contains("\r\n") { "\r\n" } else { "\n" }; let block = [START.to_string()].into_iter().chain(lines.iter().cloned()).chain([END.to_string()]).collect::<Vec<_>>().join(eol);
    let r = re!(r"# dispatch-vault-sync:start[\s\S]*?# dispatch-vault-sync:end");
    let next = if r.is_match(&cur) { r.replacen(&cur, 1, regex::NoExpand(&block)).into_owned() } else { format!("{}{}{block}{eol}", cur.trim_end_matches(js::space), if js::trim(&cur).is_empty() { String::new() } else { format!("{eol}{eol}") }) };
    if next != cur { atomic_write(f, &next)?; return Ok(true) } Ok(false)
}
/// File and folder links inside the vault (junctions count). Not followed; only the top .git is skipped.
pub fn links_in(root: &Path) -> Vec<String> {
    fn visit(d: &Path, rel: &str, out: &mut Vec<String>) { let Ok(l) = fs::read_dir(d) else { return }; for e in l.flatten() { let n = e.file_name().to_string_lossy().into_owned(); if rel.is_empty() && n == ".git" { continue } let r = if rel.is_empty() { n.clone() } else { format!("{rel}/{n}") }; let Ok(t) = e.file_type() else { continue }; if t.is_symlink() { out.push(r) } else if t.is_dir() { visit(&e.path(), &r, out) } } }
    let mut out = vec![]; visit(root, "", &mut out); out.sort(); out
}
pub fn escape_ignore(rel: &str) -> String { format!("/{}", re!(r"([\\*?\[\]!# ])").replace_all(rel, r"\$1")) }
pub struct Rule { pub link: String, ci: bool, key: String }
pub fn link_rules(r: &Path) -> Vec<Rule> { links_in(r).into_iter().map(|link| { let parts: Vec<&str> = link.split('/').collect(); let ci = case_insensitive(&at(r, &parts[..parts.len() - 1].join("/")).to_string_lossy()); Rule { key: if ci { link.to_lowercase() } else { link.clone() }, ci, link } }).collect() }
pub fn in_link<'a>(rules: &'a [Rule], rel: &str) -> Option<&'a Rule> { rules.iter().find(|x| { let p = if x.ci { rel.to_lowercase() } else { rel.into() }; p == x.key || p.starts_with(&format!("{}/", x.key)) }) }

// ── content checks ──
/// As UTF-8 text, the way TextDecoder (fatal) reads it: a NUL or a bad byte is no text; a leading BOM goes.
pub fn as_text(b: Option<&Vec<u8>>) -> Option<String> { let b = b?; if b.contains(&0) { return None } let s = std::str::from_utf8(b).ok()?; Some(s.strip_prefix('\u{feff}').unwrap_or(s).into()) }
/// Objects by name ("<sha>" or "<rev>:<path>") with git cat-file --batch; unknown or oversize -> None.
pub fn read_objects(r: &Path, names: &[String]) -> Result<HashMap<String, Option<Vec<u8>>>> {
    let mut seen = HashSet::new(); let names: Vec<&String> = names.iter().filter(|n| seen.insert(n.as_str()) && !n.contains(['\r', '\n'])).collect(); let mut out = HashMap::new(); if names.is_empty() { return Ok(out) }
    let input = names.iter().map(|n| format!("{n}\n")).collect::<String>(); let meta = git(r, &["cat-file", "--batch-check=%(objectname) %(objecttype) %(objectsize)"], Some(input.into_bytes()), false)?.text(); let meta: Vec<&str> = meta.split('\n').collect(); let mut want = vec![];
    for (i, n) in names.iter().enumerate() { out.insert((*n).clone(), None); if let Some(m) = re!(r"^([0-9a-f]+) (\w+) (\d+)$").captures(meta.get(i).copied().unwrap_or("")) { let size: u64 = m[3].parse().unwrap_or(u64::MAX); if &m[2] == "blob" && size <= MAX_SCAN { want.push(((*n).clone(), m[1].to_string(), size)); } } }
    let mut i = 0; while i < want.len() {
        let (mut batch, mut total) = (vec![], 0); while i < want.len() && (batch.is_empty() || total + want[i].2 <= BATCH_BYTES) { total += want[i].2; batch.push(want[i].clone()); i += 1; }
        let buf = git(r, &["cat-file", "--batch"], Some(batch.iter().map(|w| format!("{}\n", w.1)).collect::<String>().into_bytes()), false)?.stdout; let mut pos = 0;
        for (n, _, size) in &batch { let nl = buf[pos..].iter().position(|&c| c == b'\n').map_or(buf.len(), |x| pos + x); pos = nl + 1; let end = (pos + *size as usize).min(buf.len()); out.insert(n.clone(), Some(buf[pos.min(end)..end].to_vec())); pos += *size as usize + 1; }
    } Ok(out)
}
#[derive(Clone)] pub struct Item { pub path: String, pub sha: String }
/// Lines that look like a secret; bases: revisions whose version of the same path counts as already known.
pub fn scan_blobs(r: &Path, items: &[Item], bases: &[String], allow: &HashSet<String>) -> Result<Vec<Value>> {
    let mut seen = HashSet::new(); let items: Vec<&Item> = items.iter().filter(|i| seen.insert(format!("{}\0{}", i.sha, i.path))).collect(); let mut hits = vec![];
    let blobs = read_objects(r, &items.iter().map(|i| i.sha.clone()).collect::<Vec<_>>())?; let known = read_objects(r, &items.iter().flat_map(|i| bases.iter().map(move |b| format!("{b}:{}", i.path))).collect::<Vec<_>>())?;
    for Item { path: rel, sha } in items {
        let Some(text) = as_text(blobs.get(sha).and_then(Option::as_ref)) else { if !allow.contains(&sha[..16.min(sha.len())]) { hits.push(json!({ "path": rel, "line": null, "kind": UNREADABLE, "hash": &sha[..16.min(sha.len())] })); } continue };
        let have: HashSet<String> = bases.iter().flat_map(|b| as_text(known.get(&format!("{b}:{rel}")).and_then(Option::as_ref)).unwrap_or_default().split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect::<Vec<_>>()).collect();
        for (i, l) in text.split('\n').enumerate() { let l = l.strip_suffix('\r').unwrap_or(l); if have.contains(l) { continue } if let Some(label) = find_secret(l) { let h = line_hash(rel, l); if !allow.contains(&h) { hits.push(json!({ "path": rel, "line": i + 1, "kind": label, "hash": h })); } } }
    } Ok(hits)
}
/// Blobs the index would add or change (against HEAD; all of it on an unborn branch).
pub fn index_blobs(r: &Path) -> Result<Vec<Item>> {
    let p = z(&g(r, &["diff", "--cached", "--raw", "-z", "--no-renames", "--no-abbrev"])?); let mut out = vec![]; let mut i = 0;
    while i + 1 < p.len() { if let Some(m) = re!(r"^:\d+ (\d+) [0-9a-f]+ ([0-9a-f]+) ([AMT])").captures(&p[i]) && &m[1] != "160000" { out.push(Item { path: p[i + 1].clone(), sha: m[2].into() }); } i += 2; } Ok(out)
}
fn since<'a>(sha: &'a str, theirs: Option<&'a str>, mut a: Vec<&'a str>) -> Vec<&'a str> { a.push(sha); if let Some(t) = theirs { a.extend(["--not", t]); } a }
/// Blobs a push of sha would send: every object reachable from it that the remote branch does not have.
pub fn outgoing_blobs(r: &Path, sha: &str, theirs: Option<&str>) -> Result<Vec<Item>> {
    let t = g(r, &since(sha, theirs, vec!["rev-list", "--objects"]))?; let named: Vec<(String, String)> = t.split('\n').filter(|l| !l.is_empty()).map(|l| match l.find(' ') { Some(i) => (l[..i].into(), l[i + 1..].into()), None => (l.into(), String::new()) }).collect(); if named.is_empty() { return Ok(vec![]) }
    let types = git(r, &["cat-file", "--batch-check=%(objecttype)"], Some(named.iter().map(|o| format!("{}\n", o.0)).collect::<String>().into_bytes()), false)?.text(); let types: Vec<&str> = types.split('\n').collect();
    Ok(named.into_iter().enumerate().filter(|(i, _)| types.get(*i) == Some(&"blob")).map(|(_, (sha, p))| Item { path: if p.is_empty() { format!("(object {})", &sha[..12.min(sha.len())]) } else { p }, sha }).collect())
}
/// Paths a tree (or the index, with no rev) holds that git must not carry: links, submodules, anything under a folder link here.
/// With base, a path under a folder link counts only when rev added or changed it since base.
pub fn boundary(r: &Path, rev: Option<&str>, base: Option<&str>) -> Result<Vec<Value>> {
    let rules = link_rules(r); let mut bad = vec![];
    let tree = |t: &str| -> Result<Vec<Option<(String, String, Option<String>)>>> { Ok(z(&g(r, &["ls-tree", "-r", "-z", "--full-tree", t])?).iter().map(|x| re!(r"(?s)^(\d+) \w+ ([0-9a-f]+)\t(.*)$").captures(x).map(|m| (m[1].to_string(), m[3].to_string(), Some(m[2].to_string())))).collect()) };
    let was: Option<HashMap<String, Option<String>>> = match base { Some(b) => Some(tree(b)?.into_iter().flatten().map(|(_, p, s)| (p, s)).collect()), None => None };
    let records = match rev { Some(t) => tree(t)?, None => z(&g(r, &["ls-files", "-s", "-z"])?).iter().map(|x| re!(r"(?s)^(\d+) [0-9a-f]+ \d\t(.*)$").captures(x).map(|m| (m[1].to_string(), m[2].to_string(), None))).collect() };
    for (mode, rel, sha) in records.into_iter().flatten() {
        let link = in_link(&rules, &rel); if link.is_some() && was.as_ref().is_some_and(|w| w.get(&rel).is_some_and(|s| *s == sha)) && mode != "160000" && mode != "120000" { continue }
        if mode == "160000" { bad.push(json!({ "path": rel, "reason": "another git repository (submodule)" })) } else if mode == "120000" { bad.push(json!({ "path": rel, "reason": "a link" })) } else if let Some(l) = link { bad.push(json!({ "path": rel, "reason": format!("inside the folder link {}", l.link) })) }
        if bad.len() >= 50 { break }
    } Ok(bad)
}
/// The same check on every commit a push of sha would send; trees shared by several commits are read once.
pub fn history_boundary(r: &Path, sha: &str, theirs: Option<&str>) -> Result<Vec<Value>> {
    let t = g(r, &since(sha, theirs, vec!["log", "--format=%T"]))?; let mut seen = HashSet::new();
    for t in t.split('\n').filter(|x| !x.is_empty() && seen.insert(x.to_string())) { let b = boundary(r, Some(t), None)?; if !b.is_empty() { return Ok(b) } } Ok(vec![])
}
fn boundary_message(bad: &[Value], wher: &str) -> String { let p = lit(Some(&bad[0]["path"])); format!("Nothing was sent: {wher} holds {} path(s) git must not carry (a folder link, a link, or another repository), first {p}. Stop tracking them in the vault folder, e.g. git rm -r --cached \"{}\", then sync again.", bad.len(), p.split('/').take(2).collect::<Vec<_>>().join("/")) }
pub fn conflict_name(rel: &str, when: &str, n: u32) -> String {
    let name = rel.rsplit('/').next().unwrap_or(rel); let ext = match name.rfind('.') { Some(i) if i > 0 && name != ".." => &name[i..], _ => "" }; format!("{}.cakisma-{when}{}{ext}", &rel[..rel.len() - ext.len()], if n > 1 { format!("-{n}") } else { String::new() })
}
fn stamp(ms: i64) -> String { jiff::Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system()).strftime("%Y%m%d-%H%M%S").to_string() }

/// One vault's sync. root is the vault folder ("" while vault mode is off); lock is the vault's write lock.
pub struct Sync { pub global: PathBuf, pub root: String, pub lock: PathBuf, pub host: String }
static RUNNING: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);
enum Stop { Hits(Vec<Value>), Boundary(Vec<Value>, &'static str) }
impl Sync {
    pub fn new(global: &Path, root: &str, lock: Option<PathBuf>, host: &str) -> Self { let root = if root.is_empty() { String::new() } else { js::full(root) }; let lock = lock.unwrap_or_else(|| Path::new(&root).join(".dispatch").join("write.lock")); Self { global: global.into(), root, lock, host: host.into() } }
    fn r(&self) -> &Path { Path::new(&self.root) }
    fn read_status(&self) -> Map<String, Value> { read_obj(&status_file(&self.global)) }
    fn kept(&self, l: &Value) -> Vec<Value> { l.as_array().into_iter().flatten().filter(|c| !self.root.is_empty() && exists(&at(self.r(), &lit(Some(&c["copy"]))))).cloned().collect() }
    pub fn status(&self) -> Value {
        let s = settings(&self.global); let mut last = self.read_status(); let c = self.kept(last.get("conflicts").unwrap_or(&Value::Null)); last.insert("conflicts".into(), c.into());
        json!({ "enabled": s["enabled"], "remote": s["remote"], "branch": s["branch"], "auto": s["auto"], "intervalMinutes": s["intervalMinutes"], "vault": self.root, "repo": !self.root.is_empty() && exists(&self.r().join(".git")), "running": RUNNING.lock().unwrap().contains(&self.global), "last": last })
    }
    fn identity(&self) -> Result<Vec<String>> { let r = self.r(); let has = |k: &str| -> Result<bool> { Ok(!trim(&git(r, &["config", k], None, true)?.text()).is_empty()) }; Ok(if has("user.email")? && has("user.name")? { vec![] } else { vec!["-c".into(), format!("user.name=Dispatch ({})", self.host), "-c".into(), "user.email=dispatch@localhost".into()] }) }
    fn rev(&self, name: &str) -> Result<Option<String>> { let x = git(self.r(), &["rev-parse", "-q", "--verify", name], None, true)?; Ok((x.code == 0).then(|| trim(&x.text()).to_string())) }
    fn head(&self) -> Result<Option<String>> { self.rev("HEAD") }
    fn with_id(id: &[String], a: &[&str]) -> Vec<String> { id.iter().cloned().chain(a.iter().map(|x| x.to_string())).collect() }
    fn run_id(&self, id: &[String], a: &[&str], allow_fail: bool) -> Result<Out> { let v = Self::with_id(id, a); git(self.r(), &v.iter().map(String::as_str).collect::<Vec<_>>(), None, allow_fail) }
    /// Makes the vault a git work tree with Dispatch's ignore and attribute blocks, the remote, and the links excluded.
    fn prepare(&self, s: &Map<String, Value>) -> Result<Vec<String>> {
        let r = self.r(); let branch = lit(Some(&s["branch"])); let remote = lit(Some(&s["remote"]));
        if !exists(&r.join(".git")) { g(r, &["init", "-q"])?; g(r, &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")])?; }
        for (k, v) in [("core.autocrlf", "false"), ("core.safecrlf", "false"), ("core.precomposeunicode", "true")] { g(r, &["config", k, v])?; }
        let own = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>(); managed_block(&r.join(".gitignore"), &own(&IGNORE))?; managed_block(&r.join(".gitattributes"), &own(&ATTRIBUTES))?;
        let links = links_in(r); managed_block(&r.join(".git").join("info").join("exclude"), &links.iter().map(|l| escape_ignore(l)).collect::<Vec<_>>())?;
        let url = git(r, &["remote", "get-url", REMOTE], None, true)?; if url.code != 0 { g(r, &["remote", "add", REMOTE, &remote])?; } else if trim(&url.text()) != remote { g(r, &["remote", "set-url", REMOTE, &remote])?; } Ok(links)
    }
    fn unstage(&self) -> Result<()> { if self.head()?.is_some() { g(self.r(), &["reset", "-q"])?; } else { g(self.r(), &["rm", "-r", "-q", "--cached", "--ignore-unmatch", "."])?; } Ok(()) }
    /// Stage everything and check the commit before it exists; on a stop nothing is committed and the index is as it was.
    fn commit_local(&self, s: &Map<String, Value>, id: &[String]) -> Result<std::result::Result<usize, Stop>> {
        let r = self.r(); let cur = self.head()?; if let Some(c) = &cur { let b = boundary(r, Some(c), None)?; if !b.is_empty() { return Ok(Err(Stop::Boundary(b, "the last commit"))) } }
        g(r, &["add", "-A"])?; let bad = boundary(r, None, None)?; if !bad.is_empty() { self.unstage()?; return Ok(Err(Stop::Boundary(bad, "the changes on this computer"))) }
        let hits = scan_blobs(r, &index_blobs(r)?, &if cur.is_some() { vec!["HEAD".to_string()] } else { vec![] }, &allowed(s))?; if !hits.is_empty() { self.unstage()?; return Ok(Err(Stop::Hits(hits))) }
        let staged = z(&g(r, &["diff", "--cached", "--name-only", "-z"])?); if staged.is_empty() { return Ok(Ok(0)) }
        self.run_id(id, &["commit", "-q", "--no-verify", "-m", &format!("Vault: changes on {}", self.host)], false)?; Ok(Ok(staged.len()))
    }
    /// Merge without committing, keep both versions of every conflict, check the result like a local commit, then commit it.
    fn merge(&self, s: &Map<String, Value>, id: &[String]) -> Result<std::result::Result<(usize, Vec<Value>), Stop>> {
        let r = self.r(); let branch = lit(Some(&s["branch"])); let theirs = format!("refs/remotes/{REMOTE}/{branch}"); let before = self.head()?;
        let base = match &before { Some(b) => trim(&git(r, &["merge-base", b, &theirs], None, true)?.text()).to_string(), None => String::new() };
        let incoming = boundary(r, Some(&theirs), (!base.is_empty()).then_some(base.as_str()))?; if !incoming.is_empty() { return Ok(Err(Stop::Boundary(incoming, "the other computer's version"))) }
        let Some(before) = before else { g(r, &["checkout", "-q", "-B", &branch, &theirs])?; return Ok(Ok((z(&g(r, &["ls-files", "-z"])?).len(), vec![]))) };
        let m = self.run_id(id, &["merge", "-q", "--no-commit", "--no-edit", "--allow-unrelated-histories", &theirs], true)?; let mut conflicts = vec![];
        if m.code != 0 {
            let mut stages: Vec<(String, HashMap<String, String>)> = vec![];
            for rec in z(&g(r, &["ls-files", "-u", "-z"])?) { if let Some(mm) = re!(r"(?s)^(\d+) ([0-9a-f]+) (\d)\t(.*)$").captures(&rec) { let p = mm[4].to_string(); let i = match stages.iter().position(|x| x.0 == p) { Some(i) => i, None => { stages.push((p, HashMap::new())); stages.len() - 1 } }; stages[i].1.insert(mm[3].into(), mm[2].into()); } }
            if stages.is_empty() { let _ = git(r, &["merge", "--abort"], None, true); bail!("The merge stopped without a file conflict: {}", tail(&m.stderr, 2)) }
            let now = js::now(); let when = stamp(now); let blob = |sha: &str| -> Result<Vec<u8>> { Ok(git(r, &["cat-file", "blob", sha], None, false)?.stdout) };
            for (rel, st) in stages {
                let file = at(r, &rel); let ours = st.get("2").map(|x| blob(x)).transpose()?; let other = st.get("3").map(|x| blob(x)).transpose()?; if let Some(d) = file.parent() { fs::create_dir_all(d)?; }
                match (&ours, &other) {
                    (Some(o), Some(t)) => { let mut n = 1; let copy = loop { let c = conflict_name(&rel, &when, n); n += 1; if !exists(&at(r, &c)) { break c } }; fs::write(&file, o)?; fs::write(at(r, &copy), t)?; g(r, &["add", "--", &rel, &copy])?; conflicts.push(json!({ "path": rel, "copy": copy, "at": js::iso(js::now()) })); }
                    _ => { fs::write(&file, ours.as_ref().or(other.as_ref()).cloned().unwrap_or_default())?; g(r, &["add", "--", &rel])?; conflicts.push(json!({ "path": rel, "copy": rel, "kept": if ours.is_some() { "this computer (deleted on the other)" } else { "the other computer (deleted here)" }, "at": js::iso(js::now()) })); }
                }
            }
        }
        if exists(&r.join(".git").join("MERGE_HEAD")) {
            let bad = boundary(r, None, None)?; let hits = if bad.is_empty() { scan_blobs(r, &index_blobs(r)?, &["HEAD".to_string(), theirs.clone()], &allowed(s))? } else { vec![] };
            if !bad.is_empty() || !hits.is_empty() { let _ = git(r, &["merge", "--abort"], None, true); return Ok(Err(if bad.is_empty() { Stop::Hits(hits) } else { Stop::Boundary(bad, "the merge result") })) }
            let msg = format!("Vault: merge from {REMOTE}/{branch} on {}{}", self.host, if conflicts.is_empty() { String::new() } else { format!(", {} conflict(s) kept as copies", conflicts.len()) }); self.run_id(id, &["commit", "-q", "--no-verify", "-m", &msg], false)?;
        }
        let after = self.head()?; let pulled = match after { Some(a) if a != before => z(&g(r, &["diff", "--name-only", "-z", &before, &a])?).len(), _ => 0 }; Ok(Ok((pulled, conflicts)))
    }
    fn stopped(out: &Map<String, Value>, x: Stop, msg: &str) -> Value {
        let mut o = out.clone(); o.insert("ok".into(), false.into());
        match x { Stop::Boundary(b, w) => { o.insert("state".into(), "boundary".into()); o.insert("message".into(), boundary_message(&b, w).into()); o.insert("boundary".into(), b.into()); } Stop::Hits(h) => { o.insert("state".into(), "secret".into()); o.insert("secretHits".into(), h.into()); o.insert("message".into(), msg.into()); } } o.into()
    }
    fn run_once(&self) -> Result<Value> {
        let s = settings(&self.global); let r = self.r(); let err = |m: &str| Ok(json!({ "ok": false, "state": "error", "message": m }));
        if !js::truthy(&s["enabled"]) { return Ok(json!({ "ok": false, "state": "off", "message": "Vault sync is off." })) }
        if self.root.is_empty() || !r.exists() { return err("Vault mode is off or the vault folder is missing.") } if !js::truthy(&s["remote"]) { return err("Set the remote address first.") } if !git_available() { return err("git was not found. Install git and try again.") }
        for f in ["MERGE_HEAD", "rebase-merge", "rebase-apply", "CHERRY_PICK_HEAD"] { if exists(&r.join(".git").join(f)) { return err("The vault repository is in the middle of a merge or rebase. Finish or abort it first (git status in the vault folder).") } }
        let mut out = json!({ "ok": true, "state": "ok", "committed": 0, "pulled": 0, "pushed": false, "conflicts": [], "secretHits": [], "excluded": [] }).as_object().cloned().unwrap(); let id = self.identity()?; let branch = lit(Some(&s["branch"]));
        for attempt in 1..=3 {
            let local = { let _held = Lock::take(&self.lock, Duration::from_secs(30), Duration::from_secs(60))?; out.insert("excluded".into(), json!(self.prepare(&s)?)); self.commit_local(&s, &id)? };
            match local { Err(x) => { let n = if let Stop::Hits(h) = &x { h.len() } else { 0 }; return Ok(Self::stopped(&out, x, &format!("Nothing was sent: {n} item(s) look like a password, token or key, or cannot be checked. Remove them, or allow one you checked."))) } Ok(n) => { out["committed"] = json!(out["committed"].as_u64().unwrap_or(0) + n as u64); } }
            let fetched = git(r, &["fetch", "-q", "--no-tags", REMOTE, &format!("+refs/heads/{branch}:refs/remotes/{REMOTE}/{branch}")], None, true)?;
            if fetched.code != 0 && !re!(r"(?i)couldn't find remote ref|could not find remote ref").is_match(&fetched.stderr) { bail!("git fetch: {}", tail(&fetched.stderr, 2)) }
            let theirs = if fetched.code != 0 { None } else { self.rev(&format!("refs/remotes/{REMOTE}/{branch}"))? };
            if theirs.is_some() {
                let merged = { let _held = Lock::take(&self.lock, Duration::from_secs(30), Duration::from_secs(60))?; match self.commit_local(&s, &id)? { Err(x) => Err(x), Ok(_) => self.merge(&s, &id)? } };
                match merged { Err(x) => return Ok(Self::stopped(&out, x, "Nothing was sent: the merge result holds something that looks like a secret or cannot be checked.")), Ok((p, c)) => { out["pulled"] = json!(out["pulled"].as_u64().unwrap_or(0) + p as u64); if let Some(l) = out["conflicts"].as_array_mut() { l.extend(c); } } }
            }
            let Some(sha) = self.head()? else { out.insert("message".into(), "The vault is empty and so is the remote.".into()); break };
            if let Some(t) = &theirs && git(r, &["merge-base", "--is-ancestor", &sha, t], None, true)?.code == 0 { break }
            let bad = history_boundary(r, &sha, theirs.as_deref())?; if !bad.is_empty() { return Ok(Self::stopped(&out, Stop::Boundary(bad, "the commits to send"), "")) }
            let hits = scan_blobs(r, &outgoing_blobs(r, &sha, theirs.as_deref())?, &theirs.iter().cloned().collect::<Vec<_>>(), &allowed(&s))?;
            if !hits.is_empty() { let n = hits.len(); return Ok(Self::stopped(&out, Stop::Hits(hits), &format!("Nothing was sent: commits waiting to go hold {n} item(s) that look like a secret or cannot be checked. Remove them from those commits, or allow one you checked."))) }
            let pushed = git(r, &["push", "-q", REMOTE, &format!("{sha}:refs/heads/{branch}")], None, true)?;
            if pushed.code == 0 { out.insert("pushed".into(), true.into()); out.insert("sent".into(), sha.into()); break }
            if !re!(r"(?i)rejected|non-fast-forward|fetch first|stale info").is_match(&pushed.stderr) || attempt == 3 { bail!("git push: {}", tail(&pushed.stderr, 2)) }
        }
        let ahead = git(r, &["rev-list", "--count", &format!("{REMOTE}/{branch}..HEAD")], None, true)?; out.insert("ahead".into(), if ahead.code != 0 { Value::Null } else { trim(&ahead.text()).parse::<i64>().map(Value::from).unwrap_or(Value::Null) }); Ok(out.into())
    }
    /// One run at a time per Dispatch folder; the result is kept in vault-sync-status.json.
    pub fn run(&self) -> Value {
        if !RUNNING.lock().unwrap().insert(self.global.clone()) { return self.status()["last"].clone() } let started = js::iso(js::now());
        let prev = self.read_status(); let res = self.run_once().unwrap_or_else(|e| json!({ "ok": false, "state": "error", "message": e.to_string() }));
        let mut o = res.as_object().cloned().unwrap_or_default(); let mut c = self.kept(prev.get("conflicts").unwrap_or(&Value::Null)); c.extend(o.get("conflicts").and_then(Value::as_array).cloned().unwrap_or_default());
        o.insert("conflicts".into(), c.into()); o.insert("at".into(), started.into()); o.insert("finished".into(), js::iso(js::now()).into());
        if let Ok(t) = serde_json::to_string_pretty(&o) { let _ = atomic_write(&status_file(&self.global), &t); } RUNNING.lock().unwrap().remove(&self.global); o.into()
    }
    /// The user looked at a reported line and says it is not a secret: lines with that hash pass from now on.
    pub fn allow(&self, hashes: &Value) -> Result<Map<String, Value>> { let s = settings(&self.global); let mut l = s["allowSecrets"].as_array().cloned().unwrap_or_default(); match hashes { Value::Array(h) => l.extend(h.iter().map(|x| Value::from(lit(Some(x))))), x => l.push(lit(Some(x)).into()) } save_settings(&self.global, &json!({ "allowSecrets": l })) }
}
