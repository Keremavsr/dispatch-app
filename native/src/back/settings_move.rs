//! Move to another computer: all of the user's Dispatch settings in one .dispatch file (a ZIP, like packs). dispatch.json
//! (manifest), global/..., local-storage.json, projects/<folder>/..., repos.json and secrets.enc: every password, token and key,
//! AES-256-GCM with a key from scrypt(password). Sealed secrets are opened on export and sealed again on import.
use super::{js, pack::merge_memory, repos, seal::Seal, zip};
use aes_gcm::{Aes256Gcm, KeyInit as _, Nonce, aead::Aead as _};
use anyhow::{Result, anyhow, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}};

pub const FORMAT: &str = "dispatch-settings"; pub const VERSION: i64 = 1; pub const EXT: &str = "dispatch";
pub const PLATFORM: &str = "win32";
const SKIP: [&str; 4] = [".git", "node_modules", "__pycache__", ".venv"];
const N: usize = 1 << 15; const R: usize = 8; const P: usize = 1;
pub const OS_UI_KEYS: [&str; 6] = ["terminalShell", "terminalPath", "terminalArgs", "terminalCwd", "voiceMic", "voiceShortcut"];
pub const LOCAL_KEYS: [&str; 5] = ["dispatch.lang", "dispatch-theme", "dispatch-theme-courier", "dispatch.sidePanes", "skills-view"];
const GLOBAL_FILES: [&str; 3] = ["ui.json", "memory-global.json", "skills-settings.json"];
const GLOBAL_DIRS: [&str; 4] = ["agents", "teams", "workflows", "skills"];
const SEALED: [(&str, &[&str]); 4] = [("servers.json", &["secret", "passSecret"]), ("vpns.json", &["secret"]), ("connectors.json", &["secret"]), ("local-ai.json", &["key"])];
const PROJECT_FILES: [&str; 6] = ["memory/project.jsonl", "memory-project.json", "boss-providers.json", "boss-visible-templates.json", "schedules.json", "intellisense.json"];
const PROJECT_DIRS: [&str; 4] = ["agents", "teams", "workflows", "skills"];
pub const TOOL_NAMES: [(&str, &str); 8] = [("comfyui", "ComfyUI"), ("blender", "Blender"), ("voicestudio", "VoiceStudio"), ("whisper", "Whisper"), ("whisper-fp", "WhisperTurbo-FP"), ("qwen-asr", "Qwen3-ASR"), ("rustxng", "RustXNG"), ("ddgs", "DDGS")];
const PENDING_META: &str = ".dispatch-import.json";
fn s(v: &Value) -> String { js::text(v) }
fn read_json(f: &Path) -> Option<Value> { js::read_json(f) }
fn is_dir(f: &Path) -> bool { f.is_dir() }
fn files(dir: &Path, rel: &str, out: &mut Vec<String>) {
    let Ok(r) = fs::read_dir(dir) else { return }; let mut l: Vec<_> = r.flatten().collect(); l.sort_by_key(|e| e.file_name());
    for e in l { let n = e.file_name().to_string_lossy().into_owned(); if SKIP.contains(&n.as_str()) { continue } let r = if rel.is_empty() { n.clone() } else { format!("{rel}/{n}") }; let Ok(t) = e.file_type() else { continue }; if t.is_dir() { files(&dir.join(&n), &r, out) } else if t.is_file() { out.push(r) } }
}
fn list(dir: &Path) -> Vec<String> { let mut o = vec![]; files(dir, "", &mut o); o }
fn join(base: &Path, rel: &str) -> PathBuf { rel.split('/').fold(base.to_path_buf(), |p, x| p.join(x)) }

// ── scrypt (N=2^15, r=8, p=1), the same key Node's crypto.scryptSync makes ──
fn hmac(key: &[u8], data: &[&[u8]]) -> [u8; 32] {
    let mut k = [0u8; 64]; if key.len() > 64 { k[..32].copy_from_slice(&Sha256::digest(key)); } else { k[..key.len()].copy_from_slice(key); }
    let mut i = Sha256::new(); i.update(k.map(|b| b ^ 0x36)); for d in data { i.update(d); } let inner = i.finalize();
    let mut o = Sha256::new(); o.update(k.map(|b| b ^ 0x5c)); o.update(inner); o.finalize().into()
}
fn pbkdf2(pw: &[u8], salt: &[u8], len: usize) -> Vec<u8> { let mut out = vec![]; let mut i = 1u32; while out.len() < len { out.extend_from_slice(&hmac(pw, &[salt, &i.to_be_bytes()])); i += 1; } out.truncate(len); out }
fn salsa8(b: &mut [u32; 16]) {
    let mut x = *b;
    for _ in 0..4 {
        macro_rules! q { ($a:expr, $b:expr, $c:expr, $d:expr) => { x[$b] ^= x[$a].wrapping_add(x[$d]).rotate_left(7); x[$c] ^= x[$b].wrapping_add(x[$a]).rotate_left(9); x[$d] ^= x[$c].wrapping_add(x[$b]).rotate_left(13); x[$a] ^= x[$d].wrapping_add(x[$c]).rotate_left(18); } }
        q!(0, 4, 8, 12); q!(5, 9, 13, 1); q!(10, 14, 2, 6); q!(15, 3, 7, 11);
        q!(0, 1, 2, 3); q!(5, 6, 7, 4); q!(10, 11, 8, 9); q!(15, 12, 13, 14);
    }
    for i in 0..16 { b[i] = b[i].wrapping_add(x[i]); }
}
fn block_mix(b: &[u32], out: &mut [u32]) {
    let mut x = [0u32; 16]; x.copy_from_slice(&b[(2 * R - 1) * 16..]);
    for i in 0..2 * R { for j in 0..16 { x[j] ^= b[i * 16 + j]; } salsa8(&mut x); let at = if i % 2 == 0 { i / 2 } else { R + i / 2 }; out[at * 16..at * 16 + 16].copy_from_slice(&x); }
}
fn ro_mix(b: &mut [u8]) {
    let w = 32 * R; let mut x: Vec<u32> = b.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(); let mut v = vec![0u32; N * w]; let mut t = vec![0u32; w];
    for i in 0..N { v[i * w..(i + 1) * w].copy_from_slice(&x); block_mix(&x, &mut t); std::mem::swap(&mut x, &mut t); }
    for _ in 0..N { let j = (x[(2 * R - 1) * 16] as usize) & (N - 1); for k in 0..w { x[k] ^= v[j * w + k]; } block_mix(&x, &mut t); std::mem::swap(&mut x, &mut t); }
    for (i, n) in x.iter().enumerate() { b[i * 4..i * 4 + 4].copy_from_slice(&n.to_le_bytes()); }
}
pub fn scrypt(pw: &[u8], salt: &[u8]) -> [u8; 32] {
    let mut b = pbkdf2(pw, salt, P * 128 * R); for c in b.chunks_mut(128 * R) { ro_mix(c); }
    let k = pbkdf2(pw, &b, 32); let mut o = [0u8; 32]; o.copy_from_slice(&k); o
}
fn encrypt(obj: &Value, password: &str) -> Result<(Vec<u8>, Value)> {
    let salt = js::random(16); let iv = js::random(12); let key = scrypt(password.as_bytes(), &salt);
    let mut sealed = Aes256Gcm::new_from_slice(&key)?.encrypt(Nonce::from_slice(&iv), obj.to_string().as_bytes()).map_err(|_| anyhow!("Could not encrypt the secrets."))?;
    let tag = sealed.split_off(sealed.len() - 16);
    Ok((sealed, json!({ "cipher": "aes-256-gcm", "kdf": "scrypt", "N": N, "r": R, "p": P, "salt": B64.encode(&salt), "iv": B64.encode(&iv), "tag": B64.encode(&tag) })))
}
fn decrypt(data: &[u8], info: &Value, password: &str) -> Result<Value> {
    (|| -> Option<Value> {
        let tag = B64.decode(s(&info["tag"])).ok()?; if tag.len() != 16 { return None }
        let key = scrypt(password.as_bytes(), &B64.decode(s(&info["salt"])).ok()?); let iv = B64.decode(s(&info["iv"])).ok()?; if iv.len() != 12 { return None }
        let mut all = data.to_vec(); all.extend_from_slice(&tag);
        let plain = Aes256Gcm::new_from_slice(&key).ok()?.decrypt(Nonce::from_slice(&iv), all.as_slice()).ok()?; serde_json::from_slice(&plain).ok()
    })().ok_or_else(|| anyhow!("Wrong password. Nothing was imported."))
}

