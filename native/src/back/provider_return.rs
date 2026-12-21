//! Operation-local, explicit return to a previous Boss session.
use anyhow::{Result, ensure};
use serde_json::{Value, json};
pub fn remember(saved: &Value) -> Value {
    let mut slots = saved["providerReturns"].clone();
    if !slots.is_object() {
        slots = json!({})
    }
    let p = saved["provider"].as_str().unwrap_or_default();
    if matches!(p, "codex" | "claude")
        && saved["template"]["provider"] == p
        && saved["chatId"].as_str().is_some_and(|s| !s.is_empty())
        && saved["sessionId"].as_str().is_some_and(|s| !s.is_empty())
    {
        slots[p] = json!({"chatId":saved["chatId"],"sessionId":saved["sessionId"],"accountId":saved["accountId"],"template":saved["template"]});
    }
    slots
}
pub fn restore(
    slots: &Value,
    p: &str,
    account: &Value,
    read: impl FnOnce(&str) -> Option<Value>,
) -> Result<Value> {
    let slot = &slots[p];
    ensure!(
        matches!(p, "claude" | "codex") && slot["template"]["provider"] == p,
        "No saved session for this provider. Choose New chat."
    );
    ensure!(
        slot["accountId"] == *account,
        "Switch to the original account to resume this chat."
    );
    let id = slot["chatId"].as_str().unwrap_or_default();
    ensure!(
        !id.is_empty()
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "Invalid saved chat"
    );
    let chat = read(id).unwrap_or_default();
    ensure!(
        chat["id"] == id
            && chat["provider"] == p
            && chat["sessionId"] == slot["sessionId"]
            && chat["sessionId"].as_str().is_some_and(|x| !x.is_empty()),
        "Saved chat is missing or changed. Choose New chat."
    );
    Ok(slot.clone())
}
#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires a fresh temporary DISPATCH_HOME and Node"]
    fn isolated_boss_switch() {
        let home = std::path::PathBuf::from(std::env::var_os("DISPATCH_HOME").unwrap());
        assert_eq!(home.parent(), Some(std::env::temp_dir().as_path()));
        assert!(
            home.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("dispatch-switch-")
        );
        std::fs::create_dir(&home).unwrap();
        let work = home.join("work");
        std::fs::create_dir(&work).unwrap();
        let script = home.join("terminal.cjs");
        std::fs::write(
            &script,
            "process.stdin.resume();setTimeout(()=>process.exit(),20000)",
        )
        .unwrap();
        let (mut engine, _pump) = crate::back::engine::isolated_test_engine(&work, script.clone());
        engine.demo = true;
        engine.opts.demo_script = Some(script);
        let template = json!({"provider":"codex","model":"sample","body":"Test","extra":{"dispatch_mcp":"ddgs"}});
        engine
            .start_agent("boss", &template, None, false, false)
            .unwrap();
        let first = engine.saved("boss").unwrap().clone();
        assert!(
            engine
                .boss_switch(&json!({"provider":"claude","resume":true}))
                .is_err()
        );
        assert_eq!(engine.saved("boss").unwrap()["chatId"], first["chatId"]);
        assert!(engine.agent("boss").is_some());
        engine.boss_switch(&json!({"provider":"claude"})).unwrap();
        let second = engine.saved("boss").unwrap().clone();
        assert_ne!(first["chatId"], second["chatId"]);
        for item in [&first, &second] {
            engine
                .boss_switch(&json!({"provider":item["provider"],"resume":true}))
                .unwrap();
            for k in ["chatId", "sessionId", "template", "provider"] {
                assert_eq!(engine.saved("boss").unwrap()[k], item[k]);
            }
        }
        engine.stop_agents();
    }
    use super::*;
    #[test]
    fn round_trip_is_scoped_and_preserves_tools() {
        let mut slots = json!({});
        for p in ["codex", "claude"] {
            let s = json!({"provider":p,"accountId":"test","chatId":p,"sessionId":format!("s-{p}"),"template":{"provider":p,"extra":{"dispatch_mcp":p}},"providerReturns":slots});
            slots = remember(&s);
        }
        for p in ["codex", "claude"] {
            let chat = json!({"id":p,"provider":p,"sessionId":format!("s-{p}")});
            let r = restore(&slots, p, &json!("test"), |_| Some(chat.clone())).unwrap();
            assert_eq!(r["template"]["extra"]["dispatch_mcp"], p);
            assert!(restore(&slots, p, &json!("other"), |_| Some(chat.clone())).is_err());
            assert!(restore(&slots, p, &json!("test"), |_| None).is_err());
            assert!(
                restore(&slots, p, &json!("test"), |_| Some(
                    json!({"id":p,"provider":p,"sessionId":"wrong"})
                ))
                .is_err()
            );
        }
        assert!(restore(&slots, "other", &Value::Null, |_| None).is_err());
    }
}
