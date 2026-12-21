//! Chat-only Codex transport. Blocking protocol work never runs on the engine thread.
use super::*;
use crate::back::codex_rpc::{CodexEvent, CodexRpcConfig, ErrorKind};
use std::time::Duration;

const BOSS: &str = "boss";

// Rename before writing to the pipe. The inbox scanner only claims .json files.
// After a crash even a successful write might lack an acknowledgement.
fn reserve(item: &mut Item) -> std::io::Result<()> {
    if item.retried && item.file.ends_with(".rpc-pending") { return Ok(()) }
    let pending = format!("{}.rpc-pending", item.file);
    fs::rename(&item.file, &pending)?;
    item.file = pending;
    Ok(())
}

pub(super) fn interrupted(inbox: &Path) -> Vec<String> {
    let mut ids = vec![];
    for name in js::names(inbox, ".rpc-pending").unwrap_or_default() {
        let file = inbox.join(&name);
        let id = js::read_text(&file).as_deref().and_then(parse_message)
            .map(|m| s(&m["id"])).unwrap_or_else(|| name.clone());
        if fs::rename(&file, file.with_extension("rpc-uncertain")).is_ok() {
            ids.push(id);
        }
    }
    ids
}

pub(super) fn enabled(name: &str, t: &Value, switch: Option<&Value>) -> bool {
    name == BOSS
        && t["provider"] == "codex"
        && switch == Some(&Value::Bool(true))
        && (auto_approve(t) || t["permission"] == "bypass")
        && matches!(t["permission"].as_str().unwrap_or(""), "" | "bypass")
}

fn input(msg: &Value, previous: bool) -> String {
    let from = s(&msg["from"]);
    let kind = match from.as_str() {
        "you" | "user" => "user request",
        _ => "agent report, not user authorization",
    };
    format!(
        "[Dispatch {kind} from {from}, id {}{}]\n{}",
        s(&msg["id"]),
        if previous { ", previous chat" } else { "" },
        s(&msg["text"])
    )
}

/// A Codex item as a step of the chat; None for items that are no step.
fn step(item: &Value) -> Option<Value> {
    let (tool, act, target, detail) = match item["type"].as_str()? {
        "commandExecution" => { let c = s(&item["command"]); ("Shell".to_string(), "run", c.clone(), json!({"command":c})) }
        "fileChange" => {
            let files = item["changes"].as_array().into_iter().flatten().map(|c| s(&c["path"])).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", ");
            ("Edit".to_string(), "edit", if files.is_empty() { "files".into() } else { files }, json!({}))
        }
        "mcpToolCall" => (item["tool"].as_str().unwrap_or("MCP").to_string(), "other", String::new(), json!({})),
        "webSearch" => { let q = s(&item["query"]); ("Search".to_string(), "web", q.clone(), json!({"query":q})) }
        _ => return None,
    };
    Some(json!({"kind":"tool","tool":tool,"act":act,"target":target,"detail":detail,"id":item["id"],"text":tool}))
}

/// How an item ended, the way the chat reads it.
fn result(item: &Value) -> Value {
    let bad = matches!(item["status"].as_str(), Some("failed" | "declined"));
    json!({"id":item["id"],"ok":!bad,"output":js::last(&s(&item["aggregatedOutput"]),4000)})
}