// ── sealed fields: walk the JSON, pull them out, put them back ──
fn pull_sealed(v: &mut Value, keys: &[&str], open: &dyn Fn(&str) -> Option<String>, at: &str, out: &mut Map<String, Value>, lost: &mut i64) {
    match v {
        Value::Array(a) => for (i, x) in a.iter_mut().enumerate() { pull_sealed(x, keys, open, &format!("{at}/{i}"), out, lost) },
        Value::Object(o) => for (k, x) in o.iter_mut() {
            if keys.contains(&k.as_str()) && x.is_string() { let t = s(x); if !t.is_empty() { match open(&t).filter(|t| !t.is_empty()) { Some(t) => { out.insert(format!("{at}/{k}"), t.into()); } None => *lost += 1 } } *x = "".into(); }
            else { pull_sealed(x, keys, open, &format!("{at}/{k}"), out, lost) }
        },
        _ => {}
    }
}
fn put_at(obj: &mut Value, pointer: &str, v: Value) {
    let parts: Vec<&str> = pointer.split('/').skip(1).collect(); let Some((last, head)) = parts.split_last() else { return }; let mut o = obj;
    for p in head { o = match o { Value::Object(m) => match m.get_mut(*p) { Some(x) => x, None => return }, Value::Array(a) => match p.parse::<usize>().ok().and_then(|i| a.get_mut(i)) { Some(x) => x, None => return }, _ => return }; }
    match o { Value::Object(m) => { m.insert((*last).into(), v); } Value::Array(a) => { if let Ok(i) = last.parse::<usize>() { if i < a.len() { a[i] = v; } else if i == a.len() { a.push(v); } } } _ => {} }
}

