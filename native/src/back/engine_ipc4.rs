//! The engine's calls for the Tools page (ComfyUI, VoiceStudio, Blender, Unreal, the market, install consoles), Bellyflop's
//! page, voice typing, the code index, the shared outputs gallery and the boss's `dispatch tool` commands.
use super::{bellyflop, code_index, engine::{Engine, Reply}, goggles, js, market, tools};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::Path, sync::{Arc, Mutex}};

fn s(v: &Value) -> String { js::text(v) }
fn arg(a: &Value, i: usize) -> Value { a.get(i).cloned().unwrap_or(Value::Null) }
fn go(reply: Reply, f: impl FnOnce() -> Result<Value> + Send + 'static) { std::thread::spawn(move || reply(f())); }
fn base(f: &str) -> String { Path::new(f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }

/// What runs for the outputs gallery: watchers and the ComfyUI jobs being followed.
#[derive(Default)]
pub struct Gallery { pub watchers: Vec<notify::RecommendedWatcher>, pub comfy: HashMap<String, (std::collections::HashSet<String>, comfy_listener::L)>, pub waiting: Arc<Mutex<HashMap<String, std::time::Instant>>> }
pub mod comfy_listener { pub type L = super::super::comfy_live::Listener; }

impl Engine {
    // ── The code index ──
    pub fn start_code_index(&mut self) {
        if self.workspace.is_empty() || self.needs_folder { return }
        self.code_index = None;
        match code_index::CodeIndex::start(&self.workspace, &self.indexing()) { Ok(c) => self.code_index = Some(c), Err(e) => eprintln!("Code index stopped for {}; the app goes on without it: {e}", self.workspace) }
    }
    pub fn apply_indexing(&mut self, ix: &Value) {
        if !self.workspace.is_empty() && !self.needs_folder { self.start_code_index(); }
        let key = format!("engine-{}", self as *const _ as usize);
        if super::files::watching(&key) { let me = self.me.clone(); super::files::watch(Path::new(&self.workspace), &key, ix, move |b| me.post(move |e| e.notify("files-changed", b.into()))); }
    }
    // ── Outputs: tools log their results in outputs.jsonl; files agents save under .dispatch/outputs/<agent>/ are logged too ──
    pub fn append_output(&self, mut event: Value) {
        let f = self.dot().join("outputs.jsonl"); let _ = fs::create_dir_all(self.dot());
        let mut v = json!({ "time": js::now() }); if let Some(o) = event.as_object_mut() { v.as_object_mut().unwrap().extend(std::mem::take(o)); }
        if let Ok(mut h) = fs::OpenOptions::new().append(true).create(true).open(f) { use std::io::Write; let _ = writeln!(h, "{v}"); }
    }
    fn comfy_done(&mut self, id: &str) { let done: Vec<String> = self.gallery.comfy.iter_mut().filter_map(|(c, (ids, _))| (ids.remove(id) && ids.is_empty()).then(|| c.clone())).collect(); for c in done { self.gallery.comfy.remove(&c); } }
    fn track_comfy(&mut self, items: &[Value]) {
        for e in items {
            if e["kind"] != "job" || e["tool"] != "comfyui" || !js::truthy(&e["id"]) { continue } let id = s(&e["id"]);
            if e["status"] != "queued" { self.comfy_done(&id); continue }
            if !js::truthy(&e["client"]) || js::now() - e["time"].as_i64().unwrap_or(0) > 2 * 3600 * 1000 { continue } let client = s(&e["client"]);
            if !self.gallery.comfy.contains_key(&client) {
                let url = s(&tools::comfy_config()["url"]); if url.is_empty() { continue } let me = self.me.clone();
                let l = super::comfy_live::listen(&url, &client, move |ev: Value| { let done = ev["done"] == json!(true); let id = s(&ev["id"]); me.post(move |e| { e.notify("comfy:live", ev); if done { e.comfy_done(&id); } }) });
                self.gallery.comfy.insert(client.clone(), (Default::default(), l));
            }
            self.gallery.comfy.get_mut(&client).unwrap().0.insert(id);
        }
    }
    fn outputs_changed(&mut self) { let items = self.read_outputs(true); if !items.is_empty() { self.notify("outputs", items.clone().into()); self.track_comfy(&items); } }
    fn log_agent_file(&self, file: &str) {
        let logged = js::read_text(&self.dot().join("outputs.jsonl")).unwrap_or_default(); let quoted = serde_json::to_string(file).unwrap(); if logged.contains(&quoted[1..quoted.len() - 1]) { return }
        let Ok(m) = fs::metadata(file) else { return }; let root = self.dot().join("outputs"); let rel = Path::new(file).strip_prefix(&root).map(|r| r.to_path_buf()).unwrap_or_default();
        let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let mut ev = json!({ "tool": "agent", "kind": "file", "file": file, "size": m.len() }); if parts.len() > 1 { ev["agent"] = parts[0].clone().into(); } self.append_output(ev);
    }
    pub fn watch_tools(&mut self) {
        use notify::Watcher; self.gallery.watchers.clear(); if self.workspace.is_empty() { return }
        let era = self.era_no; let me = self.me.clone(); let file = self.dot().join("outputs.jsonl"); let _ = fs::create_dir_all(self.dot());
        if let Ok(mut w) = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| { if ev.is_ok_and(|e| e.paths.iter().any(|p| p.file_name().is_some_and(|n| n == "outputs.jsonl"))) { me.post(move |e| if e.era_no == era { e.outputs_changed() }); } }) { if w.watch(&self.dot(), notify::RecursiveMode::NonRecursive).is_ok() { self.gallery.watchers.push(w); } }
        let _ = file; let items = self.read_outputs(true); self.track_comfy(&items);
        // The shared gallery: a new file counts once it stopped changing for 2.5 s.
        let root = self.dot().join("outputs"); let _ = fs::create_dir_all(&root); let me = self.me.clone(); let waiting = self.gallery.waiting.clone(); let r2 = root.clone();
        if let Ok(mut w) = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| { let Ok(ev) = ev else { return }; for p in ev.paths {
            let Ok(rel) = p.strip_prefix(&r2) else { continue }; let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect(); if parts.len() > 7 || parts.iter().any(|x| x.starts_with('.')) { continue }
            let key = p.to_string_lossy().into_owned(); let at = std::time::Instant::now(); waiting.lock().unwrap().insert(key.clone(), at); let (w2, me) = (waiting.clone(), me.clone());
            std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(2500)); if w2.lock().unwrap().get(&key) != Some(&at) { return } w2.lock().unwrap().remove(&key);
                let Ok(m) = fs::metadata(&key) else { return }; let young = m.created().ok().and_then(|c| c.elapsed().ok()).is_some_and(|d| d.as_secs() < 600); if m.is_file() && young { me.post(move |e| if e.era_no == era { e.log_agent_file(&key) }); } });
        } }) { if w.watch(&root, notify::RecursiveMode::Recursive).is_ok() { self.gallery.watchers.push(w); } }
        // ComfyUI's models folder: a model that came in is logged.
        let app = s(&tools::comfy_config()["layout"]["app"]); if app.is_empty() { return } let dir = Path::new(&app).join("models"); let me = self.me.clone(); let waiting = self.gallery.waiting.clone();
        if let Ok(mut w) = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| { let Ok(ev) = ev else { return }; for p in ev.paths {
            let n = p.to_string_lossy().into_owned(); if regex::Regex::new(r"\.part$|_temp_|^\.|[\\/]\.").unwrap().is_match(&n) || !regex::Regex::new(r"(?i)\.(safetensors|ckpt|pt|pth|bin|gguf|onnx)$").unwrap().is_match(&n) { continue }
            let at = std::time::Instant::now(); waiting.lock().unwrap().insert(n.clone(), at); let (w2, me) = (waiting.clone(), me.clone());
            std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(1500)); if w2.lock().unwrap().get(&n) != Some(&at) { return } w2.lock().unwrap().remove(&n);
                let Ok(m) = fs::metadata(&n) else { return }; if !m.is_file() || m.created().ok().and_then(|c| c.elapsed().ok()).is_none_or(|d| d.as_secs() > 120) { return } let size = m.len(); me.post(move |e| if e.era_no == era { e.append_output(json!({ "tool": "comfyui", "kind": "model", "file": n, "size": size })) }); });
        } }) { if w.watch(&dir, notify::RecursiveMode::Recursive).is_ok() { self.gallery.watchers.push(w); } }
    }
    /// An install (or uninstall) console: PowerShell in a terminal the Tools page shows.
    fn console(&mut self, name: &str, script: String, done: impl FnOnce(&mut Engine, i64) + Send + 'static) -> Result<()> {
        let (shell, args) = if cfg!(windows) { ("powershell.exe", vec!["-NoProfile".into(), "-Command".into(), script]) } else { ("/bin/zsh", vec!["-lc".into(), script]) };
        self.side_terminal(name, shell, args, &js::home().to_string_lossy(), vec![], false, "", None, done, None)
    }
    fn custom_list(&self) -> Vec<Value> { self.host.custom_tools().map(|c| c.list()).unwrap_or_default() }

    pub fn call4(&mut self, channel: &str, a: &Value, reply: Reply) -> Option<Reply> {
        let r: Result<Value> = (|| Ok(match channel {
            "tools:file" => tools::tool_file(&s(&arg(a, 0)), &self.whisper_status()).map_or(Value::Null, |f| base(&f).into()),
            "tools:reveal" => match tools::tool_file(&s(&arg(a, 0)), &self.whisper_status()) { Some(f) => { self.host.reveal(&f); true.into() } None => false.into() },
            "tools:start" => { tools::comfy_start(false)?; true.into() }
            "tools:stop" => tools::comfy_stop().into(),
            "tools:voice-start" => tools::voice_start()?.into(),
            "tools:blender-start" => tools::blender_start()?.into(),
            "tools:unreal-enable" => tools::unreal_enable()?.into(),
            "tools:unreal-disable" => tools::unreal_disable()?.into(),
            "tools:unreal-open" => tools::unreal_open()?.into(),
            "tools:can-uninstall" => ["comfyui", "voicestudio", "rustxng", "ddgs", "whisper", "whisper-fp", "qwen-asr", "blender"].iter().map(|id| (id.to_string(), Value::Bool(tools::can_uninstall(id)))).collect::<serde_json::Map<_, _>>().into(),
            "tools:voice-choose" => match self.host.choose_file(if cfg!(windows) { "VoiceStudio.exe" } else { "VoiceStudio.app" }, &[("VoiceStudio", &[if cfg!(windows) { "exe" } else { "app" }])], None) { Some(f) => { tools::set_voice_exe(&f)?; f.into() } None => Value::Null },
            "tools:blender-choose" => match self.host.choose_file(if cfg!(windows) { "blender.exe" } else { "Blender.app" }, &[("Blender", &[if cfg!(windows) { "exe" } else { "app" }])], None) { Some(f) => { tools::set_blender_exe(&f)?; f.into() } None => Value::Null },
            "tools:unreal-choose" => match self.host.choose_file("Unreal project", &[("Unreal project", &["uproject"])], None) { Some(f) => { tools::set_unreal_project(&f)?; f.into() } None => Value::Null },
            "tools:choose-path" => match self.host.choose_folder() { Some(f) => { tools::set_comfy_path(&f)?; self.watch_tools(); f.into() } None => Value::Null },
            "tools:install" => {
                let id = if js::truthy(&arg(a, 0)) { s(&arg(a, 0)) } else { "comfyui".into() }; let uninstall = arg(a, 1) == "uninstall";
                let w = self.host.whisper(); let script = if uninstall { tools::tool_uninstall(&id, &move || { if let Some(w) = &w { w.stop(); } })? } else { tools::tool_install(&id)? };
                let Some(script) = script else { bail!("Unknown tool: {id}") };
                let name = format!("tool-{id}-{}", if uninstall { "uninstall" } else { "install" }); let (i2, n2) = (id.clone(), name.clone());
                self.console(&name, script, move |e, code| { e.watch_tools(); e.notify("tool:done", json!({ "id": i2, "exitCode": code, "name": n2 })); })?; name.into()
            }
            "market:install" => {
                let id = s(&arg(a, 0)); let m = market::Market::new(&self.global_dir()); let Some(t) = m.catalog().into_iter().find(|x| x["id"] == id) else { bail!("Not in the market: {id}") };
                if let Some(own) = self.custom_list().into_iter().find(|x| x["id"] == t["id"]) && !m.managed(&s(&own["cwd"])) { bail!("{} is already set up from {}.", s(&t["name"]), s(&own["cwd"])) }
                let name = format!("market-{}", s(&t["id"])); let (t2, n2) = (t.clone(), name.clone()); let ct = self.host.custom_tools();
                self.console(&name, m.script(&t), move |e, code| {
                    if code == 0 && let Some(ct) = &ct { let tid = s(&t2["id"]); let r = (|| -> Result<()> { ct.stop(&tid); ct.save(&market::Market::new(&e.global_dir()).entry(&t2))?; ct.start(&tid, false)?; Ok(()) })(); if let Err(x) = r { e.terminal_out(&n2, &format!("\r\n{x}\r\n")); } }
                    e.notify("tool:done", json!({ "id": t2["id"], "exitCode": code, "name": n2 }));
                })?; name.into()
            }
            "market:remove" => { let id = s(&arg(a, 0)); let Some(ct) = self.host.custom_tools() else { return Ok(false.into()) }; let Some(own) = ct.list().into_iter().find(|x| x["id"] == id) else { return Ok(false.into()) }; ct.remove(&s(&own["id"]))?; let m = market::Market::new(&self.global_dir()); if m.managed(&s(&own["cwd"])) { m.remove_folder(&s(&own["id"]))?; } true.into() }
            "bellyflop:get" => json!({ "settings": bellyflop::get(), "models": self.local.list().iter().map(|i| { let m = s(&i["model"]); let l = self.local.label(&m); json!({ "model": m, "name": if l.is_empty() { i["name"].clone() } else { l.into() }, "group": if js::truthy(&i["name"]) { i["name"].clone() } else { json!("Local AI") }, "local": super::local_ai::is_local(&s(&i["baseURL"])) }) }).collect::<Vec<_>>() }),
            "bellyflop:set" => { let p = arg(a, 0); let r = bellyflop::set(&self.local, &p)?; if p.get("live").is_some() || p.get("mic").is_some() { self.host.register_voice_key(); } r }
            "bellyflop:goggles" => {
                let all = goggles::sources(); let act = s(&arg(a, 0));
                if act == "download" { let ai = self.local.clone(); std::thread::spawn(move || match goggles::ensure(&goggles::sources()) { Ok(()) => { if bellyflop::get()["goggles"] == "off" { let _ = bellyflop::set(&ai, &json!({ "goggles": "auto" })); } } Err(e) => eprintln!("[goggles] {e}") }); }
                if act == "remove" { bellyflop::set(&self.local, &json!({ "goggles": "off" }))?; goggles::remove(&all)?; }
                goggles::status(&all)
            }
            "voice:status" => { let mut st = self.whisper_status(); let u = self.ui(); st["lang"] = u.get("voiceLang").cloned().unwrap_or(json!("tr")); st["mic"] = u.get("voiceMic").cloned().unwrap_or(json!("")); st["shortcut"] = super::voice_key::of(&Value::from(u)).into(); st["shortcutOk"] = self.host.voice_key_ok().into(); st }
            "indexing:get" | "indexing:set" => {
                let ix = if channel == "indexing:set" { let n = super::skip_dirs::normalize(&arg(a, 0)); let mut u = self.ui(); u.insert("indexing".into(), n.clone()); fs::create_dir_all(self.global_dir())?; fs::write(self.ui_file(), serde_json::to_string_pretty(&Value::from(u))?)?; self.apply_indexing(&n); n } else { self.indexing() };
                let skipped = if !self.workspace.is_empty() && !self.needs_folder { super::skip_dirs::explain(Path::new(&self.workspace), &ix) } else { vec![] };
                let mut v = ix; v["skipped"] = skipped.into(); v
            }
            _ => return Err(anyhow!("\u{0}")),
        }))();
        match r { Err(e) if e.to_string() == "\u{0}" => {} r => { reply(r); return None } }
        let a = a.clone();
        match channel {
            "tools:status" => go(reply, || Ok(tools::comfy_status())),
            "tools:voice-status" => go(reply, || Ok(tools::voice_status())),
            "tools:blender-status" => go(reply, || Ok(tools::blender_status())),
            "tools:unreal-status" => go(reply, || Ok(tools::unreal_status())),
            "market:list" => { let mine = self.custom_list(); let g = self.global_dir(); go(reply, move || { let m = market::Market::new(&g); Ok(m.with_pictures().into_iter().map(|mut t| { let own = mine.iter().find(|x| x["id"] == t["id"]); t["installed"] = own.is_some().into(); t["managed"] = own.is_some_and(|o| m.managed(&s(&o["cwd"]))).into(); t }).collect::<Vec<_>>().into()) }) }
            "bellyflop:test" => {
                let Some(bf) = self.host.bellyflop() else { reply(Err(anyhow!("Bellyflop is not available here."))); return None };
                let Some(png) = self.host.capture() else { reply(Err(anyhow!("Could not take a picture of the window."))); return None };
                go(reply, move || {
                    let img = image::load_from_memory(&png)?; let small = if img.width() > 1280 { img.resize(1280, u32::MAX, image::imageops::FilterType::Triangle) } else { img };
                    let mut out = std::io::Cursor::new(Vec::new()); small.write_to(&mut out, image::ImageFormat::Png)?; use base64::Engine as _;
                    let t = std::time::Instant::now(); let model = s(&arg(&a, 0)); let provider = s(&arg(&a, 1));
                    let mut r = bf.see(&json!({ "image": base64::engine::general_purpose::STANDARD.encode(out.into_inner()), "question": "Which app is this, and what is the main thing on screen? Answer in one sentence.", "width": small.width(), "height": small.height() }), Some(&model), Some(&provider))?;
                    r["ms"] = (t.elapsed().as_millis() as i64).into(); Ok(r)
                })
            }
            "voice:warm" => { let Some(w) = self.host.whisper() else { reply(Err(anyhow!("Voice typing is not available here."))); return None }; let lang = self.voice_lang(); let e = self.voice_engine(); go(reply, move || { w.ensure(super::whisper::Engine::pick(&e), &lang)?; Ok(true.into()) }) }
            "voice:transcribe" => {
                let Some(w) = self.host.whisper() else { reply(Err(anyhow!("Voice typing is not available here."))); return None }; let lang = self.voice_lang();
                let wav: Vec<u8> = match arg(&a, 0) { Value::Array(l) => l.iter().map(|x| x.as_u64().unwrap_or(0) as u8).collect(), Value::String(b) => { use base64::Engine as _; base64::engine::general_purpose::STANDARD.decode(b).unwrap_or_default() } Value::Object(o) if o.get("__bin").is_some_and(Value::is_string) => { use base64::Engine as _; base64::engine::general_purpose::STANDARD.decode(o["__bin"].as_str().unwrap_or("")).unwrap_or_default() } Value::Object(o) => o.get("data").and_then(Value::as_array).map(|l| l.iter().map(|x| x.as_u64().unwrap_or(0) as u8).collect()).unwrap_or_default(), _ => vec![] };
                let e = self.voice_engine(); go(reply, move || Ok(w.transcribe(&wav, super::whisper::Engine::pick(&e), &lang)?.into()))
            }
            _ => return Some(reply),
        }
        None
    }
    fn voice_lang(&self) -> String { self.ui().get("voiceLang").and_then(Value::as_str).unwrap_or("tr").to_string() }
    fn whisper_status(&self) -> Value { self.host.whisper().map(|w| w.status(&self.voice_engine())).unwrap_or(json!({})) }
    fn voice_engine(&self) -> String { self.ui().get("voiceEngine").and_then(Value::as_str).unwrap_or("whisper").to_string() }
    /// dispatch tool list|start|stop|restart|log: the boss runs the user's custom tools when one hangs or errors.
    pub fn handle_tool(&mut self, msg: &Value) {
        let req: Value = serde_json::from_str(&s(&msg["text"])).unwrap_or(json!({})); let id = s(&msg["id"]); let from = s(&msg["from"]);
        let r: Result<Option<String>> = (|| {
            let Some(ct) = self.host.custom_tools() else { bail!("Custom tools are not available here.") };
            if !["boss", "user", "you"].contains(&from.as_str()) { bail!("Only the boss manages tools; tell the boss what is wrong.") }
            let items = ct.list(); let want = s(&req["id"]).to_lowercase();
            if req["action"] == "list" { return Ok(Some(if items.is_empty() { "No custom tools.".into() } else { items.iter().map(|t| format!("{}: {} - {}", s(&t["id"]), s(&t["name"]), if !js::truthy(&t["command"]) { "note only".to_string() } else if js::truthy(&t["running"]) { format!("running since {}", s(&t["startedAt"])) } else if !t["exitCode"].is_null() { format!("stopped (exit code {})", js::lit(t.get("exitCode"))) } else { "stopped".into() })).collect::<Vec<_>>().join("\n") })) }
            let Some(t) = items.iter().find(|x| s(&x["id"]) == want).or_else(|| items.iter().find(|x| s(&x["name"]).to_lowercase() == want)).cloned() else { bail!("No tool \"{}\". Run dispatch tool list.", s(&req["id"])) };
            let (tid, name) = (s(&t["id"]), s(&t["name"]));
            Ok(Some(match s(&req["action"]).as_str() {
                "log" => { let n = super::small::number(&req["lines"]); let l = ct.tail(&tid, if n.is_finite() && n != 0. { n as i64 } else { 40 }); if l.is_empty() { "(empty log)".into() } else { l } }
                "stop" => { ct.stop(&tid); format!("{name} stopped.") }
                "start" => { ct.start(&tid, false)?; format!("{name} started. Check it with dispatch tool log {tid}.") }
                "restart" => { let me = self.me.clone(); std::thread::spawn(move || { ct.stop_quiet(&tid); std::thread::sleep(std::time::Duration::from_millis(1500)); let out = match ct.start(&tid, false) { Ok(_) => format!("{name} restarted. Check it with dispatch tool log {tid}."), Err(e) => format!("ERROR: {e}") }; me.post(move |e| e.reply_schedule(&id, &out)); }); return Ok(None) }
                _ => bail!("usage: dispatch tool list | start|stop|restart|log <id>"),
            }))
        })();
        match r { Ok(Some(t)) => self.reply_schedule(&s(&msg["id"]), &t), Ok(None) => {} Err(e) => self.reply_schedule(&s(&msg["id"]), &format!("ERROR: {e}")) }
    }
}
