//! One-time, reversible move of existing memory into the vault. Plan first, back up outside the vault, keep the old paths working,
//! roll back from a journal. Every change is one journal step (written and flushed before it is carried out); rollback plays the
//! journal backwards and decides each step from what is on disk now, so a run cut off anywhere rolls back the same way.
use super::{claude_imports as ci, js::{self, lit, text, trim, truthy}, memory_graph::{Entity, Relation}, vault::{LINKS_FILE, find_secret, mask_secrets, render_entity, sha256}, vault_instructions as vi};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde::Serialize as _;
use serde_json::{Map, Value, json};
use std::{collections::HashSet, fs, io::Write as _, path::{Path, PathBuf}, process::{Command, Stdio}, os::windows::process::CommandExt as _, sync::LazyLock};

const FORMAT: &str = "dispatch-vault-journal"; pub const VERSION: i64 = 3;
macro_rules! re { ($r:expr) => {{ static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($r).unwrap()); &*R }} }
fn read_json(f: &Path) -> Option<Value> { js::read_json(f) }
fn obj_of(v: Option<Value>) -> Map<String, Value> { v.and_then(|v| v.as_object().cloned()).unwrap_or_default() }
fn is_link(p: &Path) -> bool { fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) }
fn exists(p: &Path) -> bool { fs::symlink_metadata(p).is_ok() }
fn is_dir(p: &Path) -> bool { fs::metadata(p).is_ok_and(|m| m.is_dir()) }
fn real_or(p: &Path) -> Option<String> { js::real(&p.to_string_lossy()) }
fn empty_or_missing(p: &Path) -> bool { !exists(p) || (is_dir(p) && !is_link(p) && fs::read_dir(p).is_ok_and(|mut d| d.next().is_none())) }
/// Files under dir by "a/b" names, in the order the folder lists them; links are not followed.
fn list_files(dir: &Path) -> Vec<String> {
    fn walk(d: &Path, rel: &str, out: &mut Vec<String>) -> std::io::Result<()> { for e in fs::read_dir(d)? { let e = e?; let n = e.file_name().to_string_lossy().into_owned(); let r = if rel.is_empty() { n.clone() } else { format!("{rel}/{n}") }; let t = e.file_type()?; if t.is_dir() { walk(&e.path(), &r, out)? } else if t.is_file() { out.push(r) } } Ok(()) }
    let mut out = vec![]; let _ = walk(dir, "", &mut out); out
}
fn file_sha(f: &Path) -> Option<String> { if !fs::metadata(f).ok()?.is_file() { return None } fs::read(f).ok().map(|b| sha256(&b)) }
fn sha_value(f: &Path) -> Value { file_sha(f).map_or(Value::Null, Value::from) }
fn at(dir: &Path, rel: &str) -> PathBuf { rel.split('/').fold(dir.to_path_buf(), |p, x| p.join(x)) }
fn hashes(dir: &Path) -> Map<String, Value> { list_files(dir).into_iter().map(|f| { let s = sha_value(&at(dir, &f)); (f, s) }).collect() }
fn same_hashes(a: &Map<String, Value>, b: &Map<String, Value>) -> bool { let mut ka: Vec<&String> = a.keys().collect(); let mut kb: Vec<&String> = b.keys().collect(); ka.sort(); kb.sort(); ka == kb && ka.iter().all(|k| a[*k] == b[*k]) }
fn bad_chars(s: &str) -> String { let s = re!(r#"[<>:"/\\|?*\x00-\x1f]"#).replace_all(s, "-"); re!(r"[. ]+$").replace(&s, "").into_owned() }
fn safe_name(s: &str) -> String { let t = trim(&bad_chars(s)).to_string(); if t.is_empty() { "proje".into() } else { t } }
fn entity_file(name: &str) -> String { let t = js::cut(&bad_chars(name), 120); if t.is_empty() { "entity".into() } else { t } }
fn already_there(dir: &Path, n: &Note) -> bool { fs::read(dir.join(format!("{}.md", entity_file(&n.name)))).is_ok_and(|b| String::from_utf8_lossy(&b) == n.text) }
fn ps(p: &Path) -> String { p.to_string_lossy().into_owned() }
fn resolve(p: &str) -> String { js::full(p) }
fn lower(p: &str) -> String { resolve(p).to_lowercase() }
fn inside(a: &str, b: &str) -> bool { format!("{}\\", lower(a)).starts_with(&format!("{}\\", lower(b))) }
fn slash(p: &str) -> String { p.replace('\\', "/") }
fn base_name(p: &str) -> String { Path::new(p).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default() }
fn parent(p: &str) -> String { js::dirname(p) }
/// The part of f under from (both resolved, compared without case), or None.
fn relative_in(from: &str, f: &str) -> Option<String> { let (a, b) = (resolve(from), resolve(f)); (b.len() > a.len() && inside(&b, &a)).then(|| b[a.len() + 1..].to_string()) }

fn git_tracks(ws: &Path, rel: &str) -> bool {
    match Command::new("git").args(["-C", &ps(ws), "ls-files", "--", rel]).stdin(Stdio::null()).stderr(Stdio::null()).creation_flags(0x0800_0000).output() { Err(_) => exists(&ws.join(".git")), Ok(o) => o.status.success() && !trim(&String::from_utf8_lossy(&o.stdout)).is_empty() }
}
// Claude Code loads a CLAUDE.md @import outside the project only when ~/.claude.json approves it for that project.
const CLAUDE_FIELDS: [&str; 2] = ["hasClaudeMdExternalIncludesApproved", "hasClaudeMdExternalIncludesWarningShown"];
fn claude_keys(ws: &str) -> Vec<String> { let s = slash(&resolve(ws)); if re!(r"^[a-zA-Z]:").is_match(&s) { vec![format!("{}{}", s[..1].to_uppercase(), &s[1..]), format!("{}{}", s[..1].to_lowercase(), &s[1..])] } else { vec![s] } }
pub struct Claude { data: Map<String, Value>, indent: Option<String>, eol: &'static str, end: bool }
fn read_claude(f: &Path) -> std::result::Result<Claude, &'static str> {
    let Ok(b) = fs::read(f) else { return Err("it does not exist") }; let t = String::from_utf8_lossy(&b).into_owned(); let Ok(v) = serde_json::from_str::<Value>(&t) else { return Err("it is not valid JSON") }; let Value::Object(data) = v else { return Err("it is not a JSON object") };
    let indent = re!(r#"^\{\r?\n([ \t]+)""#).captures(&t).map(|m| m[1].to_string()).or_else(|| (trim(&t) == "{}").then(|| "  ".into()));
    Ok(Claude { data, indent, eol: if t.contains("\r\n") { "\r\n" } else { "\n" }, end: re!(r"\r?\n$").is_match(&t) })
}
fn stringify(v: &Value, indent: Option<&str>) -> String {
    match indent { None | Some("") => v.to_string(), Some(i) => { let mut b = vec![]; let f = serde_json::ser::PrettyFormatter::with_indent(i.as_bytes()); let mut ser = serde_json::Serializer::with_formatter(&mut b, f); let _ = v.serialize(&mut ser); String::from_utf8(b).unwrap_or_default() } }
}
/// Written the way it was found (indent, line ends, final newline), through a flushed temporary file and a rename.
fn write_claude(f: &Path, c: &Claude, tmp: &Path) -> Result<()> {
    let mut t = stringify(&Value::Object(c.data.clone()), c.indent.as_deref()); if c.eol == "\r\n" { t = t.replace('\n', "\r\n"); } if c.end { t += c.eol; }
    { let mut h = fs::File::create(tmp)?; h.write_all(t.as_bytes())?; h.sync_all()?; } fs::rename(tmp, f)?; Ok(())
}
/// Per project key that needs a change: whether the entry existed and the two fields as they were.
fn approval_changes(data: &Map<String, Value>, workspaces: &[String]) -> Vec<Value> {
    let empty = Map::new(); let projects = data.get("projects").and_then(Value::as_object).unwrap_or(&empty); let (mut out, mut seen) = (vec![], HashSet::new());
    for ws in workspaces {
        let keys = claude_keys(ws); let found: Vec<&String> = keys.iter().filter(|k| projects.get(*k).is_some_and(Value::is_object)).collect(); if found.is_empty() && projects.contains_key(&keys[0]) { continue }
        for key in if found.is_empty() { vec![&keys[0]] } else { found } {
            if !seen.insert(key.clone()) { continue } let e = projects.get(key); if e.is_some_and(|e| CLAUDE_FIELDS.iter().all(|f| e[*f] == json!(true))) { continue }
            out.push(json!({ "key": key, "existed": e.is_some_and(truthy), "before": CLAUDE_FIELDS.iter().filter_map(|f| e.and_then(|e| e.get(*f)).map(|v| (f.to_string(), v.clone()))).collect::<Map<_, _>>() }));
        }
    } out
}
pub struct Note { pub name: String, pub text: String }
/// Entities of a JSONL memory file, each with the note it becomes (relations included).
pub fn notes_of(file: &str) -> Vec<Note> {
    let Some(data) = js::read_text(Path::new(file)) else { return vec![] }; let rows: Vec<Value> = data.split('\n').filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(truthy).collect();
    let rels: Vec<&Value> = rows.iter().filter(|r| r["type"] == "relation" && truthy(&r["from"]) && truthy(&r["to"])).collect();
    rows.iter().filter(|r| r["type"] == "entity" && r["name"].is_string() && r["observations"].is_array()).map(|e| {
        let name = text(&e["name"]); let mine: Vec<Relation> = rels.iter().filter(|r| lit(Some(&r["from"])) == name).map(|r| Relation { from: name.clone(), to: lit(Some(&r["to"])), kind: if truthy(&r["relationType"]) { lit(Some(&r["relationType"])) } else { String::new() }, more: Map::new() }).collect();
        let more = json!({ "summary": if truthy(&e["summary"]) { e["summary"].clone() } else { "".into() }, "pinned": truthy(&e["pinned"]), "updatedAt": if truthy(&e["updatedAt"]) { e["updatedAt"].clone() } else { "1970-01-01T00:00:00.000Z".into() }, "_meta": { "migrated_from": file } });
        let ent = Entity { name: name.clone(), kind: if truthy(&e["entityType"]) { lit(Some(&e["entityType"])) } else { "note".into() }, facts: e["observations"].as_array().unwrap().iter().map(|x| lit(Some(x))).collect(), more: more.as_object().cloned().unwrap() };
        Note { text: render_entity(&ent, &mine.iter().collect::<Vec<_>>()), name }
    }).collect()
}

// ── plan ──
pub struct Ask { pub vault: String, pub home: String, pub global_dir: Option<String>, pub workspaces: Option<Vec<String>>, pub companion: String, pub bind_existing: bool }
/// Every target is checked here; a blocked workspace stays unmapped unless bind_existing.
pub fn plan(a: &Ask) -> Result<Value> {
    if a.vault.is_empty() { bail!("Give the vault folder (--vault).") } let vault = resolve(&a.vault); let home = a.home.clone(); let global = resolve(&a.global_dir.clone().unwrap_or_else(|| js::join(&home, ".dispatch"))); let comp = a.companion.clone();
    let (mut steps, mut warnings, mut projects, mut used): (Vec<Value>, Vec<String>, Vec<Value>, HashSet<String>) = Default::default();
    let ws_list = match &a.workspaces { Some(l) => l.clone(), None => match read_json(&Path::new(&global).join("workspaces.json")) { Some(Value::Array(l)) => l.iter().map(|x| lit(Some(x))).collect(), Some(Value::Null) | None => vec![], Some(_) => bail!("(workspaces || readJson(...) || []).map is not a function") } };
    let mut seen = HashSet::new(); let list: Vec<String> = ws_list.iter().map(|w| resolve(w)).filter(|w| seen.insert(w.clone())).collect();
    let mut entity_steps = |from: &str, to: &str, label: &str, steps: &mut Vec<Value>, warnings: &mut Vec<String>| {
        let notes: Vec<Note> = notes_of(from).into_iter().filter(|n| !already_there(Path::new(to), n)).collect(); if notes.is_empty() { return }
        let skip: Vec<&Note> = notes.iter().filter(|n| find_secret(&n.text).is_some()).collect();
        for n in &skip { warnings.push(format!("{label}: a memory entry (\"{}\") looks like it holds a password, token or key; it stays only in {from}.", js::cut(&mask_secrets(&n.name), 60))); }
        if notes.len() > skip.len() { let k = notes.len() - skip.len(); steps.push(json!({ "type": "entities", "from": from, "to": to, "count": k, "why": format!("{label}: {k} Dispatch memory entries become notes in {}", slash(to.get(vault.len() + 1..).unwrap_or(""))) })); }
    };
    for ws in &list {
        let w = Path::new(ws); if !exists(w) || inside(ws, &vault) || inside(&vault, ws) || lower(ws) == lower(&home) { if exists(w) { warnings.push(format!("{ws}: skipped (home folder or overlaps the vault).")); } continue }
        let beyin = js::join(ws, "beyin"); let jsonl = js::join(ws, ".dispatch\\memory\\project.jsonl"); let b = Path::new(&beyin);
        let has_beyin = is_dir(b) && !is_link(b); let has_memory = !notes_of(&jsonl).is_empty(); if is_link(b) { warnings.push(format!("{ws}: beyin/ is already a link; left as it is.")); } if !has_beyin && !has_memory { continue }
        let mut name = safe_name(&base_name(ws)); let mut n = 2; while used.contains(&name.to_lowercase()) { name = format!("{} {n}", safe_name(&base_name(ws))); n += 1; } used.insert(name.to_lowercase());
        let target = js::join(&vault, &format!("projeler\\{name}")); let mut p = json!({ "workspace": ws, "name": name, "mode": null }); let mut bind = true;
        if !empty_or_missing(Path::new(&target)) {
            p["mode"] = "blocked".into(); bind = a.bind_existing;
            warnings.push(format!("{name}: {target} already has files, so {}. {}", if has_beyin { "beyin/ is not moved or linked" } else { "nothing is written there" }, if a.bind_existing { "The workspace is bound to that existing folder (--bind-existing)." } else { "The workspace stays unmapped; map it in Settings > Vault or run again with --bind-existing." }));
        } else if has_beyin && git_tracks(w, "beyin") {
            p["mode"] = "repo".into(); steps.push(json!({ "type": "link", "path": target, "target": beyin, "trust": format!("projeler/{name}"), "why": format!("{name}: git tracks beyin/, so the files stay in the repo and projeler/{name} links to it") }));
            if has_memory { warnings.push(format!("{name}: memory notes will be written to {} inside the repo (untracked until you commit them).", js::join(&beyin, "hafiza"))); }
        } else if has_beyin {
            p["mode"] = "move".into(); steps.push(json!({ "type": "move", "from": beyin, "to": target, "why": format!("{name}: beyin/ moves into the vault; a junction keeps the old path") }));
            steps.push(json!({ "type": "junction", "path": beyin, "target": target, "imports": (["CLAUDE.md", "CLAUDE.local.md", "AGENTS.md", "GEMINI.md"].iter().map(|f| js::join(ws, f)).collect::<Vec<_>>()), "why": format!("{name}: old beyin/ path and @beyin/ imports keep working") }));
        } else { p["mode"] = "memory-only".into(); }
        if bind {
            entity_steps(&jsonl, &js::join(&target, "hafiza"), &name, &mut steps, &mut warnings); let set = js::join(ws, ".dispatch\\memory-project.json");
            steps.push(json!({ "type": "setting", "file": set, "patch": { "vaultProject": name }, "why": format!("{name}: workspace mapped to projeler/{name}{}", if p["mode"] == "blocked" { " (the folder already there)" } else { "" }) }));
            if read_json(Path::new(&set)).is_some_and(|v| truthy(&v["instructionBlock"])) { steps.push(json!({ "type": "instructions", "workspace": ws, "project": name, "why": format!("{name}: the vault block in CLAUDE.md and AGENTS.md points at projeler/{name}") })); }
        }
        projects.push(p);
    }
    let linked: Vec<String> = projects.iter().filter(|x| x["mode"] == "move" || x["mode"] == "repo").map(|x| text(&x["workspace"])).collect();
    if !linked.is_empty() {
        let file = js::join(&home, ".claude.json"); let names = linked.iter().map(|w| base_name(w)).collect::<Vec<_>>().join(", ");
        match read_claude(Path::new(&file)) { Err(why) => warnings.push(format!("{file}: {why}, so it is left as it is. In Claude Code, approve the external @imports of CLAUDE.md once in {names}, or the project brain is not loaded.")),
            Ok(c) => if !approval_changes(&c.data, &linked).is_empty() { steps.push(json!({ "type": "claude-approval", "file": file, "workspaces": linked, "why": format!("Claude Code: CLAUDE.md imports from outside the project approved in ~/.claude.json for {names}") })); } }
    }
    let ana = js::join(&vault, &comp); let claude_beyin = js::join(&home, ".claude\\beyin"); let cb = Path::new(&claude_beyin);
    if exists(cb) && !is_link(cb) {
        if !empty_or_missing(Path::new(&ana)) { warnings.push(format!("{ana} already has files; ~/.claude/beyin is not moved. Merge it by hand or choose an empty vault folder.")); }
        else { steps.insert(0, json!({ "type": "junction", "path": claude_beyin, "target": ana, "imports": [js::join(&home, ".claude\\CLAUDE.md")], "why": "~/.claude/CLAUDE.md @imports keep working" })); steps.insert(0, json!({ "type": "move", "from": claude_beyin, "to": ana, "why": "global brain (~/.claude/beyin) becomes the main companion folder" })); }
    } else if is_link(cb) { warnings.push("~/.claude/beyin is already a link; left as it is.".into()); }
    entity_steps(&js::join(&global, "memory\\global.jsonl"), &js::join(&ana, "hafiza"), "global", &mut steps, &mut warnings);
    steps.push(json!({ "type": "skeleton", "vault": vault, "companionDir": comp, "why": "missing vault folders and empty companion files are created" }));
    steps.push(json!({ "type": "setting", "file": js::join(&global, "memory-global.json"), "patch": { "vaultEnabled": true, "vaultPath": vault, "vaultCompanionDir": comp }, "why": "vault mode turned on" }));
    Ok(json!({ "vault": vault, "home": home, "globalDir": global, "companionDir": comp, "created": js::iso(js::now()), "projects": projects, "steps": steps, "warnings": warnings }))
}
pub fn describe(p: &Value) -> String {
    let mut l = vec![format!("Vault: {}", text(&p["vault"])), String::new(), "Projects:".into()];
    for x in p["projects"].as_array().into_iter().flatten() { let m = match x["mode"].as_str() { Some("move") => "beyin/ moves into the vault, junction left behind", Some("repo") => "beyin/ stays in git, the vault links to it", Some("memory-only") => "only Dispatch memory entries", Some("blocked") => "blocked, see warnings", _ => "undefined" }; l.push(format!("- {} ({}): {m}", text(&x["name"]), text(&x["workspace"]))); }
    l.extend([String::new(), "Steps:".into()]); for (i, s) in p["steps"].as_array().into_iter().flatten().enumerate() { l.push(format!("{}. {}", i + 1, text(&s["why"]))); }
    let w = p["warnings"].as_array().cloned().unwrap_or_default(); if !w.is_empty() { l.extend([String::new(), "Warnings:".into()]); for x in w { l.push(format!("- {}", text(&x))); } } l.join("\n")
}
/// Everything apply would touch is checked before the first change.
fn preflight(p: &Value, backup: &str) -> Result<()> {
    let mut problems: Vec<String> = vec![]; let steps = p["steps"].as_array().cloned().unwrap_or_default();
    for s in &steps { let f = |k: &str| PathBuf::from(text(&s[k]));
        if s["type"] == "move" { if !is_dir(&f("from")) || is_link(&f("from")) { problems.push(format!("{} is not a folder any more.", text(&s["from"]))); } if !empty_or_missing(&f("to")) { problems.push(format!("{} is not empty.", text(&s["to"]))); } }
        if s["type"] == "link" { if exists(&f("path")) { problems.push(format!("{} already exists.", text(&s["path"]))); } if !is_dir(&f("target")) { problems.push(format!("{} is not a folder.", text(&s["target"]))); } } }
    let mut roots = vec![text(&p["vault"]), js::join(&text(&p["home"]), ".claude\\beyin")]; roots.extend(p["projects"].as_array().into_iter().flatten().map(|x| text(&x["workspace"]))); for s in &steps { for k in ["from", "to", "target"] { if truthy(&s[k]) { roots.push(text(&s[k])); } } }
    for r in roots { if inside(backup, &r) || inside(&r, backup) { problems.push(format!("The backup folder {backup} overlaps {r}; choose one outside the vault and the projects.")); } }
    if exists(Path::new(backup)) && fs::read_dir(backup).is_ok_and(|mut d| d.next().is_some()) { problems.push(format!("Backup folder {backup} is not empty.")); }
    if !problems.is_empty() { let mut seen = HashSet::new(); problems.retain(|x| seen.insert(x.clone())); bail!("Nothing was changed:\n- {}", problems.join("\n- ")) } Ok(())
}

// ── apply ──
fn link_dir(p: &Path, target: &Path) -> Result<()> { junction::create(target, p).map_err(|e| anyhow!("{e}"))?; Ok(()) }
/// A copy of a file or a folder tree; links inside a folder become junctions to the same place.
fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
    let m = fs::symlink_metadata(src)?; if m.file_type().is_symlink() { let to = fs::read_link(src).or_else(|_| junction::get_target(src))?; if let Some(d) = dest.parent() { fs::create_dir_all(d)?; } return link_dir(dest, &to) }
    if m.is_dir() { fs::create_dir_all(dest)?; for e in fs::read_dir(src)? { let e = e?; copy_tree(&e.path(), &dest.join(e.file_name()))?; } return Ok(()) }
    if let Some(d) = dest.parent() { fs::create_dir_all(d)?; } fs::copy(src, dest)?; Ok(())
}
fn remove_tree(p: &Path) -> Result<()> { if is_link(p) { fs::remove_dir(p).or_else(|_| fs::remove_file(p))?; } else if fs::metadata(p)?.is_dir() { fs::remove_dir_all(p)?; } else { fs::remove_file(p)?; } Ok(()) }
fn write_flushed(f: &Path, t: &str) -> Result<()> { let tmp = PathBuf::from(format!("{}.tmp", f.display())); { let mut h = fs::File::create(&tmp)?; h.write_all(t.as_bytes())?; h.sync_all()?; } fs::rename(&tmp, f)?; Ok(()) }
/// Claude @imports that lead into a moved folder now point at the same file in its new place.
pub fn rewrite_imports(t: &str, file: &str, home: &str, from: &str, to: &str) -> String { ci::rewrite(t, file, home, |f| { let r = relative_in(from, f).or_else(|| (lower(f) == lower(from)).then(String::new))?; let n = js::join(to, &r); exists(Path::new(&n)).then_some(n) }) }

/// The test hook that cuts the run off at a known point: (step, phase) -> Err stops it there.
pub type After<'a> = &'a dyn Fn(&Value, &str) -> Result<()>;
struct Run<'a> { j: Map<String, Value>, file: PathBuf, backup: PathBuf, n: u32, after: Option<After<'a>> }
impl Run<'_> {
    fn id(&self) -> String { text(&self.j["id"]) }
    fn save(&self) -> Result<()> { write_flushed(&self.file, &serde_json::to_string_pretty(&self.j)?) }
    fn steps(&mut self) -> &mut Vec<Value> { self.j.get_mut("steps").and_then(Value::as_array_mut).unwrap() }
    fn hook(&self, i: usize, phase: &str) -> Result<()> { match self.after { Some(f) => f(&self.j["steps"][i], phase), None => Ok(()) } }
    fn copy_out(&mut self, src: &Path, label: &str) -> Result<PathBuf> { self.n += 1; let d = self.backup.join("files").join(format!("{:03}-{}", self.n, re!(r"[^A-Za-z0-9_.-]+").replace_all(label, "_"))); copy_tree(src, &d)?; Ok(d) }
    /// Journal first, then the change.
    fn step(&mut self, mut s: Value, f: impl FnOnce(&mut Self, &Value) -> Result<()>) -> Result<usize> {
        let i = self.steps().len(); s["n"] = (i + 1).into(); self.steps().push(s); self.save()?; self.hook(i, "logged")?; let st = self.j["steps"][i].clone(); f(self, &st)?; self.hook(i, "applied")?; self.steps()[i]["applied"] = true.into(); self.save()?; Ok(i)
    }
    fn write(&mut self, file: &str, t: &str, extra: Option<(&str, Value)>) -> Result<()> {
        let fp = Path::new(file); let mut before = if exists(fp) { json!({ "exists": true, "sha": sha_value(fp) }) } else { json!({ "exists": false }) };
        if exists(fp) { let b = self.copy_out(fp, &format!("{}-{}", base_name(&parent(file)), base_name(file)))?; before["backup"] = ps(&b).into(); if sha_value(&b) != before["sha"] { bail!("The backup of {file} does not match it; stopped.") } }
        let mut st = json!({ "type": "file", "path": file, "before": before, "after": { "sha": sha256(t.as_bytes()) } }); if let Some((k, v)) = extra { st[k] = v; }
        let id = self.id(); self.step(st, |_, _| { let tmp = format!("{file}.{id}.tmp"); fs::write(&tmp, t)?; fs::rename(&tmp, file)?; Ok(()) })?; Ok(())
    }
    fn mkdir(&mut self, dir: &str) -> Result<()> { if !exists(Path::new(dir)) { self.step(json!({ "type": "mkdir", "path": dir }), |_, _| Ok(fs::create_dir(dir)?))?; } Ok(()) }
    fn mkdirs(&mut self, dir: &str) -> Result<()> { let mut missing = vec![]; let mut d = resolve(dir); while !exists(Path::new(&d)) { missing.insert(0, d.clone()); let p = parent(&d); if p == d { break } d = p; } for m in missing { self.mkdir(&m)?; } Ok(()) }
}
pub struct Applied { pub journal: String, pub steps: usize, pub warnings: Vec<Value> }
pub fn apply(p: &Value, backup_dir: Option<&str>, no_links: bool, force_copy: bool, after: Option<After>) -> Result<Applied> {
    let vault = text(&p["vault"]); let home = text(&p["home"]); let comp = text(&p["companionDir"]);
    let backup = resolve(&backup_dir.map(String::from).unwrap_or_else(|| format!("{vault}-yedek-{}", js::iso(js::now())[..19].replace([':', 'T'], "-"))));
    preflight(p, &backup)?; fs::create_dir_all(Path::new(&backup).join("files"))?; let file = Path::new(&backup).join("journal.json");
    let j = json!({ "format": FORMAT, "version": VERSION, "id": js::hex(4), "vault": vault, "home": home, "backupDir": backup, "created": js::iso(js::now()), "steps": [] }).as_object().cloned().unwrap();
    let mut r = Run { j, file: file.clone(), backup: backup.clone().into(), n: 0, after }; let steps = p["steps"].as_array().cloned().unwrap_or_default();
    let mut moves: Vec<(Map<String, Value>, String)> = vec![];
    for s in &steps { if s["type"] == "move" { let from = text(&s["from"]); let files = hashes(Path::new(&from)); let b = r.copy_out(Path::new(&from), &format!("{}-{}", base_name(&parent(&from)), base_name(&from)))?; if !same_hashes(&files, &hashes(&b)) { bail!("The backup of {from} does not match the original; nothing was changed.") } moves.push((files, ps(&b))); } }
    r.save()?; let mut moves = moves.into_iter();
    let res: Result<()> = (|| {
        for s in &steps { let t = |k: &str| text(&s[k]);
            match s["type"].as_str().unwrap_or("") {
                "move" => {
                    let (from, to) = (t("from"), t("to")); r.mkdirs(&parent(&to))?; let (files, b) = moves.next().unwrap(); let id = r.id();
                    let st = json!({ "type": "move", "from": from, "to": to, "toExisted": exists(Path::new(&to)), "part": format!("{to}.tasiniyor-{id}"), "files": files, "backup": b });
                    r.step(st, |r, st| {
                        let (f, tt, part) = (Path::new(&from), Path::new(&to), PathBuf::from(text(&st["part"]))); if exists(tt) { fs::remove_dir(tt)?; }
                        let mut same = !force_copy; if same && let Err(e) = fs::rename(f, tt) { if e.raw_os_error() != Some(17) { return Err(e.into()) } same = false; }
                        if !same { copy_tree(f, &part)?; if !same_hashes(st["files"].as_object().unwrap(), &hashes(&part)) { bail!("The copy of {from} does not match; the original is untouched.") } if let Some(h) = r.after { h(st, "copied")?; } fs::rename(&part, tt)?; if let Some(h) = r.after { h(st, "promoted")?; } fs::remove_dir_all(f)?; } Ok(())
                    })?;
                }
                "link" => { let (path, target) = (t("path"), t("target")); r.mkdirs(&parent(&path))?; r.step(json!({ "type": "link", "path": path, "target": target }), |_, _| link_dir(Path::new(&path), Path::new(&target)))?;
                    let lf = js::join(&vault, LINKS_FILE); let mut cur = obj_of(read_json(Path::new(&lf))); let mut links = cur.get("links").and_then(Value::as_object).cloned().unwrap_or_default(); links.insert(t("trust"), target.into()); cur.insert("links".into(), links.into()); r.write(&lf, &serde_json::to_string_pretty(&cur)?, None)?; }
                "junction" => {
                    let (path, target) = (t("path"), t("target")); let mut linked = !no_links;
                    if linked && r.step(json!({ "type": "link", "path": path, "target": target }), |_, _| link_dir(Path::new(&path), Path::new(&target))).is_err() { linked = false; }
                    if !linked { r.mkdir(&path)?; r.write(&js::join(&path, "TASINDI.md"), &format!("# Taşındı\n\nBu klasörün dosyaları kasada: {target}\n"), None)?;
                        for f in s["imports"].as_array().into_iter().flatten().map(|x| text(x)) { let Some(cur) = js::read_text(Path::new(&f)) else { continue }; let next = rewrite_imports(&cur, &f, &home, &path, &target); if next != cur { r.write(&f, &next, None)?; } } }
                }
                "entities" => {
                    let to = t("to"); r.mkdirs(&to)?; let mut taken: HashSet<String> = js::names(Path::new(&to), "").unwrap_or_default().into_iter().map(|f| f.to_lowercase()).collect();
                    for note in notes_of(&t("from")) { if find_secret(&note.text).is_some() || already_there(Path::new(&to), &note) { continue } let base = entity_file(&note.name); let (mut f, mut k) = (format!("{base}.md"), 2); while taken.contains(&f.to_lowercase()) { f = format!("{base}-{k}.md"); k += 1; } taken.insert(f.to_lowercase()); r.write(&js::join(&to, &f), &note.text, None)?; }
                }
                "skeleton" => {
                    let v = t("vault"); let c = t("companionDir"); for d in [c.as_str(), "projeler", "knowledge/dersler", "knowledge/kaliplar", "knowledge/kavramlar", "daily", "gorevler", "kisiler", "gozlemler", "Arsiv"] { r.mkdirs(&ps(&at(Path::new(&v), d)))?; }
                    for f in ["Core.md", "Kurallar.md", "Kurallar-Detay.md", "Threads.md", "Last-Session.md", "Journal.md"] { let file = js::join(&js::join(&v, &c), f); if !exists(Path::new(&file)) { r.write(&file, &format!("# {}\n", f.trim_end_matches(".md")), None)?; } }
                    let idx = js::join(&v, "knowledge\\index.md"); if !exists(Path::new(&idx)) { r.write(&idx, "# Bilgi dizini\n\nHer kavram ve ders için bir satır.\n", None)?; }
                }
                "instructions" => { let block = vi::block(&vault, &t("project"), &comp); for f in vi::FILES { let file = js::join(&t("workspace"), f); let cur = js::read_text(Path::new(&file)); let next = vi::with_block(cur.as_deref(), &block); if Some(&next) != cur.as_ref() { r.write(&file, &next, None)?; } } }
                "claude-approval" => {
                    let file = t("file"); let ws: Vec<String> = s["workspaces"].as_array().into_iter().flatten().map(|x| text(x)).collect();
                    let cur = match read_claude(Path::new(&file)) { Ok(c) => c, Err(why) => { let w = r.j.entry("warnings").or_insert(json!([])); if let Some(l) = w.as_array_mut() { l.push(format!("{file}: {why}; left as it is, approve the external CLAUDE.md imports in Claude Code.").into()); } continue } };
                    let changes = approval_changes(&cur.data, &ws); if changes.is_empty() { continue } let id = r.id();
                    r.step(json!({ "type": "claude-approval", "path": file, "projectsExisted": cur.data.get("projects").is_some_and(Value::is_object), "changes": changes }), |_, st| {
                        let mut now = read_claude(Path::new(&file)).map_err(|why| anyhow!("{file}: {why}; it was not changed."))?; if !now.data.get("projects").is_some_and(Value::is_object) { now.data.insert("projects".into(), json!({})); }
                        let pr = now.data.get_mut("projects").and_then(Value::as_object_mut).unwrap(); for c in st["changes"].as_array().into_iter().flatten() { let k = text(&c["key"]); if !pr.get(&k).is_some_and(Value::is_object) { pr.insert(k.clone(), json!({})); } let e = pr.get_mut(&k).and_then(Value::as_object_mut).unwrap(); for f in CLAUDE_FIELDS { e.insert(f.into(), true.into()); } }
                        write_claude(Path::new(&file), &now, Path::new(&format!("{file}.{id}.tmp")))
                    })?;
                }
                "setting" => {
                    let file = t("file"); r.mkdirs(&parent(&file))?; let mut o = obj_of(read_json(Path::new(&file))); for (k, v) in s["patch"].as_object().into_iter().flatten() { o.insert(k.clone(), v.clone()); } let marker = truthy(&s["patch"]["vaultEnabled"]);
                    if marker { o.insert("vaultLastManifest".into(), ps(&file_path(&r)).into()); } r.write(&file, &serde_json::to_string_pretty(&o)?, marker.then(|| ("marker", json!(true))))?;
                }
                _ => {}
            }
        } Ok(())
    })();
    if let Err(e) = res { r.j.insert("failed".into(), e.to_string().into()); r.save()?; bail!("{e} (journal: {}; roll back with it)", file.display()) }
    r.j.insert("done".into(), true.into()); r.save()?; let n = r.j["steps"].as_array().map_or(0, Vec::len); Ok(Applied { journal: ps(&file), steps: n, warnings: r.j.get("warnings").and_then(Value::as_array).cloned().unwrap_or_default() })
}
fn file_path(r: &Run) -> PathBuf { r.file.clone() }