pub struct Build<'a> { pub global_dir: PathBuf, pub password: String, pub vault: &'a Seal, pub local: Value, pub app_version: String, pub host: String, pub extra_tools: Vec<String>, pub repos: Value }
/// Builds the settings file.
pub fn build(b: &Build) -> Result<(Vec<u8>, Value)> {
    if b.password.encode_utf16().count() < 4 { bail!("Choose a password of at least 4 characters.") }
    let g = |rel: &str| join(&b.global_dir, rel); let mut entries: Vec<(String, Vec<u8>)> = vec![]; let mut sec_files = Map::new(); let mut ssh_keys = Map::new();
    let mut c = json!({ "settings": [], "agents": 0, "teams": 0, "workflows": 0, "skills": 0, "memory": false, "servers": 0, "vpns": 0, "connectors": 0, "customAI": 0, "telegram": false, "projects": [], "secrets": 0, "lostSecrets": 0, "notMoved": { "customTools": [], "tools": [], "accounts": [] } });
    let inc = |c: &mut Value, k: &str| c[k] = (c[k].as_i64().unwrap_or(0) + 1).into();
    for f in GLOBAL_FILES { if g(f).exists() { entries.push((format!("global/{f}"), fs::read(g(f))?)); c["settings"].as_array_mut().unwrap().push(f.into()); } }
    let skill_md = Regex::new(r"(?i)(^|/)SKILL\.md$").unwrap();
    for d in GLOBAL_DIRS { for f in list(&g(d)) { entries.push((format!("global/{d}/{f}"), fs::read(join(&g(d), &f))?)); if d == "skills" { if skill_md.is_match(&f) { inc(&mut c, "skills") } } else { inc(&mut c, d) } } }
    if g("memory/global.jsonl").exists() { entries.push(("global/memory/global.jsonl".into(), fs::read(g("memory/global.jsonl"))?)); c["memory"] = true.into(); }
    for (f, keys) in SEALED {
        let Some(mut data) = read_json(&g(f)).filter(|v| !v.is_null()) else { continue };
        let (mut out, mut lost) = (Map::new(), 0); pull_sealed(&mut data, keys, &|x| b.vault.open(x).ok(), "", &mut out, &mut lost);
        for (k, v) in out { sec_files.insert(format!("{f}#{k}"), v); } c["lostSecrets"] = (c["lostSecrets"].as_i64().unwrap_or(0) + lost).into();
        if f == "servers.json" { if let Some(a) = data.as_array_mut() { for x in a { let key = s(&x["key"]); let id = s(&x["id"]); if !key.is_empty() && !id.is_empty() && Path::new(&key).is_file() { ssh_keys.insert(id, fs::read_to_string(&key).unwrap_or_default().into()); x["key"] = "".into(); x["keyMoved"] = true.into(); } } } }
        let n = data.as_array().map(Vec::len).unwrap_or_else(|| data["connections"].as_object().map_or(0, Map::len));
        c[match f { "servers.json" => "servers", "vpns.json" => "vpns", "connectors.json" => "connectors", _ => "customAI" }] = n.into();
        entries.push((format!("global/{f}"), serde_json::to_string_pretty(&data)?.into_bytes()));
    }
    if let Some(mut tg) = read_json(&g("telegram.json")).filter(Value::is_object) { let token = tg.as_object_mut().unwrap().shift_remove("token"); let t = token.as_ref().map(s).unwrap_or_default(); if !t.is_empty() { sec_files.insert("telegram.json#/token".into(), t.clone().into()); } entries.push(("global/telegram.json".into(), serde_json::to_string_pretty(&tg)?.into_bytes())); c["telegram"] = (!t.is_empty()).into(); }
    if let Some(mut rem) = read_json(&g("remote.json")).filter(Value::is_object) { let o = rem.as_object_mut().unwrap(); for k in ["token", "target", "share"] { o.shift_remove(k); } o.insert("share".into(), false.into()); entries.push(("global/remote.json".into(), serde_json::to_string_pretty(&rem)?.into_bytes())); }
    let custom = read_json(&g("custom-tools.json")).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    c["notMoved"]["customTools"] = custom.iter().filter(|t| js::truthy(&t["name"])).map(|t| Value::from(s(&t["name"]))).collect();
    let tools = read_json(&g("tools.json")).filter(Value::is_object).unwrap_or(json!({})); let mut ids: Vec<String> = tools.as_object().unwrap().keys().cloned().collect(); for x in &b.extra_tools { if !ids.contains(x) { ids.push(x.clone()); } }
    c["notMoved"]["tools"] = ids.iter().filter_map(|id| TOOL_NAMES.iter().find(|t| t.0 == id).map(|t| json!({ "id": t.0, "name": t.1 }))).collect();
    let accounts = read_json(&g("accounts.json")).unwrap_or(json!({})); let mut acc: Vec<String> = vec![];
    for p in accounts.as_array().map(|a| a.iter().map(|x| s(&x["provider"])).collect::<Vec<_>>()).unwrap_or_else(|| accounts.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default()) { if !p.is_empty() && !acc.contains(&p) { acc.push(p); } }
    c["notMoved"]["accounts"] = acc.into();
    let mut used = HashSet::new();
    for ws in read_json(&g("workspaces.json")).and_then(|v| v.as_array().cloned()).unwrap_or_default() {
        let ws = js::lit(Some(&ws)); let dot = Path::new(&ws).join(".dispatch"); if !is_dir(&dot) { continue }
        let mut l: Vec<String> = PROJECT_FILES.iter().filter(|f| join(&dot, f).exists()).map(|f| f.to_string()).collect(); for d in PROJECT_DIRS { for f in list(&dot.join(d)) { l.push(format!("{d}/{f}")); } }
        if l.is_empty() { continue }
        let full = js::full(&ws); let base = Path::new(&full).file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| "project".into());
        let mut name = base.clone(); let mut i = 2; while used.contains(&name.to_lowercase()) { name = format!("{base}-{i}"); i += 1; } used.insert(name.to_lowercase());
        for f in &l { entries.push((format!("projects/{name}/{f}"), fs::read(join(&dot, f))?)); }
        c["projects"].as_array_mut().unwrap().push(json!({ "name": name, "folder": base, "from": full, "files": l.len() }));
    }
    let keep: Map<String, Value> = LOCAL_KEYS.iter().filter_map(|k| b.local.get(*k).filter(|v| v.is_string()).map(|v| (k.to_string(), v.clone()))).collect();
    entries.push(("local-storage.json".into(), serde_json::to_string_pretty(&keep)?.into_bytes()));
    let repo_list = repos::clean(&b.repos["list"]); let root = s(&b.repos["root"]);
    let repo_tools = if !repo_list.is_empty() && !root.is_empty() { tools_in_repos(&Value::from(custom.clone()), &root, &repo_list) } else { vec![] };
    if !repo_tools.is_empty() { let moved: HashSet<String> = repo_tools.iter().map(|t| s(&t["id"])).collect(); c["notMoved"]["customTools"] = custom.iter().filter(|t| js::truthy(&t["name"]) && !moved.contains(&s(&t["id"]))).map(|t| Value::from(s(&t["name"]))).collect(); c["repoTools"] = repo_tools.iter().map(|t| t["name"].clone()).collect(); }
    if !repo_list.is_empty() { entries.push(("repos.json".into(), serde_json::to_string_pretty(&json!({ "root": root, "repos": repo_list, "tools": repo_tools }))?.into_bytes())); c["repos"] = repo_list.iter().filter(|r| !js::truthy(&r["local"])).count().into(); c["localRepos"] = repo_list.iter().filter(|r| js::truthy(&r["local"])).map(|r| r["path"].clone()).collect(); }
    c["secrets"] = (sec_files.len() + ssh_keys.len()).into();
    let (data, info) = encrypt(&json!({ "files": sec_files, "sshKeys": ssh_keys }), &b.password)?; entries.push(("secrets.enc".into(), data));
    let manifest = json!({ "format": FORMAT, "version": VERSION, "created": js::iso(js::now()), "fromOs": PLATFORM, "fromHost": b.host, "app": b.app_version, "contents": c, "crypto": info });
    entries.insert(0, ("dispatch.json".into(), serde_json::to_string_pretty(&manifest)?.into_bytes()));
    Ok((zip::write(&entries)?, manifest))
}
/// The manifest of a .dispatch file, or None when it is not one.
pub fn peek(buffer: &[u8]) -> Option<Value> { zip::read(buffer, 5000, 300 * 1024 * 1024).ok()?.into_iter().find(|x| x.0 == "dispatch.json").and_then(|x| serde_json::from_slice(&x.1).ok()) }
pub struct Pkg { pub manifest: Value, pub entries: Vec<(String, Vec<u8>)>, by_name: HashMap<String, usize> }
impl Pkg { fn get(&self, n: &str) -> Option<&[u8]> { self.by_name.get(n).map(|i| self.entries[*i].1.as_slice()) } fn json(&self, n: &str) -> Option<Value> { self.get(n).and_then(|b| serde_json::from_slice(b).ok()) } }
pub fn open(buffer: &[u8]) -> Result<Pkg> {
    let entries = zip::read(buffer, 5000, 300 * 1024 * 1024)?; let by_name: HashMap<String, usize> = entries.iter().enumerate().map(|(i, e)| (e.0.clone(), i)).collect();
    let manifest: Value = by_name.get("dispatch.json").and_then(|i| serde_json::from_slice(&entries[*i].1).ok()).ok_or_else(|| anyhow!("This file is not a Dispatch settings file."))?;
    if manifest["format"] == "dispatch-pack" { bail!("This is a workspace pack, not a settings file. Open it in Share > Import.") }
    if manifest["format"] != FORMAT { bail!("This file is not a Dispatch settings file.") }
    if manifest["version"].as_f64().unwrap_or(0.) > VERSION as f64 { bail!("This file was made by a newer Dispatch. Update Dispatch to open it.") }
    if !by_name.contains_key("secrets.enc") || !js::truthy(&manifest["crypto"]["salt"]) { bail!("This settings file is damaged (secrets.enc is missing).") }
    Ok(Pkg { manifest, entries, by_name })
}
pub fn describe(p: &Pkg) -> Value { let m = &p.manifest; json!({ "created": m["created"], "fromOs": m["fromOs"], "fromHost": m["fromHost"], "app": m["app"], "sameOs": m["fromOs"] == PLATFORM, "contents": m["contents"] }) }

