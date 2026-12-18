//! Bellyflop (tools/bellyflop): its settings file and the bridge that lets it ask an image model. The settings live in
//! ~/.dispatch/bellyflop.json; bellyflop.exe rereads them before every step. The image model's API key never leaves Dispatch:
//! bellyflop.exe sends the picture to this bridge, the bridge asks the model and hands back text.
use super::{httpd, js, local_ai::{self, LocalAi}};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, io::{Read, Write}, path::PathBuf, process::{Command, Stdio}, sync::{Arc, Mutex, OnceLock}, time::{Duration, Instant}};
use std::os::windows::process::CommandExt;

const CLI: [&str; 2] = ["claude", "codex"];
pub fn defaults() -> Value { json!({ "pointer": "own", "speed": "normal", "typing": "normal", "vision": "", "visionProvider": "", "pictures": "vision", "driver": "self", "helper": "claude-haiku-5-5", "helperProvider": "claude", "live": "off", "mic": "always", "talkKey": "0xA3", "speak": "off", "touch": "pause", "goggles": "off" }) }
pub const CHOICES: [(&str, &[&str]); 11] = [("pointer", &["own", "real"]), ("speed", &["slow", "normal", "fast"]), ("typing", &["careful", "normal", "fast"]), ("pictures", &["vision", "agent"]), ("driver", &["self", "helper"]), ("live", &["off", "on"]), ("mic", &["always", "hold"]), ("talkKey", &["0xA3", "0xA5", "0x91", "0x13"]), ("speak", &["off", "on"]), ("touch", &["pause", "keep", "stop"]), ("goggles", &["off", "auto", "gpu", "cpu"])];
const TEXT: [&str; 4] = ["vision", "visionProvider", "helper", "helperProvider"];
pub fn file() -> PathBuf { js::dispatch_home().join("bellyflop.json") }
pub fn bridge_file() -> PathBuf { js::dispatch_home().join("bellyflop-bridge.json") }

pub fn get() -> Value {
    let saved = js::read_json(&file()).filter(Value::is_object).unwrap_or(json!({})); let mut out = defaults();
    for (k, allowed) in CHOICES { if let Some(v) = saved[k].as_str() && allowed.contains(&v) { out[k] = v.into(); } }
    for k in TEXT { if let Some(v) = saved[k].as_str() && js::len(v) <= 200 { out[k] = v.into(); } }
    if js::text(&out["helper"]).is_empty() { out["helper"] = defaults()["helper"].clone(); } out
}
fn provider_of(item: &Value) -> String { let n = js::text(&item["name"]); if n.is_empty() { "Local AI".into() } else { n } }
fn entry(ai: &LocalAi, model: &str, provider: &str) -> Option<Value> { ai.list().into_iter().find(|i| i["model"] == model && (provider.is_empty() || provider_of(i) == provider)) }
pub fn set(ai: &LocalAi, patch: &Value) -> Result<Value> {
    let mut next = get(); let has = |k: &str| patch.get(k).is_some();
    for (k, allowed) in CHOICES { if has(k) { let v = js::text(&patch[k]); if !allowed.contains(&v.as_str()) || !patch[k].is_string() { bail!("Invalid {k}") } next[k] = v.into(); } }
    if has("vision") || has("visionProvider") {
        let model = js::text(if has("vision") { &patch["vision"] } else { &next["vision"] }); let provider = js::text(if has("visionProvider") { &patch["visionProvider"] } else { &next["visionProvider"] });
        if !model.is_empty() && !CLI.contains(&provider.as_str()) && entry(ai, &model, &provider).is_none() { bail!("That model is not one of your custom AI providers.") }
        next["visionProvider"] = if model.is_empty() { js::text(&patch["visionProvider"]) } else { provider }.into(); next["vision"] = model.into();
    }
    if has("helper") || has("helperProvider") {
        let model = js::cut(&js::text(if has("helper") { &patch["helper"] } else { &next["helper"] }), 200).to_string(); let pv = js::text(if has("helperProvider") { &patch["helperProvider"] } else { &next["helperProvider"] }); let provider = js::cut(if pv.is_empty() { "claude" } else { &pv }, 200).to_string();
        if model.is_empty() { bail!("Choose a model for the helper agent.") }
        if !CLI.contains(&provider.as_str()) && entry(ai, &model, &provider).is_none() { bail!("That model is not one of your custom AI providers.") }
        next["helper"] = model.into(); next["helperProvider"] = provider.into();
    }
    let f = file(); if let Some(d) = f.parent() { fs::create_dir_all(d)?; } let tmp = f.with_extension("json.tmp"); fs::write(&tmp, serde_json::to_string_pretty(&next)?)?; fs::rename(&tmp, &f)?; Ok(next)
}

