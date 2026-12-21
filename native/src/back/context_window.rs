//! The context window a user picks for an agent's CLI (today Codex: 272K by default, up to its catalog's max).
//! Kept per agent name in ~/.dispatch/context-windows.json, so the boss starts with the same size next time.
use super::js;
use serde_json::{Value, json};
use std::path::PathBuf;

fn file() -> PathBuf { js::home().join(".dispatch").join("context-windows.json") }
fn codex_home(dir: Option<&str>) -> PathBuf {
    dir.filter(|d| !d.is_empty()).map(PathBuf::from)
        .or_else(|| std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()).map(PathBuf::from))
        .unwrap_or_else(|| js::home().join(".codex"))
}
/// The model Codex runs when none is chosen: config.toml's `model`, else the first in its catalog.
fn codex_model(home: &PathBuf, rows: &[Value]) -> String {
    let conf = std::fs::read_to_string(home.join("config.toml")).unwrap_or_default();
    conf.lines().map(str::trim).find_map(|l| l.strip_prefix("model").map(str::trim_start).and_then(|r| r.strip_prefix('=')).map(|v| v.trim().trim_matches('"').to_string()))
        .filter(|m| !m.is_empty()).or_else(|| rows.first().and_then(|m| m["slug"].as_str().map(String::from))).unwrap_or_default()
}
/// The sizes to offer, smallest (the CLI's default) first. Empty when the CLI has no choice.
pub fn options(provider: &str, model: &str, dir: Option<&str>) -> Vec<u64> {
    if provider != "codex" { return vec![] }
    let home = codex_home(dir); let j = js::read_json(&home.join("models_cache.json")).unwrap_or_default();
    let rows = if j.is_array() { j.as_array() } else { j["models"].as_array() }.cloned().unwrap_or_default();
    let model = if model.is_empty() || model == "default" { codex_model(&home, &rows) } else { model.to_string() };
    let Some(m) = rows.iter().find(|m| m["slug"] == model.as_str()) else { return vec![] };
    steps(m["context_window"].as_u64().unwrap_or(0), m["max_context_window"].as_u64().unwrap_or(0))
}
fn steps(base: u64, max: u64) -> Vec<u64> {
    if base == 0 || max <= base { return vec![] }
    let mut v = vec![base]; v.extend([400_000, 600_000].into_iter().filter(|s| *s > base + 50_000 && *s + 50_000 < max)); v.push(max); v
}
pub fn chosen(name: &str, provider: &str) -> Option<u64> { js::read_json(&file()).unwrap_or_default()[name][provider].as_u64().filter(|w| *w > 0) }
/// `None` goes back to the CLI's default.
pub fn set(name: &str, provider: &str, window: Option<u64>) -> anyhow::Result<()> {
    let f = file(); let mut all = js::read_json(&f).filter(Value::is_object).unwrap_or_else(|| json!({}));
    if !all[name].is_object() { all[name] = json!({}); }
    match window { Some(w) => all[name][provider] = w.into(), None => { all[name].as_object_mut().unwrap().remove(provider); } }
    if let Some(d) = f.parent() { std::fs::create_dir_all(d)?; } std::fs::write(&f, serde_json::to_string_pretty(&all)?)?; Ok(())
}
/// Codex compacts a little before the window is full, as it does for its own default.
pub fn codex_settings(window: u64) -> [(&'static str, u64); 2] { [("model_context_window", window), ("model_auto_compact_token_limit", window * 9 / 10)] }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offers_the_default_some_steps_and_the_max() {
        assert_eq!(steps(272_000, 872_000), vec![272_000, 400_000, 600_000, 872_000]);
        assert_eq!(steps(400_000, 1_000_000), vec![400_000, 600_000, 1_000_000]);
        assert!(steps(272_000, 272_000).is_empty()); assert!(steps(0, 872_000).is_empty());
        assert_eq!(codex_settings(872_000), [("model_context_window", 872_000), ("model_auto_compact_token_limit", 784_800)]);
    }
}
