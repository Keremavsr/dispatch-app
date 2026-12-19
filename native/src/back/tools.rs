//! Local tools managed by Dispatch: ComfyUI, VoiceStudio, RustXNG, DDGS, Blender's add-on, Unreal's MCP plugin and voice typing.
//! Detects an install, starts and stops it, reports its state, and writes the PowerShell that installs or removes it.
use super::{js, net};
use anyhow::{Result, bail};
use regex::Regex;
use serde_json::{Value, json};
use std::{fs, path::{Path, PathBuf}, process::{Command, Stdio}, sync::Mutex, time::Duration};
use std::os::windows::process::CommandExt;

const NO_WINDOW: u32 = 0x0800_0000; const DETACHED: u32 = 0x0000_0008;
fn home() -> PathBuf { js::home() }
fn settings_file() -> PathBuf { js::dispatch_home().join("tools.json") }
pub fn read_settings() -> Value { js::read_json(&settings_file()).filter(Value::is_object).unwrap_or(json!({})) }
pub fn write_settings(s: &Value) { let f = settings_file(); if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(f, serde_json::to_string_pretty(s).unwrap_or_default()); }
fn set(section: &str, key: &str, v: Value) { let mut s = read_settings(); if !s[section].is_object() { s[section] = json!({}); } s[section][key] = v; write_settings(&s); }
fn local_app_data() -> PathBuf { std::env::var("LOCALAPPDATA").ok().filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".local").join("share")) }
fn q(s: &str) -> String { s.replace('\'', "''") }
fn p(x: &Path) -> String { x.to_string_lossy().into_owned() }
fn same(a: &str, b: &str) -> bool { js::full(a).to_lowercase() == js::full(b).to_lowercase() }

