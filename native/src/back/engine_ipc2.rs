//! More of the engine's calls: skills, memory, templates and workflows, local AI, providers and accounts, the user's shells,
//! servers and usage. Slow work (a CLI, the network) runs on a thread of its own and answers from there.
use super::{accounts, engine::{Engine, Reply, now}, js, local_ai, memory_graph::Memory as _, providers, pty, seal::Seal, servers, skills, templates, usage, workflows};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};
use std::{fs, path::Path, sync::{Arc, Mutex}};

fn s(v: &Value) -> String { js::text(v) }
fn arg(a: &Value, i: usize) -> Value { a.get(i).cloned().unwrap_or(Value::Null) }
const MODELS: [(&str, &[&str]); 7] = [("claude", &["claude-fable-5-2", "claude-mythos-5-2", "claude-mythos-5-1", "claude-opus-5-6", "claude-sonnet-5-6", "claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"]), ("codex", &["gpt-6.1-terra", "gpt-6.1-sol"]), ("antigravity", &["default"]), ("opencode", &["default"]), ("qoder", &["default"]), ("gemini", &["default"]), ("copilot", &["default"])];
const SKILL_SCOPES: [&str; 2] = ["project", "global"];
const MEMORY_SCOPES: [&str; 2] = ["project", "global"];
fn skill_scope(v: &Value) -> Result<String> { let x = s(v); if SKILL_SCOPES.contains(&x.as_str()) { Ok(x) } else { bail!("Unknown skill scope") } }
fn mem_scope(v: &Value) -> Result<String> { let x = s(v); if MEMORY_SCOPES.contains(&x.as_str()) { Ok(x) } else { bail!("Unknown memory scope") } }
fn enc(t: &str) -> String { t.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }

/// A terminal of the user's (Terminal tab, an ssh session) or a provider's sign-in run; never an agent.
pub struct Shell { pub terminal: Arc<pty::Term>, pub output: String, pub cwd: String, pub title: String, pub exited: bool, pub server: Option<String>, pub listed: bool }

impl Engine {
    pub fn seal(&self) -> Arc<Seal> { Arc::new(Seal::new(&self.global_dir())) }
    pub fn local_vault(&self) { let a = self.seal(); let b = a.clone(); self.local.set_vault(local_ai::Vault { seal: Box::new(move |t| a.seal(t)), open: Box::new(move |t| b.open(t)) }); }
    pub fn ui_file(&self) -> std::path::PathBuf { self.global_dir().join("ui.json") }
    pub fn usage_tracking(&self) -> bool { self.ui().get("usageTracking") == Some(&json!(true)) }
    pub fn provider_opts(&self, id: &str, account: Option<Value>) -> providers::Opts {
        let Some(a) = account.or_else(|| self.account_for(id, None)) else { return providers::Opts::default() };
        providers::Opts { env: accounts::env_for(id, &a).into_iter().map(|(k, v)| (k.to_string(), Value::from(v))).collect(), args: Some(accounts::args_for(id, &a)), account_dir: Some(s(&a["dir"])), account: Some(a) }
    }
    fn usage_account(&self, id: &str) -> (Option<String>, Option<String>) {
        let boss = self.saved("boss"); let a = match boss { Some(b) if b["provider"] == id && js::truthy(&b["accountId"]) => self.account_for(id, b["accountId"].as_str()), _ => self.account_for(id, None) };
        a.map_or((None, None), |a| (Some(s(&a["dir"])), Some(s(&a["id"]))))
    }

