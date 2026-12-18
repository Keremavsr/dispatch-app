//! Changed files straight from git: the project's repository or, when the project is a folder of repositories, each one a
//! level down. And the line that keeps a project's .dispatch folder out of git.
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::{Component, Path, PathBuf}, process::{Command, Stdio}, sync::Mutex, time::{Duration, Instant, SystemTime}};

/// Read-only: never takes locks, never asks for a password (no prompt, no helper window). None when git says no or hangs.
pub fn run(dir: &Path, args: &[&str], input: Option<String>, most: usize, limit: Duration) -> Option<String> {
    use std::{io::{Read as _, Write as _}, os::windows::process::CommandExt as _};
    let mut c = Command::new("git"); c.args(["-c", "credential.helper="]).args(args).current_dir(dir).envs([("GIT_OPTIONAL_LOCKS", "0"), ("GIT_TERMINAL_PROMPT", "0"), ("GCM_INTERACTIVE", "never"), ("GIT_ASKPASS", ""), ("SSH_ASKPASS", "")]).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x0800_0000);
    let mut p = c.spawn().ok()?; if let (Some(t), Some(mut i)) = (input, p.stdin.take()) { std::thread::spawn(move || { let _ = i.write_all(t.as_bytes()); }); }
    let mut out = p.stdout.take()?; let read = std::thread::spawn(move || { let mut b = vec![]; let _ = out.by_ref().take(most as u64 + 1).read_to_end(&mut b); b });
    let end = Instant::now() + limit;
    while !read.is_finished() { if Instant::now() > end { let _ = p.kill(); let _ = p.wait(); return None } std::thread::sleep(Duration::from_millis(3)); }
    let b = read.join().ok()?; if b.len() > most { let _ = p.kill(); let _ = p.wait(); return None } p.wait().ok()?.success().then(|| String::from_utf8_lossy(&b).into_owned())
}
fn git(dir: &Path, args: &[&str]) -> Option<String> { run(dir, args, None, 8 << 20, Duration::from_secs(8)) }
pub fn repos(dir: &Path) -> Vec<(PathBuf, String)> {
    if let Some(top) = git(dir, &["rev-parse", "--show-toplevel"]).filter(|t| !t.is_empty()) { return vec![(PathBuf::from(top.trim()), String::new())] }
    let mut names: Vec<String> = fs::read_dir(dir).into_iter().flatten().flatten().filter(|d| d.file_type().is_ok_and(|t| t.is_dir())).filter_map(|d| d.file_name().into_string().ok()).filter(|n| !n.starts_with('.') && dir.join(n).join(".git").exists()).collect();
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16())); names.into_iter().map(|n| (dir.join(&n), format!("{n}/"))).collect()
}
/// Lines of a new file, remembered by its time and size: the side panel asks every few seconds.
fn lines(f: &Path) -> u64 {
    static KNOWN: Mutex<Option<HashMap<PathBuf, (SystemTime, u64, u64)>>> = Mutex::new(None);
    let Ok(m) = fs::metadata(f) else { return 0 }; if !m.is_file() || m.len() > 2 << 20 { return 0 } let when = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    if let Some((t, s, n)) = KNOWN.lock().unwrap().get_or_insert_default().get(f) && *t == when && *s == m.len() { return *n }
    let Ok(b) = fs::read(f) else { return 0 }; let n = if b.contains(&0) { 0 } else { b.iter().filter(|c| **c == 10).count() as u64 + u64::from(b.last().is_some_and(|c| *c != 10)) };
    let mut k = KNOWN.lock().unwrap(); let k = k.get_or_insert_default(); if k.len() > 5000 { k.clear(); } k.insert(f.into(), (when, m.len(), n)); n
}
pub fn changes(dir: &Path) -> Value {
    let mut out = vec![];
    for (root, prefix) in repos(dir) {
        let (status, stat) = std::thread::scope(|s| { let a = s.spawn(|| git(&root, &["status", "--porcelain=v1", "-uall", "-z"])); let b = git(&root, &["diff", "--numstat", "-z", "HEAD"]); (a.join().ok().flatten(), b) }); let Some(status) = status else { continue };
        let mut stats: HashMap<String, (u64, u64)> = HashMap::new(); let stat = stat.unwrap_or_default(); let mut parts = stat.split('\0');
        // "add\tdel\tpath", or "add\tdel\t" followed by the old and the new name when it was renamed.
        while let Some(p) = parts.next() { let mut f = p.splitn(3, '\t'); let (Some(a), Some(d), Some(name)) = (f.next(), f.next(), f.next()) else { continue }; let n = |x: &str| if x == "-" { Some(0) } else { x.parse::<u64>().ok() }; let (Some(a), Some(d)) = (n(a), n(d)) else { continue };
            let name = if name.is_empty() { parts.next(); parts.next().unwrap_or("").to_string() } else { name.to_string() }; stats.insert(name, (a, d)); }
        let mut entries = status.split('\0');
        while let Some(e) = entries.next() {
            if e.encode_utf16().count() < 4 { continue } let (Some(code), Some(file)) = (e.get(..2), e.get(3..)) else { continue }; if code.starts_with(['R', 'C']) { entries.next(); }
            let new = code == "??"; let (add, del) = stats.get(file).copied().unwrap_or_else(|| if new { (lines(&root.join(file)), 0) } else { (0, 0) });
            out.push(json!({ "path": format!("{prefix}{file}"), "add": add, "del": del, "status": if new { "new" } else if code.contains('D') { "deleted" } else { "modified" } })); if out.len() >= 500 { return out.into() }
        }
    } out.into()
}

/// a/b/../c without asking the disk.
fn tidy(p: PathBuf) -> PathBuf { let mut o = PathBuf::new(); for c in p.components() { match c { Component::ParentDir => { o.pop(); } Component::CurDir => {} c => o.push(c) } } o }
/// The git folder of a work tree: .git is a folder, or a file "gitdir: <path>" in worktrees and submodules.
fn git_dir(root: &Path) -> Option<PathBuf> {
    let dot = root.join(".git"); if fs::metadata(&dot).ok()?.is_dir() { return Some(dot) }
    let t = fs::read_to_string(&dot).ok()?; let to = t.lines().find_map(|l| l.strip_prefix("gitdir:")).map(str::trim).filter(|x| !x.is_empty())?; let dir = tidy(root.join(to));
    // A linked worktree keeps info/exclude in the main repository.
    Some(match fs::read_to_string(dir.join("commondir")) { Ok(c) => tidy(dir.join(c.trim())), Err(_) => dir })
}
/// Adds /.dispatch/ to info/exclude when this is a git work tree: local to this clone, never committed. True when it wrote.
pub fn exclude_dispatch(root: &Path) -> bool {
    let Some(dir) = git_dir(root) else { return false }; let f = dir.join("info").join("exclude"); let text = match fs::read(&f) { Ok(b) => String::from_utf8_lossy(&b).into_owned(), Err(_) if f.exists() => return false, Err(_) => String::new() };
    if text.lines().any(|l| matches!(l.trim(), ".dispatch" | "/.dispatch" | ".dispatch/" | "/.dispatch/")) { return false } if fs::create_dir_all(dir.join("info")).is_err() { return false }
    let gap = if !text.is_empty() && !text.ends_with('\n') { "\n" } else { "" }; fs::write(f, format!("{text}{gap}# Dispatch: chats, operations and agent configs stay local\n/.dispatch/\n")).is_ok()
}
