//! Tools for ComfyUI: templates, models, prompts and their outputs. ComfyUI is started when a tool needs it; results are moved into the
//! workspace (<workspace>/.dispatch/outputs) and logged so they show under Outputs. Env: COMFY_URL, COMFY_ROOT, DISPATCH_OUTPUTS, DISPATCH_AGENT.
use super::{js, mcp::{Server, Tool, Work, text}, net, tools};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, fs, io::{Read as _, Write as _}, path::{Path, PathBuf}, sync::{LazyLock, Mutex}, time::{Duration, Instant}};

pub static SERVER: Server = Server { id: "comfyui", name: "dispatch-comfyui", version: "1.0.0", work: Work::Here(call), tools: &[
    Tool { name: "comfy_status", about: "Is ComfyUI running? GPU, version, queue length. It starts automatically when a tool needs it.", takes: r#"{"type":"object","properties":{},"required":[]}"# },
    Tool { name: "comfy_search_templates", about: "Search the official ComfyUI workflow templates (image, video, audio/music, 3D, API). Returns name, title, task, inputs/outputs.", takes: r#"{"type":"object","properties":{"query":{"type":"string"},"category":{"type":"string","description":"Image, Video, Audio, 3D, ..."},"limit":{"type":"number"}},"required":[]}"# },
    Tool { name: "comfy_get_template", about: "Load a template: required models (with download URL and whether installed), and an API-format prompt you can edit and pass to comfy_run when the graph is flat.", takes: r#"{"type":"object","properties":{"name":{"type":"string"},"include_raw":{"type":"boolean"}},"required":["name"]}"# },
    Tool { name: "comfy_download_model", about: "Download a model file into ComfyUI/models/<directory>. Progress is shown to the user in Dispatch.", takes: r#"{"type":"object","properties":{"url":{"type":"string"},"directory":{"type":"string","description":"e.g. checkpoints, loras, vae, text_encoders, diffusion_models"},"name":{"type":"string"}},"required":["url","directory"]}"# },
    Tool { name: "comfy_list_models", about: "List installed models, optionally for one folder (checkpoints, loras, vae, ...).", takes: r#"{"type":"object","properties":{"folder":{"type":"string"}},"required":[]}"# },
    Tool { name: "comfy_node_info", about: "Input/output definition of node classes (for building API prompts). Pass class names, or a search word.", takes: r#"{"type":"object","properties":{"classes":{"type":"array","items":{"type":"string"}},"search":{"type":"string"}},"required":[]}"# },
    Tool { name: "comfy_upload_input", about: "Copy a local file (image, audio, video) into ComfyUI/input so a workflow can load it. Returns the name to use in Load* nodes.", takes: r#"{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}"# },
    Tool { name: "comfy_run", about: "Queue an API-format prompt and (by default) wait for the result. Returns output file paths (images, video, audio, 3D).", takes: r#"{"type":"object","properties":{"prompt":{"type":"object"},"wait":{"type":"boolean"},"timeout_sec":{"type":"number"}},"required":["prompt"]}"# },
    Tool { name: "comfy_job", about: "Status and outputs of a queued prompt.", takes: r#"{"type":"object","properties":{"prompt_id":{"type":"string"}},"required":["prompt_id"]}"# },
    Tool { name: "comfy_start", about: "Start ComfyUI and wait until it is ready (up to 3 minutes).", takes: r#"{"type":"object","properties":{},"required":[]}"# },
    Tool { name: "comfy_stop", about: "Stop ComfyUI to free GPU memory when media work is finished and nothing is queued.", takes: r#"{"type":"object","properties":{},"required":[]}"# },
    Tool { name: "comfy_interrupt", about: "Stop the job ComfyUI is currently running.", takes: r#"{"type":"object","properties":{},"required":[]}"# },
] };

fn env(k: &str) -> String { std::env::var(k).unwrap_or_default() }
fn url() -> String { let u = env("COMFY_URL"); (if u.is_empty() { "http://127.0.0.1:8188".to_string() } else { u }).trim_end_matches('/').into() }
fn root() -> String { env("COMFY_ROOT") }
fn app() -> String { let r = root(); if !r.is_empty() && Path::new(&r).join("ComfyUI").join("main.py").exists() { js::join(&r, "ComfyUI") } else { r } }
fn agent() -> String { let a = env("DISPATCH_AGENT"); if a.is_empty() { "agent".into() } else { a } }
static CLIENT: LazyLock<String> = LazyLock::new(js::uuid);
fn log(mut e: Value) {
    let l = env("DISPATCH_OUTPUTS"); if l.is_empty() { return }
    let mut o = json!({ "time": js::now(), "agent": agent(), "tool": "comfyui" }); for (k, v) in e.as_object_mut().into_iter().flatten() { o[k.as_str()] = v.take(); }
    if let Some(d) = Path::new(&l).parent() { let _ = fs::create_dir_all(d); } if let Ok(mut f) = fs::OpenOptions::new().append(true).create(true).open(&l) { let _ = writeln!(f, "{o}"); }
}
fn api(p: &str, method: &str, body: Option<&Value>, secs: u64) -> Result<Value> {
    let (a, _) = net::send(method, &format!("{}{p}", url()), &[("content-type".into(), "application/json".into())], body.map(|b| b.to_string().into_bytes()).as_deref(), Duration::from_secs(secs))?;
    let t = String::from_utf8_lossy(&a.body).into_owned(); let b: Value = serde_json::from_str(&t).unwrap_or(Value::String(t));
    if !a.ok() { bail!("ComfyUI {p} -> {}: {}", a.status, match &b { Value::String(s) => js::cut(s, 500), x => js::cut(&x.to_string(), 1500) }) }
    Ok(b)
}
fn get(p: &str) -> Result<Value> { api(p, "GET", None, 30) }
fn running() -> bool { api("/system_stats", "GET", None, 2).is_ok() }
static STARTING: Mutex<()> = Mutex::new(());
fn need() -> Result<()> {
    if running() { return Ok(()) } let _g = STARTING.lock().unwrap(); if running() { return Ok(()) }
    if tools::comfy_config()["layout"].is_null() { bail!("ComfyUI is not installed. Ask the user to install it from Dispatch > Tools.") }
    tools::comfy_start(true)?; log(json!({ "kind": "job", "id": format!("start-{}", js::now()), "status": "starting ComfyUI" }));
    let end = Instant::now() + Duration::from_secs(180);
    while Instant::now() < end { std::thread::sleep(Duration::from_secs(2)); if running() { return Ok(()) } }
    bail!("ComfyUI did not start within 3 minutes at {}.", url())
}
fn outdir() -> Option<PathBuf> { let l = env("DISPATCH_OUTPUTS"); (!l.is_empty()).then(|| Path::new(&l).parent().unwrap_or(Path::new("")).join("outputs")) }
fn claim(file: &str) -> String {
    let Some(out) = outdir() else { return file.into() }; if !Path::new(file).exists() { return file.into() } let _ = fs::create_dir_all(&out);
    let p = Path::new(file); let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default(); let base = p.file_stem().map(|b| b.to_string_lossy().into_owned()).unwrap_or_default();
    let mut target = out.join(format!("{base}{ext}")); let mut i = 1; while target.exists() { target = out.join(format!("{base}_{i}{ext}")); i += 1; }
    if fs::rename(file, &target).is_err() { let _ = fs::copy(file, &target); let _ = fs::remove_file(file); }
    target.to_string_lossy().into_owned()
}
fn templates_dir() -> Option<PathBuf> {
    let r = root(); for sp in ["Lib", "lib"] { let d = Path::new(&r).join("python_embeded").join(sp).join("site-packages").join("comfyui_workflow_templates_json").join("templates"); if d.exists() { return Some(d) } } None
}
fn template_index() -> Result<Value> { if let Some(d) = templates_dir() && d.join("index.mcp.json").exists() { return Ok(serde_json::from_str(&fs::read_to_string(d.join("index.mcp.json"))?)?) } get("/templates/index.mcp.json") }
fn template_json(name: &str) -> Result<Value> { if let Some(d) = templates_dir() && d.join(format!("{name}.json")).exists() { return Ok(serde_json::from_str(&fs::read_to_string(d.join(format!("{name}.json")))?)?) } get(&format!("/templates/{}.json", js::encode_uri(name))) }
pub fn collect_models(g: &Value) -> Vec<Value> {
    let mut out: Vec<(String, Value)> = vec![];
    let mut walk = |nodes: &Value| for n in nodes.as_array().into_iter().flatten() { for m in n["properties"]["models"].as_array().into_iter().flatten() { let k = js::lit(m.get("name")); match out.iter_mut().find(|x| x.0 == k) { Some(x) => x.1 = m.clone(), None => out.push((k, m.clone())) } } };
    walk(&g["nodes"]); for sg in g["definitions"]["subgraphs"].as_array().into_iter().flatten() { walk(&sg["nodes"]); }
    let a = app(); out.into_iter().map(|(_, mut m)| { let inst = !a.is_empty() && Path::new(&a).join("models").join(js::text(&m["directory"])).join(js::lit(m.get("name"))).exists(); m["installed"] = inst.into(); m }).collect()
}
static INFO: Mutex<Option<Value>> = Mutex::new(None);
fn info() -> Result<Value> { if let Some(v) = INFO.lock().unwrap().clone() { return Ok(v) } let v = api("/object_info", "GET", None, 60)?; *INFO.lock().unwrap() = Some(v.clone()); Ok(v) }
const WIDGET: [&str; 5] = ["INT", "FLOAT", "STRING", "BOOLEAN", "COMBO"];
/// A flat UI workflow as an API prompt: (prompt or null, reason, warnings).
pub fn to_api(g: &Value, defs: &Value) -> Value {
    let subs: HashSet<String> = g["definitions"]["subgraphs"].as_array().into_iter().flatten().map(|s| js::lit(s.get("id"))).collect();
    let nodes = g["nodes"].as_array().cloned().unwrap_or_default();
    if nodes.iter().any(|n| subs.contains(&js::lit(n.get("type")))) { return json!({ "prompt": null, "reason": "This template uses subgraphs; read it with comfy_get_template and build an API prompt from the node definitions (comfy_node_info)." }) }
    let key = |v: &Value| js::lit(Some(v));
    let by_id: HashMap<String, &Value> = nodes.iter().map(|n| (key(&n["id"]), n)).collect();
    let links: HashMap<String, (Value, Value)> = g["links"].as_array().into_iter().flatten().map(|l| if let Some(a) = l.as_array() { (key(&a[0]), (a.get(1).cloned().unwrap_or_default(), a.get(2).cloned().unwrap_or_default())) } else { (key(&l["id"]), (l["origin_id"].clone(), l["origin_slot"].clone())) }).collect();
    fn source(link: &Value, seen: u32, links: &HashMap<String, (Value, Value)>, by_id: &HashMap<String, &Value>) -> Option<Value> {
        let k = js::lit(Some(link)); let (from, slot) = links.get(&k)?; if seen > 50 { return None } let n = by_id.get(&js::lit(Some(from)))?;
        let t = js::lit(n.get("type"));
        if t == "Reroute" { return source(&n["inputs"][0]["link"], seen + 1, links, by_id) }
        if t == "PrimitiveNode" { return Some(json!({ "value": n["widgets_values"][0] })) }
        if n["mode"] == json!(4) { let pass = n["inputs"].as_array().into_iter().flatten().find(|i| !i["link"].is_null())?; return source(&pass["link"], seen + 1, links, by_id) }
        Some(json!({ "ref": [js::lit(n.get("id")), slot] }))
    }
    let mut prompt = Map::new(); let mut warnings: Vec<String> = vec![];
    for n in &nodes {
        let t = js::lit(n.get("type")); if ["Note", "MarkdownNote", "Reroute", "PrimitiveNode"].contains(&t.as_str()) || n["mode"] == json!(2) || n["mode"] == json!(4) { continue }
        let Some(def) = defs.get(&t).filter(|d| !d.is_null()) else { warnings.push(format!("Unknown node type {t} (custom node not installed?)")); continue };
        let mut inputs = Map::new();
        let linked: Vec<(String, Option<Value>)> = n["inputs"].as_array().into_iter().flatten().filter(|i| !i["link"].is_null()).map(|i| (js::lit(i.get("name")), source(&i["link"], 0, &links, &by_id))).collect();
        let specs: Vec<(String, Value)> = ["required", "optional"].iter().flat_map(|k| def["input"][*k].as_object().cloned().unwrap_or_default().into_iter()).collect();
        let mut values: Vec<Value> = n["widgets_values"].as_array().cloned().unwrap_or_default(); let named = n["widgets_values"].as_object().cloned();
        for (name, spec) in specs {
            let ty = if spec[0].is_array() { "COMBO".to_string() } else { js::lit(spec.get(0)) };
            if WIDGET.contains(&ty.as_str()) {
                let v = match &named { Some(m) => m.get(&name).cloned(), None => if values.is_empty() { None } else { Some(values.remove(0)) } };
                if (js::truthy(&spec[1]["control_after_generate"]) || name == "seed" || name == "noise_seed") && named.is_none() && values.first().and_then(Value::as_str).is_some_and(|x| ["fixed", "increment", "decrement", "randomize"].contains(&x)) { values.remove(0); }
                if !linked.iter().any(|(k, _)| *k == name) && let Some(v) = v { inputs.insert(name.clone(), v); }
            }
            if let Some((_, Some(s))) = linked.iter().find(|(k, _)| *k == name) { inputs.insert(name.clone(), s.get("ref").cloned().unwrap_or_else(|| s["value"].clone())); }
        }
        let title = if js::truthy(&n["title"]) { n["title"].clone() } else { json!(t) };
        prompt.insert(js::lit(n.get("id")), json!({ "class_type": t, "inputs": inputs, "_meta": { "title": title } }));
    }
    json!({ "prompt": prompt, "warnings": warnings })
}
fn output_path(f: &Value) -> String {
    let ty = js::text(&f["type"]); let base = match ty.as_str() { "temp" => "temp", "input" => "input", _ => "output" }; let a = app();
    if !a.is_empty() { let mut p = Path::new(&a).join(base); let sub = js::text(&f["subfolder"]); if !sub.is_empty() { p = p.join(sub); } p.join(js::text(&f["filename"])).to_string_lossy().into_owned() }
    else { format!("{}/view?filename={}&subfolder={}&type={ty}", url(), js::encode_uri(&js::text(&f["filename"])), js::encode_uri(&js::text(&f["subfolder"]))) }
}
fn run_prompt(prompt: &Value, wait: bool, timeout: f64) -> Result<Value> {
    need()?; let r = api("/prompt", "POST", Some(&json!({ "prompt": prompt, "client_id": *CLIENT })), 30)?; let id = js::text(&r["prompt_id"]);
    log(json!({ "kind": "job", "id": id, "status": "queued", "client": *CLIENT }));
    if !wait { return Ok(json!({ "prompt_id": r["prompt_id"], "node_errors": r["node_errors"] })) }
    let end = Instant::now() + Duration::from_secs_f64(timeout.max(0.));
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(1500));
        let h = get(&format!("/history/{id}"))?; let item = &h[&id]; if item.is_null() { continue }
        let mut files: Vec<Value> = vec![];
        for (node, out) in item["outputs"].as_object().into_iter().flatten() { for (key, l) in out.as_object().into_iter().flatten() { for f in l.as_array().into_iter().flatten() { if js::truthy(&f["filename"]) { files.push(json!({ "node": node, "kind": key, "path": output_path(f), "type": f["type"] })); } } } }
        for f in files.iter_mut() { if f["type"] == "output" { f["path"] = claim(&js::text(&f["path"])).into(); } }
        let status = item["status"]["status_str"].as_str().filter(|s| !s.is_empty()).unwrap_or("success").to_string();
        log(json!({ "kind": "job", "id": id, "status": status, "files": files.iter().filter(|f| f["type"] != "temp").map(|f| f["path"].clone()).collect::<Vec<_>>() }));
        let messages: Vec<Value> = item["status"]["messages"].as_array().into_iter().flatten().filter(|m| m[0] == "execution_error").map(|m| m[1].clone()).collect();
        return Ok(json!({ "prompt_id": id, "status": status, "files": files, "messages": messages }))
    }
    Ok(json!({ "prompt_id": id, "status": "still running", "hint": "Call comfy_job with this prompt_id later." }))
}
fn download(u: &str, directory: &str, name: &str) -> Result<Value> {
    let a = app(); if a.is_empty() { bail!("ComfyUI install folder is unknown; set it in Dispatch > Tools.") }
    if !regex::Regex::new(r"^[\w./-]+$").unwrap().is_match(directory) || directory.contains("..") { bail!("Invalid model directory.") }
    let name = if name.is_empty() { js::decode_uri(u.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("")).unwrap_or_default() } else { name.into() };
    if !regex::Regex::new(r"^[\w.+-]+$").unwrap().is_match(&name) { bail!("Invalid file name.") }
    let dir = Path::new(&a).join("models").join(directory); fs::create_dir_all(&dir)?; let target = dir.join(&name); let ts = target.to_string_lossy().into_owned();
    if target.exists() { return Ok(json!({ "path": ts, "skipped": "already installed" })) }
    let mut req = net::agent_open(Duration::from_secs(30)).get(u); let hf = env("HF_TOKEN"); if !hf.is_empty() && u.contains("huggingface.co") { req = req.header("authorization", format!("Bearer {hf}")); }
    let mut r = req.call().map_err(|e| anyhow!("{e}"))?; if !(200..300).contains(&r.status().as_u16()) { bail!("Download failed: {}", r.status().as_u16()) }
    let total: u64 = r.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(0);
    let id = js::uuid(); let part = PathBuf::from(format!("{ts}.part")); let mut out = fs::File::create(&part)?;
    log(json!({ "kind": "download", "id": id, "file": ts, "url": u, "bytes": 0, "total": total, "done": false }));
    let mut body = r.body_mut().with_config().limit(u64::MAX).reader(); let mut buf = vec![0u8; 1 << 20]; let (mut bytes, mut last) = (0u64, Instant::now());
    loop { let n = body.read(&mut buf)?; if n == 0 { break } out.write_all(&buf[..n])?; bytes += n as u64; if last.elapsed() > Duration::from_secs(1) { last = Instant::now(); log(json!({ "kind": "download", "id": id, "file": ts, "bytes": bytes, "total": total, "done": false })); } }
    drop(out); fs::rename(&part, &target)?;
    log(json!({ "kind": "download", "id": id, "file": ts, "bytes": bytes, "total": if total > 0 { total } else { bytes }, "done": true }));
    Ok(json!({ "path": ts, "bytes": bytes }))
}
fn num(v: &Value, d: f64) -> f64 { v.as_f64().unwrap_or(d) }
fn work(tool: &str, a: &Value) -> Result<Value> {
    Ok(match tool {
        "comfy_status" => {
            if !running() { return Ok(json!({ "running": false, "url": url(), "hint": "Call comfy_start, or any tool that needs ComfyUI starts it." })) }
            let (s, q) = (get("/system_stats")?, get("/queue")?);
            json!({ "running": true, "url": url(), "version": s["system"]["comfyui_version"], "devices": s["devices"].as_array().map(|d| d.iter().map(|x| x["name"].clone()).collect::<Vec<_>>()), "queue": { "running": q["queue_running"].as_array().map(|x| x.len()), "pending": q["queue_pending"].as_array().map(|x| x.len()) } })
        }
        "comfy_search_templates" => {
            let idx = template_index()?; let q: Vec<String> = js::text(&a["query"]).to_lowercase().split_whitespace().map(String::from).collect(); let cat = js::text(&a["category"]).to_lowercase(); let limit = num(&a["limit"], 20.) as usize;
            let mut all: Vec<Value> = idx.as_array().into_iter().flatten().flat_map(|c| c["templates"].as_array().cloned().unwrap_or_default().into_iter().map(move |mut t| { let mut o = json!({ "category": c["category"] }); for (k, v) in t.as_object_mut().into_iter().flatten() { o[k.as_str()] = v.take(); } o })).collect();
            all.retain(|t| (cat.is_empty() || js::text(&t["category"]).to_lowercase().contains(&cat)) && { let hay = json!([t["name"], t["title"], t["task"], t["model"], t["description"]]).to_string().to_lowercase(); q.iter().all(|w| hay.contains(w)) });
            all.sort_by(|x, y| num(&y["usage"], 0.).partial_cmp(&num(&x["usage"], 0.)).unwrap_or(std::cmp::Ordering::Equal));
            Value::Array(all.into_iter().take(limit).map(|t| json!({ "name": t["name"], "title": t["title"], "category": t["category"], "task": t["task"], "model": t["model"], "api": js::text(&t["name"]).starts_with("api_"), "io": t["io"], "description": t["description"] })).collect())
        }
        "comfy_get_template" => {
            let name = js::text(&a["name"]); let g = template_json(&name)?; let models = collect_models(&g);
            let mut conv = json!({ "prompt": null, "reason": "ComfyUI is not running, so node definitions are unavailable." });
            match need().and_then(|_| info()) { Ok(d) => conv = to_api(&g, &d), Err(e) => conv["reason"] = e.to_string().into() }
            let missing = models.iter().filter(|m| m["installed"] != json!(true)).count();
            let mut o = json!({ "name": name, "models": models, "missing_models": missing, "api_prompt": conv["prompt"] });
            if conv.get("reason").is_some() { o["note"] = conv["reason"].clone(); } if conv.get("warnings").is_some() { o["warnings"] = conv["warnings"].clone(); } if js::truthy(&a["include_raw"]) { o["raw"] = g; } o
        }
        "comfy_download_model" => download(&js::text(&a["url"]), &js::text(&a["directory"]), &js::text(&a["name"]))?,
        "comfy_list_models" => {
            let folder = js::text(&a["folder"]);
            if running() { return if folder.is_empty() { get("/models") } else { get(&format!("/models/{}", js::encode_uri(&folder))) } }
            let ap = app(); if ap.is_empty() { bail!("ComfyUI folder unknown.") } let base = Path::new(&ap).join("models");
            let dirs: Vec<String> = if folder.is_empty() { fs::read_dir(&base)?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect() } else { vec![folder] };
            Value::Object(dirs.into_iter().map(|d| { let l: Vec<Value> = fs::read_dir(base.join(&d)).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| !f.starts_with("put_")).map(Value::from).collect()).unwrap_or_default(); (d, Value::Array(l)) }).collect())
        }
        "comfy_node_info" => {
            need()?; let defs = info()?; let classes: Vec<String> = a["classes"].as_array().into_iter().flatten().map(|c| js::lit(Some(c))).collect();
            if !classes.is_empty() { return Ok(Value::Object(classes.into_iter().map(|c| { let d = &defs[&c]; let v = if d.is_null() { json!("unknown") } else { json!({ "input": d["input"], "output": d["output"], "output_name": d["output_name"], "category": d["category"] }) }; (c, v) }).collect())) }
            let s = js::text(&a["search"]).to_lowercase();
            Value::Array(defs.as_object().into_iter().flatten().filter(|(k, d)| k.to_lowercase().contains(&s) || js::text(&d["display_name"]).to_lowercase().contains(&s)).take(60).map(|(k, _)| json!(k)).collect())
        }
        "comfy_upload_input" => { let ap = app(); if ap.is_empty() { bail!("ComfyUI folder unknown.") } let p = js::text(&a["path"]); let name = js::basename(&p); fs::copy(&p, Path::new(&ap).join("input").join(&name))?; json!({ "name": name }) }
        "comfy_run" => run_prompt(&a["prompt"], a["wait"] != json!(false), num(&a["timeout_sec"], 900.))?,
        "comfy_job" => { let id = js::text(&a["prompt_id"]); let h = get(&format!("/history/{id}"))?; if h[&id].is_null() { json!({ "done": false }) } else { json!({ "done": true, "status": h[&id]["status"], "outputs": h[&id]["outputs"] }) } }
        "comfy_start" => { need()?; json!({ "running": true, "url": url() }) }
        "comfy_stop" => { tools::comfy_stop(); json!({ "stopped": true }) }
        "comfy_interrupt" => { api("/interrupt", "POST", Some(&json!({})), 30)?; json!({ "ok": true }) }
        _ => bail!("Unknown tool"),
    })
}
/// JSON.stringify(v, null, 1).
fn one_space(v: &Value) -> String { let mut out = vec![]; let f = serde_json::ser::PrettyFormatter::with_indent(b" "); let mut s = serde_json::Serializer::with_formatter(&mut out, f); use serde::Serialize as _; let _ = v.serialize(&mut s); String::from_utf8(out).unwrap_or_default() }
fn call(tool: &str, a: &Value) -> Result<Vec<Value>> { let r = work(tool, a)?; Ok(vec![text(one_space(&r))]) }