fn write(f: &Path, d: &[u8]) -> Result<()> { if let Some(x) = f.parent() { fs::create_dir_all(x)?; } fs::write(f, d)?; Ok(()) }
fn backup(done: &mut Value, f: &Path) { done["backups"].as_array_mut().unwrap().push(f.to_string_lossy().into_owned().into()); }
fn bak(f: &Path) -> PathBuf { PathBuf::from(format!("{}.bak", f.display())) }
/// A different file already there is kept next to it as <name>.bak; the imported one wins.
fn write_keep(f: &Path, d: &[u8], done: &mut Value) -> Result<()> { if f.exists() { let old = fs::read(f)?; if old == d { return Ok(()) } fs::write(bak(f), &old)?; backup(done, f); } write(f, d) }
fn merge_config(mine: &Value, theirs: &Value) -> Value {
    if let (Some(m), Some(t)) = (mine.as_array(), theirs.as_array()) { let key = |x: &Value| if !x["id"].is_null() { x["id"].clone() } else { x["model"].clone() }; let ids: Vec<Value> = t.iter().map(key).filter(js::truthy).collect(); return m.iter().filter(|x| !ids.contains(&key(x))).chain(t.iter()).cloned().collect() }
    if js::truthy(&mine["connections"]) && js::truthy(&theirs["connections"]) { let mut o = mine.clone(); if let (Some(a), Some(b)) = (o.as_object_mut(), theirs.as_object()) { for (k, v) in b { a.insert(k.clone(), v.clone()); } } let mut cn = mine["connections"].clone(); if let (Some(a), Some(b)) = (cn.as_object_mut(), theirs["connections"].as_object()) { for (k, v) in b { a.insert(k.clone(), v.clone()); } } o["connections"] = cn; return o }
    theirs.clone()
}
fn write_config(f: &Path, data: &Value, done: &mut Value) -> Result<()> {
    let mine = read_json(f).filter(|v| !v.is_null() && js::truthy(v)); let next = match &mine { Some(m) => merge_config(m, data), None => data.clone() };
    if let Some(m) = &mine { if m.to_string() != next.to_string() { fs::write(bak(f), fs::read(f)?)?; backup(done, f); } }
    write(f, serde_json::to_string_pretty(&next)?.as_bytes())
}
fn merge_obj(f: &Path, theirs: &Value) -> Result<()> { let mut m = read_json(f).filter(Value::is_object).unwrap_or(json!({})); if let Some(t) = theirs.as_object() { for (k, v) in t { m[k] = v.clone(); } } write(f, serde_json::to_string_pretty(&m)?.as_bytes()) }
/// Applies one project's files (path under .dispatch, bytes) to a workspace's .dispatch folder.
pub fn apply_project(items: &[(String, Vec<u8>)], workspace: &Path, note: &str) -> Result<Value> {
    let dot = workspace.join(".dispatch"); let mut done = json!({ "files": 0, "backups": [], "schedules": 0 }); let inc = |d: &mut Value, k: &str, n: i64| d[k] = (d[k].as_i64().unwrap_or(0) + n).into();
    for (rel, data) in items {
        let f = join(&dot, rel);
        if rel == "memory/project.jsonl" { merge_memory(&f, &String::from_utf8_lossy(data))?; inc(&mut done, "files", 1); continue }
        if rel == "schedules.json" {
            let theirs: Value = serde_json::from_slice(data).unwrap_or(json!([])); let mut mine = read_json(&f).and_then(|v| v.as_array().cloned()).unwrap_or_default(); let ids: HashSet<String> = mine.iter().map(|x| s(&x["id"])).collect();
            let added: Vec<Value> = theirs.as_array().into_iter().flatten().filter(|t| js::truthy(&t["id"]) && js::truthy(&t["task"]) && !ids.contains(&s(&t["id"]))).map(|t| { let mut t = t.clone(); t["status"] = "paused".into(); t["runs"] = 0.into(); t["last"] = 0.into(); t["lastNote"] = format!("Imported from {note}").into(); t }).collect();
            inc(&mut done, "schedules", added.len() as i64); mine.extend(added); write(&f, serde_json::to_string_pretty(&mine)?.as_bytes())?; inc(&mut done, "files", 1); continue
        }
        if rel == "skills/sources.json" { merge_obj(&f, &serde_json::from_slice(data).unwrap_or(json!({})))?; inc(&mut done, "files", 1); continue }
        write_keep(&f, data, &mut done)?; inc(&mut done, "files", 1);
    }
    Ok(done)
}
fn pending_root(g: &Path) -> PathBuf { g.join("import-pending") }

