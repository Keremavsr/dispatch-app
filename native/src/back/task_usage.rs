//! Measure new transcript events only. Never sum status snapshots or restored context.
use super::js::from_iso;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Default)]
pub struct Meter {
    messages: HashSet<String>,
    last_total: Option<u64>,
    model: Option<String>,
    effort: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Sample {
    pub at: i64,
    pub provider: &'static str,
    pub input: u64,
    pub read: Option<u64>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub write: Option<u64>,
    pub output: u64,
}

fn model_id(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 96
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-_:/".contains(&b))
        })
        .map(String::from)
}
fn effort(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| {
            matches!(
                *s,
                "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra"
            )
        })
        .map(String::from)
}

impl Meter {
    pub fn turn_level(&self)->Option<Value>{
        self.model.as_ref().map(|m|json!({"effortModel":m,"effort":self.effort}))
    }
    pub fn context(&mut self, record: &Value) {
        if record["type"] == "turn_context" {
            let p = &record["payload"];
            self.model = model_id(&p["model"]);
            self.effort = effort(&p["effort"]).or_else(|| effort(&p["reasoning_effort"])).or_else(||effort(&p["reasoning"]["effort"])).or_else(||effort(&p["collaboration_mode"]["settings"]["reasoning_effort"]));
        }
    }
    pub fn observe(&mut self, claude: bool, record: &Value, since: i64) -> Option<Sample> {
        let at = from_iso(record["timestamp"].as_str()?)?;
        if at < since {
            return None;
        }
        if claude {
            let m = &record["message"];
            let id = m["id"].as_str().filter(|id| !id.is_empty())?;
            let u = &m["usage"];
            let sample = Sample {
                at,
                provider: "claude",
                model: model_id(&m["model"]),
                effort: effort(&record["effort"]).or_else(||effort(&m["effort"])).or_else(||effort(&m["output_config"]["effort"])),
                input: u["input_tokens"].as_u64()?,
                read: u["cache_read_input_tokens"].as_u64(),
                write: u["cache_creation_input_tokens"].as_u64(),
                output: u["output_tokens"].as_u64()?,
            };
            self.messages.insert(id.to_owned()).then_some(sample)
        } else {
            let info = &record["payload"]["info"];
            let total = info["total_token_usage"]["total_tokens"].as_u64()?;
            let u = &info["last_token_usage"];
            let read = u["cached_input_tokens"].as_u64()?;
            let sample = Sample {
                at,
                provider: "codex",
                model: self.model.clone(),
                effort: self.effort.clone(),
                input: u["input_tokens"].as_u64()?.checked_sub(read)?,
                read: Some(read),
                write: None,
                output: u["output_tokens"].as_u64()?,
            };
            (self.last_total.replace(total) != Some(total)).then_some(sample)
        }
    }
}

impl Sample {
    pub fn add_to(&self, card: &mut Value) {
        let u = &mut card["observedUsage"];
        if !u.is_object() {
            *u = json!({});
        }
        let row = &mut u[self.provider];
        if !row.is_object() {
            *row = json!({});
        }
        let first = row["events"].as_u64().unwrap_or(0) == 0;
        for (key, value) in [
            ("model", self.model.as_deref()),
            ("effort", self.effort.as_deref()),
        ] {
            if first {
                if let Some(v) = value {
                    row[key] = v.into();
                }
            } else if row[key].as_str() != value {
                row[key] = if value.is_some() && row[key].is_string() {
                    "mixed".into()
                } else {
                    Value::Null
                };
            }
        }
        for (key, value) in [("cacheRead", self.read), ("cacheWrite", self.write)] {
            if first {
                if let Some(n) = value {
                    row[key] = n.into();
                }
            } else if let Some(old) = row[key].as_u64() {
                row[key] = value
                    .map(|n| Value::from(old.saturating_add(n)))
                    .unwrap_or(Value::Null);
            }
        }
        let mut add = |key: &str, count: u64| {
            row[key] = row[key].as_u64().unwrap_or(0).saturating_add(count).into();
        };
        add("events", 1);
        add("input", self.input);
        add("output", self.output);
    }
}