// ── rollback ──
struct Undo { j: Map<String, Value>, file: PathBuf, report: Map<String, Value>, keep: Option<PathBuf> }
impl Undo {
    fn list(&mut self, k: &str) -> &mut Vec<Value> { self.report.get_mut(k).and_then(Value::as_array_mut).unwrap() }
    fn problem(&mut self, p: String) { self.list("problems").push(p.into()); }
    fn save(&self) -> Result<()> { let tmp = PathBuf::from(format!("{}.tmp", self.file.display())); fs::write(&tmp, serde_json::to_string_pretty(&self.j)?)?; fs::rename(&tmp, &self.file)?; Ok(()) }
    fn step(&mut self, i: usize) -> &mut Map<String, Value> { self.j.get_mut("steps").and_then(Value::as_array_mut).unwrap()[i].as_object_mut().unwrap() }
    /// A copy into the vault archive that never replaces anything; the same content is archived once per step.
    fn archive(&mut self, i: usize, file: &Path, why: &str) -> Result<()> {
        let sha = sha_value(file); let a = self.step(i).entry("archived").or_insert(json!([])).as_array_mut().unwrap(); if a.contains(&sha) { return Ok(()) } a.push(sha);
        if self.keep.is_none() { let base = format!("{}\\Arsiv\\geri-alma-{}-{}", resolve(&text(&self.j["vault"])), &js::iso(js::now())[..10], text(&self.j["id"])); let mut k = base.clone(); let mut n = 2; while exists(Path::new(&k)) { k = format!("{base}-{n}"); n += 1; } fs::create_dir_all(&k)?; self.keep = Some(k.into()); }
        let keep = self.keep.clone().unwrap(); let mut i = self.report["archived"].as_array().map_or(0, Vec::len) + 1; let dest = loop { let d = keep.join(format!("{i}-{}", base_name(&ps(file)))); if !exists(&d) { break d } i += 1; };
        fs::copy(file, &dest)?; self.list("archived").push(json!({ "file": ps(file), "copy": ps(&dest), "why": why })); Ok(())
    }
    /// One file back from its backup; true only when the result is checked to be the recorded content.
    fn from_backup(&mut self, src: &Path, dest: &Path, sha: &Value) -> Result<bool> {
        if sha_value(src) != *sha { self.problem(format!("{}: its backup {} is missing or does not match; not restored. Repair the backup and undo again.", dest.display(), src.display())); return Ok(false) }
        if let Some(d) = dest.parent() { fs::create_dir_all(d)?; } fs::copy(src, dest)?; if sha_value(dest) != *sha { self.problem(format!("{}: restored but does not match its backup; undo again.", dest.display())); return Ok(false) } Ok(true)
    }
    fn restored(&mut self, p: &str) { self.list("restored").push(p.into()); }
    /// 'done', 'open' (try again later) or 'blocked' (stop here).
    fn undo(&mut self, i: usize) -> Result<&'static str> {
        let s = Value::Object(self.step(i).clone()); let t = |k: &str| text(&s[k]); let id = text(&self.j["id"]); let path = t("path"); let p = Path::new(&path);
        Ok(match s["type"].as_str().unwrap_or("") {
            "file" => {
                let tmp = PathBuf::from(format!("{path}.{id}.tmp")); if exists(&tmp) { remove_tree(&tmp)?; } let now = sha_value(p); let was = if s["before"]["exists"] == json!(true) { s["before"]["sha"].clone() } else { Value::Null };
                if now == was { return Ok("done") } if now != s["after"]["sha"] && !now.is_null() { self.archive(i, p, "changed after the migration wrote it")?; }
                if s["before"]["exists"] != json!(true) { remove_tree(p)?; self.restored(&path); return Ok("done") }
                if !self.from_backup(Path::new(&text(&s["before"]["backup"])), p, &s["before"]["sha"])? { return Ok("open") } self.restored(&path); "done"
            }
            "claude-approval" => {
                let tmp = PathBuf::from(format!("{path}.{id}.tmp")); if exists(&tmp) { remove_tree(&tmp)?; }
                let mut cur = match read_claude(p) { Ok(c) => c, Err(why) => { self.problem(format!("{path}: {why}, so the Claude Code approvals were not put back. Repair it and undo again.")); return Ok("open") } };
                let mut changed = false; let has_projects = cur.data.get("projects").is_some_and(Value::is_object);
                if has_projects { let pr = cur.data.get_mut("projects").and_then(Value::as_object_mut).unwrap();
                    for c in s["changes"].as_array().into_iter().flatten() { let k = text(&c["key"]); let Some(e) = pr.get_mut(&k).and_then(Value::as_object_mut) else { continue };
                        if c["existed"] != json!(true) && e.keys().all(|f| CLAUDE_FIELDS.contains(&f.as_str())) { pr.shift_remove(&k); changed = true; continue }
                        for f in CLAUDE_FIELDS { match c["before"].get(f) { Some(b) => if e.get(f) != Some(b) { e.insert(f.into(), b.clone()); changed = true; }, None => if e.shift_remove(f).is_some() { changed = true; } } } }
                    if s["projectsExisted"] != json!(true) && pr.is_empty() { cur.data.shift_remove("projects"); changed = true; } }
                if changed { write_claude(p, &cur, &tmp)?; self.restored(&path); } "done"
            }
            "mkdir" => { if is_dir(p) && !is_link(p) && fs::read_dir(p).is_ok_and(|mut d| d.next().is_none()) { let _ = fs::remove_dir(p); } "done" }
            "link" => {
                if !is_link(p) { return Ok("done") } let r = real_or(p); let target = t("target"); if let Some(r) = &r && lower(r) != lower(&real_or(Path::new(&target)).unwrap_or(target.clone())) { self.problem(format!("{path} is a link to {r} now, not the one the migration made; left as it is.")); return Ok("open") }
                fs::remove_dir(p).or_else(|_| fs::remove_file(p))?; self.restored(&path); "done"
            }
            "move" => {
                let (from, to) = (t("from"), t("to")); let (f, tt, part) = (Path::new(&from), Path::new(&to), PathBuf::from(t("part"))); if exists(&part) { remove_tree(&part)?; }
                if is_link(f) { self.problem(format!("{from} is still a link; remove it and undo again.")); return Ok("blocked") }
                let at_from = exists(f); let at_to = exists(tt) && !is_link(tt); let files = s["files"].as_object().cloned().unwrap_or_default();
                if at_to && at_from { for x in list_files(f) { let here = sha_value(&at(f, &x)); if files.get(&x) != Some(&here) && here != sha_value(&at(tt, &x)) { self.archive(i, &at(f, &x), "changed on the source side of a cut-off move")?; } } fs::remove_dir_all(f)?; }
                if at_to { if let Some(d) = f.parent() { fs::create_dir_all(d)?; } if let Err(e) = fs::rename(tt, f) { if e.raw_os_error() != Some(17) { return Err(e.into()) } copy_tree(tt, f)?; fs::remove_dir_all(tt)?; } } else if !at_from { fs::create_dir_all(f)?; }
                let mut whole = true; let b = PathBuf::from(t("backup"));
                for (x, sha) in &files { let dest = at(f, x); if !exists(&dest) { if self.from_backup(&at(&b, x), &dest, sha)? { self.list("fromBackup").push(ps(&dest).into()); } else { whole = false; } } }
                if s["toExisted"] == json!(true) && !exists(tt) { fs::create_dir(tt)?; } self.restored(&from); if whole { "done" } else { "open" }
            }
            _ => "done",
        })
    }
}
pub fn rollback(journal: &str) -> Result<Value> {
    let file = PathBuf::from(journal); let j = read_json(&file);
    let old = match &j { Some(v) if v.get("format").is_none_or(|f| !truthy(f)) && v["ops"].is_array() => format!(" It is the manifest (version {}) of an earlier development build of the vault migration, which this Dispatch does not undo; undo it with the build that made it. Nothing was changed.", lit(Some(&v["version"]))), _ => String::new() };
    let Some(Value::Object(j)) = j.filter(|v| v["format"] == FORMAT && v["steps"].is_array()) else { bail!("Not a vault migration journal: {journal}.{old}") };
    if j["version"] != json!(VERSION) { let v = &j["version"]; bail!("Unknown vault migration journal version \"{}\" in {journal}: this Dispatch undoes version {VERSION} only{}. Nothing was changed.", lit(Some(v)), if v.as_f64().is_some_and(|x| x < VERSION as f64) { "; this journal belongs to an earlier development build of the vault migration, undo it with the build that made it" } else { "" }) }
    let already = j["steps"].as_array().unwrap().iter().all(|s| truthy(&s["undone"]));
    let mut u = Undo { j, file: file.clone(), report: json!({ "restored": [], "fromBackup": [], "archived": [], "problems": [], "already": already }).as_object().cloned().unwrap(), keep: None };
    let n = u.j["steps"].as_array().unwrap().len(); let marker = |u: &Undo, i: usize| truthy(&u.j["steps"][i]["marker"]);
    let order: Vec<usize> = (0..n).rev().filter(|&i| !marker(&u, i)).chain((0..n).rev().filter(|&i| marker(&u, i))).collect();
    for i in order {
        if truthy(&u.j["steps"][i]["undone"]) { continue } if marker(&u, i) && (0..n).any(|x| !marker(&u, x) && !truthy(&u.j["steps"][x]["undone"])) { continue }
        let before = u.report["problems"].as_array().unwrap().len(); let r = u.undo(i)?; let probs: Vec<Value> = u.report["problems"].as_array().unwrap()[before..].to_vec();
        if r == "done" && probs.is_empty() { let st = u.step(i); st.insert("undone".into(), true.into()); st.shift_remove("open"); } else { u.step(i).insert("open".into(), probs.into()); }
        u.save()?; if r == "blocked" { break }
    }
    let left: Vec<Value> = u.j["steps"].as_array().unwrap().iter().filter(|s| !truthy(&s["undone"])).cloned().collect();
    if !left.is_empty() {
        for s in &left { if truthy(&s["marker"]) { continue } let open = s["open"].as_array().cloned().unwrap_or_default(); let probs = u.report["problems"].as_array().unwrap().clone(); if open.iter().any(|p| probs.contains(p)) { continue }
            if open.is_empty() { u.problem(format!("step {} ({} {}) is not undone yet", lit(Some(&s["n"])), text(&s["type"]), if truthy(&s["path"]) { text(&s["path"]) } else { lit(Some(&s["from"])) })); } else { u.list("problems").extend(open); } }
        u.problem(format!("{} of {n} steps are not undone; the settings still point at {journal}, so Undo can run again.", left.len()));
    } else if !truthy(&u.j.get("rolledBack").cloned().unwrap_or_default()) { u.j.insert("rolledBack".into(), js::iso(js::now()).into()); u.save()?; }
    let already = truthy(&u.report["already"]) && left.is_empty(); u.report.insert("already".into(), already.into()); let ok = u.report["problems"].as_array().unwrap().is_empty(); u.report.insert("ok".into(), ok.into()); Ok(u.report.into())
}