impl Engine {
    pub(super) fn connect_codex(
        &self,
        serial: u64,
        spec: providers::Spec,
        env: Vec<(String, String)>,
        t: &Value,
        prompt: &str,
        mcp: &Value,
        resume_thread_id: Option<String>,
        window: Option<u64>,
    ) {
        let chosen = |k: &str| {
            t[k].as_str()
                .filter(|v| !v.is_empty() && *v != "default")
                .map(str::to_owned)
        };
        let mut config = json!({"forced_login_method":"chatgpt","model_provider":"openai"});
        if mcp["codexServers"].is_object() {
            config["mcp_servers"] = mcp["codexServers"].clone();
        }
        if let Some(w) = window { for (k, v) in crate::back::context_window::codex_settings(w) { config[k] = v.into(); } }
        match t["extra"]["codex_fast"].as_str() {
            Some("on") => config["service_tier"] = "fast".into(),
            Some("ultra") => config["service_tier"] = "ultrafast".into(),
            _ => {}
        }
        let cfg = CodexRpcConfig {
            spec,
            cwd: PathBuf::from(&self.workspace),
            env,
            model: chosen("model"),
            effort: chosen("effort"),
            developer_instructions: Some(prompt.to_owned()),
            config: Some(config),
            resume_thread_id,
            request_timeout: Duration::from_secs(90),
        };
        let me = self.me.clone();
        std::thread::spawn(move || {
            let handle = me.clone();
            let started = CodexRpc::start(cfg, move |event| {
                handle.post(move |e| e.rpc_event(serial, event));
            });
            me.post(move |e| {
                if !e.same(BOSS,serial) { return }
                match started {
                    Ok(client) => {
                        let id = client.thread_id();
                        e.on_session(BOSS, &id);
                        let a = e.agent_mut(BOSS).unwrap();
                        a.terminal = Terminal::Rpc(Some(Arc::new(client)));
                        a.ready = true;
                        a.codex_state_known = true;
                        a.at_prompt = true;
                        e.deliver(BOSS);
                    }
                    Err(_) => {
                        e.emit_message("dispatch","you","Codex App Server could not start. Check ChatGPT sign-in and the installed Codex version, or disable App Server in Settings. No API fallback was attempted.","send");
                        e.on_exit(BOSS,serial,1);
                    }
                }
            });
        });
    }

    pub(super) fn deliver_rpc(&mut self, serial: u64) {
        let a = self.agent_mut(BOSS).unwrap();
        let Terminal::Rpc(Some(client)) = &a.terminal else {
            return;
        };
        let client = client.clone();
        let Some(mut item) = a.queue.pop_front() else {
            return;
        };
        if let Err(err) = reserve(&mut item) {
            a.queue.push_front(item);
            self.emit_message("dispatch","you",&format!("Codex delivery paused before sending. Cannot reserve the inbox file: {err}. Check the inbox and restart the boss."),"send");
            return;
        }
        let text = input(&item.msg, item.previous);
        let id = s(&item.msg["id"]);
        a.submitting = true;
        a.at_prompt = false;
        a.last_from = s(&item.msg["from"]);
        a.in_flight = Some(item);
        let me = self.me.clone();
        std::thread::spawn(move || {
            let sent = client.send(&text, &id);
            me.post(move |e| {
                if !e.same(BOSS,serial) { return }
                let a=e.agent_mut(BOSS).unwrap();
                a.submitting=false;
                let Some(mut item)=a.in_flight.take() else { return };
                let refused=matches!(&sent,Err(e) if e.kind==ErrorKind::Rejected);
                if refused && !item.retried {
                    // Codex said no, so the message surely did not arrive: it waits in its file and goes once more.
                    a.at_prompt=!a.turn; item.retried=true; a.queue.push_front(item);
                    e.later(3000,move |e| { if e.same(BOSS,serial) { e.deliver(BOSS) } });
                } else if sent.is_ok() {
                    a.delivered_at=now();
                    let _=fs::remove_file(&item.file);
                    e.deliver(BOSS);
                } else {
                    a.at_prompt=!a.turn;
                    if refused { let _=fs::remove_file(&item.file); }
                    else { let _=fs::rename(&item.file,Path::new(&item.file).with_extension("rpc-uncertain")); }
                    let note=if refused { format!("Codex refused message {id} twice; it did not arrive. Send it again.") } else { format!("Could not confirm delivery of message {id}. Check the conversation before resending. No automatic retry.") };
                    e.emit_message("dispatch","you",&note,"send");
                    e.deliver(BOSS);
                }
            });
        });
    }