#[test]
fn only_new_distinct_complete_events_are_counted() {
    let mut meter = Meter::default();
    let mut card = json!({});
    let a = json!({"timestamp":"2026-01-01T00:00:00Z","message":{"id":"private-id","content":"private-text",
        "usage":{"input_tokens":2,"cache_read_input_tokens":8,"cache_creation_input_tokens":3,"output_tokens":4}}});
    let b = json!({"timestamp":"2026-01-01T00:00:00Z","payload":{"info":{"total_token_usage":{"total_tokens":2000},
        "last_token_usage":{"input_tokens":100,"cached_input_tokens":80,"output_tokens":7}}}});
    for (claude, record) in [(true, a), (false, b)] {
        assert!(meter.observe(claude, &record, i64::MAX).is_none());
        meter.observe(claude, &record, 0).unwrap().add_to(&mut card);
        assert!(meter.observe(claude, &record, 0).is_none());
    }
    assert_eq!(
        card,
        json!({"observedUsage":{
            "claude":{"events":1,"input":2,"cacheRead":8,"cacheWrite":3,"output":4},
            "codex":{"events":1,"input":20,"cacheRead":80,"output":7}
        }})
    );
}

#[test]
fn effort_metadata_is_independent_of_permission_and_request(){
    let mut meter=Meter::default();
    meter.context(&json!({"type":"turn_context","payload":{"model":"gpt-6.3-astra","reasoning":{"effort":"xhigh"},"approval_policy":"never"}}));
    assert_eq!(meter.turn_level().unwrap()["effort"],"xhigh");
    let sample=meter.observe(true,&json!({"timestamp":"2026-01-01T00:00:00Z","effort":"medium","permissionMode":"bypassPermissions","message":{"id":"fixture","model":"claude-fable-5-2","usage":{"input_tokens":8,"output_tokens":4}}}),0).unwrap();
    assert_eq!(sample.effort.as_deref(),Some("medium"));
}
#[test]
fn reset_context_changes_and_unknown_fields() {
    let mut meter = Meter::default();
    let mut card = json!({});
    let event = |total: u64| json!({"timestamp":"2026-01-01T00:00:00Z","payload":{"info":{"total_token_usage":{"total_tokens":total},"last_token_usage":{"input_tokens":8,"cached_input_tokens":2,"output_tokens":2}}}});
    meter.context(&json!({"type":"turn_context","payload":{"model":"fixture","effort":"high","text":"private"}}));
    for total in [10, 20, 10] {
        meter
            .observe(false, &event(total), 0)
            .unwrap()
            .add_to(&mut card);
    }
    assert_eq!(card["observedUsage"]["codex"]["events"], 3);
    assert_eq!(card["observedUsage"]["codex"]["effort"], "high");
    meter.context(&json!({"type":"turn_context","payload":{"model":"other","effort":"private"}}));
    meter
        .observe(false, &event(20), 0)
        .unwrap()
        .add_to(&mut card);
    assert_eq!(card["observedUsage"]["codex"]["model"], "mixed");
    assert!(card["observedUsage"]["codex"]["effort"].is_null());
    let mut a = json!({"timestamp":"2026-01-01T00:00:00Z","message":{"model":"invalid private text","id":"a","usage":{"input_tokens":1,"output_tokens":1}}});
    meter.observe(true, &a, 0).unwrap().add_to(&mut card);
    a["message"]["id"] = "b".into();
    a["message"]["usage"]["cache_read_input_tokens"] = 4.into();
    meter.observe(true, &a, 0).unwrap().add_to(&mut card);
    assert!(card["observedUsage"]["claude"]["cacheRead"].is_null());
    assert!(!card.to_string().contains("private"));
}
