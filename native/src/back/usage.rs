//! What is left of the usage limits (session 5 hours / weekly) of Claude Code, Codex and Antigravity. It never fails: what went wrong is
//! told in `error`. Claude: its OAuth usage address with the token Claude Code keeps. Codex: its app-server, or else its last session log.
//! Antigravity: `agy -p /usage`, which spends a model turn, so only an explicit refresh asks it.
use super::{js::{self, lit, read_json, text, truthy}, net};
use serde_json::{Map, Value, json};
use crate::back::js::Quiet as _;
use std::{collections::HashMap, io::{BufRead as _, Read as _, Write as _}, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Arc, Mutex}, time::{Duration, Instant}};

#[path="copilot_usage.rs"]
mod copilot_usage;
pub const AUTO: [&str; 3] = ["claude", "codex", "copilot"];
pub const SUPPORTED: [&str; 4] = ["claude", "codex", "antigravity", "copilot"];
const TTL: Duration = Duration::from_secs(60); pub const CLAUDE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
/// How to start a program: the file and the arguments in front of its own.
#[derive(Clone)] pub struct Spec { pub file: String, pub args: Vec<String> }
pub type Resolve<'a> = &'a (dyn Fn(&str) -> anyhow::Result<Spec> + Sync);
/// What a reading is asked with: how to find a CLI, an account, and a few more.
#[derive(Default)] pub struct Opts<'a> { pub resolve: Option<Resolve<'a>>, pub force: bool, pub env: Vec<(String, String)>, pub account_dir: Option<String>, pub account_id: Option<String> }

fn num(v: &Value) -> Option<f64> { v.as_f64() }
fn clamp(v: f64) -> f64 { ((v * 10. + 0.5).floor() / 10.).clamp(0., 100.) }
/// A time as ISO text: seconds since 1970 (a number) or a date as text; null when it is neither.
fn iso(v: &Value) -> Value {
    let ms = match v { Value::Number(n) => n.as_f64().map(|s| (s * 1000.).trunc() as i64), Value::String(s) => js::from_iso(s).or_else(|| js::from_iso(&format!("{s}T00:00:00Z")).filter(|_| s.len() == 10)), _ => None };
    ms.map_or(Value::Null, |m| js::iso(m).into())
}
fn n(x: f64) -> String { if x.fract() == 0. && x.abs() < 1e15 { format!("{}", x as i64) } else { format!("{x}") } }
pub fn minutes_label(m: f64) -> String { if m == 300. { "Session (5h)".into() } else if m == 10080. { "Weekly".into() } else if m != 0. && m % 1440. == 0. { format!("{}-day", n(m / 1440.)) } else if m != 0. && m % 60. == 0. { format!("{}h", n(m / 60.)) } else if m != 0. { format!("{} min", n(m)) } else { "Limit".into() } }
/// `{...a, ...b}`
fn merge(a: &Value, b: &Value) -> Map<String, Value> { let mut o = a.as_object().cloned().unwrap_or_default(); o.extend(b.as_object().cloned().unwrap_or_default()); o }
fn first<'a>(a: &'a Value, b: &'a Value) -> &'a Value { if a.is_null() { b } else { a } }
fn set(o: &mut Map<String, Value>, k: &str, v: Option<Value>) { if let Some(v) = v.filter(truthy) { o.insert(k.into(), v); } }