pub struct Apply<'a> { pub global_dir: PathBuf, pub password: String, pub vault: &'a Seal, pub projects_root: String, pub home: PathBuf, pub clone_repos: bool }
/// Applies a settings file; a wrong password fails before anything is written.
pub fn apply(p: &Pkg, a: &Apply) -> Result<Value> {
    let m = &p.manifest; let secrets = decrypt(p.get("secrets.enc").unwrap_or(&[]), &m["crypto"], &a.password)?;
    let mut done = json!({ "settings": 0, "files": 0, "secrets": 0, "sshKeys": [], "backups": [], "projects": { "imported": [], "pending": [] }, "schedules": 0 });
    let inc = |d: &mut Value, k: &str| d[k] = (d[k].as_i64().unwrap_or(0) + 1).into();
    let same_os = m["fromOs"] == PLATFORM; let g = |rel: &str| join(&a.global_dir, rel);
    for (name, bytes) in &p.entries {
        let Some(rel) = name.strip_prefix("global/") else { continue }; let file = g(rel);
        if rel == "ui.json" {
            let mut theirs = p.json(name).filter(Value::is_object).unwrap_or(json!({})); if !same_os { for k in OS_UI_KEYS { theirs.as_object_mut().unwrap().shift_remove(k); } }
            let mine = read_json(&file).filter(Value::is_object).unwrap_or(json!({})); let mut out = mine.clone(); for (k, v) in theirs.as_object().unwrap() { out[k] = v.clone(); }
            if !same_os { for k in OS_UI_KEYS { if let Some(v) = mine.get(k) { out[k] = v.clone(); } } }
            write(&file, serde_json::to_string_pretty(&out)?.as_bytes())?; inc(&mut done, "settings"); continue
        }
        if rel == "memory/global.jsonl" { merge_memory(&file, &String::from_utf8_lossy(bytes))?; inc(&mut done, "files"); continue }
        if rel == "skills/sources.json" { merge_obj(&file, &p.json(name).unwrap_or(json!({})))?; inc(&mut done, "files"); continue }
        if SEALED.iter().any(|x| x.0 == rel) {
            let Some(mut data) = p.json(name).filter(|v| !v.is_null()) else { continue };
            for (k, v) in secrets["files"].as_object().cloned().unwrap_or_default() { if let Some(ptr) = k.strip_prefix(&format!("{rel}#")) { put_at(&mut data, ptr, a.vault.seal(&s(&v))?.into()); inc(&mut done, "secrets"); } }
            if rel == "servers.json" { if let Some(list) = data.as_array_mut() { for x in list { if let Some(o) = x.as_object_mut() { o.shift_remove("keyMoved"); } let key = s(&secrets["sshKeys"][s(&x["id"])]); if key.is_empty() { continue }
                let ssh = a.home.join(".ssh"); fs::create_dir_all(&ssh)?; let id = Regex::new(r"[^A-Za-z0-9_-]").unwrap().replace_all(&s(&x["id"]), "").into_owned(); let kf = ssh.join(format!("dispatch-{id}"));
                if kf.exists() && fs::read_to_string(&kf).unwrap_or_default() != key { fs::copy(&kf, bak(&kf))?; backup(&mut done, &kf); }
                fs::write(&kf, &key)?; x["key"] = kf.to_string_lossy().into_owned().into(); done["sshKeys"].as_array_mut().unwrap().push(kf.to_string_lossy().into_owned().into());
            } } }
            write_config(&file, &data, &mut done)?; inc(&mut done, "settings"); continue
        }
        if rel == "telegram.json" { let mut data = p.json(name).filter(Value::is_object).unwrap_or(json!({})); let t = s(&secrets["files"]["telegram.json#/token"]); if !t.is_empty() { data["token"] = t.into(); inc(&mut done, "secrets"); } write_keep(&file, serde_json::to_string_pretty(&data)?.as_bytes(), &mut done)?; inc(&mut done, "settings"); continue }
        if rel == "remote.json" { let mine = read_json(&file).unwrap_or(json!({})); let mut d = p.json(name).filter(Value::is_object).unwrap_or(json!({})); for k in ["token", "target"] { if js::truthy(&mine[k]) { d[k] = mine[k].clone(); } } d["share"] = false.into(); write(&file, serde_json::to_string_pretty(&d)?.as_bytes())?; inc(&mut done, "settings"); continue }
        write_keep(&file, bytes, &mut done)?; inc(&mut done, if GLOBAL_FILES.contains(&rel) { "settings" } else { "files" });
    }
    let mut taken = HashSet::new(); let host = { let h = s(&m["fromHost"]); if h.is_empty() { "another computer".to_string() } else { h } };
    for pr in m["contents"]["projects"].as_array().cloned().unwrap_or_default() {
        let prefix = format!("projects/{}/", s(&pr["name"])); let items: Vec<(String, Vec<u8>)> = p.entries.iter().filter_map(|e| e.0.strip_prefix(&prefix).map(|r| (r.to_string(), e.1.clone()))).collect(); if items.is_empty() { continue }
        let folder = if js::truthy(&pr["folder"]) { s(&pr["folder"]) } else { s(&pr["name"]) };
        let cands = [if same_os && js::truthy(&pr["from"]) { Some(PathBuf::from(s(&pr["from"]))) } else { None }, if a.projects_root.is_empty() { None } else { Some(Path::new(&a.projects_root).join(&folder)) }];
        let target = cands.into_iter().flatten().find(|t| is_dir(t) && !taken.contains(&js::full(&t.to_string_lossy()).to_lowercase()));
        if let Some(t) = target {
            taken.insert(js::full(&t.to_string_lossy()).to_lowercase()); let r = apply_project(&items, &t, &host)?;
            for b in r["backups"].as_array().into_iter().flatten() { done["backups"].as_array_mut().unwrap().push(b.clone()); } done["schedules"] = (done["schedules"].as_i64().unwrap_or(0) + r["schedules"].as_i64().unwrap_or(0)).into();
            done["projects"]["imported"].as_array_mut().unwrap().push(json!({ "name": folder, "path": t }));
        } else {
            let dir = pending_root(&a.global_dir).join(s(&pr["name"])); let _ = fs::remove_dir_all(&dir); for (rel, d) in &items { write(&join(&dir, rel), d)?; }
            write(&dir.join(PENDING_META), serde_json::to_string_pretty(&json!({ "folder": folder, "from": pr["from"], "host": s(&m["fromHost"]), "at": js::iso(js::now()) }))?.as_bytes())?;
            done["projects"]["pending"].as_array_mut().unwrap().push(json!({ "name": folder }));
        }
    }
    let local = p.json("local-storage.json").unwrap_or(json!({}));
    done["local"] = local.as_object().map(|o| o.iter().filter(|(k, v)| LOCAL_KEYS.contains(&k.as_str()) && v.is_string()).map(|(k, v)| (k.clone(), v.clone())).collect::<Map<_, _>>()).unwrap_or_default().into();
    let not_moved = if js::truthy(&m["contents"]["notMoved"]) { m["contents"]["notMoved"].clone() } else { json!({ "customTools": [], "tools": [], "accounts": [] }) };
    let mut report = json!({ "at": js::iso(js::now()), "fromOs": m["fromOs"], "fromHost": m["fromHost"], "sameOs": same_os, "projects": done["projects"], "notMoved": not_moved, "lostSecrets": if js::truthy(&m["contents"]["lostSecrets"]) { m["contents"]["lostSecrets"].clone() } else { 0.into() } });
    if let Some(rf) = p.json("repos.json").filter(js::truthy) {
        if a.clone_repos { report["repos"] = json!({ "root": a.projects_root, "list": repos::clean(&rf["repos"]), "tools": clean_tools(&rf["tools"]) }); }
        else { let mut ct = report["notMoved"]["customTools"].as_array().cloned().unwrap_or_default(); ct.extend(clean_tools(&rf["tools"]).into_iter().map(|t| t["name"].clone())); report["notMoved"]["customTools"] = ct.into(); }
    }
    write(&g("settings-import.json"), serde_json::to_string_pretty(&report)?.as_bytes())?;
    done["report"] = report; Ok(done)
}
/// Projects still waiting for their folder on this computer.
pub fn pending(g: &Path) -> Vec<Value> {
    let root = pending_root(g); let Ok(r) = fs::read_dir(&root) else { return vec![] };
    let mut l: Vec<_> = r.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).collect(); l.sort_by_key(|e| e.file_name());
    l.into_iter().map(|e| { let dir = e.path(); let mut v = json!({ "dir": dir }); if let Some(o) = read_json(&dir.join(PENDING_META)).and_then(|x| x.as_object().cloned()) { for (k, x) in o { v[k] = x; } } if !js::truthy(&v["folder"]) { v["folder"] = e.file_name().to_string_lossy().into_owned().into(); } v }).collect()
}
/// When a workspace opens: settings waiting for a folder of this name are applied, then removed.
pub fn apply_pending(g: &Path, workspace: &Path, folder: &str) -> Result<Option<Value>> {
    let name = if folder.is_empty() { Path::new(&js::full(&workspace.to_string_lossy())).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { folder.into() }.to_lowercase();
    let Some(hit) = pending(g).into_iter().find(|p| s(&p["folder"]).to_lowercase() == name) else { return Ok(None) };
    let dir = PathBuf::from(s(&hit["dir"])); let items: Vec<(String, Vec<u8>)> = list(&dir).into_iter().filter(|f| f != PENDING_META).map(|f| { let d = fs::read(join(&dir, &f)).unwrap_or_default(); (f, d) }).collect();
    let host = { let h = s(&hit["host"]); if h.is_empty() { "another computer".to_string() } else { h } };
    let mut r = apply_project(&items, workspace, &host)?; let _ = fs::remove_dir_all(&dir); if fs::read_dir(pending_root(g)).is_ok_and(|mut d| d.next().is_none()) { let _ = fs::remove_dir(pending_root(g)); }
    r["folder"] = hit["folder"].clone(); Ok(Some(r))
}
pub fn file_name() -> String { let d = jiff::Zoned::now(); format!("Dispatch settings {}.{EXT}", d.strftime("%Y-%m-%d")) }

/// Clones repos one by one into <root>/<path>; on_status after each step. A project whose settings waited gets them after its clone.
pub fn clone_repos(g: &Path, root: &Path, list: &Value, tools: &Value, on_status: &dyn Fn(&Value)) -> Vec<Value> {
    let found = adopt_existing(g, root, list, tools); let mut out = found.clone(); for f in &found { on_status(f); }
    let rs: Vec<Value> = repos::clean(list).into_iter().filter(|r| !js::truthy(&r["local"]) && !found.iter().any(|f| f["path"] == r["path"])).collect();
    for r in &rs { on_status(&json!({ "path": r["path"], "status": "waiting" })); }
    for r in &rs {
        on_status(&json!({ "path": r["path"], "status": "cloning" }));
        let mut res = repos::clone(r, root).unwrap_or_else(|e| json!({ "status": "failed", "error": e.to_string() }));
        if res["status"] == "done" || res["status"] == "here" { let t = PathBuf::from(s(&res["target"])); let base = s(&r["path"]).rsplit('/').next().unwrap_or("").to_string(); let _ = apply_pending(g, &t, &base); res["tools"] = register_tools(g, &s(&r["path"]), &t, tools).into(); }
        let mut row = json!({ "path": r["path"] }); if let Some(o) = res.as_object() { for (k, v) in o { row[k] = v.clone(); } } out.push(row.clone()); on_status(&row);
    }
    out
}
/// Repos of the list already under root (matched by origin): rows { path, status: 'here', at, target }.
pub fn adopt_existing(g: &Path, root: &Path, list: &Value, tools: &Value) -> Vec<Value> {
    if root.as_os_str().is_empty() || !is_dir(root) { return vec![] } let have: HashMap<String, String> = repos::existing(root).into_iter().collect(); let mut out = vec![];
    for r in repos::clean(list).into_iter().filter(|x| !js::truthy(&x["local"])) {
        let Some(at) = have.get(&repos::repo_key(&s(&r["url"]))) else { continue }; let target = join(root, at); let base = s(&r["path"]).rsplit('/').next().unwrap_or("").to_string();
        let _ = apply_pending(g, &target, &base); out.push(json!({ "path": r["path"], "status": "here", "at": at, "target": target, "tools": register_tools(g, &s(&r["path"]), &target, tools) }));
    }
    out
}
const TOOL_FIELDS: [&str; 8] = ["id", "name", "command", "note", "page", "autostart", "agents", "stopped"];
fn inside(dir: &str, root: &str) -> bool { let rel = super::engine_ipc3::pathdiff(dir, root); rel.is_empty() || (!rel.starts_with("..") && !Path::new(&rel).is_absolute()) }
pub fn tools_in_repos(list: &Value, root: &str, repos: &[Value]) -> Vec<Value> {
    let mut out = vec![];
    for t in list.as_array().into_iter().flatten() {
        if !js::truthy(&t["id"]) || !js::truthy(&t["name"]) || !js::truthy(&t["cwd"]) { continue } let cwd = js::full(&s(&t["cwd"]));
        let mut hits: Vec<(&Value, String)> = repos.iter().filter(|r| !js::truthy(&r["local"])).map(|r| (r, js::full(&join(Path::new(root), &s(&r["path"])).to_string_lossy()))).filter(|x| inside(&cwd, &x.1)).collect();
        hits.sort_by(|a, b| b.1.len().cmp(&a.1.len())); let Some((r, dir)) = hits.into_iter().next() else { continue };
        let sub = super::engine_ipc3::pathdiff(&cwd, &dir).replace('\\', "/"); let mut o = json!({});
        for k in TOOL_FIELDS { if let Some(v) = t.get(k) { o[k] = v.clone(); } } o["repo"] = r["path"].clone(); o["sub"] = sub.into(); out.push(o);
    }
    out
}
pub fn clean_tools(list: &Value) -> Vec<Value> {
    let id_re = Regex::new(r"[^a-z0-9-]+").unwrap();
    list.as_array().into_iter().flatten().filter(|t| t["id"].is_string() && t["name"].is_string() && t["repo"].is_string()).map(|t| {
        let id: String = id_re.replace_all(&s(&t["id"]).to_lowercase(), "-").chars().take(40).collect(); let mut o = json!({ "id": if id.is_empty() { "tool".into() } else { id }, "name": js::cut(&s(&t["name"]), 60), "command": s(&t["command"]), "note": js::cut(&s(&t["note"]), 4000) });
        if t["page"].as_str().is_some_and(|p| !p.is_empty()) { o["page"] = t["page"].clone(); } o["autostart"] = js::truthy(&t["autostart"]).into(); o["agents"] = (t["agents"] != json!(false)).into(); if js::truthy(&t["stopped"]) { o["stopped"] = true.into(); }
        o["repo"] = t["repo"].clone(); o["sub"] = s(&t["sub"]).replace('\\', "/").split('/').filter(|x| !x.is_empty() && *x != "." && *x != "..").collect::<Vec<_>>().join("/").into(); o
    }).collect()
}
/// A command that runs the same anywhere, or None: no .exe/.bat/.cmd/.ps1, no drive letter, no UNC path.
pub fn portable_command(c: &str) -> Option<String> {
    let c = js::trim(c); if c.is_empty() || Regex::new(r"\b[A-Za-z]:[\\/]").unwrap().is_match(c) || Regex::new(r#"(^|\s|")\\\\"#).unwrap().is_match(c) || Regex::new(r"(?i)\.(exe|bat|cmd|ps1)\b").unwrap().is_match(c) { return None }
    Some(c.replace('\\', "/"))
}
/// Registers the repo's tools again with cwd = <folder>/<sub>.
pub fn register_tools(g: &Path, repo: &str, folder: &Path, tools: &Value) -> Vec<Value> {
    let mine: Vec<Value> = clean_tools(tools).into_iter().filter(|t| t["repo"] == repo).collect(); if mine.is_empty() { return vec![] }
    let file = g.join("custom-tools.json"); let mut items = read_json(&file).and_then(|v| v.as_array().cloned()).unwrap_or_default(); let mut out = vec![];
    for t in mine {
        let cmd = s(&t["command"]); let command = if cmd.is_empty() { Some(String::new()) } else { portable_command(&cmd) };
        let Some(command) = command else { out.push(json!({ "id": t["id"], "name": t["name"], "status": "manual", "command": cmd })); continue };
        let cwd = join(folder, &s(&t["sub"])); if !is_dir(&cwd) { out.push(json!({ "id": t["id"], "name": t["name"], "status": "manual", "command": cmd })); continue }
        let mut tool = t.clone(); let o = tool.as_object_mut().unwrap(); o.shift_remove("repo"); o.shift_remove("sub");
        tool["command"] = command.clone().into(); tool["cwd"] = cwd.to_string_lossy().into_owned().into(); tool["autostart"] = (js::truthy(&t["autostart"]) && !command.is_empty()).into();
        items.retain(|x| x["id"] != t["id"]); items.push(tool); out.push(json!({ "id": t["id"], "name": t["name"], "status": "added", "command": command }));
    }
    let _ = write(&file, serde_json::to_string_pretty(&items).unwrap_or_default().as_bytes()); out
}
/// Where each repo tool stands: added, manual or waiting.
pub fn repo_tools_state(g: &Path, tools: &Value) -> Vec<Value> {
    let have: HashMap<String, Value> = read_json(&g.join("custom-tools.json")).and_then(|v| v.as_array().cloned()).unwrap_or_default().into_iter().filter(|x| js::truthy(&x["id"])).map(|x| (s(&x["id"]), x)).collect();
    clean_tools(tools).into_iter().map(|t| { let cmd = s(&t["command"]); let status = if !cmd.is_empty() && portable_command(&cmd).is_none() { "manual" } else if have.get(&s(&t["id"])).is_some_and(|h| js::truthy(&h["cwd"]) && is_dir(Path::new(&s(&h["cwd"])))) { "added" } else { "waiting" }; json!({ "id": t["id"], "name": t["name"], "command": t["command"], "repo": t["repo"], "status": status }) }).collect()
}
pub fn repo_list(p: &Pkg) -> Vec<Value> { p.json("repos.json").map(|v| repos::clean(&v["repos"])).unwrap_or_default() }

#[cfg(test)]
mod tests {
    use super::*;
    fn put(f: PathBuf, d: &str) { fs::create_dir_all(f.parent().unwrap()).unwrap(); fs::write(f, d).unwrap(); }
    /// Made by Python's hashlib.scrypt with the same numbers: a file from another computer, or another version, must stay readable.
    #[test] fn the_key_is_the_one_every_other_scrypt_makes() { assert_eq!(scrypt(b"correct horse", b"0123456789abcdef").iter().map(|b| format!("{b:02x}")).collect::<String>(), "a6e1c5f30b25e0fe6d47724036c0a579988e41eb3ed39298d8fa076d41293064"); }
    /// From one computer to another: secrets are in no readable part of the file, a wrong password changes nothing, and what the
    /// second computer already had stays, or is kept next to it.
    #[test] fn settings_move_to_another_computer_with_their_secrets() {
        let dir = std::env::temp_dir().join(format!("dispatch settings {}", js::hex(4))); let (a, b) = (dir.join("a"), dir.join("b")); let (va, vb) = (Seal::new(&dir.join("va")), Seal::new(&dir.join("vb")));
        put(dir.join("keys/id"), "PRIVATE-KEY-9"); put(a.join("ui.json"), r#"{"accent":"red","terminalShell":"pwsh"}"#); put(a.join("agents/coder.md"), "Çalışkan coder"); put(a.join("memory/global.jsonl"), "{\"type\":\"entity\",\"name\":\"user\",\"observations\":[\"new\"]}\n");
        put(a.join("servers.json"), &json!([{ "id": "s1", "host": "h", "secret": va.seal("p4ssw0rd-one").unwrap(), "key": dir.join("keys/id") }]).to_string()); put(a.join("telegram.json"), r#"{"token":"tg-secret-77","on":true}"#); put(a.join("remote.json"), r#"{"token":"remote-secret-5","share":true}"#);
        put(b.join("agents/coder.md"), "mine"); put(b.join("memory/global.jsonl"), "{\"type\":\"entity\",\"name\":\"user\",\"observations\":[\"old\"]}\nnot json, kept\n"); put(b.join("servers.json"), r#"[{"id":"mine","host":"x"}]"#);
        let make = |password: &str| build(&Build { global_dir: a.clone(), password: password.into(), vault: &va, local: json!({ "dispatch.lang": "tr", "other": "x" }), app_version: "1".into(), host: "A".into(), extra_tools: vec![], repos: json!({}) }); assert!(make("abc").is_err(), "too short a password");
        let (file, _) = make("doğru parola").unwrap(); let p = open(&file).unwrap();
        for (n, d) in &p.entries { let t = String::from_utf8_lossy(d); for secret in ["p4ssw0rd-one", "PRIVATE-KEY-9", "tg-secret-77", "remote-secret-5"] { assert!(!t.contains(secret), "{secret} can be read in {n}"); } }
        let go = |password: &str| apply(&p, &Apply { global_dir: b.clone(), password: password.into(), vault: &vb, projects_root: String::new(), home: dir.join("home"), clone_repos: false });
        assert!(go("yanlış parola").unwrap_err().to_string().contains("Wrong password")); assert_eq!(fs::read_to_string(b.join("agents/coder.md")).unwrap(), "mine"); assert!(!b.join("telegram.json").exists());
        let done = go("doğru parola").unwrap(); let servers = read_json(&b.join("servers.json")).unwrap(); let l = servers.as_array().unwrap(); assert_eq!(l.iter().map(|x| s(&x["id"])).collect::<Vec<_>>(), ["mine", "s1"]); assert_eq!(vb.open(&s(&l[1]["secret"])).unwrap(), "p4ssw0rd-one"); assert_eq!(fs::read_to_string(s(&l[1]["key"])).unwrap(), "PRIVATE-KEY-9");
        assert_eq!(read_json(&b.join("telegram.json")).unwrap()["token"], "tg-secret-77"); assert_eq!(read_json(&b.join("remote.json")).unwrap()["share"], false); assert_eq!(done["local"], json!({ "dispatch.lang": "tr" }));
        assert_eq!(fs::read_to_string(b.join("agents/coder.md")).unwrap(), "Çalışkan coder"); assert_eq!(fs::read_to_string(b.join("agents/coder.md.bak")).unwrap(), "mine");
        let m = fs::read_to_string(b.join("memory/global.jsonl")).unwrap(); assert!(m.contains(r#"["old","new"]"#) && m.contains("not json, kept"), "{m}"); let _ = fs::remove_dir_all(&dir);
    }
    #[test] fn a_file_that_is_not_ours_or_too_new_says_so() {
        let made = |m: Value| zip::write(&[("dispatch.json".into(), m.to_string().into_bytes())]).unwrap(); let say = |b: &[u8]| open(b).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(!say(b"hello").is_empty()); assert!(say(&made(json!({ "format": "x" }))).contains("not a Dispatch settings file")); assert!(say(&made(json!({ "format": "dispatch-pack" }))).contains("workspace pack")); assert!(say(&made(json!({ "format": FORMAT, "version": 99 }))).contains("newer Dispatch")); assert!(say(&made(json!({ "format": FORMAT, "version": 1 }))).contains("damaged"));
    }
}
