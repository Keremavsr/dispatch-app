//! The engine's calls for .dispatch packs: share a trained workspace or an agent as one file.
use super::{engine::{Engine, Reply}, js, pack, providers, repos, settings_move};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::{fs, path::Path, sync::{Arc, Mutex}};

fn s(v: &Value) -> String { js::text(v) }
fn arg(a: &Value, i: usize) -> Value { a.get(i).cloned().unwrap_or(Value::Null) }
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
static MOVES: std::sync::LazyLock<Mutex<std::collections::HashMap<String, Arc<settings_move::Pkg>>>> = std::sync::LazyLock::new(Default::default);
static CLONE_STATUS: std::sync::LazyLock<Mutex<serde_json::Map<String, Value>>> = std::sync::LazyLock::new(Default::default);
static CLONING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PACKS: std::sync::LazyLock<Mutex<std::collections::HashMap<String, (Arc<pack::Pack>, String)>>> = std::sync::LazyLock::new(Default::default);

impl Engine {
    pub fn connectors(&mut self) -> Arc<super::connectors::Hub> {
        if let Some((h, _)) = &self.connector_hub { return h.clone() }
        let host = self.host.clone(); let me = self.me.clone();
        let (h, l) = super::connectors::shared(&self.global_dir().join("connectors.json"), self.seal(), Box::new(move |u| host.open_url(u)), Box::new(move || me.post(|e| e.notify("connectors-changed", Value::Null))));
        self.connector_hub = Some((h.clone(), l)); h
    }
    fn pack_args(&self) -> pack::Args {
        let claude = self.account_for("claude", None).map(|x| s(&x["dir"])).filter(|d| !d.is_empty()).unwrap_or_else(|| self.user_home().join(".claude").to_string_lossy().into_owned());
        pack::Args { workspace: self.workspace.clone(), global_dir: self.global_dir().to_string_lossy().into_owned(), claude_home: claude }
    }
    fn open_pack_file(&self, file: &str) -> Result<Value> {
        if fs::metadata(file)?.len() > 300 * 1024 * 1024 { bail!("This pack is larger than 300 MB.") }
        let buffer = fs::read(file)?;
        if settings_move::peek(&buffer).is_some_and(|m| m["format"] == settings_move::FORMAT) { return Ok(json!({ "settingsFile": file })) }
        let p = pack::open(&buffer)?; let id = js::uuid(); let mut d = pack::describe(&p, &self.pack_args());
        PACKS.lock().unwrap().insert(id.clone(), (Arc::new(p), file.into()));
        let mut out = json!({ "id": id, "file": file }); if let Some(o) = d.as_object_mut() { out.as_object_mut().unwrap().extend(std::mem::take(o)); } Ok(out)
    }
    pub fn call5(&mut self, channel: &str, a: &Value, reply: Reply) -> Option<Reply> {
        if let Some(r) = self.vault_call(channel, a) { reply(r); return None }
        let g = self.global_dir();
        match channel {
            "move:scan" => { let root = js::lit(a.get(0)); if root.is_empty() { reply(Ok(json!([]))); return None } if !Path::new(&root).exists() { reply(Err(anyhow!("That folder is not on this computer."))); return None } std::thread::spawn(move || reply(Ok(Value::from(repos::scan(Path::new(&root)))))); return None }
            "move:import" => {
                let id = js::lit(a.get(0)); let Some(pkg) = MOVES.lock().unwrap().get(&id).cloned() else { reply(Err(anyhow!("Open the settings file again."))); return None };
                let seal = self.seal(); let (pw, root, clone) = (js::lit(a.get(1)), if js::truthy(&arg(a, 2)) { s(&arg(a, 2)) } else { String::new() }, arg(a, 3) != json!(false)); let home = self.user_home(); let me = self.me.clone();
                std::thread::spawn(move || {
                    let r = settings_move::apply(&pkg, &settings_move::Apply { global_dir: g.clone(), password: pw, vault: &seal, projects_root: root, home, clone_repos: clone });
                    let r = r.map(|r| { CLONE_STATUS.lock().unwrap().clear(); if js::truthy(&r["report"]["repos"]["root"]) { for row in settings_move::adopt_existing(&g, Path::new(&s(&r["report"]["repos"]["root"])), &r["report"]["repos"]["list"], &r["report"]["repos"]["tools"]) { CLONE_STATUS.lock().unwrap().insert(s(&row["path"]), row); } } MOVES.lock().unwrap().remove(&id); r });
                    me.post(move |e| { if r.is_ok() { super::engine_ipc2::PROVIDER_CHECKS.lock().unwrap().clear(); e.notify("custom-tools-changed", Value::Null); if !e.needs_folder { let _ = settings_move::apply_pending(&e.global_dir(), Path::new(&e.workspace), ""); } e.notify("connectors-changed", Value::Null); } reply(r) });
                });
                return None
            }
            "connectors:connect" | "connectors:check" => { let h = self.connectors(); let x = arg(a, 0); let check = channel == "connectors:check"; std::thread::spawn(move || reply(if check { Ok(h.check(&js::lit(Some(&x)))) } else { h.connect(&x) })); return None }
            "vpns:test" => {
                let seal = self.seal(); let (g2, v, th, tp) = (g.clone(), arg(a, 0), js::lit(a.get(1)), super::vault_tools::number(&arg(a, 2)));
                std::thread::spawn(move || { let all = super::servers::Servers::new(&g2.join("servers.json"), Some(&seal)).list(); reply(super::vpns::Vpns::new(&g2.join("vpns.json"), &seal, &g2).test(&v, &th, if tp.is_finite() { tp as u16 } else { 0 }, &all)) }); return None
            }
            "move:checklist" => {
                let Some(mut report) = js::read_json(&g.join("settings-import.json")).filter(|v| !v.is_null()) else { reply(Ok(Value::Null)); return None };
                let opts: Vec<(String, String, String, providers::Opts)> = providers::ALL.iter().map(|p| (p.id.to_string(), p.name.to_string(), p.install.to_string(), self.provider_opts(p.id, None))).collect();
                std::thread::spawn(move || {
                    let list: Vec<Value> = std::thread::scope(|sc| { let hs: Vec<_> = opts.iter().map(|(id, name, install, o)| sc.spawn(move || { let st = super::engine_ipc2::PROVIDER_CHECKS.lock().unwrap().get(id).filter(|x| js::now() - x.0 < 60000).map(|x| x.1.clone()).or_else(|| providers::Ctx::real().check(&|c| providers::resolve_command(c), id, o).ok()).unwrap_or(json!({ "installed": false, "auth": "n/a" })); json!({ "id": id, "name": name, "installed": js::truthy(&st["installed"]), "auth": st["auth"], "install": install }) })).collect(); hs.into_iter().map(|h| h.join().unwrap_or(Value::Null)).collect() });
                    let pending: Vec<Value> = settings_move::pending(&g).into_iter().map(|p| p["folder"].clone()).collect();
                    let git = if report["repos"]["list"].as_array().is_some_and(|l| !l.is_empty()) { repos::installed() } else { true };
                    let rt = if report["repos"]["tools"].as_array().is_some_and(|l| !l.is_empty()) { settings_move::repo_tools_state(&g, &report["repos"]["tools"]) } else { vec![] };
                    report["os"] = settings_move::PLATFORM.into(); report["providers"] = list.into(); report["pending"] = pending.into(); report["git"] = git.into(); report["clones"] = Value::Object(CLONE_STATUS.lock().unwrap().clone()); report["repoTools"] = rt.into(); reply(Ok(report))
                });
                return None
            }
            "move:clone" => {
                if CLONING.load(std::sync::atomic::Ordering::SeqCst) { reply(Err(anyhow!("Cloning is already running."))); return None }
                let rf = g.join("settings-import.json"); let Some(mut report) = js::read_json(&rf).filter(|r| js::truthy(&r["repos"])) else { reply(Err(anyhow!("Import a settings file first."))); return None };
                let root = if js::truthy(&arg(a, 1)) { s(&arg(a, 1)) } else { s(&report["repos"]["root"]) }; if root.is_empty() { reply(Err(anyhow!("Choose the folder for your projects first."))); return None }
                let want: Vec<String> = arg(a, 0).as_array().into_iter().flatten().map(|x| js::lit(Some(x))).collect(); let me = self.me.clone();
                CLONING.store(true, std::sync::atomic::Ordering::SeqCst);
                std::thread::spawn(move || {
                    let r = (|| -> Result<Value> {
                        if !repos::installed() { bail!("Install git first.") }
                        if s(&report["repos"]["root"]) != root { report["repos"]["root"] = root.clone().into(); fs::write(&rf, serde_json::to_string_pretty(&report)?)?; }
                        let list: Vec<Value> = report["repos"]["list"].as_array().into_iter().flatten().filter(|r| want.contains(&s(&r["path"]))).cloned().collect();
                        let me2 = me.clone();
                        Ok(settings_move::clone_repos(&g, Path::new(&root), &Value::from(list), &if report["repos"]["tools"].is_array() { report["repos"]["tools"].clone() } else { json!([]) }, &|row| { CLONE_STATUS.lock().unwrap().insert(s(&row["path"]), row.clone()); let row = row.clone(); me2.post(move |e| { let t = row["tools"].as_array().is_some_and(|l| !l.is_empty()); e.notify("move-clone", row); if t { e.notify("custom-tools-changed", Value::Null); } }); }).into())
                    })();
                    CLONING.store(false, std::sync::atomic::Ordering::SeqCst); reply(r)
                });
                return None
            }
            _ => {}
        }
        let r: Result<Value> = (|| Ok(match channel {
            "packs:inventory" => pack::inventory(&self.pack_args()),
            "packs:export" => {
                let (buffer, manifest) = pack::build(&self.pack_args(), &arg(a, 0), &arg(a, 1), APP_VERSION)?;
                let mut file = if std::env::var_os("DISPATCH_TEST_HOME").is_some() && js::truthy(&arg(a, 2)) { Some(s(&arg(a, 2))) } else { None };
                if file.is_none() { let name = regex::Regex::new(r#"[<>:"/\\|?*\x00-\x1f]+"#).unwrap().replace_all(&s(&manifest["name"]), "-").trim().to_string(); let def = self.host.documents().join(format!("{}.{}", if name.is_empty() { "workspace".into() } else { name }, pack::EXT)); file = self.host.choose_save("Export Dispatch pack", &def.to_string_lossy(), &[("Dispatch pack", &[pack::EXT])]); }
                let Some(file) = file else { return Ok(Value::Null) }; fs::write(&file, &buffer)?; json!({ "file": file, "size": buffer.len(), "manifest": manifest })
            }
            "packs:choose" => match self.host.choose_file("Open Dispatch pack", &[("Dispatch pack", &[pack::EXT])], None) { Some(f) => self.open_pack_file(&f)?, None => Value::Null },
            "packs:open" => self.open_pack_file(&js::lit(a.get(0)))?,
            "packs:pending" => self.host.take_pending_pack().map_or(Value::Null, Value::from),
            "packs:discard" => { PACKS.lock().unwrap().remove(&js::lit(a.get(0))); true.into() }
            "packs:reveal" => { self.host.reveal(&js::lit(a.get(0))); true.into() }
            "packs:import" => {
                let id = js::lit(a.get(0)); let Some((p, _)) = PACKS.lock().unwrap().get(&id).cloned() else { bail!("Open the pack again.") };
                let mut target = self.workspace.clone(); let nf = arg(a, 2);
                if js::truthy(&nf) {
                    let t = if std::env::var_os("DISPATCH_TEST_HOME").is_some() && nf.is_string() { Some(s(&nf)) } else { self.host.choose_folder() };
                    let Some(t) = t else { return Ok(Value::Null) }; fs::create_dir_all(&t)?; target = t;
                }
                let mut r = pack::apply(&p, &target, &self.global_dir().to_string_lossy(), &if arg(a, 1).is_object() { arg(a, 1) } else { json!({}) })?;
                PACKS.lock().unwrap().remove(&id); r["workspace"] = js::full(&target).into(); r
            }
            "move:export-info" => json!({ "root": repos::common_root(&self.recent_workspaces()) }),
            "move:export" => {
                let extra: Vec<String> = self.host.whisper().map(|w| w.status("")).map(|v| super::whisper::ENGINES.into_iter().filter(|k| v["engines"][*k]["installed"] == json!(true)).map(String::from).collect()).unwrap_or_default();
                let seal = self.seal(); let b = settings_move::Build { global_dir: self.global_dir(), password: js::lit(a.get(0)), vault: &seal, local: if arg(a, 1).is_object() { arg(a, 1) } else { json!({}) }, app_version: APP_VERSION.into(), host: super::memory_graph::computer(), extra_tools: extra, repos: if arg(a, 3).is_object() { arg(a, 3) } else { Value::Null } };
                let (buffer, manifest) = settings_move::build(&b)?;
                let mut file = if std::env::var_os("DISPATCH_TEST_HOME").is_some() && js::truthy(&arg(a, 2)) { Some(s(&arg(a, 2))) } else { None };
                if file.is_none() { file = self.host.choose_save("Export settings", &self.host.documents().join(settings_move::file_name()).to_string_lossy(), &[("Dispatch settings", &[settings_move::EXT])]); }
                let Some(file) = file else { return Ok(Value::Null) }; fs::write(&file, &buffer)?; json!({ "file": file, "size": buffer.len(), "contents": manifest["contents"] })
            }
            "move:choose" => match self.host.choose_file("Import settings", &[("Dispatch settings", &[settings_move::EXT])], None) { Some(f) => open_move_file(&f)?, None => Value::Null },
            "move:open" => open_move_file(&js::lit(a.get(0)))?,
            "move:discard" => { MOVES.lock().unwrap().remove(&js::lit(a.get(0))); true.into() }
            "move:choose-folder" => self.host.choose_folder().map_or(Value::Null, Value::from),
            "connectors:catalog" => self.connectors().catalog(),
            "connectors:list" => { let h = self.connectors(); json!({ "connections": h.list(), "pending": h.pending() }) }
            "connectors:cancel" => { self.connectors().cancel(&js::lit(a.get(0))); true.into() }
            "connectors:remove" => self.connectors().remove(&js::lit(a.get(0))).into(),
            "connectors:rename" => self.connectors().rename(&js::lit(a.get(0)), &s(&arg(a, 1))),
            // The preview and the tests (the old core asked for npm run dev's server; the window's preview mode is that now).
            "dev:mock" => { if !self.opts.demo && std::env::var_os("VITE_DEV_SERVER_URL").is_none() && std::env::var_os("DISPATCH_TEST_HOME").is_none() { bail!("Mock data is only available in npm run dev.") } self.dev_mock()? }
            "dev:unmock" => {
                self.finish_operation(); self.stop_agents(); self.demo = std::env::args().any(|a| a == "--demo");
                let tmp = std::env::temp_dir(); let is_mock = |w: &str| { let p = Path::new(w); p.parent().is_some_and(|d| js::full(&d.to_string_lossy()).to_lowercase() == js::full(&tmp.to_string_lossy()).to_lowercase()) && regex::Regex::new(r"(?i)^dispatch-mock(-[0-9a-f]+)?$").unwrap().is_match(&p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()) };
                let back = self.recent_workspaces().into_iter().find(|w| !is_mock(w) && Path::new(w).is_dir()).unwrap_or_else(|| js::home().to_string_lossy().into_owned());
                self.workspace = back; self.remember_workspace(); self.watch();
                if let Ok(r) = fs::read_dir(&tmp) { for e in r.flatten() { let p = e.path().to_string_lossy().into_owned(); if is_mock(&p) { let _ = fs::remove_dir_all(&p); } } }
                self.workspace.clone().into()
            }
            "servers:approve" => self.servers_approve(&js::lit(a.get(0)), js::truthy(&arg(a, 1))).into(),
            "servers:pending" => self.servers_pending(),
            "servers:log" => self.servers_log(),
            "vpns:list" => { let seal = self.seal(); super::vpns::Vpns::new(&self.global_dir().join("vpns.json"), &seal, &self.global_dir()).list().into() }
            "vpns:save" => { let seal = self.seal(); let r = super::vpns::Vpns::new(&self.global_dir().join("vpns.json"), &seal, &self.global_dir()).save(&arg(a, 0))?; self.notify("vpns-changed", Value::Null); r }
            "vpns:remove" => { let id = js::lit(a.get(0)); let seal = self.seal(); super::vpns::Vpns::new(&self.global_dir().join("vpns.json"), &seal, &self.global_dir()).remove(&id)?; super::servers::Servers::new(&self.global_dir().join("servers.json"), Some(&seal)).clear_vpn(&id)?; self.notify("vpns-changed", Value::Null); self.notify("servers-changed", Value::Null); true.into() }
            "vpns:choose-conf" => match self.host.choose_file("Import WireGuard config", &[("WireGuard config", &["conf"]), ("All files", &["*"])], None) { Some(f) => { let p = Path::new(&f); json!({ "name": p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), "text": fs::read_to_string(p)? }) } None => Value::Null },
            "move:dismiss" => { let _ = fs::remove_file(self.global_dir().join("settings-import.json")); true.into() }
            _ => return Err(anyhow!("\u{0}")),
        }))();
        match r { Err(e) if e.to_string() == "\u{0}" => Some(reply), r => { reply(r); None } }
    }
}
fn open_move_file(file: &str) -> Result<Value> {
    if fs::metadata(file)?.len() > 300 * 1024 * 1024 { bail!("This file is larger than 300 MB.") }
    let pkg = settings_move::open(&fs::read(file)?)?; let id = js::uuid(); let d = settings_move::describe(&pkg); MOVES.lock().unwrap().insert(id.clone(), Arc::new(pkg));
    let mut out = json!({ "id": id, "file": file }); if let Some(o) = d.as_object() { for (k, v) in o { out[k] = v.clone(); } } Ok(out)
}
