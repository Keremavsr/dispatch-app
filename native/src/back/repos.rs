//! Git repositories under the user's projects folder, for Move to another computer: the export says where each one sits and where
//! it comes from (never the files); the import clones them into the same places on the new computer.
use super::js::{self, text, trim, truthy};
use regex::Regex;
use serde_json::{Value, json};
use std::{fs, path::{Path, PathBuf}, process::{Command, Stdio}, sync::LazyLock, time::{Duration, Instant}};
const SKIP: [&str; 8] = ["node_modules", "dist", "build", "vendor", "venv", "Library", "target", "__pycache__"];
macro_rules! re { ($n:ident, $r:expr) => { static $n: LazyLock<Regex> = LazyLock::new(|| Regex::new($r).unwrap()); } }
re!(AUTH, r"(?i)authentication failed|could not read (username|password)|permission denied \(publickey|terminal prompts disabled|403|401|repository not found|access denied|invalid username or password|host key verification failed");
re!(WEB, r"(?i)^https?://"); re!(WHO, r"(?i)^(https?://)[^@/]+@"); re!(LONG, r"(?i)^[a-z][a-z0-9+.-]*://(?:[^@/]*@)?([^/:]+)(?::[0-9]+)?/(.+)$"); re!(SHORT, r"^(?:[^@/\s]+@)?([^/:\s\\]+):([^\\/].*)$"); re!(SAYS, r"(?i)^(fatal|error|remote):\s*");
struct Said { ok: bool, out: String, err: String }
fn git(args: &[&str], cwd: Option<&Path>, limit: Duration, ssh: bool) -> Said {
    use std::{io::Read as _, os::windows::process::CommandExt as _}; let mut c = Command::new("git"); c.args(args).env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(0x0800_0000); if let Some(d) = cwd { c.current_dir(d); }
    // No questions: a host seen for the first time is accepted, a key that needs typing fails instead of hanging.
    if ssh && std::env::var_os("GIT_SSH_COMMAND").is_none() { c.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new"); }
    let mut p = match c.spawn() { Ok(p) => p, Err(e) => return Said { ok: false, out: String::new(), err: e.to_string() } }; let (mut o, mut e) = (p.stdout.take().unwrap(), p.stderr.take().unwrap()); let a = std::thread::spawn(move || { let mut b = vec![]; let _ = o.read_to_end(&mut b); b }); let b = std::thread::spawn(move || { let mut b = vec![]; let _ = e.read_to_end(&mut b); b });
    let end = Instant::now() + limit; let ok = loop { match p.try_wait() { Ok(Some(s)) => break s.success(), Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)), _ => { let _ = p.kill(); let _ = p.wait(); break false } } };
    let t = |h: std::thread::JoinHandle<Vec<u8>>| trim(&String::from_utf8_lossy(&h.join().unwrap_or_default())).to_string(); Said { ok, out: t(a), err: t(b) }
}
const QUICK: Duration = Duration::from_secs(20);
pub fn installed() -> bool { git(&["--version"], None, Duration::from_secs(8), false).ok }
/// https://user:token@host/x.git becomes https://host/x.git. git@host:x stays: it holds no secret.
pub fn strip_creds(u: &str) -> String { let u = trim(u); if !WEB.is_match(u) { return u.into() } match url::Url::parse(u) { Ok(mut x) => { let _ = x.set_username(""); let _ = x.set_password(None); x.into() } Err(_) => WHO.replace(u, "$1").into_owned() } }
/// One key per repository whatever the spelling: https://host/owner/repo, git@host:owner/repo.git and ssh://git@host:22/owner/repo/
/// all give host/owner/repo. A folder gives its full path.
pub fn repo_key(u: &str) -> String {
    let tidy = |s: &str| { let s = s.trim_end_matches('/'); let cut = s.len().checked_sub(4).filter(|i| s.is_char_boundary(*i) && s[*i..].eq_ignore_ascii_case(".git")); cut.map_or(s, |i| &s[..i]).trim_end_matches('/').to_lowercase() };
    let u = trim(u); if u.is_empty() { return String::new() } let file = u.get(..5).is_some_and(|f| f.eq_ignore_ascii_case("file:")); if !file && let Some(m) = LONG.captures(u) { return tidy(&format!("{}/{}", &m[1], &m[2])) }
    if let Some(m) = SHORT.captures(u).filter(|m| m[1].len() > 1) { return tidy(&format!("{}/{}", &m[1], m[2].trim_start_matches('/'))) }
    let p = if file { url::Url::parse(u).ok().and_then(|x| x.to_file_path().ok()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| u.get(7..).filter(|_| u[5..].starts_with("//")).unwrap_or(u).into()) } else { u.into() }; tidy(&js::full(&p).replace('\\', "/"))
}
pub fn same_url(a: &str, b: &str) -> bool { !a.is_empty() && !b.is_empty() && repo_key(a) == repo_key(b) }
fn is_repo(d: &Path) -> bool { d.join(".git").exists() }
/// Folders with a .git, up to three levels down; the top itself is not a project.
pub fn find(root: &Path) -> Vec<String> {
    fn go(dir: &Path, depth: u8, rel: &str, out: &mut Vec<String>) { if depth > 3 { return } for e in fs::read_dir(dir).into_iter().flatten().flatten() { let n = e.file_name().to_string_lossy().into_owned(); if !e.file_type().is_ok_and(|t| t.is_dir()) || n.starts_with('.') || SKIP.contains(&n.as_str()) { continue } let (d, r) = (dir.join(&n), if rel.is_empty() { n } else { format!("{rel}/{n}") }); if is_repo(&d) { out.push(r) } else { go(&d, depth + 1, &r, out) } } }
    let mut out = vec![]; go(root, 1, "", &mut out); out
}
fn at(root: &Path, rel: &str) -> PathBuf { rel.split('/').fold(root.into(), |p: PathBuf, s| p.join(s)) }
/// { path, url, branch, dirty, unpushed, local }; local: it has no origin, so it is not cloned later.
pub fn scan(root: &Path) -> Vec<Value> {
    find(root).into_iter().map(|rel| { let d = at(root, &rel); let ask = |a: &[&str]| git(a, Some(&d), QUICK, false);
        let (origin, branch, status, ahead) = std::thread::scope(|s| { let (a, b, c) = (s.spawn(|| ask(&["remote", "get-url", "origin"])), s.spawn(|| ask(&["rev-parse", "--abbrev-ref", "HEAD"])), s.spawn(|| ask(&["status", "--porcelain"]))); let d = ask(&["rev-list", "--count", "@{u}..HEAD"]); (a.join().unwrap(), b.join().unwrap(), c.join().unwrap(), d) });
        let url = if origin.ok { strip_creds(&origin.out) } else { String::new() }; json!({ "path": rel, "url": url, "branch": if branch.ok && branch.out != "HEAD" { branch.out } else { String::new() }, "dirty": status.ok && !status.out.is_empty(), "unpushed": !ahead.ok || ahead.out.parse::<u64>().is_ok_and(|n| n > 0), "local": url.is_empty() }) }).collect()
}
/// Repositories already there, in any layout: (key, relative path).
pub fn existing(root: &Path) -> Vec<(String, String)> { let mut out: Vec<(String, String)> = vec![]; for rel in find(root) { let o = git(&["remote", "get-url", "origin"], Some(&at(root, &rel)), QUICK, false); let k = if o.ok { repo_key(&o.out) } else { String::new() }; if !k.is_empty() && !out.iter().any(|x| x.0 == k) { out.push((k, rel)); } } out }
/// The folder most recent projects sit in.
pub fn common_root(all: &[String]) -> String {
    let mut n: Vec<(String, usize)> = vec![]; for w in all { let f = js::full(w); let p = js::dirname(&f); if p == js::dirname(&p) { continue } match n.iter_mut().find(|x| x.0 == p) { Some(x) => x.1 += 1, None => n.push((p, 1)) } } n.sort_by(|a, b| b.1.cmp(&a.1)); n.into_iter().next().map(|x| x.0).unwrap_or_default()
}
/// Only what the export may hold: relative paths without '..', addresses without passwords.
pub fn clean(list: &Value) -> Vec<Value> {
    list.as_array().into_iter().flatten().filter_map(|r| { let p = r["path"].as_str()?.replace('\\', "/").split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/"); let (u, b) = (strip_creds(&text(&r["url"])), text(&r["branch"])); let drive = p.as_bytes().get(1) == Some(&b':') && p.as_bytes()[0].is_ascii_alphabetic();
        if p.is_empty() || drive || p.split('/').any(|s| s == ".." || s == ".") || p.chars().any(|c| c < ' ') || u.starts_with('-') || b.starts_with('-') { return None } Some(json!({ "path": p, "url": u, "branch": b, "dirty": truthy(&r["dirty"]), "unpushed": truthy(&r["unpushed"]), "local": !truthy(&r["url"]) })) }).collect()
}
/// done, here (the same one is already cloned), exists (another folder is there, left alone) or failed.
pub fn clone(repo: &Value, root: &Path) -> std::io::Result<Value> {
    let (url, branch) = (text(&repo["url"]), text(&repo["branch"])); let to = at(root, &text(&repo["path"]));
    if to.exists() { if is_repo(&to) { let o = git(&["remote", "get-url", "origin"], Some(&to), QUICK, false); if o.ok && same_url(&o.out, &url) { return Ok(json!({ "status": "here", "target": to })) } } if !fs::read_dir(&to).is_ok_and(|mut d| d.next().is_none()) { return Ok(json!({ "status": "exists", "target": to })) } }
    if let Some(p) = to.parent() { fs::create_dir_all(p)?; } let target = to.to_string_lossy().into_owned(); let mut a = vec!["clone"]; if !branch.is_empty() { a.extend(["--branch", &branch]); } a.extend(["--", &url, &target]); let r = git(&a, None, Duration::from_secs(1800), true); if r.ok { return Ok(json!({ "status": "done", "target": to })) }
    let _ = fs::remove_dir(&to); // only when empty
    let line = r.err.split('\n').map(|l| trim(&SAYS.replace(l, "")).to_string()).find(|l| !l.is_empty()).unwrap_or_else(|| "git clone failed".into()); Ok(json!({ "status": "failed", "target": to, "error": line, "auth": AUTH.is_match(&r.err) }))
}
