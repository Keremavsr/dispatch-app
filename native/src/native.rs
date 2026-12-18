//! Calls already moved from the old core to Rust. `call` returns None for a call that still lives there.
use crate::model::Message;
use anyhow::Result;
use serde_json::Value;
use std::{fs, path::Path};

/// Not while the work is done on another computer: there its own core answers.
pub fn call(channel: &str, _args: &Value) -> Option<Result<Value>> {
    if crate::core::away() { return None }
    Some(Ok(match channel { "git:changes" => crate::back::git::changes(&crate::core::project()?), _ => return None }))
}

/// Small choices of the interface itself (a tab that stays, a view), kept in one file.
pub fn pref(name: &str) -> Option<String> { serde_json::from_slice::<Value>(&fs::read(crate::core::own_files().join("interface.json")).ok()?).ok()?[name].as_str().map(String::from) }
pub fn set_pref(name: &str, value: &str) {
    let file = crate::core::own_files().join("interface.json"); let mut all = fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(Value::is_object).unwrap_or_else(|| serde_json::json!({}));
    all[name] = value.into(); let part = file.with_extension("part"); if fs::write(&part, all.to_string()).is_ok() { let _ = fs::rename(&part, &file); }
}

/// Whether a provider's command line tool is on this computer's PATH.
pub fn installed(provider: &str) -> bool {
    if crate::core::away() { return true } // not known from here
    static FOUND: std::sync::LazyLock<Vec<&'static str>> = std::sync::LazyLock::new(|| {
        let dirs: Vec<_> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        [("claude", "claude"), ("codex", "codex"), ("antigravity", "agy"), ("opencode", "opencode"), ("qoder", "qodercli"), ("gemini", "gemini"), ("copilot", "copilot")].into_iter().filter(|(_, exe)| dirs.iter().any(|d| ["exe", "cmd"].iter().any(|e| d.join(exe).with_extension(e).is_file()))).map(|(id, _)| id).collect()
    });
    FOUND.contains(&provider)
}

/// The newest operation of a project with its messages, straight from disk: the chat is on screen before anything runs.
pub fn last_operation(project: &Path) -> Option<(Value, Vec<Message>)> {
    let dir = project.join(".dispatch");
    let op = fs::read_dir(dir.join("operations")).ok()?.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "json"))
        .filter_map(|f| serde_json::from_slice::<Value>(&fs::read(f.path()).ok()?).ok()).max_by(|a, b| a["created"].as_str().cmp(&b["created"].as_str()))?;
    let log = fs::read(dir.join("log.jsonl")).unwrap_or_default();
    let messages = messages_of(&op, &log);
    Some((op, messages))
}
pub fn messages_of(op: &Value, log: &[u8]) -> Vec<Message> {
    op["segments"].as_array().into_iter().flatten().flat_map(|s| {
        let start = (s["start"].as_u64().unwrap_or(0) as usize).min(log.len()); let end = s["end"].as_u64().map_or(log.len(), |e| e as usize).clamp(start, log.len());
        log[start..end].split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice::<Message>(l).ok()).collect::<Vec<_>>()
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[::core::prelude::v1::test] fn an_operation_shows_only_its_own_part_of_the_log() {
        let (a, b) = ("{\"id\":\"1\",\"from\":\"you\",\"to\":\"boss\",\"text\":\"eski\"}\n", "{\"id\":\"2\",\"from\":\"boss\",\"to\":\"you\",\"text\":\"yeni ş\"}\nbroken\n");
        let log = format!("{a}{b}"); let op = json!({ "segments": [{ "start": a.len(), "end": null }] });
        let m = messages_of(&op, log.as_bytes()); assert_eq!(m.len(), 1); assert_eq!(m[0].text, "yeni ş");
        let past = json!({ "segments": [{ "start": 9999, "end": null }] }); assert!(messages_of(&past, log.as_bytes()).is_empty());
    }
}
