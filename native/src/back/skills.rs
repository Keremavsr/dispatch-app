//! Dispatch skills: Claude Code skills (folders with a SKILL.md) from GitHub or a folder on this computer. Each scope is a Claude Code
//! plugin that is handed to the boss with --plugin-dir; ~/.claude/skills is never touched.
//!   <root>/.claude-plugin/plugin.json   <root>/skills/<name>/SKILL.md (on)   <root>/disabled/<name>/SKILL.md (off)   <root>/sources.json (where from)
use super::{js::{self, compare, join as j, lit, read_json, read_text, text, trim, truthy}, net, small::WS};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, fs, path::Path, sync::{LazyLock, Mutex}, time::{Duration, Instant, UNIX_EPOCH}};

pub const SCOPES: [&str; 2] = ["project", "global"];
const SKIP: [&str; 4] = [".git", "node_modules", "__pycache__", ".venv"];
const LIVE: Duration = Duration::from_secs(30 * 60);
macro_rules! re { ($p:expr) => {{ static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).unwrap()); &*R }}; }
fn name_of(p: &str) -> String { Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }
fn unquote(v: &str) -> &str { let v = v.strip_prefix(['"', '\'']).unwrap_or(v); v.strip_suffix(['"', '\'']).unwrap_or(v) }

/// The lines on top of a SKILL.md: name and description, a description may go on over indented lines.
pub fn frontmatter(t: &str) -> Map<String, Value> {
    static KV: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("^([A-Za-z0-9_-]+):[{WS}]*([^\\r\\n\\u{{2028}}\\u{{2029}}]*)$")).unwrap());
    let (mut out, mut key) = (Map::new(), None::<String>); let t = t.strip_prefix('\u{feff}').unwrap_or(t);
    let Some(m) = re!(r"^---\r?\n((?s:.*?))\r?\n---").captures(t) else { return out };
    for l in m[1].split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
        if let Some(kv) = KV.captures(l) { out.insert(kv[1].into(), trim(unquote(&kv[2])).into()); key = Some(kv[1].into()); }
        else if let Some(k) = &key && l.starts_with(js::space) && !trim(l).is_empty() { let v = format!("{} {}", lit(out.get(k)), trim(l)); out.insert(k.clone(), trim(&v).into()); }
    } out
}
fn meta(m: &Map<String, Value>, k: &str) -> String { text(m.get(k).unwrap_or(&Value::Null)) }
fn slug(s: &str) -> String { let t = s.to_lowercase(); let t = re!("[^a-z0-9-]+").replace_all(&t, "-"); t.trim_matches('-').chars().take(64).collect() }

/// { owner, repo, ref, sub } of a GitHub link: https://github.com/owner/repo, a folder or a SKILL.md inside it, or owner/repo[/folder].
pub fn parse_source(input: &str) -> Result<Value> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)^(?:https?://)?(?:www\.)?github\.com/([^/{WS}]+)/([^/{WS}#?]+)(?:/(?:tree|blob)/([^/{WS}]+)(?:/([^{WS}#?]*))?)?")).unwrap());
    let s = trim(input); let s = s.strip_suffix(".git").unwrap_or(s); let end = |v: &str| v.trim_end_matches('/').to_string();
    if let Some(m) = LINK.captures(s) { let mut sub = end(m.get(4).map_or("", |x| x.as_str())); if re!(r"(?i)(^|/)SKILL\.md$").is_match(&sub) { sub = re!(r"(?i)/?SKILL\.md$").replace(&sub, "").into(); } return Ok(json!({ "owner": &m[1], "repo": &m[2], "ref": m.get(3).map_or("", |x| x.as_str()), "sub": sub })) }
    if let Some(m) = re!(r"^([A-Za-z0-9_.-]+)/([A-Za-z0-9_.-]+)(?:/([^\n\r\x{2028}\x{2029}]+))?$").captures(s) && !s.contains(':') && !s.starts_with('.') { return Ok(json!({ "owner": &m[1], "repo": &m[2], "ref": "", "sub": end(m.get(3).map_or("", |x| x.as_str())) })) }
    bail!("Paste a GitHub link, like https://github.com/owner/repo or a link to a folder inside it.")
}