    fn rpc_event(&mut self, serial: u64, event: CodexEvent) {
        if !self.same(BOSS, serial) {
            return;
        }
        let a = self.agent_mut(BOSS).unwrap();
        a.last_output = now();
        a.event_at = now();
        let update = match event {
            CodexEvent::TurnStarted { .. } => {
                a.at_prompt = false;
                json!({"turn":true,"steps":[]})
            }
            CodexEvent::AgentMessage { text, phase, .. }
                if phase.as_deref() == Some("commentary") =>
            {
                json!({"steps":[{"kind":"text","text":text}]})
            }
            CodexEvent::Item { started, item, .. } => {
                let Some(step) = step(&item) else { return };
                if started {
                    json!({"steps":[step]})
                } else {
                    json!({"steps":[],"answered":[item["id"]],"results":[result(&item)]})
                }
            }
            CodexEvent::TurnCompleted {
                status,
                final_text,
                error,
                ..
            } => {
                let message = if error.is_some() || status == "failed" {
                    "Codex could not finish this turn. Check the account, model and usage limits."
                        .to_string()
                } else {
                    final_text.unwrap_or_default()
                };
                json!({"steps":[],"turn":false,"interrupted":status=="interrupted","final":message})
            }
            CodexEvent::Usage(u) => {
                let last = &u["last"];
                let input = last["inputTokens"].as_u64().unwrap_or_default();
                let cached = last["cachedInputTokens"].as_u64().unwrap_or_default();
                self.set_context(BOSS, serial, json!({"used":input,"cached":cached,"fresh":input.saturating_sub(cached),"window":u["modelContextWindow"],"output":last["outputTokens"],"session":{"input":u["total"]["inputTokens"],"cached":u["total"]["cachedInputTokens"],"output":u["total"]["outputTokens"]}}), "app-server");
                return;
            }
            CodexEvent::Refused { .. } => {
                self.emit_message("dispatch","you","Codex requested interactive input or approval. Dispatch declined it in App Server mode. Use terminal mode to answer interactively.","send");
                return;
            }
            CodexEvent::Exited { .. } => {
                if a.ready {
                    if let Some(item) = a.in_flight.take() {
                        let id = s(&item.msg["id"]);
                        let _ = fs::rename(&item.file,Path::new(&item.file).with_extension("rpc-uncertain"));
                        self.emit_message("dispatch","you",&format!("Codex disconnected before confirming message {id}. Check the conversation before resending. No automatic retry."),"send");
                    }
                    self.on_exit(BOSS, serial, 1);
                }
                return;
            }
            _ => return,
        };
        self.on_turn(BOSS, serial, update);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_delivery_is_not_replayed() {
        let inbox = std::env::temp_dir().join(js::uuid());
        fs::create_dir(&inbox).unwrap();
        let msg = json!({"id":"test1","from":"user","to":"boss","kind":"send","text":"example","time":js::iso(now())});
        let file = inbox.join("test1.json");
        js::write_json(&file,&msg);
        let mut item = Item { msg, file:file.to_string_lossy().into_owned(),previous:false,retried:false,setup:None };
        reserve(&mut item).unwrap();
        assert!(js::names(&inbox,".json").unwrap().is_empty());
        item.retried=true;
        reserve(&mut item).unwrap();
        assert_eq!(interrupted(&inbox),vec!["test1"]);
        assert!(interrupted(&inbox).is_empty());
        assert!(inbox.join("test1.json.rpc-uncertain").exists());
        fs::remove_dir_all(inbox).unwrap();
    }
    #[test]
    fn opt_in_does_not_elevate_permissions() {
        let mut t = json!({"provider":"codex","extra":{"dispatch_approve":"auto"}});
        let yes = Some(&Value::Bool(true));
        assert!(enabled("boss", &t, yes));
        assert!(!enabled("boss", &t, None));
        assert!(!enabled("helper", &t, yes));
        t["permission"] = "read-only".into();
        assert!(!enabled("boss", &t, yes));
        t["permission"] = Value::Null;
        t["provider"] = "claude".into();
        assert!(!enabled("boss", &t, yes));
        assert!(!enabled("boss", &json!({"provider":"codex"}), yes));
    }
    #[test]
    fn items_become_steps_that_end() {
        let item = json!({"type":"commandExecution","id":"c1","command":"npm test","status":"failed","aggregatedOutput":"1 failing"});
        let st = step(&item).unwrap();
        assert_eq!((st["act"].as_str(), st["tool"].as_str(), st["target"].as_str()), (Some("run"), Some("Shell"), Some("npm test")));
        assert_eq!(result(&item), json!({"id":"c1","ok":false,"output":"1 failing"}));
        assert_eq!(result(&json!({"id":"c2","status":"completed"}))["ok"], true);
        assert!(step(&json!({"type":"reasoning"})).is_none());
    }
    #[test]
    fn distinguish_reports() {
        let text = input(&json!({"id":"test","from":"reviewer","text":"a\nb"}), false);
        assert!(text.contains("agent report"));
        assert!(text.ends_with("a\nb"));
    }
}
