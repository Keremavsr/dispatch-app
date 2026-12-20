//! Per-launch settings only. Switching Boss must leave templates and other projects untouched.
use serde_json::{Value, json};
use std::{fs, path::Path};

/// A separate local settings file opts this machine in. Never inherit the pilot's helper,
/// vision model or credentials. An unavailable tool must not prevent a chat from starting.
pub(super) fn local_desktop(home: &Path, exe: &Path) -> Option<Value> {
    let settings = home.join("bellyflop-codex-local.json");
    if !exe.is_absolute() || !exe.is_file() || !settings.is_absolute() {
        return None;
    }
    let cfg: Value = serde_json::from_slice(&fs::read(&settings).ok()?).ok()?;
    if cfg["driver"] != "self" || cfg["vision"].as_str().is_some_and(|s| !s.is_empty()) {
        return None;
    }
    Some(json!({
        "command": exe, "args": ["mcp"],
        "env": { "DISPATCH_BELLYFLOP_SETTINGS": settings, "BELLYFLOP_INNER": "1" }
    }))
}

pub(super) fn guidance(provider: &str, direct: bool, pilot: bool) -> &'static str {
    match provider {
        "codex" if direct => {
            "\nCodex Boss: for requested browser work prefer agent-browser. For Windows use Computer Use when connected, or bellyflop_local directly. Start with windows and verify the target. Never send desktop work to a helper model unless the user asks. Prefer Codex for delegated work unless the user or project specifies a provider."
        }
        "codex" if !pilot => {
            "\nCodex Boss: for requested browser work prefer agent-browser when available. Check Computer Use availability before desktop actions. Prefer Codex for delegated work unless the user or project specifies a provider."
        }
        "claude" if !pilot => {
            "\nClaude Boss: for requested browser work prefer Claude in Chrome when connected, falling back to agent-browser when available. Use Claude's native skills and direct MCP connectors when available. Prefer Claude for delegated work unless the user or project specifies a provider."
        }
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::super::bridge::full_access_boss;
    use super::*;
    use crate::back::mcp_presets::{Opts, configure};

    #[test]
    fn only_full_access_codex_boss() {
        let mut t = json!({"provider":"codex","extra":{"dispatch_approve":"auto"}});
        assert!(full_access_boss("boss", &t));
        assert!(!full_access_boss("worker", &t));
        t["permission"] = "read-only".into();
        assert!(!full_access_boss("boss", &t));
        for provider in ["claude", "local", "gemini", "opencode"] {
            assert!(!full_access_boss(
                "boss",
                &json!({"provider":provider,"permission":"bypass"})
            ));
        }
    }

    #[test]
    fn local_desktop_needs_explicit_safe_settings() {
        let dir = std::env::temp_dir().join(crate::back::js::uuid());
        fs::create_dir(&dir).unwrap();
        let exe = std::env::current_exe().unwrap();
        let path = dir.join("bellyflop-codex-local.json");
        assert!(local_desktop(&dir, &exe).is_none());
        for config in [
            "{",
            r#"{"driver":"helper"}"#,
            r#"{"driver":"self","vision":"model"}"#,
        ] {
            fs::write(&path, config).unwrap();
            assert!(local_desktop(&dir, &exe).is_none());
        }
        fs::write(&path, r#"{"driver":"self","vision":""}"#).unwrap();
        let server = local_desktop(&dir, &exe).unwrap();
        assert_eq!(server["env"]["BELLYFLOP_INNER"], "1");
        assert_eq!(server["env"]["DISPATCH_BELLYFLOP_SETTINGS"], json!(path));
        assert!(local_desktop(&dir, &dir.join("missing")).is_none());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn claude_receives_only_the_explicit_bellyflop_preset() {
        let exe = r"C:\fixture path\bellyflop.exe";
        let resolve = |name: &str| {
            assert_eq!(name, exe);
            Ok(crate::back::usage::Spec { file: name.into(), args: vec![] })
        };
        let env = |_: &str| json!({"DISPATCH_BELLYFLOP_SETTINGS":"fixture.json"});
        let opts = Opts {
            agent: Some("boss".into()),
            local_desktop: Some(json!({"command":"codex-only"})),
            bellyflop: Some(exe.into()),
            builtin_env: Some(&env),
            ..Default::default()
        };
        let off = configure("claude", &json!({"extra":{}}), &resolve, None, &opts).unwrap();
        assert_eq!(off["args"], json!([]));
        let on = configure("claude", &json!({"extra":{"dispatch_mcp":"bellyflop"}}), &resolve, None, &opts).unwrap();
        assert_eq!(on["args"][0], "--mcp-config");
        let cfg: Value = serde_json::from_str(on["args"][1].as_str().unwrap()).unwrap();
        assert_eq!(cfg, json!({"mcpServers":{"dispatch_bellyflop":{
            "command":exe,"args":["mcp"],"env":{"DISPATCH_BELLYFLOP_SETTINGS":"fixture.json"}
        }}}));
    }

    #[test]
    fn switching_providers_does_not_mix_tools() {
        let server = json!({"command":"C:\\test dir\\bellyflop.exe","args":["mcp"],"env":{"BELLYFLOP_INNER":"1"}});
        let dir = std::env::temp_dir().join(crate::back::js::uuid());
        let mut opts = Opts {
            agent: Some("boss".into()),
            local_desktop: Some(server.clone()),
            connectors: vec![json!({"id":"demo","name":"Demo","url":"http://localhost/mcp"})],
            apps_dir: Some(dir.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let resolve = |_: &str| panic!("unexpected lookup");
        let t = json!({"extra":{}});
        let gpt = configure("codex", &t, &resolve, None, &opts).unwrap();
        assert_eq!(gpt["codexServers"]["bellyflop_local"], server);
        assert!(gpt["codexServers"]["dispatch_apps"].is_object());
        assert!(
            gpt["args"]
                .to_string()
                .contains("mcp_servers.bellyflop_local")
        );
        let claude = configure("claude", &t, &resolve, None, &opts).unwrap();
        assert!(claude["args"].to_string().contains("mcp_demo"));
        assert!(!claude.to_string().contains("bellyflop_local"));
        assert!(!claude.to_string().contains("dispatch_apps"));
        assert_eq!(configure("codex", &t, &resolve, None, &opts).unwrap(), gpt);
        opts.connectors.clear();
        let explicit = json!({"extra":{"dispatch_mcp":"bellyflop"}});
        let single = configure("codex", &explicit, &resolve, None, &opts).unwrap();
        assert_eq!(single["codexServers"].as_object().unwrap().len(), 1);
        opts.agent = Some("worker".into());
        assert!(
            !configure("codex", &t, &resolve, None, &opts)
                .unwrap()
                .to_string()
                .contains("bellyflop_local")
        );
        for entry in fs::read_dir(&dir).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn guidance_matches_provider_and_preserves_specialist_browser_policy() {
        assert!(guidance("claude", false, false).contains("Claude in Chrome"));
        assert!(guidance("codex", true, false).contains("bellyflop_local"));
        assert!(!guidance("codex", false, false).contains("bellyflop_local"));
        assert_eq!(guidance("claude", false, true), "");
        assert_eq!(guidance("gemini", false, false), "");
    }
}
