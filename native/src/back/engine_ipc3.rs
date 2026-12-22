//! The engine's calls for the Files panel and editor, chat media and attachments, outputs, the music scene, the side chat and the
//! tool market.
use super::{chat_image, engine::{Engine, Reply}, files, js, lint, lsp, market, media, side_chat};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::{fs, path::Path, sync::Arc};

fn s(v: &Value) -> String { js::text(v) }
fn arg(a: &Value, i: usize) -> Value { a.get(i).cloned().unwrap_or(Value::Null) }
fn enc(t: &str) -> String { t.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }
fn go(reply: Reply, f: impl FnOnce() -> Result<Value> + Send + 'static) { std::thread::spawn(move || reply(f())); }
fn inside(root: &str, file: &str) -> bool { !root.is_empty() && js::full(file).to_lowercase().starts_with(&(js::full(root).to_lowercase() + "\\")) }

impl Engine {
    fn ws(&self) -> &Path { Path::new(&self.workspace) }
    pub fn indexing(&self) -> Value { super::skip_dirs::normalize(self.ui().get("indexing").unwrap_or(&Value::Null)) }
    pub fn chat_roots(&self) -> Vec<String> { let mut l = vec![self.dot().to_string_lossy().into_owned()]; let r = js::text(&super::tools::comfy_config()["layout"]["root"]); if !r.is_empty() { l.push(r); } l }
    fn outputs_dir(&self) -> std::path::PathBuf { self.dot().join("outputs") }
    fn outputs_file(&self) -> std::path::PathBuf { self.dot().join("outputs.jsonl") }
    pub fn read_outputs(&mut self, only_new: bool) -> Vec<Value> {
        let lines: Vec<String> = js::read_text(&self.outputs_file()).map(|t| t.split('\n').filter(|l| !l.is_empty()).map(String::from).collect()).unwrap_or_default();
        let start = if only_new { self.outputs_offset.min(lines.len()) } else { 0 }; self.outputs_offset = lines.len();
        lines[start..].iter().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }
    fn lsp_hub(&mut self) -> Arc<lsp::Lsp> {
        if let Some(l) = &self.lsp { return l.clone() }
        let (a, b) = (self.me.clone(), self.me.clone());
        let l = Arc::new(lsp::Lsp::new(Arc::new(move |d| a.post(move |e| e.notify("lsp-diagnostics", d))), Arc::new(move |st: Value| { let v = json!({ "lang": st["lang"], "text": st["text"] }); b.post(move |e| e.notify("lsp-status", v)) }), super::lsp_servers::CLANGD_RELEASES));
        self.lsp = Some(l.clone()); l
    }
    fn side_chat(&mut self) -> Arc<side_chat::SideChat> {
        if let Some(c) = &self.side { return c.clone() }
        let me = self.me.clone();
        let c = Arc::new(side_chat::SideChat::new(Arc::new(|cmd: &str| { let r = super::providers::resolve_command(cmd)?; Ok((r.file, r.args)) }), Arc::new(move |v: Value| { let ch = s(&v["channel"]); let val = v["value"].clone(); me.post(move |e| e.notify(if ch.is_empty() { "side:update" } else { &ch }, val)) })));
        self.side = Some(c.clone()); c
    }
    fn side_custom(&self) -> Option<side_chat::Custom> {
        let st = side_chat::SideChat::state_now(); let p = s(&st["provider"]); if p != "local" && !p.starts_with("local:") { return None }
        let item = self.local.read(&s(&st["model"]))?;
        let codex = super::local_ai::LocalAi::via_codex(&item).then(|| { let k = self.local.api_key(&s(&item["model"])); (self.local.codex_args(&item), super::local_ai::PROVIDER_ENV.to_string(), if k.is_empty() { "none".into() } else { k }) });
        Some(side_chat::Custom { model: s(&item["model"]), config: self.local.env_config(&item, None), codex })
    }

    pub fn call3(&mut self, channel: &str, a: &Value, reply: Reply) -> Option<Reply> {
        let r: Result<Value> = (|| Ok(match channel {
            "files:read" => files::read(self.ws(), &s(&arg(a, 0)))?,
            "files:write" => super::activity::num(files::write(self.ws(), &s(&arg(a, 0)), &s(&arg(a, 1)))?),
            "files:media" => {
                let Some(info) = chat_image::workspace_media(&files::resolve(self.ws(), &js::lit(a.get(0)))?.to_string_lossy(), &self.workspace) else { return Ok(Value::Null) };
                json!({ "kind": info["kind"], "size": info["size"], "url": format!("dispatch-media://workspace?path={}&v={}", enc(&s(&info["path"])), info["mtime"].as_f64().unwrap_or(0.).round() as i64) }) // later (remote): data URL for another computer
            }
            "files:import" => {
                let Some(items) = arg(a, 1).as_array().cloned() else { bail!("Nothing to copy") };
                let root = files::resolve(self.ws(), &if js::truthy(&arg(a, 0)) { s(&arg(a, 0)) } else { ".".into() })?; let mut tops: std::collections::HashMap<String, String> = Default::default(); let mut n_out = 0;
                for it in items {
                    let name = js::lit(it.get("name")); let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty() && *p != "." && *p != "..").collect(); if parts.is_empty() { continue }
                    if !tops.contains_key(parts[0]) { let mut top = parts[0].to_string(); let mut n = 1; let ext = js::ext(&top); let stem = top[..top.len() - ext.len()].to_string(); while root.join(&top).exists() { top = format!("{stem} copy{}{ext}", if n > 1 { format!(" {n}") } else { String::new() }); n += 1; } tops.insert(parts[0].into(), top); }
                    let mut file = root.join(&tops[parts[0]]); for p in &parts[1..] { file = file.join(p); }
                    if !file.starts_with(&root) { continue }
                    if let Some(d) = file.parent() { fs::create_dir_all(d)?; }
                    if it["data"].is_null() { fs::create_dir_all(&file)?; } else { let bytes: Vec<u8> = match &it["data"] { Value::Array(l) => l.iter().map(|x| x.as_u64().unwrap_or(0) as u8).collect(), Value::String(b) => { use base64::Engine as _; base64::engine::general_purpose::STANDARD.decode(b).unwrap_or_default() } _ => vec![] }; fs::write(&file, bytes)?; }
                    n_out += 1;
                }
                n_out.into()
            }
            "files:watch" => { let key = format!("engine-{}", self as *const _ as usize); if js::truthy(&arg(a, 0)) { let me = self.me.clone(); files::watch(self.ws(), &key, &self.indexing(), move |b| me.post(move |e| e.notify("files-changed", b.into()))); } else { files::unwatch(&key); } true.into() }
            "files:reveal" => { let f = files::resolve(self.ws(), &s(&arg(a, 0)))?; self.host.reveal(&f.to_string_lossy()); true.into() }
            "files:act" => {
                let list: Vec<String> = arg(a, 1).as_array().into_iter().flatten().map(|x| js::lit(Some(x))).collect(); let fulls: Vec<String> = list.iter().map(|r| files::resolve(self.ws(), r).map(|p| p.to_string_lossy().into_owned())).collect::<Result<_>>()?; if fulls.is_empty() { return Ok(json!([])) }
                let base = |f: &str| Path::new(f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                match s(&arg(a, 0)).as_str() {
                    "reveal" => self.host.reveal(&fulls[0]), "open" => for f in &fulls { self.host.open_path(f) },
                    "copy-path" => self.host.clipboard(&fulls.join("\n")), "copy-rel" => self.host.clipboard(&list.iter().map(|r| r.replace('\\', "/")).collect::<Vec<_>>().join("\n")),
                    "copy-name" => self.host.clipboard(&fulls.iter().map(|f| base(f)).collect::<Vec<_>>().join("\n")),
                    "trash" => return Ok(list.iter().zip(&fulls).filter(|(_, f)| !self.host.trash(f)).map(|(r, _)| Value::from(r.clone())).collect::<Vec<_>>().into()),
                    _ => {}
                }
                json!([])
            }
            "files:context" => Value::Null, // later (window): the native right-click menu belongs to the window now
            "lsp:open" => json!(self.lsp_hub().open(&s(&arg(a, 0)), &self.workspace, &s(&arg(a, 1)), &js::text(&arg(a, 2)))?),
            "lsp:change" => { let v = { let n = super::small::number(&arg(a, 2)); if n.is_finite() && n != 0. { json!(n as i64) } else { json!(1) } }; json!(self.lsp_hub().change(&s(&arg(a, 0)), &self.workspace, &s(&arg(a, 1)), &v, &js::text(&arg(a, 3)))?) }
            "lsp:close" => json!(self.lsp_hub().close(&s(&arg(a, 0)), &self.workspace, &s(&arg(a, 1)))?),
            "lsp:c-options" => self.lsp_hub().c_options(&self.workspace, &s(&arg(a, 0)))?,
            "lsp:c-choose" => json!(self.lsp_hub().c_choose(&self.workspace, &s(&arg(a, 0)), &s(&arg(a, 1)))?),
            // ── Chat media ──
            "chat:image" => chat_image::image_data(&s(&arg(a, 0)), &self.chat_roots()).map_or(Value::Null, Value::from),
            "chat:media" => match chat_image::info(&s(&arg(a, 0)), &self.chat_roots()) { Some(i) => json!({ "kind": i["kind"], "url": format!("dispatch-media://local?path={}", enc(&s(&i["path"]))) }), None => Value::Null },
            "chat:diagram" => chat_image::diagram(&s(&arg(a, 0)), &self.chat_roots()).unwrap_or(Value::Null),
            "chat:open-diagram" => match chat_image::diagram(&s(&arg(a, 0)), &self.chat_roots()) { Some(d) => { self.host.open_path(&s(&d["path"])); true.into() } None => false.into() },
            "chat:open-image" => match chat_image::info(&s(&arg(a, 0)), &self.chat_roots()).filter(|i| i["kind"] == "image") { Some(i) => { self.host.open_path(&s(&i["path"])); true.into() } None => false.into() },
            "chat:open-path" => {
                let t = s(&arg(a, 0)); if regex::Regex::new(r"^[\\/]{2}").unwrap().is_match(&t) { return Ok(json!({ "missing": true })) }
                let full = js::resolve(&self.workspace, &t); let Ok(m) = fs::metadata(&full) else { return Ok(json!({ "missing": true })) };
                let rel = pathdiff(&self.workspace, &full);
                if !m.is_dir() && !rel.is_empty() && !rel.starts_with("..") && !js::is_absolute(&rel) { return Ok(json!({ "rel": rel.replace('\\', "/") })) }
                if m.is_dir() { self.host.open_path(&full) } else { self.host.reveal(&full) } json!({})
            }
            // ── Attachments: copies kept with the operation ──
            "attachments:save" => {
                let Some(op) = self.op_id() else { bail!("Start an operation before attaching files.") };
                let list = arg(a, 0); let Some(items) = list.as_array().filter(|l| l.len() <= 20) else { bail!("Attach up to 20 files at a time.") };
                let dir = self.operations_dir().join(op).join("attachments"); fs::create_dir_all(&dir)?; let mut saved: Vec<String> = vec![];
                let r = (|| -> Result<()> { for f in items {
                    let bytes: Vec<u8> = match &f["data"] { Value::Array(l) => l.iter().map(|x| x.as_u64().unwrap_or(0) as u8).collect(), Value::String(b) => { use base64::Engine as _; base64::engine::general_purpose::STANDARD.decode(b).unwrap_or_default() } Value::Object(o) => o.get("data").and_then(Value::as_array).map(|l| l.iter().map(|x| x.as_u64().unwrap_or(0) as u8).collect()).unwrap_or_default(), _ => vec![] };
                    if bytes.len() > 20 * 1024 * 1024 { bail!("Each attachment must be 20 MB or smaller.") }
                    let raw = regex::Regex::new(r"[\\/]").unwrap().replace_all(&js::lit(f.get("name")), "_").into_owned(); let base = Path::new(&raw).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let name = js::cut(&regex::Regex::new(r#"[<>:"|?*\x00-\x1f]"#).unwrap().replace_all(&base, "_"), 160).to_string(); let name = if name.is_empty() { "attachment".into() } else { name };
                    let to = dir.join(format!("{}-{name}", js::uuid())); fs::OpenOptions::new().write(true).create_new(true).open(&to).and_then(|mut h| std::io::Write::write_all(&mut h, &bytes))?; saved.push(to.to_string_lossy().into_owned());
                } Ok(()) })();
                if let Err(e) = r { for f in &saved { let _ = fs::remove_file(f); } return Err(e) }
                saved.into()
            }
            "attachments:preview" => {
                let Some((actual, name)) = self.sent_file(&s(&arg(a, 0))) else { return Ok(Value::Null) };
                if !regex::Regex::new(r"(?i)\.(png|jpe?g|webp|gif|bmp|ico)$").unwrap().is_match(&name) { return Ok(json!({ "name": name })) }
                let Ok(m) = fs::metadata(&actual) else { return Ok(Value::Null) }; if !m.is_file() || m.len() > 40 * 1024 * 1024 { return Ok(json!({ "name": name })) }
                match self.host.image_url(&actual, if js::truthy(&arg(a, 1)) { 2200 } else { 480 }) { Some(u) => json!({ "name": name, "image": u }), None => json!({ "name": name }) }
            }
            // ── Outputs ──
            "outputs:list" => {
                // The window asks every few seconds and the file grows to a megabyte: it is read again only when it changed.
                let now = fs::metadata(self.outputs_file()).ok().map(|m| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len()));
                if let (Some(n), Some((k, v))) = (now, &self.outputs_seen) && n == *k { return Ok(v.clone()) }
                let l = self.read_outputs(false); let v = Value::from(l[l.len().saturating_sub(300)..].to_vec()); self.outputs_seen = now.map(|n| (n, v.clone())); v
            }
            "outputs:preview" => { let f = js::full(&s(&arg(a, 0))); if !inside(&self.outputs_dir().to_string_lossy(), &f) || !regex::Regex::new(r"(?i)\.(png|jpe?g|webp|gif)$").unwrap().is_match(&f) { return Ok(Value::Null) } self.host.image_url(&f, 96).map_or(Value::Null, Value::from) }
            "outputs:reveal" => { let f = if js::truthy(&arg(a, 0)) { js::full(&s(&arg(a, 0))) } else { String::new() }; if !f.is_empty() && inside(&self.outputs_dir().to_string_lossy(), &f) && Path::new(&f).exists() { self.host.reveal(&f); return Ok(true.into()) } let d = self.outputs_dir(); let _ = fs::create_dir_all(&d); self.host.open_path(&d.to_string_lossy()); false.into() }
            // ── Music scene ──
            "media:watch" => { if let Some(stop) = self.media_stop.take() { stop(); } if js::truthy(&arg(a, 0)) { let me = self.me.clone(); let stop = MEDIA.watch(Arc::new(move |u: &Value| { let u = u.clone(); me.post(move |e| e.notify("media:update", u)) })); self.media_stop = Some(Box::new(stop)); } true.into() }
            "media:control" => MEDIA.send(&js::lit(a.get(0))).into(),
            // ── Side chat ──
            "side:state" => self.side_chat().state(),
            "side:stop" => { self.side_chat().stop(); Value::Null }
            "side:reset" => self.side_chat().reset(&json!({}))?,
            "side:choose" => { let c = if arg(a, 0).is_object() { arg(a, 0) } else { json!({}) }; self.side_chat().choose(&c)? }
            _ => return Err(anyhow!("\u{0}")),
        }))();
        match r { Err(e) if e.to_string() == "\u{0}" => {} r => { reply(r); return None } }
        let a = a.clone();
        match channel {
            // These run git or walk the whole project: on a thread of their own, so the agents' news never waits for them.
            "git:changes" => { let ws = self.workspace.clone(); go(reply, move || Ok(if ws.is_empty() { json!([]) } else { super::git::changes(Path::new(&ws)) })) }
            "files:list" => { let ws = self.workspace.clone(); go(reply, move || Ok(files::list(Path::new(&ws), &s(&arg(&a, 0)))?.into())) }
            "files:head" => { let ws = self.workspace.clone(); go(reply, move || Ok(files::head(Path::new(&ws), &s(&arg(&a, 0)))?.map_or(Value::Null, Value::from))) }
            "files:all" => { let (ws, skip) = (self.workspace.clone(), self.indexing()); go(reply, move || Ok(files::all(Path::new(&ws), &skip).into())) }
            "files:search" => { let (ws, skip) = (self.workspace.clone(), self.indexing()); go(reply, move || Ok(files::search(Path::new(&ws), &js::lit(a.get(0)), js::truthy(&arg(&a, 1)["exact"]), &skip).into())) }
            "files:lint" => { let (ws, rel, text) = (self.workspace.clone(), s(&arg(&a, 0)), js::text(&arg(&a, 1))); go(reply, move || Ok(lint::lint(Path::new(&ws), &rel, &text).unwrap_or_default().into())) }
            "lsp:resolve" => { let l = self.lsp_hub(); let ws = self.workspace.clone(); go(reply, move || l.resolve(&s(&arg(&a, 0)), &ws, &s(&arg(&a, 1)), &arg(&a, 2))) }
            "lsp:request" => { let m = s(&arg(&a, 1)); if !regex::Regex::new(r"^textDocument/(completion|hover|signatureHelp)$").unwrap().is_match(&m) { reply(Err(anyhow!("Not allowed"))); return None } let l = self.lsp_hub(); let ws = self.workspace.clone(); go(reply, move || l.request(&s(&arg(&a, 0)), &ws, &m, &s(&arg(&a, 2)), &arg(&a, 3))) }
            "side:ask" => { let c = self.side_chat(); let ws = self.workspace.clone(); let custom = self.side_custom(); let q = js::lit(a.get(0)); let q = if a.get(0).is_none_or(Value::is_null) { String::new() } else { q }; go(reply, move || Ok(c.ask(&q, &ws, custom.as_ref())?.into())) }
            _ => return Some(reply),
        }
        None
    }
    /// A file the user sent: a copy kept with the operation, or a file named in one of their messages.
    fn sent_file(&self, target: &str) -> Option<(String, String)> {
        let op = self.op_id()?; if !js::is_absolute(target) { return None }
        let actual = js::real(target)?; let dir = js::real(&self.operations_dir().join(op).join("attachments").to_string_lossy());
        if let Some(d) = dir && js::dirname(&actual) == d { let n = Path::new(&actual).file_name()?.to_string_lossy().into_owned(); return regex::Regex::new(r"(?i)^[a-f0-9-]{36}-").unwrap().is_match(&n).then(|| (actual.clone(), n.chars().skip(37).collect())) }
        self.sent_files.contains(&js::full(target).to_lowercase()).then(|| { let n = Path::new(&actual).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(); (actual, n) })
    }
}
static MEDIA: std::sync::LazyLock<media::Media> = std::sync::LazyLock::new(media::Media::new);
/// path.relative for two absolute paths.
pub fn pathdiff(from: &str, to: &str) -> String {
    let (f, t) = (js::full(from), js::full(to)); let fa: Vec<&str> = f.split(js::SEP).filter(|x| !x.is_empty()).collect(); let ta: Vec<&str> = t.split(js::SEP).filter(|x| !x.is_empty()).collect();
    if fa.first().map(|x| x.to_lowercase()) != ta.first().map(|x| x.to_lowercase()) { return t }
    let mut i = 0; while i < fa.len() && i < ta.len() && fa[i].eq_ignore_ascii_case(ta[i]) { i += 1; }
    let mut out: Vec<&str> = vec![".."; fa.len() - i]; out.extend(&ta[i..]); out.join(&js::SEP.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn folder() -> std::path::PathBuf { let d = std::env::temp_dir().join(js::uuid()); fs::create_dir_all(d.join(".dispatch")).unwrap(); d }
    /// The answer, and whether it was made on the thread that asked: that is where the engine lives.
    fn ask(e: &mut Engine, channel: &str, a: Value) -> (Value, bool) {
        let (tx, rx) = std::sync::mpsc::channel(); let here = std::thread::current().id();
        assert!(e.call3(channel, &a, Box::new(move |r| { let _ = tx.send((r.unwrap(), std::thread::current().id() == here)); })).is_none(), "{channel} is not known");
        rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap()
    }
    #[test] fn the_engine_does_not_wait_for_git_or_a_search() {
        let d = folder(); fs::write(d.join("not.txt"), "bir\nelma agaci\n").unwrap(); let (mut e, _) = super::super::engine::isolated_test_engine(&d, Default::default());
        for (channel, a) in [("git:changes", json!([])), ("files:list", json!(["."])), ("files:head", json!(["not.txt"])), ("files:all", json!([])), ("files:search", json!(["elma"]))] {
            let (v, here) = ask(&mut e, channel, a); assert!(!here, "{channel} holds the engine");
            if channel == "files:all" { assert_eq!(v, json!(["not.txt"])); } if channel == "files:search" { assert_eq!((v[0]["path"].as_str(), v[0]["line"].as_u64(), v.as_array().map(Vec::len)), (Some("not.txt"), Some(2), Some(1))); }
        }
        let _ = fs::remove_dir_all(d);
    }
    #[test] fn the_outputs_are_read_again_when_there_is_a_new_one() {
        use std::io::Write as _; let d = folder(); let (mut e, _) = super::super::engine::isolated_test_engine(&d, Default::default()); let f = d.join(".dispatch").join("outputs.jsonl");
        assert_eq!(ask(&mut e, "outputs:list", json!([])).0, json!([])); fs::write(&f, "{\"id\":\"a\"}\n").unwrap();
        for _ in 0..2 { assert_eq!(ask(&mut e, "outputs:list", json!([])).0, json!([{ "id": "a" }])); }
        writeln!(fs::OpenOptions::new().append(true).open(&f).unwrap(), "{{\"id\":\"b\"}}").unwrap(); assert_eq!(ask(&mut e, "outputs:list", json!([])).0, json!([{ "id": "a" }, { "id": "b" }]));
        fs::remove_file(&f).unwrap(); assert_eq!(ask(&mut e, "outputs:list", json!([])).0, json!([])); let _ = fs::remove_dir_all(d);
    }
}
