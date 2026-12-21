//! Resolve account-specific model capabilities once per catalog request or launch.
use super::{js, providers};
use serde_json::{Value, json};
use std::path::PathBuf;
pub const LEVELS: [&str; 8] = [
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

fn parse(p: &str, rows: &Value) -> Value {
    let mut out = json!({});
    for m in rows.as_array().into_iter().flatten() {
        let Some(id) = m["slug"].as_str().or(m["id"].as_str()) else {
            continue;
        };
        let items = if p == "claude" {
            &m["thinking"]["effort_options"]
        } else {
            &m["supported_reasoning_levels"]
        };
        let Some(items) = items
            .as_array()
            .or_else(|| m["supportedReasoningEfforts"].as_array())
        else {
            continue;
        };
        let mut supported = vec![];
        for item in items {
            if let Some(level) = item
                .as_str()
                .or(item["id"].as_str())
                .or(item["effort"].as_str())
                .or(item["reasoningEffort"].as_str())
                && LEVELS.contains(&level)
                && !supported.contains(&level)
            {
                supported.push(level)
            }
        }
        out[id] = json!(supported);
    }
    out
}
pub fn catalog(p: &str, dir: Option<&str>) -> Value {
    if !matches!(p, "claude" | "codex") {
        return json!({});
    }
    let claude = p == "claude";
    let root = dir
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os(if claude {
                "CLAUDE_CONFIG_DIR"
            } else {
                "CODEX_HOME"
            })
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
        })
        .unwrap_or_else(|| js::home().join(if claude { ".claude" } else { ".codex" }));
    if !claude {
        let j = js::read_json(&root.join("models_cache.json")).unwrap_or_default();
        return parse(
            p,
            if j.is_array() {
                &j
            } else if j["models"].is_array() {
                &j["models"]
            } else {
                &j["data"]
            },
        );
    }
    let root = root.join("cache/model-catalog");
    let mut latest = None;
    for f in js::names(&root, "-cc.json").unwrap_or_default() {
        let Some(v) = js::read_json(&root.join(f)) else {
            continue;
        };
        let at = v["fetchedAt"].as_f64().unwrap_or(0.);
        let rows = parse(p, &v["catalog"]["config"]["models"]);
        if rows.as_object().is_some_and(|o| !o.is_empty())
            && latest.as_ref().is_none_or(|(t, _)| *t < at)
        {
            latest = Some((at, rows))
        }
    }
    latest.map(|(_, v)| v).unwrap_or_else(|| json!({}))
}
pub fn levels(table: &Value, p: &str, m: &str) -> Vec<String> {
    let raw = if table[m].is_array() {
        table[m].clone()
    } else if p == "claude" && (m.contains("opus-4-6") || m.contains("sonnet-4-6")) {
        json!(["low", "medium", "high", "max"])
    } else if p == "codex" && m.starts_with("gpt-6") {
        json!(["low", "medium", "high", "xhigh"])
    } else {
        providers::efforts()[p].clone()
    };
    raw.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(String::from))
        .collect()
}
pub fn args(p: &str, level: &str) -> Vec<String> {
    if level.is_empty() {
        return vec![];
    }
    match p {
        "codex" => vec!["-c".into(), format!("model_reasoning_effort=\"{level}\"")],
        "qoder" | "copilot" => vec!["--reasoning-effort".into(), level.into()],
        "claude" => vec!["--effort".into(), level.into()],
        _ => vec![],
    }
}
pub fn automatic(levels: &[String], want: &str) -> Option<String> {
    let order = match want {
        "xhigh" => ["xhigh", "high", "medium", "low"],
        "high" => ["high", "medium", "xhigh", "low"],
        "medium" => ["medium", "low", "high", "xhigh"],
        _ => ["low", "medium", "high", "xhigh"],
    };
    order
        .into_iter()
        .find(|x| levels.iter().any(|s| s == x))
        .map(str::to_string)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_and_wire_settings() {
        let c = parse(
            "codex",
            &json!([{"slug":"a","supported_reasoning_levels":[{"effort":"low"},{"effort":"max"},{"effort":"ultra"},{"effort":"persistent"}]},{"slug":"b","supported_reasoning_levels":[]}]),
        );
        assert_eq!(levels(&c, "codex", "a"), ["low", "max", "ultra"]);
        assert!(levels(&c, "codex", "b").is_empty());
        assert_eq!(automatic(&levels(&c, "codex", "a"), "high").unwrap(), "low");
        let f = parse(
            "claude",
            &json!([{"id":"claude-fable-5-2","thinking":{"effort_options":[{"id":"medium"},{"id":"xhigh"}]}}]),
        );
        assert_eq!(
            levels(&f, "claude", "claude-fable-5-2"),
            ["medium", "xhigh"]
        );
        assert_eq!(
            args("codex", "xhigh"),
            ["-c", "model_reasoning_effort=\"xhigh\""]
        );
        assert_eq!(args("claude", "medium"), ["--effort", "medium"]);
        assert!(args("antigravity", "high").is_empty());
    }
}
