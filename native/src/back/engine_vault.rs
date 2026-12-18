//! The vault channels of a tab: the second brain panel (vault-ui:*), the vault move (memory:vault-*), and the vault extras
//! (vault-sync:*, vault-capture:*, vault-hooks:*) with their inbox drain and timed sync, idle while vault mode is off.
use super::{engine::Engine, js, vault, vault_capture as cap, vault_hooks, vault_migrate as vm, vault_sync, vault_tools, vault_ui::Ui};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}, time::Duration};

fn arg(a: &Value, i: usize) -> Value { a.get(i).cloned().unwrap_or(Value::Null) }
const OFF: &str = "Vault mode is off. Turn it on in Settings > Memory first.";
fn mem_settings(g: &Path) -> Value { let mut s = json!({ "vaultEnabled": false, "vaultPath": "", "vaultCompanionDir": "Ana", "secretFilter": true }); if let Some(Value::Object(o)) = js::read_json(&g.join("memory-global.json")) { for (k, v) in o { s[k] = v; } } s }
fn vault_on(g: &Path) -> bool { let s = mem_settings(g); js::truthy(&s["vaultEnabled"]) && js::truthy(&s["vaultPath"]) && Path::new(&js::text(&s["vaultPath"])).exists() }
fn open_vault(g: &Path) -> Option<Arc<vault::Vault>> {
    let s = mem_settings(g); if !vault_on(g) { return None }
    let comp = js::text(&s["vaultCompanionDir"]); vault::open(&vault::Options { root: js::text(&s["vaultPath"]), state_dir: g.to_path_buf(), companion: if comp.is_empty() { "Ana".into() } else { comp }, no_secret_filter: s["secretFilter"] == json!(false), watch: false }).ok()
}
fn need_vault(g: &Path) -> Result<Arc<vault::Vault>> { open_vault(g).ok_or_else(|| anyhow!(OFF)) }
fn host() -> String { std::env::var("COMPUTERNAME").unwrap_or_else(|_| "computer".into()) }
fn sync_of(g: &Path) -> vault_sync::Sync { let root = if vault_on(g) { js::text(&mem_settings(g)["vaultPath"]) } else { String::new() }; vault_sync::Sync::new(g, &root, None, &host()) }

static STARTED: AtomicBool = AtomicBool::new(false);
static DRAINING: Mutex<()> = Mutex::new(());
static SYNC_ERA: Mutex<u64> = Mutex::new(0);
/// Drains the request inbox (CLI and hooks write there); tells the windows when something was written.
fn drain(g: &Path, tell: &(dyn Fn(Value) + Send + Sync)) {
    let Ok(_held) = DRAINING.try_lock() else { return };
    match cap::drain(g, || open_vault(g), &cap::apply_request) { Ok(r) => if js::truthy(&r["done"]) || js::truthy(&r["rejected"]) { tell(json!({ "capture": r })); }, Err(e) => eprintln!("Vault inbox: {e}") }
}
/// The timed sync: started again whenever its settings change (an older loop sees a newer era and stops).
fn schedule(g: PathBuf, tell: Arc<dyn Fn(Value) + Send + Sync>) {
    let era = { let mut e = SYNC_ERA.lock().unwrap(); *e += 1; *e };
    let s = vault_sync::settings(&g); if !js::truthy(&s["enabled"]) || !js::truthy(&s["auto"]) { return }
    let every = vault_tools::number(&s["intervalMinutes"]).max(1.) * 60_000.;
    std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(20)); while *SYNC_ERA.lock().unwrap() == era { if vault_on(&g) { let r = sync_of(&g).run(); tell(json!({ "sync": r })); } std::thread::sleep(Duration::from_millis(every as u64)); } });
}

