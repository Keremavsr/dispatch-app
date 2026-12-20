//! Chat-only Codex transport. Blocking protocol work never runs on the engine thread.
use super::*;
use crate::back::codex_rpc::{CodexEvent, CodexRpcConfig};
use std::time::Duration;

const BOSS: &str = "boss";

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
        let Some(item) = a.queue.pop_front() else {
            return;
        };
        let text = input(&item.msg, item.previous);
        let id = s(&item.msg["id"]);
        a.submitting = true;
        a.at_prompt = false;
        a.last_from = s(&item.msg["from"]);
        a.in_flight = Some(item);
        let me = self.me.clone();
        std::thread::spawn(move || {
            let ok = client.send(&text, &id).is_ok();
            me.post(move |e| {
                if !e.same(BOSS,serial) { return }
                let a=e.agent_mut(BOSS).unwrap();
                a.submitting=false;
                let Some(item)=a.in_flight.take() else { return };
                if ok {
                    a.delivered_at=now();
                    let _=fs::remove_file(&item.file);
                    e.deliver(BOSS);
                } else {
                    a.at_prompt=!a.turn;
                    // A timeout can mean the server already accepted the message.
                    // Keep it in history but never replay it on restart.
                    let _=fs::remove_file(&item.file);
                    e.emit_message("dispatch","you",&format!("Could not confirm delivery of message {id}. Check the conversation before resending. No automatic retry."),"send");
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
                let tool = match item["type"].as_str() {
                    Some("commandExecution") => "Shell",
                    Some("fileChange") => "Edit",
                    Some("mcpToolCall") => item["tool"].as_str().unwrap_or("MCP"),
                    Some("webSearch") => "Search",
                    _ => return,
                };
                if started {
                    json!({"steps":[{"kind":"tool","name":tool,"id":item["id"],"text":tool}]})
                } else {
                    json!({"steps":[],"answered":[item["id"]],"results":[{"id":item["id"],"error":item["status"]=="failed"}]})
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
    fn distinguish_reports() {
        let text = input(&json!({"id":"test","from":"reviewer","text":"a\nb"}), false);
        assert!(text.contains("agent report"));
        assert!(text.ends_with("a\nb"));
    }
}
