//! The engine's calls by their old channel names: what the window asks of one project tab.
use super::{engine::{Engine, Reply, now}, js, providers, small, teams, templates};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};
use std::{fs, path::Path};

#[path="auto_route.rs"] mod auto_route;
#[path="provider_return.rs"] mod provider_return;
fn s(v: &Value) -> String { js::text(v) }
fn arg(a: &Value, i: usize) -> Value { a.get(i).cloned().unwrap_or(Value::Null) }
fn write_pretty(f: &Path, v: &Value) -> Result<()> { if let Some(d) = f.parent() { fs::create_dir_all(d)?; } fs::write(f, serde_json::to_string_pretty(v)?)?; Ok(()) }
fn listed(all: &Value, p: &str, v: &str) -> bool { all[p].as_array().is_some_and(|l| l.iter().any(|x| x == v)) }
const LIVE_SLASH: [&str; 1] = ["claude"];
fn live_permission(provider: &str, permission: &str) -> bool { !permission.is_empty() && (provider == "claude" || (provider == "antigravity" && permission != "bypass")) }

impl Engine {
    /// A call: `reply` hears the answer, now or once the work is done.
    pub fn invoke(&mut self, channel: &str, a: Value, reply: Reply) {
        match channel {
            "send" => return self.send_call(a, reply),
            "question:answer" => { let name = s(&arg(&a, 0)); return self.answer_question(&name, arg(&a, 1), "", Box::new(move |_, r| reply(r))) }
            "enlist" => {
                let (name, template, task) = (s(&arg(&a, 0)), arg(&a, 1), s(&arg(&a, 2)));
                if let Err(e) = self.start_agent(&name, &template, None, false, true) { return reply(Err(e)) }
                let out = json!({ "name": name, "template": self.agent(&name).map(|x| x.template.clone()).unwrap_or(template) });
                if task.is_empty() { return reply(Ok(out)) }
                return self.send_message(&name, &task, "you", "", move |_, r| reply(r.map(|_| out)))
            }
            "agent:set-model" | "agent:set-effort" | "agent:set-permission" => return self.set_setting(channel, a, reply),
            _ => {}
        }
        let Some(reply) = self.call2(channel, &a, reply) else { return };
        let Some(reply) = self.call3(channel, &a, reply) else { return };
        let Some(reply) = self.call4(channel, &a, reply) else { return };
        let Some(reply) = self.call5(channel, &a, reply) else { return };
        let r = self.call(channel, &a);
        reply(r)
    }
    /// Fire and forget: keystrokes and sizes.
    pub fn on(&mut self, channel: &str, a: &Value) {
        match channel {
            "input" => {
                let (name, data) = (s(&arg(a, 0)), s(&arg(a, 1)));
                if self.host.custom_tools().is_some_and(|c| c.input(&name, &data)) { return }
                if let Some(sh) = self.shells.get(&name) { if !sh.exited { sh.terminal.write(&data); } return }
                let Some(x) = self.agent_mut(&name) else { return };
                x.typed_at = if data.ends_with('\r') { 0 } else if data.chars().next().is_some_and(|c| c as u32 >= 32) { now() } else { x.typed_at };
                if x.attention.as_deref() == Some("Trust folder") { x.trust_interacted = true; }
                let menu = x.blocked && (data.contains('\r') || data.contains('\n'));
                if menu { self.menu_answered(&name); if self.agent(&name).and_then(|x| x.question.as_ref()).is_some_and(|q| q["kind"] == "menu") { self.clear_question(&name); } }
                if let Some(x) = self.agent(&name) { x.terminal.write(&data); }
            }
            "resize" => {
                let name = s(&arg(a, 0)); let (c, r) = (arg(a, 1).as_f64().unwrap_or(0.) as u16, arg(a, 2).as_f64().unwrap_or(0.) as u16);
                if c == 0 || r == 0 { return }
                if self.host.custom_tools().is_some_and(|x| x.resize(&name, c, r)) { return }
                if let Some(sh) = self.shells.get(&name) { sh.terminal.resize(c, r); return }
                if let Some(x) = self.agent_mut(&name) { x.terminal.resize(c, r); x.view.resize(c as usize, r as usize); }
            }
            _ => {}
        }
    }
    fn call(&mut self, channel: &str, a: &Value) -> Result<Value> {
        let name = || s(&arg(a, 0));
        Ok(match channel {
            "routing:get" => self.routing(),
            "routing:set" => self.set_routing(&arg(a,0))?,
            "app:ready" => json!({ "ok": true, "workspace": self.workspace, "needsFolder": self.needs_folder, "indexStarted": self.needs_folder, "mainQuietMs": 1000 }),
            "info" => json!({ "workspace": self.workspace, "needsFolder": self.needs_folder, "demo": self.demo, "mock": Engine::is_mock(&self.workspace), "operations": self.list_operations(), "workspaces": self.recent_workspaces() }),
            "workspace" => {
                let Some(target) = arg(a, 0).as_str().filter(|t| !t.is_empty()).map(String::from).or_else(|| self.host.choose_folder()) else { return Ok(self.workspace.clone().into()) };
                if !Path::new(&target).is_dir() { bail!("Workspace is not a directory") }
                if !self.host.free(&target) { self.host.focus_folder(&target); return Ok(self.workspace.clone().into()) }
                self.switch_workspace(&target); self.host.changed(); self.workspace.clone().into()
            }
            "operations:list" => self.list_operations().into(),
            "operations:delete" => {
                let id = s(&arg(a, 0)); if !regex::Regex::new(r"^[\w-]+$").unwrap().is_match(&id) { bail!("Invalid operation") }
                if self.op_id().as_deref() == Some(&id) { self.stop_agents(); self.operation = None; }
                let _ = fs::remove_file(self.operations_dir().join(format!("{id}.json"))); let dir = self.operations_dir().join(&id);
                std::thread::spawn(move || { for _ in 0..20 { if fs::remove_dir_all(&dir).is_ok() || !dir.exists() { break } std::thread::sleep(std::time::Duration::from_millis(250)); } });
                self.list_operations().into()
            }
            "operations:resume" => self.resume(&s(&arg(a, 0)))?,
            "chat:recent" => {
                let limit = { let n = small::number(&arg(a, 0)); if arg(a, 0).is_null() { 80. } else if n.is_nan() || n == 0. { 80. } else { n } }.clamp(1., 500.) as usize;
                let Some(op) = self.operation.clone() else { return Ok(json!([])) };
                let h: Vec<Value> = self.history(&op).into_iter().filter(|m| (m["from"] == "boss" && m["to"] == "you") || ((m["from"] == "you" || m["from"] == "user") && m["to"] == "boss")).collect();
                h[h.len().saturating_sub(limit)..].to_vec().into()
            }
            "chats:list" => { let n = name(); let active = self.saved(&n).map(|x| x["chatId"].clone()).unwrap_or(Value::Null); self.chats(&n).into_iter().filter(|c| n == "boss" || c["id"] == active).map(|mut c| { c["active"] = (c["id"] == active).into(); c }).collect::<Vec<_>>().into() }
            "chats:switch" => { let id = arg(a, 1); self.switch_chat(&name(), id.as_str())? }
            "boss-providers:get" => self.boss_providers().into(),
            "boss-providers:set" => {
                let data = arg(a, 0); let Some(o) = data.as_object() else { bail!("Invalid provider settings") };
                let mut clean = Map::new();
                for (id, v) in o {
                    let plan = if js::truthy(&v["plan"]) { s(&v["plan"]) } else { "unknown".into() };
                    if !(providers::ALL.iter().any(|p| p.id == id) || id == "local") || !v.is_object() || !["unknown", "free", "paid"].contains(&plan.as_str()) || !v["note"].is_string() || js::len(&s(&v["note"])) > 500 || !v["enabled"].is_boolean() { bail!("Invalid provider settings") }
                    clean.insert(id.clone(), json!({ "enabled": v["enabled"], "plan": plan, "note": v["note"] }));
                }
                write_pretty(&self.dot().join("boss-providers.json"), &clean.into())?; true.into()
            }
            "templates:visibility:get" => js::read_json(&self.dot().join("boss-visible-templates.json")).filter(Value::is_array).unwrap_or(Value::Null),
            "templates:visibility:set" => {
                let files = arg(a, 0); let Some(l) = files.as_array().filter(|l| l.iter().all(Value::is_string)) else { bail!("Invalid template selection") };
                let mut seen: Vec<Value> = vec![]; for f in l { if !seen.contains(f) { seen.push(f.clone()); } }
                write_pretty(&self.dot().join("boss-visible-templates.json"), &seen.into())?; true.into()
            }
            "context:list" => self.processes.iter().filter_map(|(n, x)| x.context.clone().map(|c| (n.clone(), c))).collect::<Map<_, _>>().into(),
            "context:compact" => {
                let n = name(); let Some(x) = self.agent(&n) else { bail!("This provider cannot compact its conversation from here.") };
                if x.terminal.rpc() { bail!("Manual compaction requires terminal mode. Codex will still compact automatically.") }
                if !["claude", "codex"].contains(&x.provider.as_str()) { bail!("This provider cannot compact its conversation from here.") }
                if self.is_working(&n) || x.blocked || !x.ready { bail!("{n} is busy. Compact when it is idle.") }
                self.emit_message("you", &n, "/compact", "send");
                let x = self.agent_mut(&n).unwrap(); x.turn = true; x.turn_known = true; x.turn_at = now(); x.compacting = true; x.at_prompt = false; x.terminal.write("/compact\r");
                true.into()
            }
            "agent:interrupt" => self.interrupt_agent(&name(), 0).into(),
            "schedules:list" => self.schedule_list(),
            "schedules:status" => { let st = s(&arg(a, 1)); if !["active", "paused"].contains(&st.as_str()) { bail!("Unknown status") } self.schedule_store().set_status(&s(&arg(a, 0)), &st)?; self.schedule_list() }
            "schedules:add" => { let i = if arg(a, 0).is_object() { arg(a, 0) } else { json!({}) }; self.schedule_store().add(&i, &json!({ "by": "you", "approved": true }))?; let l = self.schedule_list(); self.notify("schedules", l.clone()); l }
            "schedules:edit" => { let i = if arg(a, 1).is_object() { arg(a, 1) } else { json!({}) }; self.schedule_store().edit(&s(&arg(a, 0)), &i)?; let l = self.schedule_list(); self.notify("schedules", l.clone()); l }
            "schedules:remove" => { self.schedule_store().remove(&s(&arg(a, 0)))?; self.schedule_list() }
            "schedules:run-now" => { if self.roster().is_empty() { bail!("Open a chat with your team first; schedules run inside the open operation.") } self.schedule_store().run_now(&s(&arg(a, 0)))?; self.run_schedules(); self.schedule_list() }
            "telegram:owner" => self.tg_owner().map_or(Value::Null, Value::from),
            "telegram:set-owner" => self.set_tg_owner(&js::lit(a.get(0)))?.into(),
            "output" => self.host.custom_tools().and_then(|c| c.output(&name())).or_else(|| self.agent(&name()).map(|x| x.output.clone())).filter(|o| !o.is_empty()).or_else(|| self.shells.get(&name()).map(|x| x.output.clone())).unwrap_or_default().into(),
            "start" => self.start_call(&arg(a, 0), arg(a, 1).as_str())?,
            "operation:reset" => self.reset()?,
            "templates:save-agent" => {
                let (an, nm, scope) = (name(), arg(a, 1), s(&arg(a, 2)));
                let Some(sv) = self.saved(&an) else { bail!("Agent {an} is not on this team.") }; let t = sv["template"].clone();
                let or = |k: &str, d: &str| if js::truthy(&t[k]) { t[k].clone() } else { d.into() };
                let body = s(&t["body"]); let body = body.split("\n\n## Your team:").next().unwrap_or("").to_string();
                let file = templates::save(Path::new(&self.workspace), &json!({ "name": nm, "scope": if scope == "global" { "global" } else { "project" }, "description": or("description", ""), "provider": or("provider", "claude"), "model": or("model", ""), "effort": or("effort", ""), "permission": or("permission", ""), "extra": {}, "body": body }))?;
                self.notify("templates-changed", Value::Null); json!(file)
            }
            "teams:save-current" => {
                let Some(boss) = self.saved("boss").cloned() else { bail!("No operation with a boss is open.") };
                let members: Vec<Value> = self.roster().into_iter().filter(|x| x["name"] != "boss").collect();
                if members.is_empty() { bail!("This operation has no agents besides the boss yet.") }
                let mut bt = boss["template"].clone(); bt["body"] = s(&bt["body"]).split("\n\n## Your team:").next().unwrap_or("").into();
                let tl = templates::list(Path::new(&self.workspace));
                let team = json!({ "name": arg(a, 0), "scope": if s(&arg(a, 1)) == "project" { "project" } else { "global" },
                    "boss": { "template": if js::truthy(&bt["name"]) { bt["name"].clone() } else { "boss".into() }, "provider": bt["provider"], "model": if js::truthy(&bt["model"]) { bt["model"].clone() } else { "".into() }, "snapshot": teams::pick(Some(&bt)) },
                    "members": members.iter().map(|m| { let tn = if js::truthy(&m["template"]["name"]) { m["template"]["name"].clone() } else { m["name"].clone() }; let mut t = m["template"].clone(); t["name"] = tn.clone(); json!({ "name": s(&m["name"]).to_lowercase().replace('_', "-"), "template": tn, "snapshot": teams::pick(Some(&t)) }) }).collect::<Vec<_>>() });
                let file = teams::save(Path::new(&self.workspace), &team, &tl)?; self.notify("teams-changed", Value::Null); json!(file)
            }
            "teams:list" => teams::list(Path::new(&self.workspace)).into(),
            "teams:save" => { let file = teams::save(Path::new(&self.workspace), &arg(a, 0), &templates::list(Path::new(&self.workspace)))?; self.notify("teams-changed", Value::Null); json!(file) }
            "teams:remove" => { teams::remove(Path::new(&self.workspace), &s(&arg(a, 0)))?; self.notify("teams-changed", Value::Null); true.into() }
            "tasks:list" => {
                self.board_open();
                if self.operation.is_some() { let running = self.processes.keys(); let roster = self.roster(); self.board.reconcile(|n| !running.iter().any(|r| r == n) && roster.iter().find(|x| x["name"] == n).is_none_or(|x| js::truthy(&x["stopped"])), now()); }
                self.board.list().into()
            }
            "agent:working" => self.is_working(&name()).into(),
            "boss:change" => self.boss_change(arg(a, 0), arg(a, 1).as_str())?,
            "boss:switch" => self.boss_switch(&arg(a, 0))?,
            "agent:action" => self.agent_action(&name(), &s(&arg(a, 1)))?.into(),
            "agent:keeps-chat" => self.keeps_chat(&name()).into(),
            "debug:agent" => self.agent(&name()).map_or(Value::Null, |x| json!({ "command": x.command, "args": x.args, "prompt": x.prompt })),
            "questions:list" => self.processes.iter().filter_map(|(n, x)| x.question.clone().map(|q| (n.clone(), q))).collect::<Map<_, _>>().into(),
            "attention:list" => { let mut m = Map::new(); for n in &self.exited { m.insert(n.clone(), "Exited".into()); } for (n, x) in self.processes.iter() { if let Some(r) = &x.attention { m.insert(n.clone(), r.clone().into()); } } m.into() }
            "attention:trust" => {
                write_pretty(&self.dot().join("trust.json"), &json!({ "trusted": true }))?;
                let mut manual = vec![]; for n in self.processes.keys() { if self.agent(&n).is_some_and(|x| x.attention.as_deref() == Some("Trust folder")) && !self.answer_trust(&n) { manual.push(n); } } manual.into()
            }
            "status" => self.status(),
            "dispose" => { self.dispose(); true.into() }
            _ => bail!("No handler registered for '{channel}'"),
        })
    }
    pub fn status(&self) -> Value {
        let names: Vec<String> = self.roster().iter().map(|x| s(&x["name"])).filter(|n| self.processes.has(n)).collect();
        json!({ "running": names.len(), "needs": self.exited.len() + names.iter().filter(|n| self.agent(n).is_some_and(|x| x.attention.is_some())).count(), "working": names.iter().filter(|n| self.is_working(n)).count() })
    }
    fn schedule_store(&self) -> super::schedules::Store { super::schedules::Store::new(&self.dot()) }
    fn schedule_list(&self) -> Value { self.schedule_store().list().into() }
    fn send_call(&mut self, a: Value, reply: Reply) {
        let (to, text) = (s(&arg(&a, 0)), js::lit(a.get(1)));
        if self.tg_owner().as_deref() == Some(&to) { self.tg_waiting = 0; }
        let q = self.agent(&to).and_then(|x| x.question.clone());
        if let Some(q) = &q {
            let t = js::trim(&text);
            if q["kind"] == "menu" && regex::Regex::new(r"^\d{1,2}$").unwrap().is_match(t) && let Ok(i) = text.trim().parse::<usize>() && i >= 1 && let Some(l) = q["options"].get(i - 1) && js::truthy(l) { return self.answer_question(&to, json!({ "label": l }), "", Box::new(move |_, r| reply(r))) }
            if !js::truthy(&q["kind"]) && q["questions"].as_array().is_some_and(|l| l.len() == 1) && !t.is_empty() && !t.contains('\n') { let ans = Engine::reply_as_answer(&q["questions"][0], &text); return self.answer_question(&to, json!([ans]), "", Box::new(move |_, r| reply(r))) }
        }
        let ticket=if to=="boss" && q.is_none(){self.queue_routing(&text)}else{None};
        self.send_message(&to, &text, "you", "", move |e,r| {
            if r.is_err() && let Some(key)=ticket{e.pending_routes.remove(&key);}
            reply(r.map(|_| Value::Bool(true)))
        });
    }
    fn start_call(&mut self, template: &Value, team_file: Option<&str>) -> Result<Value> {
        if let Some(tf) = team_file.filter(|t| !t.is_empty()) {
            let tl = templates::list(Path::new(&self.workspace));
            let Some(team) = teams::list(Path::new(&self.workspace)).into_iter().find(|t| t["file"] == tf) else { bail!("Team not found.") };
            let r = teams::resolve(&team, &tl)?; let members = r["members"].as_array().cloned().unwrap_or_default();
            self.stop_agents(); self.new_operation(); self.roster_hint = members.iter().map(|m| s(&m["name"])).collect();
            let go = (|| -> Result<()> { self.start_agent("boss", &r["boss"], None, false, true)?; for m in &members { self.start_agent(&s(&m["name"]), &m["template"], Some("boss"), false, true)?; self.notify("enlisted", json!({ "name": m["name"], "template": m["template"], "enlistedBy": "boss" })); } Ok(()) })();
            self.roster_hint.clear(); go?;
            let mut names = vec![json!("boss")]; names.extend(members.iter().map(|m| m["name"].clone())); return Ok(names.into())
        }
        if !js::truthy(&template["provider"]) || template["extra"]["role"] != "boss" { bail!("Choose a boss template") }
        self.stop_agents(); self.new_operation();
        let names: Vec<&str> = if self.demo { vec!["boss", "scout", "coder"] } else { vec!["boss"] };
        for n in &names { let t = if *n == "boss" { template.clone() } else { json!({ "provider": template["provider"], "model": "", "body": "" }) }; self.start_agent(n, &t, None, false, true)?; }
        Ok(json!(names))
    }
    fn reset(&mut self) -> Result<Value> {
        if self.roster().is_empty() { bail!("No operation is open.") }
        let roster: Vec<Value> = self.roster().iter().map(|x| { let mut r = json!({ "name": x["name"], "template": x["template"], "stopped": js::truthy(&x["stopped"]) }); if !x["enlistedBy"].is_null() { r["enlistedBy"] = x["enlistedBy"].clone(); } r }).collect();
        self.stop_agents();
        for x in &roster { if let Ok(rd) = fs::read_dir(self.dot().join("inbox").join(s(&x["name"]))) { for f in rd.flatten() { let _ = fs::remove_file(f.path()); } } }
        self.new_operation(); self.roster_hint = roster.iter().filter(|x| !js::truthy(&x["stopped"])).map(|x| s(&x["name"])).collect();
        let me: *mut Engine = self;
        // Both closures need the engine, one after the other; restart_roster never calls them at the same time.
        let failed = small::restart_roster(&roster, |x| unsafe { (*me).start_agent(&s(&x["name"]), &x["template"], x["enlistedBy"].as_str(), false, true) }, |x| unsafe {
            let e = &mut *me; let n = s(&x["name"]);
            if e.saved(&n).is_none() { let mut sv = json!({ "name": n, "template": x["template"], "provider": x["template"]["provider"], "model": if js::truthy(&x["template"]["model"]) { x["template"]["model"].clone() } else { "".into() } }); if !x["enlistedBy"].is_null() { sv["enlistedBy"] = x["enlistedBy"].clone(); } if let Some(l) = e.operation.as_mut().and_then(|o| o["agents"].as_array_mut()) { l.push(sv); } e.create_chat(&n); }
            if let Some(sv) = e.saved_mut(&n) { sv["stopped"] = true.into(); } e.save_operation();
        });
        self.roster_hint.clear();
        Ok(self.roster().iter().map(|x| { let mut r = json!({ "name": x["name"], "template": x["template"], "stopped": js::truthy(&x["stopped"]) }); if !x["enlistedBy"].is_null() { r["enlistedBy"] = x["enlistedBy"].clone(); } if let Some(f) = failed.iter().find(|f| f["name"] == x["name"]) { r["error"] = f["text"].clone(); } r }).collect::<Vec<_>>().into())
    }
    fn resume(&mut self, id: &str) -> Result<Value> {
        let attached = self.op_id().as_deref() == Some(id) && self.roster().iter().any(|x| self.processes.has(&s(&x["name"])));
        let op = if attached { self.operation.clone().unwrap() } else { self.list_operations().into_iter().find(|o| o["id"] == id).ok_or_else(|| anyhow!("Operation not found"))? };
        if !attached { self.finish_operation(); self.stop_agents(); }
        let log = fs::read(self.log_path()).ok();
        let mut messages: Vec<Value> = match &log { Some(log) => op["segments"].as_array().into_iter().flatten().flat_map(|sg| { let start = sg["start"].as_u64().unwrap_or(0) as usize; let end = sg["end"].as_u64().map_or(log.len(), |e| e as usize); String::from_utf8_lossy(log.get(start.min(log.len())..end.min(log.len()).max(start.min(log.len()))).unwrap_or(&[])).split('\n').filter_map(small::parse_message).filter(|m| m["to"] != "orchestrator").collect::<Vec<_>>() }).collect(), None => vec![] };
        for m in &messages { self.note_sent(m); }
        let index: std::collections::HashMap<String, usize> = messages.iter().enumerate().map(|(i, m)| (s(&m["id"]), i)).collect();
        for x in op["agents"].as_array().into_iter().flatten() {
            let an = s(&x["name"]);
            if an != "boss" && js::truthy(&x["chatId"]) { for m in messages.iter_mut() { if m["from"] == an.as_str() || m["to"] == an.as_str() { if !m["chats"].is_object() { m["chats"] = json!({}); } m["chats"][&an] = "previous".into(); } } }
            let dir = self.operations_dir().join(s(&op["id"])).join("chats").join(&an);
            let Ok(rd) = fs::read_dir(&dir) else { continue }; let mut files: Vec<String> = rd.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect(); files.sort();
            for f in files { if an != "boss" && f != format!("{}.json", s(&x["chatId"])) { continue } let Some(chat) = js::read_json(&dir.join(&f)) else { break };
                for item in chat["messages"].as_array().into_iter().flatten() { if let Some(&i) = index.get(&s(&item["id"])) { let m = &mut messages[i]; if !m["chats"].is_object() { m["chats"] = json!({}); } m["chats"][&an] = chat["id"].clone(); } } }
        }
        if attached { let starting: Vec<Value> = op["agents"].as_array().into_iter().flatten().filter(|x| self.agent(&s(&x["name"])).is_some_and(|p| p.starting)).map(|x| x["name"].clone()).collect(); return Ok(json!({ "operation": op, "messages": messages, "notes": [], "starting": starting })) }
        let mut op = op; let size = self.log_size();
        if let Some(last) = op["segments"].as_array_mut().and_then(|l| l.last_mut()) && last["end"].is_null() { last["end"] = size.into(); }
        if !op["segments"].is_array() { op["segments"] = json!([]); } op["segments"].as_array_mut().unwrap().push(json!({ "start": size, "end": null }));
        self.operation = Some(op); self.save_operation();
        let mut failed = vec![];
        for x in self.roster() { let an = s(&x["name"]); if js::truthy(&x["stopped"]) && an != "boss" { continue }
            if let Some(sv) = self.saved_mut(&an) { sv["stopped"] = false.into(); }
            if let Err(e) = self.start_agent(&an, &x["template"], x["enlistedBy"].as_str(), true, true) { if let Some(sv) = self.saved_mut(&an) { sv["stopped"] = true.into(); } failed.push(json!({ "name": an, "text": format!("{an} could not start: {e}") })); } }
        self.save_operation();
        let op = self.operation.clone().unwrap();
        for x in op["agents"].as_array().into_iter().flatten() { let an = s(&x["name"]); let p = self.agent(&an);
            let fresh = !js::truthy(&x["stopped"]) && x["provider"] != "claude" && !((x["provider"] == "codex" || p.is_some_and(|p| p.engine == "codex")) && js::truthy(&x["sessionId"])) && !["--conversation", "--session", "--session-id"].iter().any(|f| p.is_some_and(|p| p.args.iter().any(|a| a == f)));
            if fresh { failed.push(json!({ "name": an, "text": format!("{an}: started a fresh {} session; prior conversation is shown in chat.", s(&x["provider"])) })); } }
        Ok(json!({ "operation": op, "messages": messages, "notes": failed }))
    }
    fn boss_change(&mut self, mut template: Value, source: Option<&str>) -> Result<Value> {
        self.manual_route()?;
        if self.saved("boss").is_none() { bail!("Boss not found") }
        if let Some(src) = source.filter(|x| !x.is_empty()) { let Some(o) = self.saved(src).filter(|_| src != "boss") else { bail!("Agent not found") }; template = o["template"].clone(); self.agent_action(src, "dismiss")?; }
        if !js::truthy(&template["provider"]) { bail!("Choose a boss") }
        self.kill_agent("boss");
        let p = s(&template["provider"]); let acc = self.account_for(&p, None).map(|x| x["id"].clone());
        { let sv = self.saved_mut("boss").unwrap(); sv["template"] = template.clone(); sv["provider"] = p.into(); sv["model"] = if js::truthy(&template["model"]) { template["model"].clone() } else { "".into() }; match acc { Some(i) => sv["accountId"] = i, None => { sv.as_object_mut().unwrap().shift_remove("accountId"); } } sv["stopped"] = false.into(); }
        self.create_chat("boss"); self.start_agent("boss", &template, None, true, false)?; self.save_operation(); Ok(template)
    }
    fn boss_switch(&mut self, o: &Value) -> Result<Value> { self.manual_route()?; self.switch_to(o,None) }
    fn switch_to(&mut self, o:&Value, auto:Option<&Value>)->Result<Value>{
        let Some(sv) = self.saved("boss").cloned() else { bail!("Boss not found") };
        let next = if js::truthy(&o["provider"]) { s(&o["provider"]) } else { s(&sv["provider"]) }; let same = next == s(&sv["provider"]);
        if same {
            if let Some(t)=auto {
                self.kill_agent("boss");
                let b=self.saved_mut("boss").unwrap();
                b["template"]=t.clone(); b["model"]=t["model"].clone();
                if let Err(err)=self.start_agent("boss",t,None,true,true){
                    *self.saved_mut("boss").unwrap()=sv.clone();
                    let _=self.start_agent("boss",&sv["template"],None,true,true);
                    return Err(err)
                }
                self.save_operation();
                self.notify("agent-action",json!({"name":"boss","action":"restart"}));
                return Ok(t.clone())
            }
            self.kill_agent("boss");
            let acc = s(&o["accountId"]);
            if !acc.is_empty() && super::accounts::PROVIDERS.contains(&next.as_str()) { self.accounts().activate(&next, &acc)?; if let Some(sv) = self.saved_mut("boss") { sv["accountId"] = acc.into(); } } // later (usage): the account change goes to the other tabs and the usage bar
            if let Some(sv) = self.saved_mut("boss") { sv["stopped"] = false.into(); }
            let t = self.saved("boss").unwrap()["template"].clone(); self.start_agent("boss", &t, None, true, true)?; self.save_operation();
            self.notify("agent-action", json!({ "name": "boss", "action": "restart" }));
            let sv = self.saved("boss").unwrap(); return Ok(json!({ "provider": sv["provider"], "accountId": sv["accountId"], "template": sv["template"] }))
        }
        let boss_t = templates::list(Path::new(&self.workspace)).into_iter().find(|t| t["extra"]["role"] == "boss" && t["provider"] == next.as_str());
        let mut nt = match boss_t { Some(mut b) => { if js::truthy(&sv["template"]["body"]) { b["body"] = sv["template"]["body"].clone(); } b } None => { let mut t = if sv["template"].is_object() { sv["template"].clone() } else { json!({}) }; t["provider"] = next.clone().into(); t["model"] = "".into(); t } };
        let account = self.account_for(&next,None);
        let acc = account.as_ref().map(|x| x["id"].clone());
        // Upgrade only the active legacy chat whose session is still bound to this Boss.
        if let Some(id)=sv["chatId"].as_str().filter(|id|!id.is_empty() && id.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b'_'))
            && let Some(mut chat)=self.read_chat("boss",id)
            && chat["id"]==id && chat["provider"].is_null() && chat["sessionId"]==sv["sessionId"] && js::truthy(&sv["sessionId"]) {
            chat["provider"]=sv["provider"].clone();
            write_pretty(&self.chat_path("boss",id),&chat)?;
        }
        let slots=provider_return::remember(&sv);
        let returning=o["resume"]==true;
        let mut prior=Value::Null;
        if returning {
            prior=provider_return::restore(&slots,&next,acc.as_ref().unwrap_or(&Value::Null),|id|self.read_chat("boss",id))?;
            if next=="claude" && !self.demo {
                let dir=account.as_ref().map(|a|s(&a["dir"]));
                if !super::activity::claude_file(&self.workspace,&s(&prior["sessionId"]),dir.as_deref()).exists(){bail!("Claude session not found. Choose New chat.")}
            }
            nt=prior["template"].clone();
        }
        if let Some(t)=auto { nt=t.clone(); }
        self.kill_agent("boss");
        { let sv = self.saved_mut("boss").unwrap(); sv["template"] = nt.clone(); sv["provider"] = next.into(); sv["model"] = if js::truthy(&nt["model"]) { nt["model"].clone() } else { "".into() }; let m = sv.as_object_mut().unwrap(); match acc { Some(i) => { m.insert("accountId".into(), i); } None => { m.shift_remove("accountId"); } } m.shift_remove("sessionId"); m.insert("stopped".into(), false.into()); }
        self.saved_mut("boss").unwrap()["providerReturns"]=slots;
        if returning {
            let b=self.saved_mut("boss").unwrap();
            b["chatId"]=prior["chatId"].clone();
            b["sessionId"]=prior["sessionId"].clone();
        } else {self.create_chat("boss");}
        if let Err(err)=self.start_agent("boss",&nt,None,true,returning) {
            *self.saved_mut("boss").unwrap()=sv.clone();
            let _=self.start_agent("boss",&sv["template"],None,true,true);
            self.save_operation();
            return Err(err)
        }
        self.save_operation();
        self.notify("agent-action", json!({ "name": "boss", "action": "restart" }));
        let sv = self.saved("boss").unwrap(); Ok(json!({ "provider": sv["provider"], "accountId": sv["accountId"], "template": nt }))
    }
    pub fn kill_agent(&mut self, name: &str) { if let Some(mut x) = self.processes.remove(name) { self.clear(x.timer.take()); self.set_attention_of(name, &mut x, None); x.kill(); } }

    // ── Model, effort and permission: live where the CLI can, else a restart in the same conversation ──
    fn set_setting(&mut self, channel: &str, a: Value, reply: Reply) {
        let name = s(&arg(&a, 0));
        let Some(sv) = self.saved(&name).cloned() else { return reply(Err(anyhow!("Agent not found"))) };
        let p = s(&sv["template"]["provider"]);
        let account_dir=self.agent(&name).and_then(|a|a.account_dir.clone()).or_else(||self.account_for(&p,sv["accountId"].as_str()).map(|a|s(&a["dir"])));
        let allowed=|model:&str,level:&str|level.is_empty()||super::effort::levels(&super::effort::catalog(&p,account_dir.as_deref()),&p,model).iter().any(|v|v==level);
        let (field, value) = match channel {
            "agent:set-model" => { let m = js::trim(&s(&arg(&a, 1))).to_string(); if m.is_empty() || m.contains(['\r', '\n']) { return reply(Err(anyhow!("Invalid model"))) } ("model", m) }
            "agent:set-effort" => { let e = s(&arg(&a, 1)); if !allowed(&s(&sv["template"]["model"]),&e) { return reply(Err(anyhow!("This provider does not take that effort level"))) } ("effort", e) }
            _ => { let e = s(&arg(&a, 1)); if !e.is_empty() && !listed(&providers::permissions(), &p, &e) { return reply(Err(anyhow!("This provider does not take that permission mode"))) } ("permission", e) }
        };
        if name=="boss" && channel!="agent:set-permission" && let Err(e)=self.manual_route(){return reply(Err(e))}
        let reset=field=="model"&&!allowed(&value,&s(&sv["template"]["effort"]));
        if let Some(sv) = self.saved_mut(&name) { if reset{sv["template"]["effort"]="".into();} sv["template"][field] = value.clone().into(); if field == "model" { sv["model"] = value.clone().into(); } } self.save_operation();
        self.agent_switch(&name, field, &value, reply);
    }
    fn agent_switch(&mut self, name: &str, field: &str, value: &str, reply: Reply) {
        let stopped = self.saved(name).is_none_or(|sv| js::truthy(&sv["stopped"]));
        let Some(x) = self.agent(name) else { return reply(Ok(json!({ "mode": "saved" }))) }; if stopped { return reply(Ok(json!({ "mode": "saved" }))) }
        let provider = s(&self.saved(name).unwrap()["template"]["provider"]); let serial = x.serial;
        let can_slash = x.ready && x.at_prompt && !x.turn && x.in_flight.is_none() && !x.submitting && !x.answering && !x.blocked; let timer = x.switch_timer.is_some();
        let idle = !x.submitting && x.in_flight.is_none() && x.ready && x.at_prompt && !x.answering && !x.blocked;
        if field == "model" || field == "effort" {
            if LIVE_SLASH.contains(&provider.as_str()) {
                if can_slash && !timer { self.apply_slash(name, field, value); return reply(Ok(json!({ "mode": "sent" }))) }
                self.queue_switch(name, field, value); return reply(Ok(json!({ "mode": "queued" })))
            }
            return reply(self.switch_restart(name))
        }
        if live_permission(&provider, value) {
            let agy_ready = provider != "antigravity" || ["idle", "busy"].contains(&x.screen_state.as_str());
            if idle && agy_ready && !timer {
                let (n, v) = (name.to_string(), value.to_string());
                return self.live_mode(name, &provider, value, Box::new(move |e: &mut Engine, ok| {
                    if ok { e.notify("agent-setting-applied", json!({ "name": n, "field": "permission", "value": v })); return reply(Ok(json!({ "mode": "applied" }))) }
                    if !e.same(&n, serial) { return reply(Ok(json!({ "mode": "saved" }))) }
                    reply(e.switch_restart(&n))
                }))
            }
            self.queue_switch(name, "permission", value); return reply(Ok(json!({ "mode": "queued" })))
        }
        reply(self.switch_restart(name))
    }
    fn apply_slash(&mut self, name: &str, field: &str, value: &str) {
        let slash = if field == "model" { format!("/model {value}") } else { format!("/effort {}", if value.is_empty() { "auto" } else { value }) };
        if let Some(x) = self.agent_mut(name) { x.terminal.write(&format!("{slash}\r")); x.at_prompt = false; }
        self.notify("agent-setting-sent", json!({ "name": name, "field": field, "value": value }));
    }
    fn switch_restart(&mut self, name: &str) -> Result<Value> {
        self.clear_switches(name); let fresh = !self.keeps_chat(name);
        self.agent_action(name, "restart")?; Ok(json!({ "mode": if fresh { "fresh" } else { "restarted" } }))
    }
    fn clear_switches(&mut self, name: &str) { let t = self.agent_mut(name).and_then(|x| { x.pending_switches = None; x.switch_timer.take() }); self.clear(t); }
    fn queue_switch(&mut self, name: &str, field: &str, value: &str) {
        let Some(x) = self.agent_mut(name) else { return }; x.pending_switches.get_or_insert_with(Map::new).insert(field.into(), value.into());
        if x.switch_timer.is_some() { return }
        let (serial, n) = (x.serial, name.to_string()); let tries = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0)); let draining = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let id = self.every(500, move |e| {
            use std::sync::atomic::Ordering::SeqCst;
            let stopped = e.saved(&n).is_none_or(|sv| js::truthy(&sv["stopped"]));
            if !e.same(&n, serial) || stopped || tries.fetch_add(1, SeqCst) + 1 > 1200 { if e.same(&n, serial) { e.clear_switches(&n); } return }
            if draining.load(SeqCst) { return }
            let x = e.agent(&n).unwrap(); let Some(pending) = x.pending_switches.clone() else { e.clear_switches(&n); return };
            let provider = s(&e.saved(&n).unwrap()["template"]["provider"]);
            let slash_now = LIVE_SLASH.contains(&provider.as_str()) && x.ready && x.at_prompt && !x.turn && x.in_flight.is_none() && !x.submitting && !x.answering && !x.blocked;
            let idle = !x.submitting && x.in_flight.is_none() && x.ready && x.at_prompt && !x.answering && !x.blocked;
            if !idle || (!slash_now && (pending.contains_key("model") || pending.contains_key("effort"))) { return }
            let Some(field) = ["model", "effort", "permission"].into_iter().find(|f| pending.contains_key(*f)) else { e.clear_switches(&n); return };
            let value = s(&pending[field]);
            let left = { let x = e.agent_mut(&n).unwrap(); let p = x.pending_switches.as_mut().unwrap(); p.shift_remove(field); p.is_empty() };
            if left { e.clear_switches(&n); }
            if field != "permission" { e.apply_slash(&n, field, &value); return }
            draining.store(true, SeqCst); let d = draining.clone(); let n2 = n.clone();
            let v2 = value.clone(); e.live_mode(&n, &provider, &v2, Box::new(move |e: &mut Engine, ok| {
                d.store(false, SeqCst);
                if ok { e.notify("agent-setting-applied", json!({ "name": n2, "field": "permission", "value": value })); }
                else if e.same(&n2, serial) { e.clear_switches(&n2); let _ = e.switch_restart(&n2); }
            }));
        });
        if let Some(x) = self.agent_mut(name) { x.switch_timer = Some(id); }
    }
    /// Shift+Tab until the footer shows the mode (Claude, Antigravity).
    fn live_mode(&mut self, name: &str, provider: &str, permission: &str, done: Box<dyn FnOnce(&mut Engine, bool) + Send>) {
        let Some(x) = self.agent(name) else { return done(self, false) };
        if self.demo || !live_permission(provider, permission) || !x.ready || x.blocked || x.submitting || x.answering || (provider == "antigravity" && !["idle", "busy"].contains(&x.screen_state.as_str())) { return done(self, false) }
        let target = if provider == "claude" && permission == "bypass" { "bypassPermissions".to_string() } else { permission.to_string() };
        self.agent_mut(name).unwrap().answering = true; let serial = self.agent(name).unwrap().serial;
        self.mode_step(name.to_string(), serial, provider.to_string(), target, 0, done);
    }
    fn mode_step(&mut self, name: String, serial: u64, provider: String, target: String, i: u32, done: Box<dyn FnOnce(&mut Engine, bool) + Send>) {
        let finish = |e: &mut Engine, ok: bool, done: Box<dyn FnOnce(&mut Engine, bool) + Send>| { if let Some(x) = e.agent_mut(&name).filter(|x| x.serial == serial) { x.answering = false; if !x.queue.is_empty() { e.deliver(&name); } } done(e, ok) };
        let Some(x) = self.agent(&name).filter(|x| x.serial == serial) else { return finish(self, false, done) };
        if super::screen::shown_mode(&provider, &x.view.lines()) == target { return finish(self, true, done) }
        if i == 5 { return finish(self, false, done) }
        x.terminal.write("\x1b[Z");
        self.later(500, move |e| e.mode_step(name, serial, provider, target, i + 1, done));
    }
}
