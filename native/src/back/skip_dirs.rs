//! One rule for everything that walks a project (watching, the code index, quick open): which folders are left out.
//! The Files panel still shows every folder.
use super::js;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet, VecDeque}, fs, path::{Path, PathBuf}, time::{Duration, Instant}};
/// Made by tools, whatever the language.
const ALWAYS: [&str; 41] = [".git", "node_modules", "bower_components", "jspm_packages", "__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache", ".tox", ".nox", ".venv", ".gradle", ".dart_tool", ".pub-cache", "pods", "deriveddata", ".build", ".next", ".nuxt", ".svelte-kit", ".turbo", ".parcel-cache", ".vercel", ".angular", ".expo", ".terraform", ".serverless", ".cache", "coverage", ".nyc_output", ".dispatch", ".myarmy", "win-unpacked", "win-unpacked.tmp", ".vs", ".idea", "zig-cache", ".zig-cache", "_build", ".stack-work", "dist-newstyle"];
const ALWAYS_TOO: [&str; 3] = ["elm-stuff", ".cargo", "cmakefiles"];
/// Names a real source folder may have too: left out only when .gitignore or a build file beside them proves it.
const MAYBE: [&str; 11] = ["build", "dist", "out", "release", "target", "bin", "obj", "vendor", "lib", "output", "tmp"];
const FRESH: Duration = Duration::from_secs(15);
fn always(n: &str) -> bool { ALWAYS.contains(&n) || ALWAYS_TOO.contains(&n) }
fn never_kept(n: &str) -> bool { n == ".git" || n == ".dispatch" }
fn tidy(s: &str) -> String { s.replace('\\', "/").trim_matches('/').into() }
fn entries(v: &Value) -> Vec<String> { let (mut out, mut seen) = (vec![], HashSet::new()); for s in v.as_array().into_iter().flatten().filter_map(Value::as_str) { let c = js::cut(&tidy(js::trim(s)), 200); if c.is_empty() || !seen.insert(c.to_lowercase()) { continue } out.push(c); if out.len() >= 200 { break } } out }
pub fn normalize(v: &Value) -> Value { json!({ "skip": entries(&v["skip"]), "keep": entries(&v["keep"]) }) }
fn marker(folder: &str, beside: &[String]) -> Option<String> {
    let exact: &[&str] = match folder { "target" => &["Cargo.toml", "pom.xml"], "build" => &["build.gradle", "build.gradle.kts", "CMakeLists.txt", "package.json", "setup.py", "pubspec.yaml"], "dist" | "out" | "release" => &["package.json"], "vendor" => &["go.mod", "composer.json"], "bin" | "obj" => return beside.iter().find(|n| [".csproj", ".fsproj", ".vbproj"].iter().any(|e| n.ends_with(e))).cloned(), _ => &[] };
    exact.iter().find(|w| beside.contains(&w.to_lowercase())).map(|w| w.to_string())
}
pub fn is_marker_file(n: &str) -> bool { let l = n.to_lowercase(); ["package.json", "cargo.toml", "pom.xml", "build.gradle", "build.gradle.kts", "cmakelists.txt", "setup.py", "pubspec.yaml", "go.mod", "composer.json", "mix.exs", "pyvenv.cfg"].contains(&l.as_str()) || [".csproj", ".fsproj", ".vbproj"].iter().any(|e| l.ends_with(e)) }
pub struct Skipper { root: PathBuf, skip: HashSet<String>, keep: HashSet<String>, rules: HashMap<PathBuf, Option<Gitignore>>, lists: HashMap<PathBuf, (Instant, Vec<String>)>, known: HashMap<String, (Instant, Option<String>)> }
impl Skipper {
    /// opts: { skip, keep }, folder names or paths in the project.
    pub fn new(root: &Path, opts: &Value) -> Self { let set = |k: &str| entries(&opts[k]).into_iter().map(|e| e.to_lowercase()).collect(); Self { root: root.into(), skip: set("skip"), keep: set("keep"), rules: HashMap::new(), lists: HashMap::new(), known: HashMap::new() } }
    fn beside(&mut self, dir: &Path) -> Vec<String> {
        if let Some((t, n)) = self.lists.get(dir) && t.elapsed() < FRESH { return n.clone() } let n: Vec<String> = js::names(dir, "").unwrap_or_default().into_iter().map(|n| n.to_lowercase()).collect(); self.lists.insert(dir.into(), (Instant::now(), n.clone())); n
    }
    /// Whether a .gitignore on the way from the top ignores this path; a / at the end marks a folder.
    pub fn gitignored(&mut self, rel: &str) -> bool {
        let folder = rel.ends_with('/'); let parts: Vec<&str> = rel.trim_end_matches('/').split('/').collect(); let mut dir = self.root.clone();
        for i in 0..parts.len() {
            let rules = self.rules.entry(dir.clone()).or_insert_with(|| { let t = js::read_text(&dir.join(".gitignore"))?; let mut b = GitignoreBuilder::new(""); let _ = b.case_insensitive(true); for l in t.lines() { let _ = b.add_line(None, l); } b.build().ok() });
            // Nothing inside an ignored folder comes back, so the way down is asked step by step.
            if let Some(r) = rules { for end in i..parts.len() { if r.matched(parts[i..=end].join("/"), end + 1 < parts.len() || folder).is_ignore() { return true } } } dir.push(parts[i]);
        } false
    }
    fn listed(set: &HashSet<String>, name: &str, rel: &str) -> bool { set.contains(rel) || (!name.contains('/') && set.contains(name)) }
    pub fn is_kept(&self, rel: &str) -> bool { let c = tidy(rel).to_lowercase(); let n = c.rsplit('/').next().unwrap_or(""); !c.is_empty() && !never_kept(n) && Self::listed(&self.keep, n, &c) }
    fn steps(rel: &str) -> Vec<String> { let mut at = String::new(); rel.split(['/', '\\']).filter(|s| !s.is_empty()).map(|s| { if !at.is_empty() { at.push('/'); } at.push_str(s); at.clone() }).collect() }
    pub fn path_kept(&self, rel: &str) -> bool { Self::steps(rel).iter().any(|s| self.is_kept(s)) }
    /// Why a folder is left out (always, gitignore, marker:<file>, user), or None.
    pub fn reason(&mut self, rel: &str) -> Option<String> {
        let c = tidy(rel); if c.is_empty() { return None } let low = c.to_lowercase(); if let Some((t, r)) = self.known.get(&low) && t.elapsed() < FRESH { return r.clone() }
        let name = low.rsplit('/').next().unwrap_or("").to_string(); let abs = self.root.join(c.replace('/', "\\")); let up = abs.parent().map(Path::to_path_buf).unwrap_or_default();
        let why = if never_kept(&name) { Some("always".into()) } else if Self::listed(&self.keep, &name, &low) { None } else if Self::listed(&self.skip, &name, &low) { Some("user".into()) }
            else if name == "venv" { abs.join("pyvenv.cfg").exists().then(|| "marker:pyvenv.cfg".into()) } else if name == "deps" { self.beside(&up).iter().any(|n| n == "mix.exs").then(|| "marker:mix.exs".into()) }
            else if always(&name) { Some("always".into()) } else if MAYBE.contains(&name.as_str()) { if self.gitignored(&format!("{c}/")) { Some("gitignore".into()) } else { marker(&name, &self.beside(&up)).map(|m| format!("marker:{m}")) } } else { None };
        self.known.insert(low, (Instant::now(), why.clone())); why
    }
    /// Whether any folder on a path is left out.
    pub fn skip_path(&mut self, rel: &str) -> bool { Self::steps(rel).into_iter().any(|s| { let l = s.to_lowercase(); let n = l.rsplit('/').next().unwrap_or(""); (always(n) || MAYBE.contains(&n) || n == "venv" || n == "deps" || Self::listed(&self.skip, n, &l)) && self.reason(&s).is_some() }) }
    pub fn clear(&mut self) { self.rules.clear(); self.lists.clear(); self.known.clear(); }
}
/// The folders left out in the top three levels: [{ path, reason }].
pub fn explain(root: &Path, opts: &Value) -> Vec<Value> {
    if root.as_os_str().is_empty() { return vec![] } let mut s = Skipper::new(root, opts); let mut out = vec![]; let mut queue = VecDeque::from([(String::new(), 0)]);
    while let Some((rel, depth)) = queue.pop_front() { if out.len() >= 300 { break } let Ok(d) = fs::read_dir(root.join(&rel)) else { continue }; let mut dirs: Vec<String> = d.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.file_name().to_string_lossy().into_owned()).collect(); dirs.sort_by(|a, b| js::compare(a, b));
        for n in dirs { let c = if rel.is_empty() { n } else { format!("{rel}/{n}") }; if let Some(r) = s.reason(&c) { out.push(json!({ "path": c, "reason": r })); if out.len() >= 300 { break } } else if depth + 1 < 3 { queue.push_back((c, depth + 1)); } } } out
}
