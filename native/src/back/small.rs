//! The smallest pieces of the old core: restarting the team in a new chat, moving the old data folder, reading a message of the bus.
use super::js::{self, lit, put, truthy};
use anyhow::{Result, bail};
use serde_json::{Map, Value};
use std::{fs, path::Path};

/// What JavaScript's `\s` is, to put inside a regex class (Rust's own `\s` knows U+0085 and not U+FEFF).
pub const WS: &str = r"\t\n\x0B\x0C\r \x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}";

/// New chat starts the old team again. A stopped agent stays stopped; one that cannot start is parked, so one missing CLI
/// never aborts the whole reset. Gives { name, text } for each that failed.
pub fn restart_roster(roster: &[Value], mut start: impl FnMut(&Value) -> Result<()>, mut park: impl FnMut(&Value)) -> Vec<Value> {
    let mut failed = vec![];
    for m in roster {
        if truthy(&m["stopped"]) { park(m); continue }
        if let Err(e) = start(m) { park(m); let mut o = Map::new(); put(&mut o, "name", m.get("name").cloned()); o.insert("text".into(), format!("{} could not start: {e}", lit(m.get("name"))).into()); failed.push(o.into()); }
    } failed
}

/// ~/.myarmy becomes ~/.dispatch; both at once is for the user to settle. Gives the new folder.
pub fn migrate(base: &str) -> Result<String> {
    let (old, new) = (js::join(base, ".myarmy"), js::join(base, ".dispatch")); let (o, n) = (Path::new(&old).exists(), Path::new(&new).exists());
    if o && n { bail!("Both {old} and {new} exist; resolve them before starting Dispatch.") }
    if o { fs::rename(&old, &new)?; } Ok(new)
}

/// A bus message must have an id, a sender, a receiver and a text, all of them text.
pub fn parse_message(text: &str) -> Option<Value> { let m: Value = serde_json::from_str(text).ok()?; ["id", "from", "to", "text"].iter().all(|k| m[*k].is_string()).then_some(m) }

/// What JavaScript's `Number(v)` makes of a JSON value (NaN when it is not a number).
pub fn number(v: &Value) -> f64 {
    use std::sync::LazyLock; static DEC: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?$").unwrap());
    match v {
        Value::Null | Value::Bool(false) => 0., Value::Bool(true) => 1., Value::Number(n) => n.as_f64().unwrap_or(f64::NAN), Value::Object(_) => f64::NAN,
        Value::Array(_) | Value::String(_) => { let s = js::lit(Some(v)); let t = js::trim(&s); let radix = |p: &str, r: u32| t.strip_prefix(p).or_else(|| t.strip_prefix(&p.to_uppercase())).filter(|d| !d.is_empty()).map(|d| u64::from_str_radix(d, r).map_or(f64::NAN, |n| n as f64));
            if t.is_empty() { 0. } else if let Some(n) = radix("0x", 16).or_else(|| radix("0o", 8)).or_else(|| radix("0b", 2)) { n } else if DEC.is_match(t) { t.parse().unwrap_or(f64::NAN) } else { match t { "Infinity" | "+Infinity" => f64::INFINITY, "-Infinity" => f64::NEG_INFINITY, _ => f64::NAN } } }
    }
}