struct Found { dir: String, rel: String, name: String, description: String, files: usize, scripts: usize }
type Count<'a> = &'a dyn Fn(&str) -> Result<Vec<String>>;
/// Every folder under `dir` that holds a SKILL.md (a skill is not searched further). A skill whose files Windows cannot open (the
/// antivirus may quarantine one right after unpacking) is named in `blocked`; the rest are kept.
fn find(dir: &str, rel: &str, count: Count, depth: usize, out: &mut Vec<Found>, blocked: &mut Vec<String>) {
    let Ok(rd) = fs::read_dir(dir) else { return }; let entries: Vec<(String, fs::FileType)> = rd.flatten().filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), e.file_type().ok()?))).collect();
    if let Some((file, _)) = entries.iter().find(|(n, t)| t.is_file() && n.to_lowercase() == "skill.md") {
        let (Some(m), Ok(files)) = (read_text(Path::new(&j(dir, file))).map(|t| frontmatter(&t)), count(dir)) else { blocked.push(if rel.is_empty() { name_of(dir) } else { rel.into() }); return };
        let name = meta(&m, "name"); let name = slug(&if name.is_empty() { name_of(dir) } else { name }); let scripts = re!(r"(?i)\.(sh|ps1|py|js|mjs|cjs|ts|bat|cmd|exe)$");
        out.push(Found { dir: dir.into(), rel: rel.into(), name: if name.is_empty() { "skill".into() } else { name }, description: meta(&m, "description"), files: files.len(), scripts: files.iter().filter(|f| scripts.is_match(f)).count() }); return
    }
    if depth > 6 { return }
    for (n, t) in entries { if t.is_dir() && !SKIP.contains(&n.as_str()) { find(&j(dir, &n), &if rel.is_empty() { n.clone() } else { format!("{rel}/{n}") }, count, depth + 1, out, blocked); } }
}
fn list_files(dir: &str, rel: &str, out: &mut Vec<String>) -> Result<()> {
    for e in fs::read_dir(dir)?.flatten() { let n = e.file_name().to_string_lossy().into_owned(); if SKIP.contains(&n.as_str()) { continue } let r = if rel.is_empty() { n.clone() } else { format!("{rel}/{n}") }; if e.file_type()?.is_dir() { list_files(&j(dir, &n), &r, out)?; } else { out.push(r); } } Ok(())
}
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    if SKIP.contains(&name_of(&from.to_string_lossy()).as_str()) { return Ok(()) }
    if from.is_dir() { fs::create_dir_all(to)?; for e in fs::read_dir(from)?.flatten() { copy(&e.path(), &to.join(e.file_name()))?; } } else { fs::copy(from, to)?; } Ok(())
}
fn tar(args: &[String]) -> Result<Vec<u8>> {
    use crate::back::js::Quiet as _; let exe = if cfg!(windows) { j(&std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()), "System32\\tar.exe") } else { "/usr/bin/tar".into() };
    let o = std::process::Command::new(exe).args(args).stdin(std::process::Stdio::null()).creation_flags(0x0800_0000).output()?; if !o.status.success() { bail!("{}", trim(&String::from_utf8_lossy(&o.stderr))) } Ok(o.stdout)
}
/// A downloaded repository, kept packed: only the SKILL.md files come out at first, and a skill's folder when it is installed.
/// Security repositories are full of exploit samples, and unpacking all of them made the antivirus warn about files nobody installed.
struct Archive { file: String, out: String, files: Vec<String> }
impl Archive {
    /// (name in the archive, name inside the folder)
    fn members(&self, dir: &str) -> Vec<(String, String)> {
        let prefix = Path::new(dir).strip_prefix(&self.out).map(|p| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")).unwrap_or_default() + "/";
        self.files.iter().filter(|n| n.starts_with(&prefix) && !n.split('/').any(|x| SKIP.contains(&x))).map(|n| (n.clone(), n[prefix.len()..].into())).collect()
    }
    fn unpack_names(&self, names: &[String]) -> Result<()> { for c in names.chunks(200) { tar(&[vec!["-xzf".into(), self.file.clone(), "-C".into(), self.out.clone()], c.to_vec()].concat())?; } Ok(()) }
    fn unpack(&self, dir: &str) -> Result<()> { self.unpack_names(&self.members(dir).into_iter().map(|m| m.0).collect::<Vec<_>>()) }
}
fn encode(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }

/// GitHub's two addresses; the tests point them to a small server of their own.
pub struct Hub { pub api: String, pub codeload: String }
impl Default for Hub { fn default() -> Self { Self { api: "https://api.github.com".into(), codeload: "https://codeload.github.com".into() } } }
struct Preview { work: String, source: Value, found: Vec<Found>, archive: Option<Archive>, born: Instant }
pub struct Skills { roots: [String; 2], global: String, hub: Hub, previews: Mutex<HashMap<String, Preview>> }

impl Skills {
    /// roots: project, global.
    pub fn new(global_dir: &str, project_dir: &str, hub: Hub) -> Self { Self { roots: [j(project_dir, "skills"), j(global_dir, "skills")], global: global_dir.into(), hub, previews: Default::default() } }
    pub fn roots(&self) -> Value { json!({ "global": self.roots[1], "project": self.roots[0] }) }
    fn root(&self, scope: &str) -> Result<&str> { SCOPES.iter().position(|s| *s == scope).map(|i| self.roots[i].as_str()).ok_or_else(|| anyhow!("Unknown skill scope")) }
    fn sources_file(&self, scope: &str) -> Result<String> { Ok(j(self.root(scope)?, "sources.json")) }
    fn sources(&self, scope: &str) -> Result<Map<String, Value>> { Ok(match read_json(Path::new(&self.sources_file(scope)?)) { Some(Value::Object(o)) => o, _ => Map::new() }) }
    pub fn settings(&self) -> Map<String, Value> { let mut o = Map::new(); o.insert("claudeAgents".into(), false.into()); if let Some(Value::Object(f)) = read_json(Path::new(&j(&self.global, "skills-settings.json"))) { o.extend(f); } o }
    pub fn save_settings(&self, patch: &Value) -> Result<Value> { let mut n = self.settings(); n.extend(patch.as_object().cloned().unwrap_or_default()); fs::create_dir_all(&self.global)?; fs::write(j(&self.global, "skills-settings.json"), serde_json::to_string_pretty(&n)?)?; Ok(n.into()) }
    pub fn ensure_plugin(&self, scope: &str) -> Result<String> {
        let r = self.root(scope)?; fs::create_dir_all(j(r, ".claude-plugin"))?; fs::create_dir_all(j(r, "skills"))?; let manifest = j(&j(r, ".claude-plugin"), "plugin.json");
        if !Path::new(&manifest).exists() { fs::write(&manifest, serde_json::to_string_pretty(&json!({ "name": if scope == "global" { "dispatch" } else { "dispatch-project" }, "version": "1.0.0", "description": format!("Skills installed with Dispatch ({scope})") }))?)?; } Ok(r.into())
    }
    pub fn list(&self) -> Vec<Value> {
        let mut out = vec![];
        for (i, scope) in SCOPES.iter().enumerate() { let sources = self.sources(scope).unwrap_or_default();
            for (folder, enabled) in [("skills", true), ("disabled", false)] { let dir = j(&self.roots[i], folder);
                for e in fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
                    let name = e.file_name().to_string_lossy().into_owned(); let full = j(&dir, &name);
                    let Some(file) = fs::read_dir(&full).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).find(|f| f.to_lowercase() == "skill.md") else { continue };
                    let m = read_text(Path::new(&j(&full, &file))).map(|t| frontmatter(&t)).unwrap_or_default(); let source = sources.get(&name).filter(|s| truthy(s)).cloned().unwrap_or(Value::Null);
                    out.push(json!({ "name": name, "scope": scope, "enabled": enabled, "description": meta(&m, "description"), "dir": full, "file": j(&full, &file), "source": source }));
                } } }
        out.sort_by(|a, b| compare(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or(""))); out
    }
    fn default_ref(&self, owner: &str, repo: &str, ref_: &str) -> String {
        let url = format!("{}/repos/{owner}/{repo}", self.hub.api);
        net::get(&url, &[("user-agent", "dispatch-skills")], Duration::from_secs(20)).ok().filter(|r| r.ok()).and_then(|r| r.json().ok()).map_or(ref_.into(), |v| { let b = text(&v["default_branch"]); if b.is_empty() { ref_.into() } else { b } })
    }
    /// Returns where the repository's folder is, the branch, and the packed archive.
    fn download(&self, src: &Value, work: &str) -> Result<(String, String, Archive)> {
        let (owner, repo) = (text(&src["owner"]), text(&src["repo"])); let mut ref_ = text(&src["ref"]);
        if ref_.is_empty() {
            let r = net::get(&format!("{}/repos/{owner}/{repo}", self.hub.api), &[("user-agent", "dispatch-skills"), ("accept", "application/vnd.github+json")], Duration::from_secs(20))?;
            if r.status == 404 { bail!("GitHub repository {owner}/{repo} was not found (or it is private).") } if !r.ok() { bail!("GitHub answered {} for {owner}/{repo}.", r.status) }
            let b = text(&r.json()?["default_branch"]); ref_ = if b.is_empty() { "main".into() } else { b };
        }
        let res = net::get(&format!("{}/{owner}/{repo}/tar.gz/{}", self.hub.codeload, encode(&ref_)), &[("user-agent", "dispatch-skills")], Duration::from_secs(120))?;
        if !res.ok() { bail!("Could not download {owner}/{repo}@{ref_} ({}).", res.status) } if res.body.len() > 200 * 1024 * 1024 { bail!("That repository is larger than 200 MB.") }
        let (file, out) = (j(work, "src.tar.gz"), j(work, "x")); fs::write(&file, &res.body)?; fs::create_dir_all(&out)?;
        let listing: Vec<String> = String::from_utf8_lossy(&tar(&["-tzf".into(), file.clone()])?).split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).filter(|l| !l.is_empty()).collect();
        let files: Vec<String> = listing.iter().filter(|n| !n.ends_with('/')).cloned().collect(); let top = listing.first().and_then(|l| l.split('/').next()).unwrap_or("").to_string(); if top.is_empty() { bail!("The download was empty.") }
        let sub = text(&src["sub"]); let sub = if sub.is_empty() { format!("{top}/") } else { format!("{top}/{}/", sub.trim_end_matches('/')) };
        let a = Archive { file, out: out.clone(), files }; a.unpack_names(&a.files.iter().filter(|n| n.starts_with(&sub) && n.rsplit('/').next().is_some_and(|b| b.to_lowercase() == "skill.md")).cloned().collect::<Vec<_>>())?; fs::create_dir_all(j(&out, &top))?;
        Ok((j(&out, &top), ref_, a))
    }
    fn forget_old(&self) { let mut p = self.previews.lock().unwrap(); let old: Vec<String> = p.iter().filter(|(_, v)| v.born.elapsed() > LIVE).map(|(k, _)| k.clone()).collect(); for k in old { if let Some(v) = p.remove(&k) { let _ = fs::remove_dir_all(v.work); } } }
    /// Looks a GitHub link or a folder up and says which skills are in it. Nothing is installed yet.
    pub fn preview(&self, input: &str) -> Result<Value> {
        self.forget_old(); let work = std::env::temp_dir().join(format!("dispatch-skill-{}", js::hex(4))); fs::create_dir_all(&work)?; let work = work.to_string_lossy().into_owned();
        let r = self.look(input, &work); if r.is_err() { let _ = fs::remove_dir_all(&work); } r
    }
    fn look(&self, input: &str, work: &str) -> Result<Value> {
        let (base, source, archive);
        if !input.is_empty() && Path::new(input).is_dir() { base = js::full(input); source = json!({ "kind": "folder", "path": base }); archive = None; }
        else {
            let src = parse_source(input)?; let (root, ref_, a) = self.download(&src, work)?; let sub = text(&src["sub"]); let (owner, repo) = (text(&src["owner"]), text(&src["repo"]));
            base = if sub.is_empty() { root } else { sub.split('/').fold(root, |p, s| j(&p, s)) }; if !Path::new(&base).exists() { bail!("Folder \"{sub}\" is not in {owner}/{repo}@{ref_}.") }
            source = json!({ "kind": "github", "owner": owner, "repo": repo, "ref": if truthy(&src["ref"]) { src["ref"].clone() } else { ref_.into() }, "pinnedRef": truthy(&src["ref"]), "sub": sub, "url": format!("https://github.com/{owner}/{repo}") }); archive = Some(a);
        }
        let (mut found, mut blocked) = (vec![], vec![]); let count = |d: &str| -> Result<Vec<String>> { match &archive { Some(a) => Ok(a.members(d).into_iter().map(|m| m.1).collect()), None => { let mut o = vec![]; list_files(d, "", &mut o)?; Ok(o) } } };
        find(&base, "", &count, 0, &mut found, &mut blocked);
        if found.is_empty() && !blocked.is_empty() { bail!("Windows could not open {} ({}{}). Usually the antivirus removed a file it flagged, which happens with offensive-security skills.", if blocked.len() == 1 { "this skill".into() } else { format!("these {} skills", blocked.len()) }, blocked.iter().take(5).cloned().collect::<Vec<_>>().join(", "), if blocked.len() > 5 { ", …" } else { "" }) }
        if found.is_empty() { bail!("No SKILL.md found there. A skill is a folder with a SKILL.md file.") }
        let installed: Vec<String> = self.list().iter().map(|s| format!("{}:{}", s["scope"].as_str().unwrap_or(""), s["name"].as_str().unwrap_or(""))).collect(); let id = js::hex(6);
        let skills: Vec<Value> = found.iter().map(|f| json!({ "name": f.name, "path": if f.rel.is_empty() { "." } else { &f.rel }, "description": f.description, "files": f.files, "scripts": f.scripts, "installed": { "project": installed.contains(&format!("project:{}", f.name)), "global": installed.contains(&format!("global:{}", f.name)) } })).collect();
        self.previews.lock().unwrap().insert(id.clone(), Preview { work: work.into(), source: source.clone(), found, archive, born: Instant::now() });
        Ok(json!({ "id": id, "source": source, "blocked": blocked, "skills": skills }))
    }
    pub fn discard(&self, id: &str) { if let Some(p) = self.previews.lock().unwrap().remove(id) { let _ = fs::remove_dir_all(p.work); } }
    /// Puts the chosen skills of a preview in; gives the names that went in.
    pub fn install(&self, id: &str, names: &[String], scope: &str) -> Result<Vec<String>> {
        self.forget_old(); let mut previews = self.previews.lock().unwrap(); let Some(p) = previews.get(id) else { bail!("This preview expired. Look the link up again.") };
        let r = self.ensure_plugin(scope)?; let mut sources = self.sources(scope)?; let mut done = vec![];
        for f in p.found.iter().filter(|f| names.contains(&f.name)) {
            let target = j(&j(&r, "skills"), &f.name); let _ = fs::remove_dir_all(&target); let _ = fs::remove_dir_all(j(&j(&r, "disabled"), &f.name));
            if p.archive.as_ref().map_or(Ok(()), |a| a.unpack(&f.dir)).is_err() || copy(Path::new(&f.dir), Path::new(&target)).is_err() { let _ = fs::remove_dir_all(&target); continue }
            let mut s = p.source.as_object().cloned().unwrap_or_default(); s.insert("skillPath".into(), f.rel.clone().into()); s.insert("installedAt".into(), js::iso(js::now()).into()); sources.insert(f.name.clone(), s.into()); done.push(f.name.clone());
        }
        fs::write(self.sources_file(scope)?, serde_json::to_string_pretty(&sources)?)?; if let Some(p) = previews.remove(id) { let _ = fs::remove_dir_all(p.work); } Ok(done)
    }
    /// Looks the skill's source up again and installs what is there now.
    pub fn update(&self, name: &str, scope: &str) -> Result<bool> {
        let src = self.sources(scope)?.get(name).cloned().unwrap_or(Value::Null); if src["kind"] != "github" { bail!("This skill was not installed from GitHub, so it cannot be updated.") }
        let sub = [text(&src["sub"]), text(&src["skillPath"])].into_iter().filter(|x| !x.is_empty() && x != ".").collect::<Vec<_>>().join("/"); let (owner, repo) = (text(&src["owner"]), text(&src["repo"]));
        let tail = if truthy(&src["pinnedRef"]) || !sub.is_empty() { format!("/tree/{}{}", if truthy(&src["pinnedRef"]) { text(&src["ref"]) } else { self.default_ref(&owner, &repo, &text(&src["ref"])) }, if sub.is_empty() { String::new() } else { format!("/{sub}") }) } else { String::new() };
        let p = self.preview(&format!("https://github.com/{owner}/{repo}{tail}"))?; let all = p["skills"].as_array().cloned().unwrap_or_default(); let id = text(&p["id"]);
        let Some(m) = all.iter().find(|s| s["name"] == name).or_else(|| if all.len() == 1 { all.first() } else { None }) else { self.discard(&id); bail!("\"{name}\" is no longer in {owner}/{repo}.") };
        let enabled = Path::new(&j(&j(self.root(scope)?, "skills"), name)).exists(); self.install(&id, &[text(&m["name"])], scope)?; if !enabled { self.set_enabled(name, scope, false)?; } Ok(true)
    }
    pub fn set_enabled(&self, name: &str, scope: &str, on: bool) -> Result<bool> {
        let r = self.root(scope)?; let (from, to) = (j(&j(r, if on { "disabled" } else { "skills" }), name), j(&j(r, if on { "skills" } else { "disabled" }), name));
        if !Path::new(&from).exists() { return Ok(Path::new(&to).exists()) } fs::create_dir_all(js::dirname(&to))?; fs::rename(from, to)?; Ok(true)
    }
    pub fn remove(&self, name: &str, scope: &str) -> Result<bool> {
        let r = self.root(scope)?; for d in ["skills", "disabled"] { let _ = fs::remove_dir_all(j(&j(r, d), name)); }
        let mut s = self.sources(scope)?; s.shift_remove(name); if Path::new(&self.sources_file(scope)?).exists() { fs::write(self.sources_file(scope)?, serde_json::to_string_pretty(&s)?)?; } Ok(true)
    }
    /// The plugin folders for --plugin-dir: only scopes with a skill that is on.
    pub fn plugin_dirs(&self) -> Result<Vec<String>> { SCOPES.iter().zip(&self.roots).filter(|(_, r)| fs::read_dir(j(r, "skills")).is_ok_and(|mut d| d.next().is_some())).map(|(s, _)| self.ensure_plugin(s)).collect() }
}