pub fn parse_claude(data: &Value, plan: &Value) -> Value {
    let mut windows: Vec<Value> = vec![];
    fn add(windows: &mut Vec<Value>, id: &str, label: &str, w: &Value, mins: Option<u32>) { if let Some(u) = num(first(&w["utilization"], &w["percent"])) { let mut o = Map::new(); o.insert("id".into(), id.into()); o.insert("label".into(), label.into()); o.insert("usedPercent".into(), clamp(u).into()); o.insert("resetsAt".into(), iso(&w["resets_at"])); if let Some(m) = mins { o.insert("windowMinutes".into(), m.into()); } windows.push(o.into()); } }
    add(&mut windows, "session", "Session (5h)", &data["five_hour"], Some(300)); add(&mut windows, "weekly", "Weekly", &data["seven_day"], Some(10080));
    let scoped: Vec<&Value> = data["limits"].as_array().into_iter().flatten().filter(|l| l["kind"] == "weekly_scoped").collect();
    if !scoped.is_empty() { for (i, l) in scoped.iter().enumerate() { let name = [&l["scope"]["model"]["display_name"], &l["scope"]["surface"]["display_name"]].into_iter().find(|v| truthy(v)).map_or("scoped".into(), |v| lit(Some(v))); add(&mut windows, &format!("weekly-scoped-{i}"), &format!("Weekly {name}"), l, Some(10080)); } }
    else { add(&mut windows, "weekly-opus", "Weekly Opus", &data["seven_day_opus"], Some(10080)); add(&mut windows, "weekly-sonnet", "Weekly Sonnet", &data["seven_day_sonnet"], Some(10080)); }
    if !windows.iter().any(|w|text(&w["label"]).to_lowercase().contains("fable")) { add(&mut windows,"weekly-fable","Weekly Fable",&data["seven_day_fable"],Some(10080)); }
    if windows.is_empty() { for (i, l) in data["limits"].as_array().into_iter().flatten().enumerate() { add(&mut windows, &format!("limit-{i}"), if l["group"] == "session" { "Session (5h)" } else { "Weekly" }, l, None); } }
    let mut o = Map::new(); o.insert("provider".into(), "claude".into()); set(&mut o, "plan", Some(plan.clone())); o.insert("windows".into(), windows.into()); o.insert("source".into(), "Anthropic OAuth usage endpoint".into()); o.into()
}
fn codex_window(id: &str, fallback: &str, w: &Value) -> Option<Value> {
    let used = num(first(&w["usedPercent"], &w["used_percent"]))?; let mins = num(first(&w["windowDurationMins"], &w["window_minutes"])).unwrap_or(0.);
    let resets = [&w["resetsAt"], &w["resets_at"]].into_iter().find(|v| !v.is_null()).cloned().unwrap_or_else(|| num(&w["resets_in_seconds"]).map_or(Value::Null, |s| ((js::now() / 1000) as f64 + s).into()));
    let mut o = Map::new(); o.insert("id".into(), id.into()); o.insert("label".into(), if mins != 0. { minutes_label(mins) } else { fallback.into() }.into()); o.insert("usedPercent".into(), clamp(used).into()); o.insert("resetsAt".into(), iso(&resets)); if mins != 0. { o.insert("windowMinutes".into(), mins.into()); } Some(o.into())
}
pub fn parse_codex_limits(rl: &Value, plan: &Value) -> Value {
    let mut windows: Vec<Value> = vec![]; let by_id = rl["rateLimitsByLimitId"].as_object().filter(|_| truthy(&rl["rateLimitsByLimitId"])); let main = js::or(&rl["rateLimits"], rl);
    let mut push = |snap: &Value, prefix: &str, name: &str| { for (k, fb) in [("primary", "Session (5h)"), ("secondary", "Weekly")] { if let Some(mut w) = codex_window(&format!("{prefix}{k}"), fb, &snap[k]) { if !name.is_empty() { w["label"] = format!("{name} {}", text(&w["label"])).into(); } windows.push(w); } } };
    push(main, "", ""); let own = if truthy(&main["limitId"]) { text(&main["limitId"]) } else { "codex".into() };
    for (id, snap) in by_id.into_iter().flatten() { if *id != own && truthy(snap) { push(snap, &format!("{id}-"), &if truthy(&snap["limitName"]) { text(&snap["limitName"]) } else { id.clone() }); } }
    let mut o = Map::new(); o.insert("provider".into(), "codex".into()); set(&mut o, "plan", Some(js::or(&main["planType"], plan).clone())); o.insert("windows".into(), windows.into()); o.insert("source".into(), "Codex app-server (account/rateLimits/read)".into()); o.into()
}
pub fn parse_codex_rollout(t: &str) -> Option<Value> {
    for l in t.split('\n').rev() {
        let l = l.strip_suffix('\r').unwrap_or(l); if !l.contains("\"rate_limits\"") { continue } let Ok(j) = serde_json::from_str::<Value>(l) else { continue }; let rl = &j["payload"]["rate_limits"]; if !truthy(&rl["primary"]) && !truthy(&rl["secondary"]) { continue }
        let mut x = rl.as_object().cloned().unwrap_or_default(); if !rl["limit_id"].is_null() { x.insert("limitId".into(), rl["limit_id"].clone()); } let mut out = parse_codex_limits(&x.into(), &rl["plan_type"]); let now = js::now();
        let ws: Vec<Value> = out["windows"].as_array().into_iter().flatten().map(|w| if w["resetsAt"].as_str().and_then(js::from_iso).is_some_and(|t| t < now) { let mut m = w.as_object().cloned().unwrap_or_default(); m.insert("usedPercent".into(), 0.into()); m.insert("resetsAt".into(), Value::Null); m.insert("note".into(), "window reset since the last session".into()); m.into() } else { w.clone() }).collect();
        out["source"] = "Codex session log (last token_count event)".into(); if truthy(&j["timestamp"]) { out["updatedAt"] = iso(&j["timestamp"]); } out["windows"] = ws.into(); return Some(out)
    } None
}
pub fn parse_antigravity(j: &Value) -> Value {
    let group = |g: &str| match g { "Gemini Models" => "Gemini".to_string(), "Claude and GPT models" => "Claude/GPT".into(), x => x.into() }; let mut windows = vec![];
    for g in j["command"]["data"]["groups"].as_array().into_iter().flatten() { for b in g["buckets"].as_array().into_iter().flatten() {
        let Some(frac) = (if truthy(&b["disabled"]) { Some(0.) } else { num(first(&b["remaining_fraction"], &b["remainingFraction"])) }) else { continue };
        let which = text(js::or(&b["window"], &b["id"])); let five = which.contains("5h"); let name = group(&lit(Some(&g["name"])));
        windows.push(json!({ "id": if truthy(&b["id"]) { b["id"].clone() } else { format!("{}-{}", lit(g.get("name")), if five { "5h" } else { "weekly" }).into() }, "label": format!("{name} {}", if five { "Session (5h)" } else { "Weekly" }), "usedPercent": clamp((1. - frac) * 100.), "resetsAt": iso(first(&b["reset_time"], &b["resetTime"])), "windowMinutes": if five { 300 } else { 10080 }, "group": name }));
    } }
    json!({ "provider": "antigravity", "windows": windows, "source": "agy /usage" })
}