const SYSTEM: &str = "You read screenshots for an agent that operates a Windows computer. Answer the question about the picture precisely and briefly, in plain text. When you mention something the agent could click or type into, give its center as (x, y) in this picture's pixels, measured from the top-left corner. Quote visible text exactly. If you cannot see what is asked, say so plainly; never guess.";

/// What the bridge needs from Dispatch: the custom AI providers, how to find a program, Bellyflop's own exe, and where a
/// notice goes when the image model fails.
pub struct Bellyflop { ai: Arc<LocalAi>, pub exe: Mutex<String>, notice: Mutex<Arc<dyn Fn(String) + Send + Sync>>, noticed: Mutex<HashMap<String, Instant>>, busy: Mutex<bool>, running: Mutex<Vec<u32>>, url: OnceLock<String> }
impl Bellyflop {
    pub fn new(ai: Arc<LocalAi>, exe: &str) -> Arc<Self> { Arc::new(Self { ai, exe: Mutex::new(exe.into()), notice: Mutex::new(Arc::new(|_| {})), noticed: Default::default(), busy: Mutex::new(false), running: Default::default(), url: OnceLock::new() }) }
    pub fn on_failure(&self, f: impl Fn(String) + Send + Sync + 'static) { *self.notice.lock().unwrap() = Arc::new(f); }
    /// Asks the chosen image model about a PNG (base64).
    pub fn see(&self, body: &Value, model: Option<&str>, provider: Option<&str>) -> Result<Value> {
        let g = get(); let model = model.map(String::from).unwrap_or_else(|| js::text(&g["vision"]));
        let provider = provider.map(String::from).unwrap_or_else(|| if model == js::text(&g["vision"]) { js::text(&g["visionProvider"]) } else { String::new() });
        if model.is_empty() { bail!("No image model is chosen in Bellyflop settings.") }
        if CLI.contains(&provider.as_str()) { return self.see_cli(body, &provider, &model) }
        let Some(cfg) = entry(&self.ai, &model, &provider) else { bail!("The image model \"{model}\" is no longer one of your custom AI providers.") };
        let key = self.ai.api_key(&model); let q = if js::truthy(&body["question"]) { js::cut(&js::lit(body.get("question")), 4000).to_string() } else { "Describe what is on screen: the app, the main controls and any text that matters.".into() };
        let wh = |k: &str| if js::truthy(&body[k]) { js::lit(body.get(k)) } else { "?".into() };
        let prompt = format!("The picture is {}x{} pixels.\n\n{q}", wh("width"), wh("height")); let data_url = format!("data:image/png;base64,{}", js::text(&body["image"]));
        let formats: &[&str] = if cfg["api"] == "responses" { &["chat", "responses"] } else { &["chat"] }; let mut last = anyhow!("");
        for f in formats { match ask(&cfg, &key, f, &prompt, &data_url) { Ok(t) => return Ok(json!({ "text": t, "name": cfg["name"], "model": cfg["model"] })), Err(e) => last = e } }
        Err(last)
    }
    fn tell(&self, error: &anyhow::Error) {
        let g = get(); let (vision, vp) = (js::text(&g["vision"]), js::text(&g["visionProvider"])); let id = format!("{vp}|{vision}");
        { let mut n = self.noticed.lock().unwrap(); if n.get(&id).is_some_and(|t| t.elapsed() < Duration::from_secs(600)) { return } n.insert(id, Instant::now()); }
        let text = error.to_string(); let no_pictures = regex::Regex::new(r"(?i)image|vision|multimodal|picture|feature_not_enabled|no text").unwrap().is_match(&text);
        let f = self.notice.lock().unwrap().clone();
        f(if no_pictures { format!("Bellyflop: {vision}{} does not seem to read pictures. Choose another image model on the Bellyflop page.", if vp.is_empty() { String::new() } else { format!(" ({vp})") }) } else { format!("Bellyflop could not ask its image model {vision}: {}", js::cut(&text, 200)) });
    }
    /// Runs a CLI to the end; the prompt goes in on stdin.
    fn run_cli(&self, cmd: &str, args: &[String], prompt: Option<&str>, env: &[(String, String)], limit: Duration) -> Result<(String, String, i32)> {
        let dir = js::dispatch_home(); fs::create_dir_all(&dir)?; let bin = super::providers::resolve_command(cmd)?;
        let mut c = Command::new(&bin.file); c.args(&bin.args).args(args).current_dir(&dir).envs(env.iter().map(|(k, v)| (k, v))).stdin(if prompt.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(0x0800_0000);
        let mut child = c.spawn().map_err(|e| anyhow!("{cmd} could not start: {e}"))?; let pid = child.id(); self.running.lock().unwrap().push(pid);
        if let Some(p) = prompt { let mut i = child.stdin.take().unwrap(); let p = p.to_string(); std::thread::spawn(move || { let _ = i.write_all(p.as_bytes()); }); }
        let mut so = child.stdout.take().unwrap(); let mut se = child.stderr.take().unwrap();
        let ho = std::thread::spawn(move || { let mut b = Vec::new(); let _ = so.read_to_end(&mut b); b }); let he = std::thread::spawn(move || { let mut b = Vec::new(); let _ = se.read_to_end(&mut b); b });
        let start = Instant::now(); let code = loop { if let Some(s) = child.try_wait()? { break s.code().unwrap_or(-1) } if start.elapsed() > limit { let _ = child.kill(); } std::thread::sleep(Duration::from_millis(100)); };
        self.running.lock().unwrap().retain(|p| *p != pid);
        let out = String::from_utf8_lossy(&ho.join().unwrap_or_default()).into_owned(); let err = String::from_utf8_lossy(&he.join().unwrap_or_default()).into_owned();
        Ok((out, js::cut_end(&err, 10000), code))
    }
    pub fn stop_task(&self) { for pid in self.running.lock().unwrap().iter() { let _ = Command::new("taskkill").args(["/pid", &pid.to_string(), "/T", "/F"]).creation_flags(0x0800_0000).spawn(); } }
    fn see_cli(&self, body: &Value, provider: &str, model: &str) -> Result<Value> {
        let png = temp_file("screen.png"); use base64::Engine as _; fs::write(&png, base64::engine::general_purpose::STANDARD.decode(js::text(&body["image"])).unwrap_or_default())?;
        let wh = |k: &str| if js::truthy(&body[k]) { js::lit(body.get(k)) } else { "?".into() };
        let prompt = format!("The picture is {}x{} pixels.\n\n{}", wh("width"), wh("height"), if js::truthy(&body["question"]) { js::cut(&js::lit(body.get("question")), 4000).to_string() } else { "Describe what is on screen.".into() });
        let r = (|| -> Result<Value> {
            let pngs = png.to_string_lossy().into_owned(); let dir = png.parent().unwrap().to_string_lossy().into_owned();
            if provider == "claude" {
                let (out, err, _) = self.run_cli("claude", &["-p", "--model", model, "--output-format", "json", "--tools", "Read", "--allowedTools", "Read", "--add-dir", &dir, "--append-system-prompt", SYSTEM].map(String::from), Some(&format!("Read the picture at {pngs}, then answer.\n\n{prompt}")), &[], Duration::from_secs(120))?;
                let j = last_json(&out); if j.as_ref().is_none_or(|j| js::truthy(&j["is_error"])) { let why = j.as_ref().map(|j| js::text(&j["result"])).filter(|x| !x.is_empty()).unwrap_or_else(|| if err.trim().is_empty() { "no answer".into() } else { err.clone() }); bail!("Claude ({model}) could not answer: {}", js::cut(js::trim(&why), 300)) }
                return Ok(json!({ "text": js::trim(&js::text(&j.unwrap()["result"])), "name": "Claude", "model": model }))
            }
            let last = temp_file("answer.txt"); let ls = last.to_string_lossy().into_owned();
            let (_, err, _) = self.run_cli("codex", &["exec", "--skip-git-repo-check", "--ephemeral", "--sandbox", "read-only", "-m", model, "-i", &pngs, "-o", &ls, "-"].map(String::from), Some(&format!("{SYSTEM}\n\n{prompt}")), &[], Duration::from_secs(120))?;
            let text = js::read_text(&last).map(|t| js::trim(&t).to_string()).unwrap_or_default(); let _ = fs::remove_file(&last);
            if text.is_empty() { bail!("Codex ({model}) could not answer: {}", { let e = js::cut_end(js::trim(&err), 300); if e.is_empty() { "no answer".to_string() } else { e } }) }
            Ok(json!({ "text": text, "name": "Codex", "model": model }))
        })();
        let _ = fs::remove_file(&png); r
    }
    /// Hands a whole job to the helper agent: the chosen provider's CLI with only an inner Bellyflop's tools.
    pub fn run_task(&self, job: &str) -> Result<Value> {
        let task = js::trim(job).to_string(); if task.is_empty() { bail!("Describe the job in task.") }
        { let mut b = self.busy.lock().unwrap(); if *b { bail!("The helper agent is busy with another job. Try again when it is done.") } *b = true; }
        let r = self.task(&task); *self.busy.lock().unwrap() = false; r
    }
    fn task(&self, task: &str) -> Result<Value> {
        let g = get(); let (model, provider) = (js::text(&g["helper"]), js::text(&g["helperProvider"])); let exe = self.exe.lock().unwrap().clone(); let settings = file().to_string_lossy().into_owned();
        let pilot = pilot_prompt(); let brief = format!("{pilot}\n\nThe job:\n{task}");
        let no_report = |code: i32, err: &str| anyhow!("The helper agent stopped without a report (exit {code}). {}", js::cut_end(js::trim(err), 300));
        if provider == "claude" {
            let mcp_file = js::dispatch_home().join("bellyflop-helper-mcp.json");
            fs::write(&mcp_file, serde_json::to_string_pretty(&json!({ "mcpServers": { "bellyflop": { "command": exe, "args": ["mcp"], "env": { "BELLYFLOP_INNER": "1", "DISPATCH_BELLYFLOP_SETTINGS": settings } } } }))?)?;
            let (out, err, code) = self.run_cli("claude", &["-p", "--model", &model, "--output-format", "json", "--mcp-config", &mcp_file.to_string_lossy(), "--strict-mcp-config", "--tools", "", "--allowedTools", "mcp__bellyflop", "--append-system-prompt", &pilot].map(String::from), Some(task), &[], Duration::from_secs(900))?;
            let Some(j) = last_json(&out) else { return Err(no_report(code, &err)) };
            if js::truthy(&j["is_error"]) { bail!("The helper agent failed: {}", js::cut(&(if js::truthy(&j["result"]) { js::text(&j["result"]) } else if js::truthy(&j["subtype"]) { js::text(&j["subtype"]) } else { "unknown error".to_string() }), 400)) }
            let t = js::trim(&js::text(&j["result"])).to_string(); let mut r = json!({ "text": if t.is_empty() { "Done.".into() } else { t }, "model": model }); if j["total_cost_usd"].is_number() { r["cost"] = j["total_cost_usd"].clone(); } return Ok(r)
        }
        let cfg = if provider == "codex" { None } else { Some(entry(&self.ai, &model, &provider).ok_or_else(|| anyhow!("The helper model \"{model}\" is no longer one of your custom AI providers."))?) };
        if provider == "codex" || cfg.as_ref().is_some_and(LocalAi::via_codex) {
            let q = |s: &str| serde_json::to_string(s).unwrap();
            let mcp = format!("mcp_servers.bellyflop={{command={},args=[\"mcp\"],env={{BELLYFLOP_INNER=\"1\",DISPATCH_BELLYFLOP_SETTINGS={}}},default_tools_approval_mode=\"approve\"}}", q(&exe), q(&settings));
            let last = temp_file("report.txt"); let extra = match &cfg { Some(c) => self.ai.codex_args(c), None => vec!["-m".into(), model.clone()] };
            let env: Vec<(String, String)> = cfg.as_ref().map(|c| { let k = self.ai.api_key(&js::text(&c["model"])); vec![(local_ai::PROVIDER_ENV.to_string(), if k.is_empty() { "none".into() } else { k })] }).unwrap_or_default();
            let mut args: Vec<String> = ["exec", "--skip-git-repo-check", "--ephemeral", "--sandbox", "read-only", "-c", "approval_policy=\"never\"", "-c"].map(String::from).to_vec(); args.push(mcp); args.extend(extra); args.extend(["-o".into(), last.to_string_lossy().into_owned(), "-".into()]);
            let (_, err, code) = self.run_cli("codex", &args, Some(&brief), &env, Duration::from_secs(900))?;
            let text = js::read_text(&last).map(|t| js::trim(&t).to_string()).unwrap_or_default(); let _ = fs::remove_file(&last);
            if text.is_empty() { return Err(no_report(code, &err)) } return Ok(json!({ "text": text, "model": model }))
        }
        let cfg = cfg.unwrap(); let mut config: Value = serde_json::from_str(&self.ai.env_config(&cfg, None))?;
        config["tools"] = json!({ "bash": false, "edit": false, "write": false, "patch": false, "webfetch": false, "read": false, "grep": false, "glob": false, "list": false });
        config["mcp"] = json!({ "bellyflop": { "type": "local", "command": [exe, "mcp"], "environment": { "BELLYFLOP_INNER": "1", "DISPATCH_BELLYFLOP_SETTINGS": settings }, "enabled": true } });
        let flat = regex::Regex::new(r"\s*\n\s*").unwrap().replace_all(&brief, " ").into_owned();
        let (out, err, code) = self.run_cli("opencode", &["run".into(), "--format".into(), "json".into(), "-m".into(), format!("dispatch-local/{}", js::text(&cfg["model"])), flat], None, &[("OPENCODE_CONFIG_CONTENT".into(), config.to_string())], Duration::from_secs(900))?;
        let text = out.split('\n').filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|e| e["type"] == "text").map(|e| js::text(&e["part"]["text"])).filter(|t| !t.is_empty()).last().unwrap_or_default();
        if text.is_empty() { return Err(no_report(code, &err)) } Ok(json!({ "text": js::trim(&text), "model": model }))
    }
    /// The bridge: 127.0.0.1 only, behind a random path, started on first use. bellyflop.exe finds it through bellyflop-bridge.json.
    pub fn url(self: &Arc<Self>) -> String {
        self.url.get_or_init(|| {
            let token = js::hex(16); let me = self.clone(); let t2 = token.clone();
            let port = httpd::serve("127.0.0.1:0", 30 * 1024 * 1024, Arc::new(move |req: httpd::Request, _s: &mut std::net::TcpStream| {
                let route = req.path.strip_prefix(&format!("/{t2}/")).filter(|_| req.method == "POST").unwrap_or(""); let body = req.json();
                match route {
                    "task" => httpd::json(200, &me.run_task(&js::text(&body["task"])).unwrap_or_else(|e| json!({ "error": e.to_string() }))),
                    "see" => httpd::json(200, &me.see(&body, None, None).unwrap_or_else(|e| { me.tell(&e); json!({ "error": e.to_string() }) })),
                    _ => httpd::Reply::Send(404, "text/plain", vec![]),
                }
            })).unwrap_or(0);
            let url = format!("http://127.0.0.1:{port}/{token}"); let _ = fs::create_dir_all(js::dispatch_home()); let _ = fs::write(bridge_file(), json!({ "url": url, "pid": std::process::id() }).to_string()); url
        }).clone()
    }
    /// What bellyflop.exe needs to find its settings and the bridge.
    pub fn env(self: &Arc<Self>) -> Vec<(String, String)> { self.url(); vec![("DISPATCH_BELLYFLOP_SETTINGS".into(), file().to_string_lossy().into_owned())] }
}
fn ask(cfg: &Value, key: &str, format: &str, prompt: &str, data_url: &str) -> Result<String> {
    let responses = format == "responses"; let model = js::text(&cfg["model"]);
    let body = if responses { json!({ "model": model, "instructions": SYSTEM, "input": [{ "role": "user", "content": [{ "type": "input_text", "text": prompt }, { "type": "input_image", "image_url": data_url }] }], "max_output_tokens": 2000 }) }
        else { json!({ "model": model, "temperature": 0, "max_tokens": 2000, "messages": [{ "role": "system", "content": SYSTEM }, { "role": "user", "content": [{ "type": "text", "text": prompt }, { "type": "image_url", "image_url": { "url": data_url } }] }] }) };
    let label = if js::truthy(&cfg["name"]) { js::text(&cfg["name"]) } else { model.clone() };
    let mut r = super::net::agent(Duration::from_secs(90)).post(&format!("{}/{}", js::text(&cfg["baseURL"]), if responses { "responses" } else { "chat/completions" })).header("Content-Type", "application/json");
    if !key.is_empty() { r = r.header("Authorization", &format!("Bearer {key}")); }
    let mut a = r.send(body.to_string().as_bytes()).map_err(|e| if e.to_string().to_lowercase().contains("timeout") { anyhow!("{label} ({model}) did not answer within 90 seconds.") } else { anyhow!("{e}") })?;
    let status = a.status().as_u16(); let text = a.body_mut().read_to_string().unwrap_or_default();
    if !(200..300).contains(&status) { bail!("{label} answered {status}: {}", js::cut(&text, 300)) }
    let data: Value = serde_json::from_str(&text)?;
    let answer = if responses { let o = js::text(&data["output_text"]); if o.is_empty() { data["output"].as_array().into_iter().flatten().flat_map(|o| o["content"].as_array().cloned().unwrap_or_default()).map(|c| js::text(&c["text"])).collect::<String>() } else { o } }
        else { let c = &data["choices"][0]["message"]["content"]; match c.as_array() { Some(l) => l.iter().map(|p| js::text(&p["text"])).collect(), None => js::text(c) } };
    if js::trim(&answer).is_empty() { bail!("{label} ({model}) returned no text. This model probably does not read images.") }
    Ok(js::trim(&answer).to_string())
}
fn last_json(out: &str) -> Option<Value> { serde_json::from_str(js::trim(out).split('\n').last()?).ok() }
fn temp_file(name: &str) -> PathBuf { let d = js::dispatch_home().join("bellyflop-tmp"); let _ = fs::create_dir_all(&d); d.join(format!("{}-{}-{name}", js::now(), js::hex(3))) }
fn pilot_prompt() -> String {
    js::read_text(&js::shipped("builtin-agents/pilot.md")).map(|t| js::trim(&regex::Regex::new(r"^---[\s\S]*?---\s*").unwrap().replace(&t, "")).to_string())
        .unwrap_or_else(|| "You operate the user's Windows computer with the Bellyflop tools. Start with look, act by element number, and reply in one or two short lines with what you did and the result.".into())
}

// ── Live mode: a strip at the top of the screen that keeps listening. What the user says starts a job for the helper agent;
// anything said while it works goes into Bellyflop's inbox and reaches the helper at its next step. "Dur" / "stop" stops it.
// Ctrl+Alt+B toggles. The strip itself is drawn by the window; this keeps what it does. ──
pub const LIVE_KEY: &str = "Control+Alt+B";
pub fn is_stop(text: &str) -> bool { regex::Regex::new(r"(?i)^\s*(dur|durdur|iptal|vazge[cç]|bırak|stop|cancel)\b").unwrap().is_match(text) }
/// What live mode asks of the window: show or hide the strip, and send it a change.
pub trait Strip: Send + Sync { fn show(&self); fn hide(&self); fn send(&self, patch: Value); }
#[derive(Default)] struct LiveState { on: bool, busy: bool, last_status: String, holder: Option<std::process::Child>, era: u64 }
pub struct Live { bf: Arc<Bellyflop>, strip: Arc<dyn Strip>, st: Mutex<LiveState> }
fn beside(name: &str) -> PathBuf { js::dispatch_home().join(name) }
fn inbox() -> PathBuf { beside("bellyflop-inbox.txt") }
fn flag_file() -> PathBuf { beside("bellyflop-live.flag") }
impl Live {
    pub fn new(bf: Arc<Bellyflop>, strip: Arc<dyn Strip>) -> Arc<Self> { Arc::new(Self { bf, strip, st: Default::default() }) }
    fn listen_patch() -> Value { let g = get(); json!({ "listen": true, "mic": g["mic"], "key": if js::truthy(&g["talkKey"]) { g["talkKey"].clone() } else { json!("0xA3") }, "speak": g["speak"] == "on" }) }
    fn flag(self: &Arc<Self>, on: bool) {
        let era = { let mut s = self.st.lock().unwrap(); s.era += 1; s.era };
        if !on { let _ = fs::remove_file(flag_file()); return }
        let me = self.clone(); std::thread::spawn(move || while me.st.lock().unwrap().era == era { let _ = fs::write(flag_file(), js::now().to_string()); std::thread::sleep(Duration::from_secs(5)); });
    }
    fn watch_hold(self: &Arc<Self>, start: bool) {
        if let Some(mut h) = self.st.lock().unwrap().holder.take() { let _ = h.kill(); }
        if !start || get()["mic"] != "hold" { return }
        let vk = i64::from_str_radix(js::text(&get()["talkKey"]).trim_start_matches("0x"), 16).unwrap_or(0xA3);
        let Ok(mut c) = Command::new(self.bf.exe.lock().unwrap().clone()).args(["hold", &vk.to_string()]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x0800_0000).spawn() else { return };
        let out = c.stdout.take().unwrap(); let strip = self.strip.clone();
        std::thread::spawn(move || { use std::io::BufRead; for l in std::io::BufReader::new(out).lines().map_while(Result::ok) { let l = l.trim().to_string(); if l == "down" || l == "up" { strip.send(json!({ "talk": l == "down" })); } } });
        self.st.lock().unwrap().holder = Some(c);
    }
    fn watch_status(self: &Arc<Self>) {
        let me = self.clone(); let era = self.st.lock().unwrap().era;
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(300));
            if !me.st.lock().unwrap().on { return } let _ = era;
            let t = js::read_text(&beside("bellyflop-status.txt")).map(|t| js::trim(&t).to_string()).unwrap_or_default();
            let busy = { let mut s = me.st.lock().unwrap(); if t.is_empty() || t == s.last_status { continue } s.last_status = t.clone(); s.busy };
            if t.starts_with("Stopped") { me.strip.send(json!({ "note": t })); } else if busy { me.strip.send(json!({ "doing": t })); }
        });
    }
    pub fn show(self: &Arc<Self>) { self.strip.show(); self.st.lock().unwrap().on = true; self.watch_status(); self.watch_hold(true); self.strip.send(Self::listen_patch()); }
    pub fn hide(self: &Arc<Self>) { self.st.lock().unwrap().on = false; self.flag(false); self.watch_hold(false); self.strip.send(json!({ "listen": false })); self.strip.hide(); }
    pub fn toggle(self: &Arc<Self>) { if self.st.lock().unwrap().on { self.hide() } else { self.show() } }
    pub fn ready(&self) { if self.st.lock().unwrap().on { self.strip.send(Self::listen_patch()); } }
    /// The settings changed: the hold watcher follows the mic setting. Returns whether live mode wants its key.
    pub fn settings_changed(self: &Arc<Self>) -> bool { let on = self.st.lock().unwrap().on; if get()["live"] != "on" { if on { self.hide(); } return false } if on { self.watch_hold(true); self.strip.send(Self::listen_patch()); } true }
    fn add(line: &str) { if let Ok(mut f) = fs::OpenOptions::new().append(true).create(true).open(inbox()) { let _ = writeln!(f, "{line}"); } }
    pub fn said(self: &Arc<Self>, text: &str) {
        let text = js::trim(text).to_string(); if text.is_empty() { return } let busy = self.st.lock().unwrap().busy;
        if is_stop(&text) && text.split_whitespace().count() <= 3 {
            if busy { Self::add("[stop]"); let me = self.clone(); std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(5)); if me.st.lock().unwrap().busy { me.bf.stop_task(); } }); }
            self.strip.send(json!({ "note": if busy { "Stopping…" } else { "Nothing is running." } })); return
        }
        if busy { Self::add(&text); self.strip.send(json!({ "queued": text })); return }
        let me = self.clone(); std::thread::spawn(move || me.run(text));
    }
    fn run(self: &Arc<Self>, text: String) {
        { let mut s = self.st.lock().unwrap(); s.busy = true; s.last_status.clear(); } self.flag(true); let _ = fs::write(inbox(), "");
        self.strip.send(json!({ "job": text }));
        match self.bf.run_task(&text) { Ok(r) => self.strip.send(json!({ "done": r["text"] })), Err(e) => self.strip.send(json!({ "error": e.to_string() })) }
        self.st.lock().unwrap().busy = false; self.flag(false);
        let left = js::read_text(&inbox()).map(|t| js::trim(&regex::Regex::new(r"(?m)^\[stop\]$").unwrap().replace_all(&t, "")).to_string()).unwrap_or_default(); let _ = fs::write(inbox(), "");
        if !left.is_empty() && self.st.lock().unwrap().on { self.run(left); }
    }
    pub fn quit(&self) { let _ = fs::remove_file(flag_file()); if let Some(mut h) = self.st.lock().unwrap().holder.take() { let _ = h.kill(); } }
}