impl Engine {
    fn vault_tell(&self) -> Arc<dyn Fn(Value) + Send + Sync> { let me = self.me.clone(); Arc::new(move |v| { me.post(move |e| e.notify("vault-ext", v)); }) }
    /// Once per program: the inbox is drained on start, when a file lands and every minute; the sync runs on its timer.
    pub fn start_vault_ext(&mut self) {
        if STARTED.swap(true, Ordering::Relaxed) { return }
        let g = self.global_dir(); let tell = self.vault_tell(); let inbox = cap::inbox_dir(&g); let _ = std::fs::create_dir_all(&inbox);
        { let (g, t) = (g.clone(), tell.clone()); std::thread::spawn(move || {
            use notify::Watcher as _; let (tx, rx) = std::sync::mpsc::channel::<()>();
            let w = notify::recommended_watcher(move |_: notify::Result<notify::Event>| { let _ = tx.send(()); }).ok().map(|mut w| { let _ = w.watch(&inbox, notify::RecursiveMode::NonRecursive); w });
            std::thread::sleep(Duration::from_secs(3)); drain(&g, &*t);
            loop { match rx.recv_timeout(Duration::from_secs(60)) { Ok(()) => { std::thread::sleep(Duration::from_millis(150)); while rx.try_recv().is_ok() {} } Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {} Err(_) => if w.is_some() { break } else { std::thread::sleep(Duration::from_secs(60)) } } drain(&g, &*t); }
        }); }
        schedule(g, tell);
    }
    fn vault_ui(&self) -> Ui<'static> {
        Ui { memory: self.memory_store(""), workspace: if self.needs_folder { String::new() } else { self.workspace.clone() }, home: self.user_home().to_string_lossy().into_owned(), trash: &|_| false }
    }
    fn hooks(&self) -> vault_hooks::Hooks { vault_hooks::Hooks { home: self.user_home(), env: std::env::vars().collect(), bin: self.bin().to_string_lossy().into_owned(), state_dir: self.global_dir(), now: Box::new(js::now) } }
    fn vault_plan(&self, p: &Value) -> Result<Value> {
        let mut ws = vec![self.workspace.clone()]; for w in self.recent_workspaces() { if !ws.contains(&w) { ws.push(w); } }
        vm::plan(&vm::Ask { vault: js::trim(&js::lit(Some(p))).into(), home: self.user_home().to_string_lossy().into_owned(), global_dir: Some(self.global_dir().to_string_lossy().into_owned()), workspaces: Some(ws), companion: "Ana".into(), bind_existing: false })
    }
    /// None when the channel is not one of these.
    pub fn vault_call(&mut self, channel: &str, a: &Value) -> Option<Result<Value>> {
        if !(channel.starts_with("vault-") || channel.starts_with("memory:vault-")) { return None }
        let g = self.global_dir();
        let r = (|| -> Result<Value> { Ok(match channel {
            "vault-ui:list" => self.vault_ui().list(),
            "vault-ui:search" => self.vault_ui().search(&js::lit(a.get(0)))?,
            "vault-ui:read" => self.vault_ui().read(&js::lit(a.get(0)))?,
            "vault-ui:save" | "vault-ui:bulk" | "vault-ui:merge" | "vault-ui:trash" => {
                let x = if arg(a, 0).is_object() { arg(a, 0) } else { json!({}) }; let host = self.host.clone(); let trash = move |f: &str| host.trash(f);
                let ui = Ui { trash: &trash, ..self.vault_ui() };
                let r = match channel { "vault-ui:save" => ui.save(&x)?, "vault-ui:bulk" => ui.bulk(&x)?, "vault-ui:merge" => ui.merge(&x)?, _ => ui.trash(&x)? };
                self.notify("memory-changed", Value::Null); r
            }
            "vault-ui:context" => self.vault_ui().context(&if arg(a, 0).is_object() { arg(a, 0) } else { json!({}) })?,
            "vault-ui:audit" => self.vault_ui().audit()?,
            "vault-ui:dismiss" => self.vault_ui().dismiss(&if arg(a, 0).is_object() { arg(a, 0) } else { json!({}) })?,
            "vault-ui:reveal" => { let f = self.vault_ui().abs_path(&js::lit(a.get(0)))?; self.host.reveal(&f); true.into() }
            "memory:vault-plan" => { let p = self.vault_plan(&arg(a, 0))?; json!({ "text": vm::describe(&p), "steps": p["steps"].as_array().map_or(0, |l| l.len()), "warnings": p["warnings"] }) }
            "memory:vault-apply" => { let p = self.vault_plan(&arg(a, 0))?; let r = vm::apply(&p, None, false, false, None)?; vault::close_all(); self.notify("memory-changed", Value::Null); json!({ "manifest": r.journal, "journal": r.journal, "steps": r.steps, "warnings": r.warnings }) }
            "memory:vault-rollback" => {
                let f = self.memory_store("").map(|m| js::text(&m.settings()["vaultLastManifest"])).unwrap_or_default(); if f.is_empty() { bail!("No migration to undo.") }
                let r = vm::rollback(&f)?; vault::close_all(); self.notify("memory-changed", Value::Null);
                if r["ok"] == json!(false) { bail!("Undo finished with problems:\n{}", r["problems"].as_array().into_iter().flatten().map(|x| js::lit(Some(x))).collect::<Vec<_>>().join("\n")) }
                self.notify("memory-changed", Value::Null); r
            }
            "vault-sync:status" => sync_of(&g).status(),
            "vault-sync:settings" => { vault_sync::save_settings(&g, &if arg(a, 0).is_object() { arg(a, 0) } else { json!({}) })?; schedule(g.clone(), self.vault_tell()); sync_of(&g).status() }
            "vault-sync:run" => { if !vault_on(&g) { bail!(OFF) } let r = sync_of(&g).run(); self.notify("vault-ext", json!({ "sync": r })); r }
            "vault-sync:allow" => { sync_of(&g).allow(&arg(a, 0))?; sync_of(&g).status() }
            "vault-capture:add" => {
                let x = arg(a, 0); let v = need_vault(&g)?;
                let project = if x.get("project").is_some_and(|p| !p.is_null()) { js::text(&x["project"]) } else if self.needs_folder { String::new() } else { js::trim(&js::text(&js::read_json(&Path::new(&self.workspace).join(".dispatch").join("memory-project.json")).unwrap_or_default()["vaultProject"])).into() };
                let r = cap::capture(&v, &js::lit(x.get("text")), &project, "app", &x["at"], &js::text(&x["id"]))?; self.notify("vault-ext", json!({ "capture": { "done": 1 } })); r
            }
            "vault-capture:list" => { let o = arg(a, 0); json!(cap::pending(&*need_vault(&g)?, vault_tools::clamp(&o["days"], 30., 1., 366.), &js::text(&o["project"]), o["limit"].as_u64().unwrap_or(100) as usize)?) }
            "vault-capture:done" => { let o = arg(a, 0); cap::settle(&*need_vault(&g)?, &js::text(&o["path"]), &js::text(&o["id"]), o["done"] != json!(false))? }
            "vault-capture:inbox" => cap::inbox(&g),
            "vault-capture:dismiss" => cap::dismiss(&g, &js::lit(a.get(0)))?.into(),
            "vault-hooks:status" => self.hooks().status(),
            "vault-hooks:install" => { if !vault_on(&g) { bail!(OFF) } self.hooks().install(&arg(a, 0))? }
            "vault-hooks:uninstall" => self.hooks().uninstall(&arg(a, 0))?,
            _ => bail!("No handler registered for '{channel}'"),
        }) })();
        Some(r)
    }
}