/// Claude Code's sign-in for a config folder: its .credentials.json, or on the mac the Keychain item Claude Code keeps it in
/// ("Claude Code-credentials", with the first 8 hex of the folder's SHA-256 for a folder other than ~/.claude).
pub fn claude_credentials(dir: &str, default_dir: bool) -> Option<Value> {
    if let Some(j) = read_json(&PathBuf::from(js::join(dir, ".credentials.json"))) { return Some(j) }
    if !cfg!(target_os = "macos") { return None }
    use sha2::Digest as _; let service = if default_dir { "Claude Code-credentials".to_string() } else { format!("Claude Code-credentials-{}", &sha2::Sha256::digest(dir.as_bytes()).iter().map(|x| format!("{x:02x}")).collect::<String>()[..8]) };
    let o = Command::new("/usr/bin/security").args(["find-generic-password", "-s", &service, "-w"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    if !o.status.success() { return None } serde_json::from_slice(String::from_utf8_lossy(&o.stdout).trim().as_bytes()).ok()
}
fn claude_token(dir: Option<&str>, home: &str) -> Option<(String, Option<f64>, Value)> {
    let env = std::env::var("CLAUDE_CONFIG_DIR").ok().filter(|d| !d.is_empty()); let default = dir.is_none() && env.is_none();
    let d = dir.map(String::from).or(env).unwrap_or_else(|| js::join(home, ".claude")); let j = claude_credentials(&d, default)?;
    let o = &j["claudeAiOauth"]; truthy(&o["accessToken"]).then(|| (text(&o["accessToken"]), num(&o["expiresAt"]), o["subscriptionType"].clone()))
}
fn newest_rollout(dir: Option<&str>, home: &str) -> Option<String> {
    let root = js::join(&dir.map(String::from).or_else(|| std::env::var("CODEX_HOME").ok().filter(|d| !d.is_empty())).unwrap_or_else(|| js::join(home, ".codex")), "sessions"); let mut best: Option<(String, f64)> = None;
    fn walk(dir: &str, depth: u32, best: &mut Option<(String, f64)>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() { let name = e.file_name().to_string_lossy().into_owned(); let f = js::join(dir, &name); let Ok(t) = e.file_type() else { continue };
            if t.is_dir() && depth < 4 { walk(&f, depth + 1, best); } else if t.is_file() && name.starts_with("rollout-") && name.ends_with(".jsonl") && let Ok(m) = std::fs::metadata(&f).and_then(|m| m.modified()) { let ms = m.duration_since(std::time::UNIX_EPOCH).map_or(0., |d| d.as_secs_f64() * 1000.); if best.as_ref().is_none_or(|b| ms > b.1) { *best = Some((f, ms)); } } }
    }
    walk(&root, 0, &mut best); best.map(|b| b.0)
}
fn kill_tree(pid: u32) { super::js::kill_tree(pid) }
fn spawn_error(file: &str, e: &std::io::Error) -> String { if e.kind() == std::io::ErrorKind::NotFound { format!("spawn {file} ENOENT") } else { e.to_string() } }
/// Asks Codex's app-server for the limits: initialize, then account/rateLimits/read.
fn codex_app_server(spec: &Spec, secs: u64, env: &[(String, String)]) -> Result<Value, String> {
    let mut c = Command::new(&spec.file); c.args(&spec.args).arg("app-server").envs(env.iter().cloned()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x0800_0000);
    let mut p = c.spawn().map_err(|e| spawn_error(&spec.file, &e))?; let mut stdin = p.stdin.take().unwrap(); let out = p.stdout.take().unwrap(); let pid = p.id();
    let send = |s: &mut std::process::ChildStdin, o: Value| { let _ = writeln!(s, "{o}"); let _ = s.flush(); }; send(&mut stdin, json!({ "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "dispatch", "version": "1" } } }));
    let (tx, rx) = std::sync::mpsc::channel(); std::thread::spawn(move || { for l in std::io::BufReader::new(out).lines().map_while(Result::ok) { if tx.send(l).is_err() { return } } });
    let end = Instant::now() + Duration::from_secs(secs); let r = loop {
        let Some(left) = end.checked_duration_since(Instant::now()) else { break Err("timed out".to_string()) };
        match rx.recv_timeout(left) { Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break Err("timed out".into()), Err(_) => break Err("app-server exited".into()),
            Ok(l) => { let Ok(m) = serde_json::from_str::<Value>(&l) else { continue }; if m["id"] == 1 { send(&mut stdin, json!({ "method": "initialized" })); send(&mut stdin, json!({ "id": 2, "method": "account/rateLimits/read" })); }
                else if m["id"] == 2 { break if truthy(&m["error"]) { Err(if truthy(&m["error"]["message"]) { text(&m["error"]["message"]) } else { "rate limit request failed".into() }) } else { Ok(m["result"].clone()) } } } }
    }; kill_tree(pid); let _ = p.kill(); let _ = p.wait(); r
}
/// A program's words, all of them (what it printed and what it complained of), cleaned of colours; Err(message) when it said nothing and failed.
fn agy(spec: &Spec, args: &[&str], secs: u64, env: &[(String, String)]) -> Result<String, String> {
    let mut c = Command::new(&spec.file); c.args(&spec.args).args(args).envs(env.iter().cloned()).env("NO_COLOR", "1").env("CI", "1").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(0x0800_0000);
    let mut p = c.spawn().map_err(|e| spawn_error(&spec.file, &e))?; let pipe = |mut r: Box<dyn std::io::Read + Send>| std::thread::spawn(move || { let mut b = vec![]; let _ = r.read_to_end(&mut b); String::from_utf8_lossy(&b).into_owned() });
    let (o, e) = (pipe(Box::new(p.stdout.take().unwrap())), pipe(Box::new(p.stderr.take().unwrap()))); let end = Instant::now() + Duration::from_secs(secs); let (mut killed, mut ok) = (false, false);
    loop { match p.try_wait() { Ok(Some(s)) => { ok = s.success(); break } Ok(None) if Instant::now() > end => { kill_tree(p.id()); let _ = p.kill(); let _ = p.wait(); killed = true; break } Ok(None) => std::thread::sleep(Duration::from_millis(10)), Err(_) => break } }
    let (out, err) = (o.join().unwrap_or_default(), e.join().unwrap_or_default());
    if (!ok || killed) && out.is_empty() && err.is_empty() { return Err(if killed { "timed out".into() } else { format!("Command failed: {} {}\n", spec.file, [spec.args.clone(), args.iter().map(|a| a.to_string()).collect()].concat().join(" ")) }) }
    let all = format!("{out}{err}"); Ok(regex::Regex::new(r"\x1b\[[0-9;?]*[a-zA-Z]").unwrap().replace_all(&all, "").into_owned())
}

type Slot = Arc<(Mutex<()>, Mutex<Option<(Instant, Value)>>)>;
pub struct Usage { claude_url: String, home: Mutex<Option<String>>, file: Mutex<Option<PathBuf>>, saved: Mutex<Option<Map<String, Value>>>, slots: Mutex<HashMap<String, Slot>> }
impl Usage {
    /// claude_url: where Claude's limits are asked (Anthropic).
    pub fn new(claude_url: &str) -> Self { Self { claude_url: claude_url.into(), home: Mutex::new(None), file: Mutex::new(None), saved: Mutex::new(None), slots: Default::default() } }
    /// Where the last good reading of each provider is kept: a failed first reading after a restart still shows the last numbers.
    pub fn set_cache_file(&self, f: Option<&Path>) { *self.file.lock().unwrap() = f.map(Path::to_path_buf); *self.saved.lock().unwrap() = None; self.slots.lock().unwrap().clear(); }
    fn home(&self) -> String { std::env::var("DISPATCH_USAGE_HOME").ok().filter(|h| !h.is_empty()).unwrap_or_else(|| js::home().to_string_lossy().into_owned()) }
    fn saved(&self) -> Map<String, Value> { let mut s = self.saved.lock().unwrap(); if s.is_none() { *s = Some(self.file.lock().unwrap().as_ref().and_then(|f| read_json(f)).and_then(|v| v.as_object().cloned()).unwrap_or_default()); } s.clone().unwrap() }
    fn fetch_claude(&self, o: &Opts) -> Value {
        let Some((token, expires, plan)) = claude_token(o.account_dir.as_deref(), &self.home()) else { return json!({ "error": "No Claude subscription sign-in found (API-key users have no session or weekly limits).", "errorCode": "unsupported" }) };
        let tell = |mut v: Map<String, Value>| { set(&mut v, "plan", Some(plan.clone())); Value::from(v) }; let mut m = Map::new();
        if expires.is_some_and(|e| e != 0. && e < js::now() as f64) { m.insert("error".into(), "The Claude sign-in token has expired. Open Claude Code once to refresh it.".into()); m.insert("errorCode".into(), "token-expired".into()); return tell(m) }
        let r = net::agent(Duration::from_secs(12)).get(&self.claude_url).header("authorization", format!("Bearer {token}")).header("anthropic-beta", "oauth-2025-04-20").header("accept", "application/json").call();
        let mut a = match r { Ok(a) => a, Err(e) => { m.insert("error".into(), format!("Claude usage request failed: {}", if e.to_string().to_lowercase().contains("timeout") { "timed out" } else { "fetch failed" }).into()); return tell(m) } };
        let status = a.status().as_u16(); let retry = a.headers().get("retry-after").and_then(|h| h.to_str().ok()).map(|h| Value::from(h)).unwrap_or(Value::Null); let body = a.body_mut().read_to_vec().unwrap_or_default();
        match status {
            401 | 403 => { m.insert("error".into(), "Claude rejected the stored token. Sign in again from Providers.".into()); m.insert("errorCode".into(), "auth".into()); }
            429 => { let w = super::small::number(&retry); m.insert("error".into(), "Claude usage endpoint is rate limited; try again in a minute.".into()); m.insert("errorCode".into(), "rate-limited".into()); m.insert("retryAfter".into(), if w.is_finite() && w > 0. { w.into() } else { 60.into() }); }
            s if !(200..300).contains(&s) => { m.insert("error".into(), format!("Claude usage endpoint returned {s}.").into()); }
            _ => match serde_json::from_slice::<Value>(&body) { Err(e) => { m.insert("error".into(), format!("Claude usage request failed: {e}").into()); } Ok(j) => { let out = parse_claude(&j, &plan); if out["windows"].as_array().is_some_and(|w| !w.is_empty()) { return out } m.insert("error".into(), "Claude returned no limit windows for this account.".into()); m.insert("errorCode".into(), "unsupported".into()); } },
        } tell(m)
    }
    fn fetch_codex(&self, o: &Opts) -> Value {
        let Some(spec) = o.resolve.and_then(|r| r("codex").ok()) else { return json!({ "error": "Codex is not installed.", "errorCode": "not-installed" }) };
        let live = match codex_app_server(&spec, 15, &o.env) { Ok(r) => { let out = parse_codex_limits(&r, &Value::Null); if out["windows"].as_array().is_some_and(|w| !w.is_empty()) { return out } "no limits reported".to_string() } Err(e) => e };
        if let Some(f) = newest_rollout(o.account_dir.as_deref(), &self.home()) && let Some(mut p) = js::read_text(Path::new(&f)).and_then(|t| parse_codex_rollout(&t)) && p["windows"].as_array().is_some_and(|w| !w.is_empty()) { p["stale"] = true.into(); return p }
        json!({ "error": format!("Codex limits are unavailable ({live}). Sign in with a ChatGPT plan; API-key use has no session limits."), "errorCode": "unavailable" })
    }
    fn fetch_antigravity(&self, o: &Opts) -> Value {
        let Some(spec) = o.resolve.and_then(|r| r("agy").ok()) else { return json!({ "error": "Antigravity is not installed.", "errorCode": "not-installed" }) };
        match agy(&spec, &["-p", "/usage", "--output-format", "json"], 30, &o.env) {
            Ok(out) => { let j = match (out.find('{'), out.rfind('}')) { (Some(s), Some(e)) if e > s => serde_json::from_str(&out[s..=e]), _ => serde_json::from_str(&out) }.unwrap_or(Value::Null); let mut p = parse_antigravity(&j);
                if p["windows"].as_array().is_some_and(|w| !w.is_empty()) { p["updatedAt"] = js::iso(js::now()).into(); p } else { json!({ "error": "Antigravity returned no limit windows. It may have answered as a normal prompt instead of /usage.", "errorCode": "unavailable" }) } }
            Err(e) => json!({ "error": format!("Antigravity usage request failed: {e}"), "errorCode": "unavailable" }),
        }
    }
    fn load(&self, provider: &str, o: &Opts, prev: Option<Value>) -> Value {
        let r = match provider { "claude" => self.fetch_claude(o), "codex" => self.fetch_codex(o), "copilot" => copilot_usage::fetch(o), _ => self.fetch_antigravity(o) };
        let mut v = Map::new(); v.insert("provider".into(), provider.into()); v.insert("windows".into(), json!([])); v.extend(r.as_object().cloned().unwrap_or_default()); v.insert("updatedAt".into(), js::iso(js::now()).into()); let v = Value::from(v);
        if truthy(&v["error"]) && prev.as_ref().is_some_and(|p| p["windows"].as_array().is_some_and(|w| !w.is_empty())) && v["errorCode"] != "not-installed" && v["errorCode"] != "unsupported" {
            let p = prev.unwrap(); let mut m = p.as_object().cloned().unwrap_or_default(); m.insert("stale".into(), true.into()); m.insert("error".into(), v["error"].clone()); m.insert("staleSince".into(), if truthy(&p["staleSince"]) { p["staleSince"].clone() } else { p["updatedAt"].clone() }); return m.into()
        } v
    }
    fn key(provider: &str, id: Option<&str>) -> String { format!("{provider}:{}", id.filter(|i| !i.is_empty()).unwrap_or("default")) }
    /// The limits of one provider, kept for a minute; `force` asks again. Never fails.
    // A failed refresh must supersede an older successful disk snapshot.
    pub(super) fn latest_reading(&self, provider:&str, account:&str)->Option<Value>{
        let slot=self.slots.lock().unwrap().get(&Self::key(provider,Some(account))).cloned()?;
        let result=slot.1.lock().unwrap().as_ref().map(|(_,v)|v.clone());
        result
    }
    pub fn get_usage(&self, provider: &str, o: &Opts) -> Value {
        let now = || js::iso(js::now());
        if !SUPPORTED.contains(&provider) { return json!({ "provider": provider, "windows": [], "updatedAt": now(), "source": "none", "error": "Usage limits are not available for this provider.", "errorCode": "unsupported" }) }
        let key = Self::key(provider, o.account_id.as_deref()); let slot: Slot = self.slots.lock().unwrap().entry(key.clone()).or_default().clone(); let known = slot.1.lock().unwrap().clone();
        let default = o.account_id.as_deref().is_none_or(|a| a.is_empty() || a == "default"); let saved_for = |s: &Map<String, Value>| s.get(&key).cloned().or_else(|| if default { s.get(provider).cloned() } else { None });
        // Reading Antigravity costs a model turn: until the user presses Refresh the last saved reading is shown, as not live.
        if provider == "antigravity" && !o.force {
            let prev = known.as_ref().map(|k| k.1.clone()).filter(|v| v["windows"].as_array().is_some_and(|w| !w.is_empty())).or_else(|| saved_for(&self.saved()).filter(truthy));
            return match prev.filter(|p| p["windows"].as_array().is_some_and(|w| !w.is_empty())) { Some(mut p) => { p["stale"] = true.into(); p } None => json!({ "provider": provider, "windows": [], "updatedAt": now(), "source": "agy /usage", "error": "Press Refresh to read the Antigravity limit. Reading it spends one model turn.", "errorCode": "manual" }) };
        }
        if !o.force && let Some((at, v)) = &known && at.elapsed() < TTL { return v.clone() }
        // Whoever comes while a reading is under way gets that one.
        let began = Instant::now(); let _turn = slot.0.lock().unwrap(); if let Some((at, v)) = slot.1.lock().unwrap().as_ref() && *at >= began { return v.clone() }
        let prev = known.map(|k| k.1).or_else(|| saved_for(&self.saved())); let v = self.load(provider, o, prev); *slot.1.lock().unwrap() = Some((Instant::now(), v.clone()));
        if !truthy(&v["error"]) && v["windows"].as_array().is_some_and(|w| !w.is_empty()) && let Some(f) = self.file.lock().unwrap().clone() { let mut all = self.saved(); all.insert(key, v.clone()); *self.saved.lock().unwrap() = Some(all.clone()); let _ = js::write_over(&f, Value::from(all).to_string().as_bytes()); } v
    }
    /// Every provider asked for, side by side: { provider: reading }. `for_provider` gives the account of each.
    pub fn get_all(&self, providers: Option<&[String]>, o: &Opts, for_provider: &(dyn Fn(&str) -> (Option<String>, Option<String>) + Sync)) -> Value {
        let ids: Vec<String> = providers.map_or_else(|| SUPPORTED.iter().map(|s| s.to_string()).collect(), |p| p.to_vec()); let ids: Vec<&String> = ids.iter().filter(|i| SUPPORTED.contains(&i.as_str())).collect();
        let list: Vec<Value> = std::thread::scope(|s| { let hs: Vec<_> = ids.iter().map(|id| s.spawn(|| { let (dir, aid) = for_provider(id); self.get_usage(id, &Opts { resolve: o.resolve, force: o.force, env: o.env.clone(), account_dir: dir.or(o.account_dir.clone()), account_id: aid.or(o.account_id.clone()) }) })).collect(); hs.into_iter().map(|h| h.join().unwrap_or(Value::Null)).collect() });
        let mut m = Map::new(); for u in list { m.insert(text(&u["provider"]), u); } m.into()
    }
}
/// Fixed sample data for demo mode and screenshots (no network, no CLI).
pub fn demo() -> Value {
    let (now, h) = (js::now(), |x: f64| js::iso(js::now() + (x * 3600e3) as i64)); let mk = |provider: &str, plan: Option<&str>, windows: Value| { let mut o = Map::new(); o.insert("provider".into(), provider.into()); if let Some(p) = plan { o.insert("plan".into(), p.into()); } o.insert("source".into(), "demo data".into()); o.insert("windows".into(), windows); o.insert("updatedAt".into(), js::iso(now).into()); Value::from(o) };
    json!({ "claude": mk("claude", Some("max"), json!([{ "id": "session", "label": "Session (5h)", "usedPercent": 38, "resetsAt": h(3.2), "windowMinutes": 300 }, { "id": "weekly", "label": "Weekly", "usedPercent": 64, "resetsAt": h(96.), "windowMinutes": 10080 }, { "id": "weekly-scoped-0", "label": "Weekly Opus", "usedPercent": 91, "resetsAt": h(96.), "windowMinutes": 10080 }])),
        "codex": mk("codex", Some("plus"), json!([{ "id": "primary", "label": "Session (5h)", "usedPercent": 12, "resetsAt": h(4.1), "windowMinutes": 300 }, { "id": "secondary", "label": "Weekly", "usedPercent": 22, "resetsAt": h(120.), "windowMinutes": 10080 }])),
        "antigravity": mk("antigravity", None, json!([{ "id": "gemini-weekly", "label": "Gemini Weekly", "usedPercent": 8, "resetsAt": h(150.), "windowMinutes": 10080, "group": "Gemini" }, { "id": "3p-weekly", "label": "Claude/GPT Weekly", "usedPercent": 96, "resetsAt": h(150.), "windowMinutes": 10080, "group": "Claude/GPT" }])) })
}