/// The skills Claude Code and Codex load on their own (not ours to manage): the user's, the project's, those of installed plugins
/// (read only). Read afresh every time, so what they add shows up on the next look.
pub fn claude_skills(claude_home: &str, workspace: Option<&str>, codex_home: Option<&str>, agents_home: Option<&str>) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    let mut scan = |dir: String, provider: &str, kind: &str, plugin: Option<String>| {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned(); let t = e.file_type(); if !t.is_ok_and(|t| t.is_dir() || t.is_symlink()) || n.starts_with('.') { continue }
            let full = j(&dir, &n); let Some(file) = fs::read_dir(&full).ok().and_then(|d| d.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).find(|f| f.to_lowercase() == "skill.md")) else { continue };
            let m = read_text(Path::new(&j(&full, &file))).map(|t| frontmatter(&t)).unwrap_or_default();
            let created = fs::metadata(&full).ok().and_then(|m| m.created().or_else(|_| m.modified()).ok()).and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| (d.as_secs() as f64 * 1000.0 + d.subsec_nanos() as f64 / 1e6 + 0.5).floor() as i64);
            let mut o = json!({ "id": format!("{provider}:{kind}:{}:{n}", plugin.clone().unwrap_or_default()), "name": if truthy(&m.get("name").cloned().unwrap_or_default()) { meta(&m, "name") } else { n.clone() }, "folder": n, "provider": provider, "kind": kind, "created": created, "description": meta(&m, "description"), "dir": full, "file": j(&full, &file), "removable": kind != "plugin" });
            if let Some(p) = &plugin { o["plugin"] = p.clone().into(); } out.push(o);
        }
    };
    scan(j(claude_home, "skills"), "claude", "user", None); if let Some(w) = workspace.filter(|w| !w.is_empty()) { scan(j(&j(w, ".claude"), "skills"), "claude", "project", None); }
    let installed = read_json(Path::new(&j(&j(claude_home, "plugins"), "installed_plugins.json"))).unwrap_or_else(|| json!({}));
    for (id, v) in installed["plugins"].as_object().into_iter().flatten() { let all = match v { Value::Array(a) => a.clone(), Value::Null | Value::Bool(false) => vec![], x => vec![x.clone()] }; for e in all { if truthy(&e["installPath"]) { scan(j(&text(&e["installPath"]), "skills"), "claude", "plugin", Some(id.split('@').next().unwrap_or("").into())); } } }
    if let Some(c) = codex_home.filter(|c| !c.is_empty()) { scan(j(c, "skills"), "codex", "user", None); } if let Some(a) = agents_home.filter(|a| !a.is_empty()) { scan(j(a, "skills"), "codex", "user", None); }
    if let Some(w) = workspace.filter(|w| !w.is_empty()) { scan(j(&j(w, ".codex"), "skills"), "codex", "project", None); scan(j(&j(w, ".agents"), "skills"), "codex", "project", None); }
    out.sort_by(|a, b| b["created"].as_i64().cmp(&a["created"].as_i64()).then_with(|| compare(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")))); out
}