    /// The calls of this part; None when the channel is not one of them.
    pub fn call2(&mut self, channel: &str, a: &Value, reply: Reply) -> Option<Reply> {
        let r: Result<Value> = (|| Ok(match channel {
            // ── Skills ──
            "skills:list" => { let st = self.skills(); json!({ "skills": st.list(), "settings": st.settings(), "roots": st.roots() }) }
            "skills:settings" => self.skills().save_settings(&json!({ "claudeAgents": js::truthy(&arg(a, 0)["claudeAgents"]) }))?,
            "skills:board" => self.skills().settings().get("board").cloned().filter(|b| !b.is_null()).unwrap_or(Value::Null),
            "skills:board-save" => {
                let b = arg(a, 0); let groups: Vec<Value> = b["groups"].as_array().map(|l| l.iter().take(60).map(|g| json!({ "id": js::lit(g.get("id")), "name": js::cut(&js::lit(g.get("name")), 60), "x": num0(&g["x"]), "y": num0(&g["y"]) })).collect()).unwrap_or_default();
                let assign: Map<String, Value> = b["assign"].as_object().map(|o| o.iter().take(5000).map(|(k, v)| (k.clone(), js::lit(Some(v)).into())).collect()).unwrap_or_default();
                self.skills().save_settings(&json!({ "board": { "groups": groups, "assign": assign } }))?; true.into()
            }
            "skills:update" => json!(self.skills().update(&s(&arg(a, 0)), &skill_scope(&arg(a, 1))?)?),
            "skills:enabled" => json!(self.skills().set_enabled(&s(&arg(a, 0)), &skill_scope(&arg(a, 1))?, js::truthy(&arg(a, 2)))?),
            "skills:remove" => json!(self.skills().remove(&s(&arg(a, 0)), &skill_scope(&arg(a, 1))?)?),
            "skills:read" => { let (n, sc) = (arg(a, 0), arg(a, 1)); self.skills().list().into_iter().find(|x| x["name"] == n && x["scope"] == sc).and_then(|x| js::read_text(Path::new(&s(&x["file"])))).unwrap_or_default().into() }
            "skills:reveal" => {
                let (n, sc) = (arg(a, 0), arg(a, 1)); let st = self.skills();
                match st.list().into_iter().find(|x| x["name"] == n && x["scope"] == sc) { Some(x) => self.host.reveal(&s(&x["file"])), None => { let d = s(&st.roots()[skill_scope(&sc)?]); let _ = fs::create_dir_all(&d); self.host.open_path(&d); } }
                true.into()
            }
            "skills:claude" => self.agent_skills().into(),
            "skills:claude-read" => fs::read_to_string(s(&self.claude_skill(&s(&arg(a, 0)))?["file"]))?.into(),
            "skills:claude-reveal" => { let x = self.claude_skill(&s(&arg(a, 0)))?; self.host.reveal(&s(&x["file"])); true.into() }
            "skills:claude-remove" => { let x = self.claude_skill(&s(&arg(a, 0)))?; if !js::truthy(&x["removable"]) { bail!("Plugin skills are managed with /plugin in Claude Code.") } if !self.host.trash(&s(&x["dir"])) { bail!("Could not move it to the Recycle Bin.") } true.into() }
            "skills:discard" => { if let Some(st) = SKILL_PREVIEW.lock().unwrap().as_ref() { st.discard(&s(&arg(a, 0))); } true.into() }
            "skills:install" => { let g = SKILL_PREVIEW.lock().unwrap(); let Some(st) = g.as_ref() else { bail!("Look the link up first.") }; let names: Vec<String> = arg(a, 1).as_array().into_iter().flatten().map(|x| js::lit(Some(x))).collect(); json!(st.install(&s(&arg(a, 0)), &names, &skill_scope(&arg(a, 2))?)?) }
            // ── Memory ──
            "memory:get" => self.memory_snapshot()?,
            "memory:candidates" => self.memory_store("").ok_or_else(|| anyhow!("Memory is not available"))?.candidates().into(),
            "memory:resolve" => self.memory_store("").ok_or_else(|| anyhow!("Memory is not available"))?.resolve(&s(&arg(a, 0)), js::truthy(&arg(a, 1)))?,
            "memory:quiet" => self.memory_store("").ok_or_else(|| anyhow!("Memory is not available"))?.quiet_writes().into(),
            "memory:undo" => self.memory_store("").ok_or_else(|| anyhow!("Memory is not available"))?.undo(&s(&arg(a, 0)))?,
            "memory:settings" => {
                let patch = if arg(a, 0).is_object() { arg(a, 0) } else { json!({}) }; let out = self.memory_store("").ok_or_else(|| anyhow!("Memory is not available"))?.save_settings(&patch)?;
                if ["instructionBlock", "vaultEnabled", "vaultPath", "vaultProject"].iter().any(|k| patch.get(*k).is_some()) && let Some(m) = self.memory_store("") { let on = js::truthy(&m.settings()["instructionBlock"]) && m.vault.is_some(); let vp = m.vault_project(); let _ = super::vault_instructions::sync(Path::new(&self.workspace), m.vault.as_ref().filter(|_| on).map(|v| (v.root.as_str(), vp.as_str(), v.companion.as_str()))); }
                out
            }
            "memory:save" => {
                let (scope, e, new) = (mem_scope(&arg(a, 0))?, arg(a, 1), js::truthy(&arg(a, 2))); let m = self.memory_store("").ok_or_else(|| anyhow!("Memory is not available"))?; let g = m.graph_of(&scope)?;
                let name = js::trim(&s(&e["name"])).to_string(); if name.is_empty() { bail!("Name is required") }
                let kind = js::trim(&s(&e["entityType"])).to_string();
                let clean = json!({ "entityType": if kind.is_empty() { "note".to_string() } else { kind }, "summary": js::trim(&regex::Regex::new(r"[\r\n]+").unwrap().replace_all(&s(&e["summary"]), " ")), "observations": e["observations"].as_array().into_iter().flatten().map(|o| js::trim(&js::lit(Some(o))).to_string()).filter(|o| !o.is_empty()).collect::<Vec<_>>(), "pinned": js::truthy(&e["pinned"]) });
                if new { let mut x = clean.clone(); x["name"] = name.clone().into(); let c = g.create_entities(&[x])?; if c.as_array().is_none_or(|l| l.is_empty()) { bail!("\"{name}\" already exists") } } else { g.update_entity(&name, &clean)?; }
                m.record(json!({ "by": "user", "tool": if new { "create_entities" } else { "update_entity" }, "scope": scope, "detail": name, "ok": true }).as_object().cloned().unwrap()); true.into()
            }
            "memory:delete" => { let scope = mem_scope(&arg(a, 0))?; let m = self.memory_store("").ok_or_else(|| anyhow!("Memory is not available"))?; let n = js::lit(a.get(1)); m.graph_of(&scope)?.delete_entities(&[n.clone()])?; m.record(json!({ "by": "user", "tool": "delete_entities", "scope": scope, "detail": n, "ok": true }).as_object().cloned().unwrap()); true.into() }
            "memory:relation" => {
                let scope = mem_scope(&arg(a, 0))?; let rel = arg(a, 1); let remove = js::truthy(&arg(a, 2)); let m = self.memory_store("").ok_or_else(|| anyhow!("Memory is not available"))?; let g = m.graph_of(&scope)?;
                let r = json!({ "from": js::lit(rel.get("from")), "to": js::lit(rel.get("to")), "relationType": js::trim(&s(&rel["relationType"])) }); if r["relationType"] == "" { bail!("Relation type is required") }
                if remove { g.delete_relations(&[r.clone()])?; } else { g.create_relations(&[r.clone()])?; }
                m.record(json!({ "by": "user", "tool": if remove { "delete_relations" } else { "create_relations" }, "scope": scope, "detail": format!("{} {} {}", s(&r["from"]), s(&r["relationType"]), s(&r["to"])), "ok": true }).as_object().cloned().unwrap()); true.into()
            }
            "memory:clear-activity" => { let _ = fs::write(self.dot().join("memory-log.jsonl"), ""); true.into() }
            "memory:reveal" => {
                let scope = mem_scope(&arg(a, 0))?; let f = if scope == "global" { self.global_dir().join("memory").join("global.jsonl") } else { self.dot().join("memory").join("project.jsonl") };
                let d = f.parent().unwrap().to_path_buf(); let _ = fs::create_dir_all(&d); if f.exists() { self.host.reveal(&f.to_string_lossy()) } else { self.host.open_path(&d.to_string_lossy()) } true.into() // later (vault-ui): the vault's own folders
            }
            // ── Templates and workflows ──
            "templates:list" => {
                let ctx = providers::Ctx::real(); let mut models: Map<String, Value> = MODELS.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
                if let Some(o) = ctx.all_models().as_object() { models.extend(o.clone()); }
                let la = self.local.list(); models.insert("local".into(), if la.is_empty() { json!(["default"]) } else { la.iter().map(|i| i["model"].clone()).collect::<Vec<_>>().into() });
                for i in &la { models.insert(format!("local:{}", enc(&s(&i["model"]))), json!([i["model"]])); }
                let lp: Vec<Value> = la.iter().map(|i| { let m = s(&i["model"]); let l = self.local.label(&m); json!({ "id": format!("local:{}", enc(&m)), "name": if l.is_empty() { i["name"].clone() } else { l.into() }, "group": if js::truthy(&i["name"]) { i["name"].clone() } else { "Local AI".into() }, "model": m, "icon": i["icon"], "context": if js::truthy(&i["context"]) { i["context"].clone() } else { 0.into() }, "local": local_ai::is_local(&s(&i["baseURL"])) }) }).collect();
                json!({ "items": templates::list(Path::new(&self.workspace)), "efforts": providers::efforts(), "effortsByModel": {"codex": super::effort::catalog("codex", self.usage_account("codex").0.as_deref()), "claude": super::effort::catalog("claude", self.usage_account("claude").0.as_deref())}, "permissions": providers::permissions(), "models": models, "localProviders": lp })
            }
            "templates:save" => json!(templates::save(Path::new(&self.workspace), &arg(a, 0))?),
            "templates:delete" => json!(templates::remove(&s(&arg(a, 0)))?),
            "templates:reveal" | "outputs:reveal-file" => { self.host.reveal(&s(&arg(a, 0))); true.into() }
            "workflows:list" => workflows::list(&self.workspace).into(),
            "workflows:save" => { let f = workflows::save(&self.workspace, &arg(a, 0))?; self.notify("workflows-changed", Value::Null); f.into() }
            "workflows:remove" => { workflows::remove(&s(&arg(a, 0)))?; self.notify("workflows-changed", Value::Null); true.into() }
            // ── Local AI ──
            "local-ai:get" => self.local.read("").or_else(|| self.local.list().into_iter().next()).unwrap_or(Value::Null),
            "local-ai:list" => self.local.list().into(),
            "local-ai:remove" => { let r = self.local.remove(&s(&arg(a, 0)))?; self.notify("templates-changed", Value::Null); self.notify("local-ai-changed", r.first().cloned().unwrap_or(Value::Null)); r.into() }
            "local-ai:choose-icon" => match self.host.choose_file("Choose local AI icon", &[("Images", &["png", "jpg", "jpeg", "ico", "webp"])], None) {
                None => Value::Null,
                Some(f) => { if fs::metadata(&f)?.len() > 5 * 1024 * 1024 { bail!("Choose an image smaller than 5 MB.") } self.host.image_url(&f, 256).ok_or_else(|| anyhow!("Could not open this image."))?.into() }
            },
            // ── Providers and accounts ──
            "providers:list" => providers::ALL.iter().map(|p| json!({ "id": p.id, "name": p.name })).collect::<Vec<_>>().into(),
            "providers:update-info" => providers::update_info(&s(&arg(a, 0)), &s(&arg(a, 1)))?,
            "providers:action" => self.provider_action(&s(&arg(a, 0)), &s(&arg(a, 1)))?.into(),
            "providers:close" => { let n = s(&arg(a, 0)); if let Some(x) = self.shells.remove(&n) { x.terminal.kill(); } true.into() }
            "accounts:list" => self.accounts().list(arg(a, 0).as_str()).into(),
            "accounts:add" => self.account_add(&s(&arg(a, 0)), &arg(a, 1))?,
            "accounts:activate" => { let p = s(&arg(a, 0)); self.accounts().activate(&p, &s(&arg(a, 1)))?; self.account_switched(&p); self.accounts().list(Some(&p)).into() }
            "accounts:rename" => { let p = s(&arg(a, 0)); let l = self.accounts().rename(&p, &s(&arg(a, 1)), &arg(a, 2))?; self.notify("accounts-changed", p.into()); l.into() }
            "accounts:remove" => {
                let (p, id) = (s(&arg(a, 0)), s(&arg(a, 1))); // Agents that ran on it, by choice or not, go on with the active one.
                let l = self.accounts().remove(&p, &id)?; self.account_switched(&p); l.into()
            }
            // ── The user's shells ──
            "shell:list" => self.shells.iter().filter(|(_, x)| x.listed).map(|(n, x)| json!({ "name": n, "title": x.title, "cwd": x.cwd, "exited": x.exited, "server": x.server })).collect::<Vec<_>>().into(),
            "terminal:shells" => shell_choices().into(),
            "shell:open" => self.shell_open(arg(a, 0).as_str())?.into(),
            "shell:close" => { let n = s(&arg(a, 0)); if let Some(x) = self.shells.remove(&n) { x.terminal.kill(); self.notify("shells-changed", Value::Null); } true.into() }
            "shell:rename" => { let (n, t) = (s(&arg(a, 0)), js::trim(&js::lit(a.get(1))).to_string()); if !t.is_empty() && let Some(x) = self.shells.get_mut(&n) { x.title = js::cut(&t, 40).to_string(); self.notify("shells-changed", Value::Null); } true.into() }
            // ── Servers ──
            "servers:list" => self.server_store(|st| st.list()).into(),
            "servers:save" => { let x = arg(a, 0); if js::truthy(&x["vpnId"]) && !self.vpn_known(&s(&x["vpnId"])) { bail!("Selected VPN was not found") } let seal = self.seal(); let r = servers::Servers::new(&self.global_dir().join("servers.json"), Some(&seal)).save(&x)?; self.notify("servers-changed", Value::Null); r }
            "servers:remove" => { self.server_store(|st| st.remove(&s(&arg(a, 0))))?; self.notify("servers-changed", Value::Null); true.into() }
            "servers:order" => { let ids: Vec<String> = arg(a, 0).as_array().into_iter().flatten().map(|x| js::lit(Some(x))).collect(); self.server_store(|st| st.order(&ids))?; self.notify("servers-changed", Value::Null); true.into() }
            "servers:choose-key" => self.host.choose_file("SSH private key", &[], Some(&self.user_home().join(".ssh").to_string_lossy())).map_or(Value::Null, Value::from),
            "servers:choose-icon" => match self.host.choose_file("Server icon", &[("Images", &["png", "jpg", "jpeg", "webp", "ico", "svg"])], None) {
                None => Value::Null,
                Some(f) if f.to_lowercase().ends_with(".svg") => { use base64::Engine as _; let d = fs::read(&f)?; if d.len() > 200000 { bail!("That SVG is too large") } format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(d)).into() }
                Some(f) => self.host.image_url(&f, 96).ok_or_else(|| anyhow!("Could not read that image"))?.into(),
            },
            "servers:connect" => self.server_connect(&s(&arg(a, 0)))?.into(),
            // ── UI settings ──
            "ui:get" => { let mut u = self.ui(); u.insert("material".into(), self.host.material()); u.into() }
            "ui:set" => self.ui_set(&arg(a, 0))?,
            "mcp:status" => { let belly = self.host.bellyflop().map(|b| b.exe.lock().unwrap().clone()).unwrap_or_default(); let belly = if belly.is_empty() { self.bin().with_file_name(super::bellyflop_update::EXE).to_string_lossy().into_owned() } else { belly };
                super::mcp_presets::presets().iter().map(|(id, p)| (id.clone(), Value::Bool(if js::truthy(&p["remote"]) { true } else if js::truthy(&p["builtin"]) { match id.as_str() { "blender" => !super::tools::blender_exe().is_empty(), _ => true } } else if id == "bellyflop" { std::path::Path::new(&belly).is_file() || providers::resolve_command(&s(&p["command"])).is_ok() } else { providers::resolve_command(&s(&p["command"])).is_ok() }))).collect::<Map<_, _>>() }.into(), // later (tools): blender, comfyui, voicestudio, unreal look for their programs
            _ => return Err(anyhow!("\u{0}")),
        }))();
        match r { Err(e) if e.to_string() == "\u{0}" => {} r => { reply(r); return None } }
        // Slow ones: answered from a thread.
        let a = a.clone();
        match channel {
            "skills:preview" => { let st = self.skills(); let input = js::lit(a.get(0)); let input = if a.get(0).is_none_or(Value::is_null) { String::new() } else { input }; go(reply, Box::new(move || { let r = st.preview(&input); *SKILL_PREVIEW.lock().unwrap() = Some(st); r })) }
            "skills:choose-folder" => { let Some(d) = self.host.choose_folder() else { reply(Ok(Value::Null)); return None }; let st = self.skills(); go(reply, Box::new(move || { let r = st.preview(&d); *SKILL_PREVIEW.lock().unwrap() = Some(st); r })) }
            "local-ai:check" => { let l = self.local.clone(); let c = arg(&a, 0); go(reply, Box::new(move || l.check(&c))) }
            "local-ai:save" => {
                let l = self.local.clone(); let c = arg(&a, 0); let me = self.me.clone();
                go(reply, Box::new(move || { let api = if l.probe_responses(&c) { "responses" } else { "chat" }; let listed = l.check(&c).ok(); let mut x = c.clone(); x["api"] = api.into(); x["probed"] = true.into(); x["sized"] = true.into(); x["contexts"] = listed.filter(|v| js::truthy(&v["ok"])).map(|v| v["contexts"].clone()).unwrap_or(json!({})); let saved = l.save(&x)?; let sv = saved.clone(); me.post(move |e| { e.notify("templates-changed", Value::Null); e.notify("local-ai-changed", sv); }); Ok(saved) }))
            }
            "providers:check" => self.provider_check(s(&arg(&a, 0)), reply),
            "providers:models" => { let id = s(&arg(&a, 0)); let o = self.provider_opts(&id, None); go(reply, Box::new(move || Ok(json!(providers::Ctx::real().refresh_models(&|c| providers::resolve_command(c), &id, None, &o)?)))) }
            "servers:test" => { let x = arg(&a, 0); let seal = self.seal(); let file = self.global_dir().join("servers.json"); go(reply, Box::new(move || { let st = servers::Servers::new(&file, Some(&seal)); let saved = if js::truthy(&x["id"]) { st.get(&s(&x["id"])).map(|v| st.secrets(&v)) } else { None }.unwrap_or(servers::Secrets { password: String::new(), passphrase: String::new() }); let sec = servers::Secrets { password: x["password"].as_str().map(String::from).unwrap_or(saved.password), passphrase: x["passphrase"].as_str().map(String::from).unwrap_or(saved.passphrase) }; let way = match super::vpns::Vpns::new(&file.with_file_name("vpns.json"), &seal, file.parent().unwrap()).prepare(&x, &st.list()) { Ok(w) => w, Err(e) => return Ok(json!({ "ok": false, "message": e.to_string() })) }; let (ok, msg) = servers::test(&x, &sec, &way); Ok(json!({ "ok": ok, "message": msg })) })) } // later (vpns): a server behind a VPN
            "usage:get" | "usage:refresh" => {
                if self.demo { let all = usage::demo(); if channel == "usage:refresh" { self.notify("usage:update", all.clone()); } reply(Ok(all)); return None }
                let ids: Vec<String> = usage::SUPPORTED.iter().filter(|p| self.provider_enabled(p)).map(|p| p.to_string()).collect();
                if !self.usage_tracking() { let off: Map<String, Value> = ids.iter().map(|id| (id.clone(), json!({ "provider": id, "windows": [], "updatedAt": js::iso(now()), "source": "none", "error": "Live usage is off. Turn it on from Home.", "errorCode": "off" }))).collect(); let v = Value::from(off); if channel == "usage:refresh" { self.share_usage(v.clone()); } reply(Ok(v)); return None }
                let accts: std::collections::HashMap<String, (Option<String>, Option<String>)> = ids.iter().map(|i| (i.clone(), self.usage_account(i))).collect();
                let one = arg(&a, 0).as_str().map(String::from).filter(|x| !x.is_empty() && channel == "usage:refresh"); let force = channel == "usage:refresh"; let me = self.me.clone(); let refresh = channel == "usage:refresh";
                go(reply, Box::new(move || {
                    let u = USAGE.get_or_init(|| { let u = usage::Usage::new("https://api.anthropic.com/api/oauth/usage"); u.set_cache_file(Some(&js::dispatch_home().join("usage.json"))); u });
                    let resolve = |c: &str| -> Result<usage::Spec> { let r = providers::resolve_command(c)?; Ok(usage::Spec { file: r.file, args: r.args }) };
                    let o = usage::Opts { resolve: Some(&resolve), force, ..Default::default() }; let fp = |id: &str| accts.get(id).cloned().unwrap_or((None, None));
                    let auto: Vec<String> = match &one { Some(x) => vec![x.clone()], None => ids.iter().filter(|i| usage::AUTO.contains(&i.as_str())).cloned().collect() };
                    let mut all = u.get_all(Some(&auto), &o, &fp);
                    if one.is_none() && ids.iter().any(|i| i == "antigravity") { let (d, i) = fp("antigravity"); let o2 = usage::Opts { resolve: Some(&resolve), force: false, account_dir: d, account_id: i, ..Default::default() }; all["antigravity"] = u.get_usage("antigravity", &o2); }
                    if refresh { let v = all.clone(); me.post(move |e| e.share_usage(v)); }
                    Ok(all)
                }))
            }
            _ => return Some(reply),
        }
        None
    }

    fn agent_skills(&self) -> Vec<Value> {
        let h = self.user_home(); let claude = self.account_for("claude", None).map(|x| s(&x["dir"])).unwrap_or_else(|| h.join(".claude").to_string_lossy().into_owned());
        let codex = self.account_for("codex", None).map(|x| s(&x["dir"])).unwrap_or_else(|| if std::env::var_os("DISPATCH_TEST_HOME").is_some() { h.join(".codex").to_string_lossy().into_owned() } else { std::env::var("CODEX_HOME").ok().filter(|x| !x.is_empty()).unwrap_or_else(|| h.join(".codex").to_string_lossy().into_owned()) });
        skills::claude_skills(&claude, Some(&self.workspace), Some(&codex), Some(&h.join(".agents").to_string_lossy()))
    }
    fn claude_skill(&self, id: &str) -> Result<Value> { self.agent_skills().into_iter().find(|x| x["id"] == id).ok_or_else(|| anyhow!("Skill not found")) }
    fn memory_snapshot(&self) -> Result<Value> {
        let m = self.memory_store("").ok_or_else(|| anyhow!("Memory is not available"))?; let mut scopes = Map::new();
        for sc in MEMORY_SCOPES { let g = m.graph(sc)?; let text = g["entities"].as_array().into_iter().flatten().map(|e| { let mut p = vec![s(&e["name"]), s(&e["entityType"]), s(&e["summary"])]; p.extend(e["observations"].as_array().into_iter().flatten().map(|o| js::lit(Some(o)))); p.join(" ") }).collect::<Vec<_>>().join("\n");
            let file = if sc == "global" { self.global_dir().join("memory").join("global.jsonl") } else { self.dot().join("memory").join("project.jsonl") };
            scopes.insert(sc.into(), json!({ "file": file, "enabled": m.enabled(sc), "entities": g["entities"], "relations": g["relations"], "tokens": super::memory::tokens(&text) })); }
        let o = m.overview(None, &Default::default())?;
        Ok(json!({ "vault": null, "settings": m.settings(), "scopes": scopes, "overview": { "text": o["text"], "shown": o["shown"], "total": o["total"], "tokens": o["tokens"] }, "activity": m.activity(200) })) // later (vault-ui): the vault part
    }
    fn account_switched(&mut self, provider: &str) { if !self.host.account_changed(provider) { self.on_account_change(provider); } }
    /// Providers > Switch account: running agents of that provider move to the new account, a working one when its turn ends.
    /// New usage numbers go to every open tab (each shows the providers it uses).
    pub fn share_usage(&mut self, all: Value) { if !self.host.usage(&all) { self.on_usage(&all); } }
    pub fn on_usage(&mut self, all: &Value) {
        if self.demo { return } let ids: Vec<String> = usage::SUPPORTED.iter().filter(|p| self.provider_enabled(p)).map(|p| p.to_string()).collect();
        let mine: Map<String, Value> = all.as_object().into_iter().flatten().filter(|(k, _)| ids.contains(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        if !mine.is_empty() { self.notify("usage:update", Value::Object(mine)); }
    }
    pub fn on_account_change(&mut self, provider: &str) {
        if self.operation.is_none() { return }
        let multi = accounts::PROVIDERS.contains(&provider); let target = if multi { self.account_for(provider, None) } else { None }; if multi && target.is_none() { return }
        self.notify("accounts-changed", provider.into());
        for sv in self.roster() {
            let n = s(&sv["name"]); if sv["provider"] != provider && sv["template"]["provider"] != provider { continue }
            // Put on an account of its own: it stays there as long as that account exists.
            if multi && let Some(pin) = super::engine_agent::account_pin(&n, &sv["template"]) && self.accounts().get(provider, pin).is_some() { continue }
            if let Some(t) = &target && let Some(x) = self.saved_mut(&n) { x["accountId"] = t["id"].clone(); }
            let Some(ag) = self.agent(&n) else { continue }; if js::truthy(&sv["stopped"]) || target.as_ref().is_some_and(|t| ag.account_id.as_deref() == t["id"].as_str()) { continue }
            let serial = ag.serial; if let Some(old) = self.account_moves.remove(&n) { self.clear(Some(old)); }
            let tries = Arc::new(std::sync::atomic::AtomicU32::new(0)); let n2 = n.clone();
            let mv = move |e: &mut Engine| {
                let stopped = e.saved(&n2).is_none_or(|x| js::truthy(&x["stopped"]));
                if !e.same(&n2, serial) || stopped || tries.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1 > 3600 { if let Some(t) = e.account_moves.remove(&n2) { e.clear(Some(t)); } return }
                let busy = e.is_working(&n2) || e.agent(&n2).is_some_and(|x| x.answering || x.submitting); if busy { return }
                if let Some(t) = e.account_moves.remove(&n2) { e.clear(Some(t)); } let _ = e.agent_action(&n2, "restart");
            };
            let mv = Arc::new(mv); let m2 = mv.clone(); let id = self.every(1000, move |e| m2(e)); self.account_moves.insert(n.clone(), id); mv(self);
        }
        self.save_operation();
    }
    pub fn side_terminal(&mut self, name: &str, file: &str, args: Vec<String>, cwd: &str, env: Vec<(String, String)>, listed: bool, title: &str, server: Option<String>, on_exit: impl FnOnce(&mut Engine, i64) + Send + 'static, mut answer: Option<servers::Answerer>) -> Result<()> {
        if let Some(x) = self.shells.remove(name) { x.terminal.kill(); }
        let me = self.me.clone(); let n = name.to_string(); let exit = Arc::new(Mutex::new(Some(on_exit))); let writer: Arc<Mutex<Option<Arc<pty::Term>>>> = Default::default(); let w2 = writer.clone();
        let t = pty::spawn(&pty::Start { file: file.into(), args, line: None, cwd: cwd.into(), env, without: vec![], cols: 100, rows: 24 }, move |x| match x {
            pty::Said::Text(d) => { if let Some(a) = answer.as_mut() && let servers::Say::Type(k) = a.hear(&d) && let Some(t) = w2.lock().unwrap().as_ref() { t.write(&k); } let n = n.clone(); me.post(move |e| { let limit = if e.shells.get(&n).is_some_and(|x| x.listed) { (600000, 400000) } else { (300000, 200000) }; if let Some(x) = e.shells.get_mut(&n) { x.output.push_str(&d); if js::len(&x.output) > limit.0 { x.output = js::last(&x.output, limit.1).to_string(); } } e.terminal_out(&n, &d); }) }
            pty::Said::Exit(c) => { let n = n.clone(); let f = exit.lock().unwrap().take(); me.post(move |e| { if let Some(x) = e.shells.get_mut(&n) { x.exited = true; } if let Some(f) = f { f(e, c) } }) }
        })?;
        *writer.lock().unwrap() = Some(t.clone());
        self.shells.insert(name, Shell { terminal: t, output: String::new(), cwd: cwd.into(), title: title.into(), exited: false, server, listed });
        Ok(())
    }
    fn provider_action(&mut self, id: &str, kind: &str) -> Result<String> {
        let name = format!("provider-{id}-{kind}"); let o = self.provider_opts(id, None);
        let spec = providers::action_spec(&|c| providers::resolve_command(c), id, kind, &o)?;
        let mut env: Vec<(String, String)> = o.env.iter().map(|(k, v)| (k.clone(), js::lit(Some(v)))).collect(); if let Some(e) = &spec.env { env.extend(e.iter().map(|(k, v)| (k.clone(), js::lit(Some(v))))); }
        let (id2, kind2, n2) = (id.to_string(), kind.to_string(), name.clone());
        self.side_terminal(&name, &spec.file, spec.args.clone(), &js::home().to_string_lossy(), env, false, "", None, move |e, code| { e.notify("provider:done", json!({ "id": id2, "kind": kind2, "exitCode": code, "name": n2 })); if kind2 == "switch" && code == 0 { e.account_switched(&id2) } else { e.notify("accounts-changed", id2.into()) } }, None)?;
        Ok(name)
    }
    fn account_add(&mut self, provider: &str, label: &Value) -> Result<Value> {
        let account = self.accounts().add(provider, label)?; self.notify("accounts-changed", provider.into());
        let name = format!("provider-{provider}-login-{}", s(&account["id"]));
        let o = providers::Opts { account: Some(account.clone()), ..Default::default() };
        let spec = providers::action_spec(&|c| providers::resolve_command(c), provider, "login", &o)?;
        let mut env: Vec<(String, String)> = accounts::env_for(provider, &account).into_iter().map(|(k, v)| (k.to_string(), v)).collect(); if let Some(e) = &spec.env { env.extend(e.iter().map(|(k, v)| (k.clone(), js::lit(Some(v))))); }
        let (p, acc, n2) = (provider.to_string(), account.clone(), name.clone());
        self.side_terminal(&name, &spec.file, spec.args.clone(), &js::home().to_string_lossy(), env, false, "", None, move |e, code| {
            let (email, plan) = accounts::meta(&p, &s(&acc["dir"])); if !email.is_empty() || !plan.is_empty() { let _ = e.accounts().update_meta(&p, &s(&acc["id"]), &json!({ "email": email, "plan": plan })); }
            let switched = accounts::has_login(&p, &s(&acc["dir"])) != Some(false) && e.accounts().activate(&p, &s(&acc["id"])).is_ok();
            e.notify("provider:done", json!({ "id": p, "kind": "login", "exitCode": code, "name": n2 }));
            if switched { e.account_switched(&p) } else { e.notify("accounts-changed", p.clone().into()) }
        }, None)?;
        Ok(json!({ "account": account, "terminal": name, "list": self.accounts().list(Some(provider)) }))
    }
    fn shell_open(&mut self, requested: Option<&str>) -> Result<String> {
        self.shell_seq += 1; let name = format!("shell-{}", self.shell_seq); let ui = self.ui();
        let is_dir = |p: &str| !p.is_empty() && Path::new(p).is_dir();
        let explicit = requested.map(js::trim).filter(|r| !r.is_empty()).map(|r| if js::is_absolute(r) { js::full(r) } else { js::resolve(&self.workspace, r) });
        let wanted = ui.get("terminalCwd").map(s).filter(|c| is_dir(c));
        let cwd = explicit.filter(|e| is_dir(e)).or(wanted).unwrap_or_else(|| if self.workspace.is_empty() { js::home().to_string_lossy().into_owned() } else { self.workspace.clone() });
        let (file, args, env) = shell_spec(&ui);
        let title = format!("Terminal {}", self.shell_seq);
        self.side_terminal(&name, &file, args, &cwd, env, true, &title, None, |e, _| e.notify("shells-changed", Value::Null), None).map_err(|e| anyhow!("Could not start {file}: {e}. Pick another shell in Settings > Terminal."))?;
        self.notify("shells-changed", Value::Null); Ok(name)
    }
    fn server_store<T>(&self, f: impl FnOnce(&servers::Servers) -> T) -> T { let seal = self.seal(); f(&servers::Servers::new(&self.global_dir().join("servers.json"), Some(&seal))) }
    fn vpn_known(&self, id: &str) -> bool { let seal = self.seal(); super::vpns::Vpns::new(&self.global_dir().join("vpns.json"), &seal, &self.global_dir()).get(id).is_some() }
    fn server_connect(&mut self, id: &str) -> Result<String> {
        let (x, sec) = self.server_store(|st| { let x = st.get(id); let sec = x.as_ref().map(|v| st.secrets(v)); (x, sec) }); let Some(x) = x else { bail!("Server not found") };
        let way = { let seal = self.seal(); let all = self.server_store(|st| st.list()); super::vpns::Vpns::new(&self.global_dir().join("vpns.json"), &seal, &self.global_dir()).prepare(&x, &all)? };
        self.shell_seq += 1; let name = format!("shell-{}", self.shell_seq);
        let cwd = format!("{}{}", if js::truthy(&x["user"]) { format!("{}@", s(&x["user"])) } else { String::new() }, s(&x["host"]));
        let answer = sec.map(servers::Answerer::new);
        self.side_terminal(&name, if cfg!(windows) { "ssh.exe" } else { "/usr/bin/ssh" }, servers::ssh_args(&x, false, false, &way), &js::home().to_string_lossy(), way.env.clone(), true, &s(&x["name"]), Some(s(&x["id"])), |e, _| e.notify("shells-changed", Value::Null), answer)?;
        if let Some(sh) = self.shells.get_mut(&name) { sh.cwd = cwd; }
        self.notify("shells-changed", Value::Null); Ok(name)
    }
    fn provider_check(&mut self, id: String, reply: Reply) {
        if id != "local" && !id.starts_with("local:") {
            if let Some((at, v)) = PROVIDER_CHECKS.lock().unwrap().get(&id).cloned() && now() - at < 60000 { return reply(Ok(v)) }
            let o = self.provider_opts(&id, None);
            std::thread::spawn(move || { let r = providers::Ctx::real().check(&|c| providers::resolve_command(c), &id, &o); if let Ok(v) = &r { PROVIDER_CHECKS.lock().unwrap().insert(id, (now(), v.clone())); } reply(r) });
            return
        }
        let model = id.strip_prefix("local:").map(super::engine_agent::local_model_of_id); let l = self.local.clone();
        std::thread::spawn(move || {
            let config = l.read(model.as_deref().unwrap_or(""));
            let cli = if config.as_ref().is_some_and(local_ai::LocalAi::via_codex) { "codex" } else { "opencode" }; let installed = providers::resolve_command(cli).is_ok();
            let status = match (&config, installed) { (Some(c), true) => l.check(c).ok(), _ => None };
            let name = config.as_ref().map(|c| { let lb = l.label(&s(&c["model"])); if lb.is_empty() { if js::truthy(&c["name"]) { s(&c["name"]) } else { "Custom AI".into() } } else { lb } }).unwrap_or_else(|| "Custom AI".into());
            let st = status.clone().unwrap_or(Value::Null); let ok = js::truthy(&st["ok"]); let matches = js::truthy(&st["matches"]);
            let detail = if !installed { if cli == "codex" { "The Codex CLI is required.".to_string() } else { "OpenCode is required.".into() } } else if config.is_none() { "Configure a custom AI provider in Providers.".into() } else if !ok { if js::truthy(&st["error"]) { s(&st["error"]) } else { "Server is offline.".into() } } else if !matches { "Configured model was not found on the server.".into() } else { s(&config.as_ref().unwrap()["baseURL"]) };
            reply(Ok(json!({ "id": id, "name": name, "installed": installed, "auth": if ok && matches { "signed-in" } else { "error" }, "detail": detail, "models": config.map(|c| vec![c["model"].clone()]).unwrap_or_default() })))
        });
    }
    fn ui_set(&mut self, p: &Value) -> Result<Value> {
        let mut next = self.ui(); let Some(o) = p.as_object() else { return Ok(next.into()) };
        let str_in = |k: &str, l: &[&str]| o.get(k).and_then(Value::as_str).filter(|v| l.contains(v)).map(String::from);
        if let Some(v) = str_in("scene", &["studio", "pixel", "office", "music"]) { next.insert("scene".into(), v.into()); }
        for k in ["hintSeen", "ideOpen", "officeOpen", "usageTracking", "notifyBossDone", "codexAppServer", "ideEditorOnFile", "ideTreeToggle", "toolUpdates"] { if let Some(b) = o.get(k).filter(|v| v.is_boolean()) { next.insert(k.into(), b.clone()); } }
        let finite = |k: &str| o.get(k).and_then(Value::as_f64).filter(|x| x.is_finite());
        if let Some(h) = finite("officeHeight") { next.insert("officeHeight".into(), (h.round().clamp(160., 1600.) as i64).into()); }
        if let Some(v) = str_in("voiceLang", &["tr", "en", "auto"]) { if next.get("voiceLang").and_then(Value::as_str) != Some(v.as_str()) && let Some(w) = self.host.whisper() { w.stop(); } next.insert("voiceLang".into(), v.into()); }
        if let Some(v) = str_in("voiceEngine", &super::whisper::ENGINES) { if next.get("voiceEngine").and_then(Value::as_str) != Some(v.as_str()) && let Some(w) = self.host.whisper() { std::thread::spawn(move || w.stop()); } next.insert("voiceEngine".into(), v.into()); }
        if let Some(m) = o.get("voiceMic").and_then(Value::as_str).filter(|m| js::len(m) <= 300) { next.insert("voiceMic".into(), m.into()); }
        let mut rekey = false; if let Some(k) = o.get("voiceShortcut").filter(|k| super::voice_key::valid(k)) { next.insert("voiceShortcut".into(), k.clone()); rekey = true; }
        if let Some(t) = o.get("terminalShell").and_then(Value::as_str).filter(|t| regex::Regex::new(r"^[\w-]{1,20}$").unwrap().is_match(t)) { next.insert("terminalShell".into(), t.into()); }
        for k in ["terminalPath", "terminalArgs", "terminalCwd"] { if let Some(v) = o.get(k).and_then(Value::as_str).filter(|v| js::len(v) <= 1000) { next.insert(k.into(), js::trim(v).into()); } }
        if let Some(v) = str_in("navIcons", &["mono", "color", "art"]) { next.insert("navIcons".into(), v.into()); }
        let mut theme = None; if let Some(v) = str_in("theme", &["courier", "dark", "light", "frosted"]) { next.insert("theme".into(), v.clone().into()); next.insert("themeMigrated".into(), true.into()); theme = Some(v); }
        if let Some(tc) = o.get("themeColors").filter(|v| v.is_object()) {
            let mut clean = Map::new(); let hex = regex::Regex::new(r"^#[0-9a-fA-F]{6}$").unwrap();
            for (t, own) in tc.as_object().unwrap() { if ["courier", "dark", "light", "frosted"].contains(&t.as_str()) && own.is_object() { let mut c = Map::new(); for k in ["accent", "background", "surface", "text"] { if let Some(v) = own[k].as_str().filter(|v| hex.is_match(v)) { c.insert(k.into(), v.into()); } } clean.insert(t.clone(), c.into()); } }
            next.insert("themeColors".into(), clean.into());
        }
        if let Some(v) = str_in("bossDelegation", &["balanced", "solo", "team"]) { next.insert("bossDelegation".into(), v.into()); }
        if let Some(w) = finite("ideWidth") { next.insert("ideWidth".into(), (w.round().clamp(420., 3000.) as i64).into()); }
        if let Some(rf) = o.get("railFolders").filter(|r| r.is_object() && r["order"].is_array() && r["folders"].is_array()) {
            let st = |v: &Value, n: usize| v.as_str().map(|x| js::cut(x, n).to_string()).unwrap_or_default();
            let order: Vec<String> = rf["order"].as_array().unwrap().iter().take(200).map(|x| st(x, 200)).filter(|x| !x.is_empty()).collect();
            let folders: Vec<Value> = rf["folders"].as_array().unwrap().iter().take(50).filter(|f| f.is_object()).map(|f| { let nm = st(&f["name"], 24); json!({ "id": st(&f["id"], 20), "name": if nm.is_empty() { "Folder".into() } else { nm }, "open": js::truthy(&f["open"]), "items": f["items"].as_array().map(|l| l.iter().take(100).map(|x| st(x, 200)).filter(|x| !x.is_empty()).collect::<Vec<_>>()).unwrap_or_default() }) }).filter(|f| f["id"] != "").collect();
            next.insert("railFolders".into(), json!({ "order": order, "folders": folders }));
        }
        let mut indexing = None; if let Some(ix) = o.get("indexing").filter(|v| v.is_object()) { let n = super::skip_dirs::normalize(ix); next.insert("indexing".into(), n.clone()); indexing = Some(n); }
        fs::create_dir_all(self.global_dir())?; fs::write(self.ui_file(), serde_json::to_string_pretty(&Value::from(next.clone()))?)?;
        if let Some(n) = indexing { self.apply_indexing(&n); }
        if rekey { self.host.register_voice_key(); } if let Some(t) = theme { self.host.set_theme(&t); }
        Ok(next.into())
    }
}
fn num0(v: &Value) -> Value { let n = super::small::number(v); if n.is_finite() && n != 0. { activity_num(n) } else { 0.into() } }
fn activity_num(n: f64) -> Value { super::activity::num(n) }
fn go(reply: Reply, f: Box<dyn FnOnce() -> Result<Value> + Send>) { std::thread::spawn(move || reply(f())); }
static SKILL_PREVIEW: Mutex<Option<skills::Skills>> = Mutex::new(None);
pub static PROVIDER_CHECKS: std::sync::LazyLock<Mutex<std::collections::HashMap<String, (i64, Value)>>> = std::sync::LazyLock::new(Default::default);
pub(super) static USAGE: std::sync::OnceLock<usage::Usage> = std::sync::OnceLock::new();

fn on_path(exe: &str) -> Option<String> { std::env::split_paths(&std::env::var_os("PATH")?).filter(|d| !d.as_os_str().is_empty()).map(|d| d.join(exe)).find(|f| f.is_file()).map(|f| f.to_string_lossy().into_owned()) }
#[cfg(windows)]
fn git_bash() -> Option<String> {
    let mut roots = vec![]; if let Some(g) = on_path("git.exe") { let d = Path::new(&g).parent().unwrap().to_path_buf(); roots.push(d.join("..")); roots.push(d.join("..").join("..")); }
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    roots.push(Path::new(&if env("ProgramFiles").is_empty() { "C:/Program Files".into() } else { env("ProgramFiles") }).join("Git")); roots.push(Path::new(&env("LOCALAPPDATA")).join("Programs").join("Git")); roots.push(Path::new(&env("ProgramFiles(x86)")).join("Git"));
    roots.into_iter().map(|r| r.join("bin").join("bash.exe")).find(|f| f.is_file()).map(|f| js::full(&f.to_string_lossy()))
}
#[cfg(not(windows))]
fn shell_choices() -> Vec<Value> {
    // the mac: the user's own login shell first, then the others it has
    let mut l = vec![]; let mine = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    for (id, label, path) in [("zsh", "zsh", "/bin/zsh"), ("bash", "bash", "/bin/bash")] { if Path::new(path).exists() { l.push(json!({ "id": id, "label": label, "path": path })); } }
    for (id, label) in [("fish", "fish"), ("nu", "Nushell")] { if let Some(p) = on_path(id) { l.push(json!({ "id": id, "label": label, "path": p })); } }
    if let Some(i) = l.iter().position(|c| c["path"] == mine.as_str()) { let c = l.remove(i); l.insert(0, c); }
    l.push(json!({ "id": "custom", "label": "Custom…", "path": "" })); l
}
#[cfg(not(windows))]
fn shell_spec(ui: &Map<String, Value>) -> (String, Vec<String>, Vec<(String, String)>) {
    let id = ui.get("terminalShell").map(s).filter(|x| !x.is_empty()).unwrap_or_default();
    let path = ui.get("terminalPath").map(s).unwrap_or_default();
    if id == "custom" && !path.is_empty() { let a = ui.get("terminalArgs").map(s).unwrap_or_default(); let args = regex::Regex::new(r#""[^"]*"|\S+"#).unwrap().find_iter(&a).map(|m| m.as_str().trim_matches('"').to_string()).collect(); return (path, args, vec![]) }
    let l = shell_choices(); let hit = l.iter().find(|c| c["id"] == id.as_str()).or(l.first()).cloned().unwrap_or_else(|| json!({ "path": "/bin/zsh" }));
    // a login shell, as Terminal opens one, so the user's PATH and prompt are there
    (s(&hit["path"]), vec!["-l".into()], vec![("TERM_PROGRAM".into(), "Dispatch".into())])
}
#[cfg(windows)]
fn shell_choices() -> Vec<Value> {
    let mut l = vec![json!({ "id": "powershell", "label": "Windows PowerShell", "path": "powershell.exe" })];
    if let Some(p) = on_path("pwsh.exe") { l.push(json!({ "id": "pwsh", "label": "PowerShell 7", "path": p })); }
    l.push(json!({ "id": "cmd", "label": "Command Prompt", "path": "cmd.exe" }));
    if let Some(b) = git_bash() { l.push(json!({ "id": "gitbash", "label": "Git Bash", "path": b })); }
    if let Some(w) = on_path("wsl.exe") { l.push(json!({ "id": "wsl", "label": "WSL", "path": w })); }
    l.push(json!({ "id": "custom", "label": "Custom…", "path": "" })); l
}
#[cfg(windows)]
fn shell_spec(ui: &Map<String, Value>) -> (String, Vec<String>, Vec<(String, String)>) {
    let id = ui.get("terminalShell").map(s).filter(|x| !x.is_empty()).unwrap_or_else(|| "powershell".into());
    let path = ui.get("terminalPath").map(s).unwrap_or_default();
    if id == "custom" && !path.is_empty() { let a = ui.get("terminalArgs").map(s).unwrap_or_default(); let args = regex::Regex::new(r#""[^"]*"|\S+"#).unwrap().find_iter(&a).map(|m| m.as_str().trim_matches('"').to_string()).collect(); return (path, args, vec![]) }
    let hit = shell_choices().into_iter().find(|c| c["id"] == id.as_str());
    match (id.as_str(), hit) {
        ("gitbash", Some(h)) => (s(&h["path"]), vec!["--login".into(), "-i".into()], vec![("CHERE_INVOKING".into(), "1".into()), ("MSYSTEM".into(), "MINGW64".into())]),
        ("cmd", _) => ("cmd.exe".into(), vec![], vec![]),
        ("pwsh", Some(h)) => (s(&h["path"]), vec!["-NoLogo".into()], vec![]),
        ("wsl", Some(h)) => (s(&h["path"]), vec![], vec![]),
        _ => ("powershell.exe".into(), vec!["-NoLogo".into()], vec![]),
    }
}