// ── ComfyUI ──
/// A ComfyUI root holds ComfyUI/main.py (portable build) or main.py directly (git checkout).
pub fn comfy_layout(root: &str) -> Option<Value> {
    if root.is_empty() { return None } let r = Path::new(root);
    if r.join("ComfyUI").join("main.py").exists() { let py = r.join("python_embeded").join("python.exe"); let portable = py.exists(); return Some(json!({ "root": root, "app": p(&r.join("ComfyUI")), "python": if portable { p(&py) } else { "python".into() }, "portable": portable })) }
    if r.join("main.py").exists() && r.join("comfy").exists() { return Some(json!({ "root": root, "app": root, "python": "python", "portable": false })) }
    None
}
pub fn default_install() -> PathBuf { local_app_data().join("Dispatch").join("ComfyUI") }
fn candidates() -> Vec<String> {
    let h = home(); let mut l = vec![js::text(&read_settings()["comfyui"]["path"]), p(&default_install())];
    for d in ["C:", "D:", "E:"] { for x in ["ComfyUI", "ComfyUI_windows_portable", "DevStation\\Apps\\ComfyUI", "AI\\ComfyUI"] { l.push(format!("{d}\\{x}")); } }
    for x in [h.join("ComfyUI"), h.join("ComfyUI_windows_portable"), h.join("Documents").join("ComfyUI"), h.join("Desktop").join("ComfyUI_windows_portable")] { l.push(p(&x)); }
    l.into_iter().filter(|x| !x.is_empty()).collect()
}
pub fn comfy_config() -> Value {
    let s = &read_settings()["comfyui"]; let layout = candidates().iter().find_map(|c| comfy_layout(c)).unwrap_or(Value::Null);
    json!({ "url": if js::truthy(&s["url"]) { s["url"].clone() } else { json!("http://127.0.0.1:8188") }, "layout": layout, "extraArgs": if s["args"].is_array() { s["args"].clone() } else { json!(["--lowvram"]) } })
}
fn count_models(app: &str) -> usize {
    let re = Regex::new(r"(?i)\.(safetensors|ckpt|pt|pth|bin|gguf|onnx)$").unwrap(); let mut n = 0;
    if let Ok(r) = fs::read_dir(Path::new(app).join("models")) { for d in r.flatten() { if let Ok(x) = fs::read_dir(d.path()) { n += x.flatten().filter(|f| re.is_match(&f.file_name().to_string_lossy())).count(); } } } n
}
static CHILD: Mutex<Option<std::process::Child>> = Mutex::new(None);
fn started() -> bool { let mut c = CHILD.lock().unwrap(); if let Some(ch) = c.as_mut() && ch.try_wait().ok().flatten().is_some() { *c = None; } c.is_some() }
pub fn comfy_status() -> Value {
    let cfg = comfy_config(); let url = js::text(&cfg["url"]);
    let stats = net::get(&format!("{url}/system_stats"), &[], Duration::from_secs(2)).ok().filter(|a| a.ok()).and_then(|a| a.json().ok());
    let app = js::text(&cfg["layout"]["app"]);
    let version = stats.as_ref().map(|s| js::text(&s["system"]["comfyui_version"])).filter(|v| !v.is_empty()).unwrap_or_else(|| js::read_text(&Path::new(&app).join("comfyui_version.py")).and_then(|t| Regex::new(r#"__version__\s*=\s*"([^"]+)""#).unwrap().captures(&t).map(|c| c[1].to_string())).unwrap_or_default());
    json!({ "id": "comfyui", "name": "ComfyUI", "installed": !cfg["layout"].is_null() || stats.is_some(), "running": stats.is_some(), "url": url, "path": js::text(&cfg["layout"]["root"]), "version": version,
        "models": if app.is_empty() { 0 } else { count_models(&app) }, "gpu": stats.as_ref().map(|s| js::text(&s["devices"][0]["name"])).unwrap_or_default(), "startedByDispatch": started() })
}
/// detached: started by an agent's MCP server, so it must outlive that process.
pub fn comfy_start(detached: bool) -> Result<bool> {
    let cfg = comfy_config(); if cfg["layout"].is_null() { bail!("ComfyUI is not installed.") } let l = &cfg["layout"];
    let (root, app, python) = (js::text(&l["root"]), js::text(&l["app"]), js::text(&l["python"])); let cache = Path::new(&root).join("cache");
    let port = Regex::new(r":(\d+)").unwrap().captures(&js::text(&cfg["url"])).map(|c| c[1].to_string()).unwrap_or_else(|| "8188".into());
    let mut args = vec!["-s".to_string(), p(&Path::new(&app).join("main.py"))]; if l["portable"] == json!(true) { args.push("--windows-standalone-build".into()); }
    args.extend(["--port".into(), port]); args.extend(cfg["extraArgs"].as_array().into_iter().flatten().map(|x| js::lit(Some(x))));
    let mut c = Command::new(&python); c.args(&args).current_dir(&root).env("HF_HOME", cache.join("huggingface")).env("TORCH_HOME", cache.join("torch")).env("PYTHONNOUSERSITE", "1").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if detached { c.creation_flags(NO_WINDOW | DETACHED).spawn()?; return Ok(true) }
    let ch = c.creation_flags(NO_WINDOW).spawn()?; *CHILD.lock().unwrap() = Some(ch); Ok(true)
}
pub fn comfy_stop() -> bool {
    if let Some(mut c) = CHILD.lock().unwrap().take() { let _ = c.kill(); return true }
    let cfg = comfy_config(); if cfg["layout"].is_null() { return false }
    let py = q(&js::text(&cfg["layout"]["python"]));
    let _ = Command::new("powershell.exe").args(["-NoProfile", "-Command", &format!("Get-CimInstance Win32_Process -Filter \"Name = 'python.exe'\" | Where-Object {{ $_.ExecutablePath -eq '{py}' -and $_.CommandLine -like '*main.py*' }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId }}")]).creation_flags(NO_WINDOW).spawn(); true
}
pub fn set_comfy_path(path: &str) -> Result<()> { if comfy_layout(path).is_none() { bail!("This folder does not contain ComfyUI (main.py not found).") } set("comfyui", "path", path.into()); Ok(()) }
/// One-click install: the official Windows portable build, downloaded and unpacked by Windows tar (bsdtar reads .7z).
pub fn install_script() -> String {
    let target = p(&default_install());
    [format!("$ErrorActionPreference='Stop'; $dst='{}'; New-Item -ItemType Directory -Force $dst | Out-Null", q(&target)),
     "$rel=Invoke-RestMethod https://api.github.com/repos/comfyanonymous/ComfyUI/releases/latest".into(),
     "$asset=$rel.assets | Where-Object name -match 'windows_portable_nvidia\\.7z$' | Select-Object -First 1".into(),
     "Write-Host \"Downloading $($asset.name) ($([math]::Round($asset.size/1GB,2)) GB)...\"; $file=Join-Path $env:TEMP $asset.name".into(),
     "Invoke-WebRequest $asset.browser_download_url -OutFile $file".into(),
     "Write-Host 'Unpacking...'; & (Join-Path $env:SystemRoot 'System32\\tar.exe') -xf $file -C $dst; if ($LASTEXITCODE -ne 0) { throw 'Unpacking failed.' }; Remove-Item $file".into(),
     "$inner=Get-ChildItem $dst -Directory | Where-Object { Test-Path (Join-Path $_.FullName 'ComfyUI\\main.py') } | Select-Object -First 1".into(),
     "if ($inner) { Get-ChildItem $inner.FullName -Force | Move-Item -Destination $dst -Force; Remove-Item $inner.FullName -Recurse -Force }".into(),
     "Write-Host 'ComfyUI installed to' $dst".into()].join("; ")
}
fn tools_home() -> PathBuf { local_app_data().join("Dispatch") }
pub fn bin_dirs() -> [PathBuf; 2] { [tools_home().join("bin"), tools_home().join("ddgs").join("Scripts")] }

// ── VoiceStudio ──
pub fn voice_url() -> String { let u = js::text(&read_settings()["voicestudio"]["url"]); (if u.is_empty() { "http://127.0.0.1:3900".into() } else { u }).trim_end_matches('/').to_string() }
fn on_path(names: &[&str]) -> Option<String> { std::env::var("PATH").unwrap_or_default().split(';').filter(|d| !d.is_empty()).flat_map(|d| names.iter().map(move |n| Path::new(d).join(n))).find(|f| f.exists()).map(|f| p(&f)) }
fn voice_app() -> Option<(Option<String>, Option<String>)> {
    let l = local_app_data(); let chosen = js::text(&read_settings()["voicestudio"]["exe"]);
    let exe = [chosen, p(&l.join("Programs").join("VoiceStudio").join("VoiceStudio.exe")), p(&l.join("Programs").join("voicestudio").join("VoiceStudio.exe")), p(&l.join("VoiceStudio").join("VoiceStudio.exe"))].into_iter().find(|f| !f.is_empty() && Path::new(f).exists());
    let cli = on_path(&["voicestudio.exe", "voicestudio.cmd", "voicestudio.bat"]);
    (exe.is_some() || cli.is_some()).then_some((exe, cli))
}
pub fn voice_status() -> Value {
    let running = net::get(&format!("{}/", voice_url()), &[], Duration::from_secs(2)).is_ok_and(|a| a.status < 500); let app = voice_app();
    json!({ "installed": app.is_some() || running, "running": running, "url": voice_url(), "path": app.map(|(e, c)| e.or(c).unwrap_or_default()).unwrap_or_default() })
}
pub fn voice_start() -> Result<bool> {
    let Some((exe, cli)) = voice_app() else { bail!("VoiceStudio is not installed.") };
    let cmd = exe.or(cli).unwrap(); let mut c = if Regex::new(r"(?i)\.(cmd|bat)$").unwrap().is_match(&cmd) { let mut c = Command::new("cmd.exe"); c.args(["/d", "/c", &cmd]); c } else { Command::new(&cmd) };
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(DETACHED).spawn()?; Ok(true)
}
pub fn set_voice_exe(file: &str) -> Result<()> { if !file.to_lowercase().ends_with(".exe") || !Path::new(file).exists() { bail!("Choose VoiceStudio.exe.") } set("voicestudio", "exe", file.into()); Ok(()) }
fn voice_uninstaller() -> Option<String> { let (exe, _) = voice_app()?; let d = Path::new(&exe?).parent()?.to_path_buf(); let re = Regex::new(r"(?i)^(uninstall.*|unins\d*)\.exe$").unwrap(); fs::read_dir(&d).ok()?.flatten().find(|f| re.is_match(&f.file_name().to_string_lossy())).map(|f| p(&f.path())) }

// ── Blender ──
pub const BLENDER_PORT: u16 = 9876; const MODULE: &str = "blender_mcp_addon"; const ADDON_URL: &str = "https://raw.githubusercontent.com/ahujasid/blender-mcp/main/addon.py";
fn steam_libraries() -> Vec<PathBuf> {
    let roots = ["C:\\Program Files (x86)\\Steam", "C:\\Program Files\\Steam"]; let mut libs: Vec<String> = roots.iter().map(|s| s.to_string()).collect();
    for r in roots { if let Some(t) = js::read_text(&Path::new(r).join("steamapps").join("libraryfolders.vdf")) { for c in Regex::new(r#""path"\s+"([^"]+)""#).unwrap().captures_iter(&t) { let l = c[1].replace("\\\\", "\\"); if !libs.contains(&l) { libs.push(l); } } } }
    libs.iter().map(|l| Path::new(l).join("steamapps").join("common").join("Blender").join("blender.exe")).collect()
}
fn foundation_installs() -> Vec<PathBuf> { let mut l: Vec<PathBuf> = ["C", "D"].iter().flat_map(|d| { let root = PathBuf::from(format!("{d}:\\Program Files\\Blender Foundation")); fs::read_dir(&root).map(|r| r.flatten().map(|n| root.join(n.file_name()).join("blender.exe")).collect::<Vec<_>>()).unwrap_or_default() }).collect(); l.sort(); l.reverse(); l }
pub fn blender_exe() -> String { let chosen = js::text(&read_settings()["blender"]["exe"]); std::iter::once(PathBuf::from(&chosen)).filter(|_| !chosen.is_empty()).chain(steam_libraries()).chain(foundation_installs()).find(|f| f.exists()).map(|f| p(&f)).unwrap_or_default() }
fn blender_version(file: &str) -> String {
    let Some(dir) = Path::new(file).parent() else { return String::new() }; let re = Regex::new(r"^\d+\.\d+$").unwrap();
    let mut l: Vec<String> = fs::read_dir(dir).map(|r| r.flatten().map(|n| n.file_name().to_string_lossy().into_owned()).filter(|n| re.is_match(n)).collect()).unwrap_or_default();
    l.sort_by(|a, b| { let k = |s: &str| s.split('.').map(|x| x.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>(); k(b).cmp(&k(a)) }); l.into_iter().next().unwrap_or_default()
}
fn addon_file(v: &str) -> PathBuf { PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("Blender Foundation").join("Blender").join(v).join("scripts").join("addons").join(format!("{MODULE}.py")) }
fn listening(port: u16) -> bool { std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(800)).is_ok() }
pub fn blender_status() -> Value { let f = blender_exe(); let v = if f.is_empty() { String::new() } else { blender_version(&f) }; json!({ "installed": !f.is_empty(), "path": f, "version": v, "addon": !v.is_empty() && addon_file(&v).exists(), "running": listening(BLENDER_PORT), "port": BLENDER_PORT }) }
pub fn set_blender_exe(file: &str) -> Result<()> { if !file.to_lowercase().ends_with("blender.exe") || !Path::new(file).exists() { bail!("Choose blender.exe.") } set("blender", "exe", file.into()); Ok(()) }
pub fn blender_start() -> Result<bool> { let f = blender_exe(); if f.is_empty() { bail!("Blender was not found.") } Command::new(&f).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(DETACHED).spawn()?; Ok(true) }
pub fn blender_install_script() -> Result<String> {
    let f = blender_exe(); let v = if f.is_empty() { String::new() } else { blender_version(&f) }; if f.is_empty() || v.is_empty() { bail!("Blender was not found. Choose blender.exe first.") }
    let target = p(&addon_file(&v)); let py = std::env::temp_dir().join("dispatch-blender-enable.py");
    fs::write(&py, format!("import addon_utils, bpy\naddon_utils.enable('{MODULE}', default_set=True, persistent=True)\nbpy.ops.wm.save_userpref()\nprint('MCP for Blender enabled')\n"))?;
    Ok(["$ErrorActionPreference='Stop'".to_string(), format!("New-Item -ItemType Directory -Force '{}' | Out-Null", p(Path::new(&target).parent().unwrap())), "Write-Host 'Downloading MCP for Blender add-on (github.com/ahujasid/blender-mcp)...'".into(),
        format!("Invoke-WebRequest '{ADDON_URL}' -OutFile '{target}' -UseBasicParsing"), format!("Write-Host 'Enabling it in Blender {v}...'"), format!("& '{f}' --background --python '{}'", p(&py)),
        format!("Write-Host 'Done. The add-on starts its server on port {BLENDER_PORT} whenever Blender opens.'")].join("; "))
}
pub fn blender_uninstall_script() -> Result<String> {
    let f = blender_exe(); let v = if f.is_empty() { String::new() } else { blender_version(&f) }; if v.is_empty() { bail!("Blender was not found.") }
    let target = addon_file(&v); let cache = target.parent().unwrap().join("__pycache__"); let py = std::env::temp_dir().join("dispatch-blender-disable.py");
    fs::write(&py, format!("import addon_utils, bpy\naddon_utils.disable('{MODULE}', default_set=True)\nbpy.ops.wm.save_userpref()\nprint('MCP for Blender disabled')\n"))?;
    Ok(["$ErrorActionPreference='Stop'".to_string(), "if (Get-Process blender -ErrorAction SilentlyContinue) { Write-Host 'Close Blender first, then try again.'; exit 1 }".into(), format!("Write-Host 'Disabling MCP for Blender in Blender {v}...'"),
        format!("& '{f}' --background --python '{}'", p(&py)), format!("Remove-Item '{}' -Force -ErrorAction SilentlyContinue", p(&target)), format!("Get-ChildItem '{}' -Filter '{MODULE}*' -ErrorAction SilentlyContinue | Remove-Item -Force", p(&cache)),
        "Write-Host 'MCP for Blender removed. Blender itself is untouched.'".into()].join("; "))
}

// ── Unreal Engine 5.8+: Epic's "Unreal MCP" plugin runs an HTTP MCP server inside the editor ──
pub const UNREAL_URL: &str = "http://127.0.0.1:8000/mcp";
pub const PLUGINS: [&str; 5] = ["ModelContextProtocol", "ToolsetRegistry", "EditorToolset", "LiveCodingToolset", "AutomationTestToolset"];
pub fn editor_exe(root: &str) -> PathBuf { Path::new(root).join("Engine").join("Binaries").join("Win64").join("UnrealEditor.exe") }
fn has_mcp_plugin(root: &str) -> bool { Path::new(root).join("Engine").join("Plugins").join("Experimental").join("ModelContextProtocol").join("ModelContextProtocol.uplugin").exists() }
fn launcher_installs() -> Vec<(String, String)> {
    let f = PathBuf::from(std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into())).join("Epic").join("UnrealEngineLauncher").join("LauncherInstalled.dat");
    js::read_json(&f).and_then(|v| v["InstallationList"].as_array().cloned()).unwrap_or_default().iter().filter(|i| Regex::new(r"^UE_\d").unwrap().is_match(&js::text(&i["AppName"])) && editor_exe(&js::text(&i["InstallLocation"])).exists()).map(|i| (js::text(&i["AppName"])[3..].to_string(), js::text(&i["InstallLocation"]))).collect()
}
fn scanned_installs() -> Vec<(String, String)> {
    let re = Regex::new(r"^UE_\d").unwrap();
    ["C", "D", "E", "F"].iter().flat_map(|d| [format!("{d}:\\Program Files\\Epic Games"), format!("{d}:\\Epic Games")]).flat_map(|r| fs::read_dir(&r).map(|x| x.flatten().map(|n| n.file_name().to_string_lossy().into_owned()).filter(|n| re.is_match(n)).map(|n| (n[3..].to_string(), p(&Path::new(&r).join(&n)))).collect::<Vec<_>>()).unwrap_or_default()).filter(|(_, root)| editor_exe(root).exists()).collect()
}
fn installs() -> Vec<(String, String)> { let mut seen = std::collections::HashSet::new(); launcher_installs().into_iter().chain(scanned_installs()).filter(|(_, r)| seen.insert(js::full(r).to_lowercase())).collect() }
pub fn unreal_config() -> Value {
    let s = &read_settings()["unreal"]; let mut engines = installs(); let k = |v: &str| v.split(|c: char| !c.is_ascii_digit()).map(|x| x.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>(); engines.sort_by(|a, b| k(&b.0).cmp(&k(&a.0)));
    let engine = engines.iter().find(|e| has_mcp_plugin(&e.1)).map(|e| json!({ "version": e.0, "root": e.1 })).unwrap_or(Value::Null); let project = js::text(&s["project"]);
    json!({ "engines": engines.iter().map(|e| json!({ "version": e.0, "root": e.1 })).collect::<Vec<_>>(), "engine": engine, "project": if !project.is_empty() && Path::new(&project).exists() { project } else { String::new() }, "url": if js::truthy(&s["url"]) { js::text(&s["url"]) } else { UNREAL_URL.into() } })
}
pub fn unreal_url() -> String { js::text(&unreal_config()["url"]) }
fn enabled_plugins(file: &str) -> Vec<&'static str> { let Some(p) = js::read_json(Path::new(file)) else { return vec![] }; PLUGINS.iter().copied().filter(|n| p["Plugins"].as_array().into_iter().flatten().any(|x| x["Name"] == *n && js::truthy(&x["Enabled"]))).collect() }
fn reachable(u: &str) -> bool { super::net::agent(Duration::from_millis(1500)).post(u).header("content-type", "application/json").header("accept", "application/json, text/event-stream").send(json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string().as_bytes()).is_ok() }
const SERVER_SECTION: &str = "[/Script/ModelContextProtocolEngine.ModelContextProtocolSettings]";
fn ini_of(project: &str) -> PathBuf { Path::new(project).parent().unwrap_or(Path::new(".")).join("Config").join("DefaultEditorPerProjectUserSettings.ini") }
fn server_auto_starts(project: &str) -> bool { let Some(t) = js::read_text(&ini_of(project)) else { return false }; let Some(i) = t.find(SERVER_SECTION) else { return false }; let end = t[i + 1..].find("\n[").map(|n| n + i + 1).unwrap_or(t.len()); Regex::new(r"(?i)bAutoStartServer=True").unwrap().is_match(&t[i..end]) }
pub fn unreal_status() -> Value {
    let c = unreal_config(); let project = js::text(&c["project"]); let enabled = if project.is_empty() { vec![] } else { enabled_plugins(&project) };
    json!({ "installed": !c["engine"].is_null(), "version": js::text(&c["engine"]["version"]), "engines": c["engines"].as_array().into_iter().flatten().map(|e| e["version"].clone()).collect::<Vec<_>>(), "url": c["url"],
        "project": project, "projectName": Path::new(&project).file_stem().map(|n| n.to_string_lossy().into_owned()).filter(|_| !project.is_empty()).unwrap_or_default(),
        "pluginsEnabled": !project.is_empty() && enabled.len() == PLUGINS.len() && server_auto_starts(&project), "running": reachable(&js::text(&c["url"])) })
}
pub fn set_unreal_project(file: &str) -> Result<()> { if !file.to_lowercase().ends_with(".uproject") || !Path::new(file).exists() { bail!("Choose a .uproject file.") } serde_json::from_str::<Value>(&fs::read_to_string(file)?)?; set("unreal", "project", file.into()); Ok(()) }
fn tabbed(v: &Value) -> String { let mut out = Vec::new(); let f = serde_json::ser::PrettyFormatter::with_indent(b"\t"); let mut s = serde_json::Serializer::with_formatter(&mut out, f); serde::Serialize::serialize(v, &mut s).ok(); String::from_utf8(out).unwrap_or_default() + "\n" }
pub fn unreal_enable() -> Result<bool> {
    let project = js::text(&unreal_config()["project"]); if project.is_empty() { bail!("Choose a project first.") }
    let raw = fs::read_to_string(&project)?; let mut pj: Value = serde_json::from_str(&raw)?; if !pj["Plugins"].is_array() { pj["Plugins"] = json!([]); }
    for name in PLUGINS { let l = pj["Plugins"].as_array_mut().unwrap(); if let Some(h) = l.iter_mut().find(|x| x["Name"] == name) { h["Enabled"] = true.into(); } else { l.push(json!({ "Name": name, "Enabled": true })); } }
    fs::write(format!("{project}.bak"), &raw)?; fs::write(&project, tabbed(&pj))?;
    let port = Regex::new(r":(\d+)").unwrap().captures(&unreal_url()).and_then(|c| c[1].parse::<u16>().ok()).unwrap_or(8000);
    let file = ini_of(&project); let mut text = js::read_text(&file).unwrap_or_default(); let body = format!("{SERVER_SECTION}\nbAutoStartServer=True\nServerPortNumber={port}\n");
    if let Some(start) = text.find(SERVER_SECTION) { let next = text[start + 1..].find("\n[").map(|n| n + start + 1); text = format!("{}{body}{}", &text[..start], next.map(|n| &text[n + 1..]).unwrap_or("")); }
    else { text = format!("{}{}{body}", if !text.is_empty() && !text.ends_with('\n') { format!("{text}\n") } else { text.clone() }, if text.is_empty() { "" } else { "\n" }); }
    if let Some(d) = file.parent() { fs::create_dir_all(d)?; } fs::write(&file, text)?; Ok(true)
}
pub fn unreal_disable() -> Result<bool> {
    let project = js::text(&unreal_config()["project"]); if project.is_empty() { bail!("Choose a project first.") }
    let raw = fs::read_to_string(&project)?; let mut pj: Value = serde_json::from_str(&raw)?; if let Some(l) = pj["Plugins"].as_array_mut() { l.retain(|x| !PLUGINS.contains(&js::text(&x["Name"]).as_str())); }
    fs::write(format!("{project}.bak"), &raw)?; fs::write(&project, tabbed(&pj))?;
    let file = ini_of(&project);
    if let Some(text) = js::read_text(&file) && let Some(start) = text.find(SERVER_SECTION) { let next = text[start + 1..].find("\n[").map(|n| n + start + 1); let t = format!("{}{}", &text[..start], next.map(|n| &text[n + 1..]).unwrap_or("")); let _ = fs::write(&file, Regex::new(r"\n{3,}").unwrap().replace_all(&t, "\n\n").into_owned()); }
    Ok(true)
}
pub fn unreal_open() -> Result<bool> {
    let c = unreal_config(); if c["engine"].is_null() { bail!("Unreal Engine 5.8 or newer was not found.") } let project = js::text(&c["project"]); if project.is_empty() { bail!("Choose a project first.") }
    Command::new(editor_exe(&js::text(&c["engine"]["root"]))).arg(&project).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(DETACHED).spawn()?; Ok(true)
}

// ── Install and remove ──
fn remove_path(x: &str, label: &str) -> String { format!("$ErrorActionPreference='Stop'; $d='{}'; if (Test-Path $d) {{ Write-Host 'Removing' $d; Remove-Item $d -Recurse -Force; Write-Host '{label} removed.' }} else {{ Write-Host '{label} was already removed.' }}", q(x)) }
pub fn tool_install(id: &str) -> Result<Option<String>> {
    let th = q(&p(&tools_home().join("bin")));
    Ok(Some(match id {
        "comfyui" => install_script(),
        "rustxng" => [format!("$ErrorActionPreference='Stop'; $bin='{th}'; New-Item -ItemType Directory -Force $bin | Out-Null"), "$rel=Invoke-RestMethod https://api.github.com/repos/sahenjp/RustXNG/releases/latest".into(),
            "$a=$rel.assets | Where-Object name -match 'x86_64-pc-windows-msvc\\.exe$' | Select-Object -First 1; $s=$rel.assets | Where-Object name -eq ($a.name + '.sha256')".into(),
            "Write-Host \"Downloading RustXNG $($rel.tag_name)...\"; $f=Join-Path $bin 'rustxng.download'; Invoke-WebRequest $a.browser_download_url -OutFile $f".into(),
            "$want=((Invoke-RestMethod $s.browser_download_url) -split '\\s+')[0].ToLower(); $got=(Get-FileHash $f -Algorithm SHA256).Hash.ToLower()".into(),
            "if ($want -ne $got) { Remove-Item $f; throw 'Checksum mismatch, download removed.' }".into(), "Move-Item $f (Join-Path $bin 'rustxng.exe') -Force; Write-Host 'RustXNG installed, checksum verified.'".into()].join("; "),
        "ddgs" => [format!("$ErrorActionPreference='Stop'; $venv='{}'", q(&p(&tools_home().join("ddgs")))), "$py=(Get-Command py -ErrorAction SilentlyContinue).Source; $pyArgs=@('-3'); if (-not $py) { $py=(Get-Command python -ErrorAction Stop).Source; $pyArgs=@() }".into(),
            "Write-Host 'Creating environment...'; & $py @pyArgs -m venv $venv".into(), "& (Join-Path $venv 'Scripts\\python.exe') -m pip install -U 'ddgs[mcp]'".into(), "Write-Host 'DDGS installed.'".into()].join("; "),
        "voicestudio" => "$ErrorActionPreference='Stop'; Write-Host 'Running the official VoiceStudio installer (voicestudio.sh). Finish the setup wizard when it opens.'; irm https://voicestudio.sh/install.ps1 | iex".into(),
        "blender" => blender_install_script()?,
        "whisper" => super::whisper::install_script(&vulkan_dir()),
        "whisper-fp" => super::whisper::fp_script(&vulkan_dir()),
        "qwen-asr" => super::whisper::qwen_script(),
        _ => return Ok(None),
    }))
}
fn comfy_managed() -> bool { let l = &comfy_config()["layout"]; !l.is_null() && same(&js::text(&l["root"]), &p(&default_install())) }
pub fn tool_uninstall(id: &str, whisper_stop: &dyn Fn()) -> Result<Option<String>> {
    Ok(Some(match id {
        "rustxng" => remove_path(&p(&bin_dirs()[0].join("rustxng.exe")), "RustXNG"),
        "ddgs" => remove_path(&p(&tools_home().join("ddgs")), "DDGS"),
        "whisper" | "whisper-fp" => { whisper_stop(); format!("Start-Sleep -Seconds 1; {}", remove_path(&super::whisper::leftovers(id), if id == "whisper" { "Whisper" } else { "WhisperTurbo-FP" })) }
        "qwen-asr" => { whisper_stop(); format!("Start-Sleep -Seconds 1; {}", remove_path(&super::whisper::qwen_home(), "Qwen3-ASR")) }
        "blender" => blender_uninstall_script()?,
        "comfyui" => { if !comfy_managed() { bail!("This ComfyUI was not installed by Dispatch, so Dispatch leaves its files alone.") } let root = js::text(&comfy_config()["layout"]["root"]); comfy_stop(); format!("Start-Sleep -Seconds 3; {}", remove_path(&root, "ComfyUI")) }
        "voicestudio" => { let Some(u) = voice_uninstaller() else { bail!("VoiceStudio uninstaller not found. Remove it from Windows Settings, Apps.") }; format!("$ErrorActionPreference='Stop'; Write-Host 'Running the VoiceStudio uninstaller. Finish it in its window.'; Start-Process -FilePath '{}' -Wait; Write-Host 'Done.'", q(&u)) }
        _ => return Ok(None),
    }))
}
pub fn can_uninstall(id: &str) -> bool { match id { "comfyui" => comfy_managed(), "voicestudio" => voice_uninstaller().is_some(), _ => ["rustxng", "ddgs", "whisper", "whisper-fp", "qwen-asr", "blender"].contains(&id) } }
/// The file that matters for each tool: what the user would start or replace by hand.
pub fn tool_file(id: &str, whisper: &Value) -> Option<String> {
    match id {
        "comfyui" => { let c = comfy_config(); let l = &c["layout"]; if l.is_null() { return None } let root = js::text(&l["root"]); ["run_nvidia_gpu.bat", "run_cpu.bat"].iter().map(|f| Path::new(&root).join(f)).find(|f| f.exists()).map(|f| p(&f)).or_else(|| Some(p(&Path::new(&js::text(&l["app"])).join("main.py")))) }
        "voicestudio" => voice_app().and_then(|(e, c)| e.or(c)),
        "blender" => Some(blender_exe()).filter(|x| !x.is_empty()),
        "unreal" => Some(js::text(&unreal_config()["project"])).filter(|x| !x.is_empty()),
        "whisper" | "whisper-fp" | "qwen-asr" => [js::text(&whisper["engines"][id]["model"]), js::text(&whisper["engines"][id]["exe"])].into_iter().find(|x| !x.is_empty()),
        "rustxng" => Some(bin_dirs()[0].join("rustxng.exe")).filter(|f| f.exists()).map(|f| p(&f)),
        "ddgs" => Some(bin_dirs()[1].join("ddgs.exe")).filter(|f| f.exists()).map(|f| p(&f)),
        _ => None,
    }
}
/// The Vulkan voice engine shipped inside Dispatch (for AMD and Intel graphics cards), or "".
pub fn vulkan_dir() -> String {
    let exe = std::env::current_exe().unwrap_or_default(); let d = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    [d.join("resources").join("whisper-vulkan"), d.join("whisper-vulkan"), d.join("..").join("..").join("..").join("desktop").join("resources").join("whisper-vulkan")].into_iter().find(|x| x.exists()).map(|x| p(&x)).unwrap_or_default()
}
