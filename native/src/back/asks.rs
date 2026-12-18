//! Questions of the parity tests to the small modules: the same kind of table as in mod.rs. None: not one of these.
use super::{js, local_ai, lsp_servers as lsp, lsp as lspc, mcp_presets, screen, skills, small, usage, whisper, workflows};
use anyhow::{Result, anyhow};
use serde_json::{Value, json};

pub fn run(name: &str, a: &[Value]) -> Option<Result<Value>> { go(name, a).transpose() }
fn go(name: &str, a: &[Value]) -> Result<Option<Value>> {
    let at = |i: usize| a.get(i).cloned().unwrap_or(Value::Null); let s = |i: usize| a.get(i).and_then(Value::as_str).unwrap_or("").to_string(); let list = |i: usize| at(i).as_array().cloned().unwrap_or_default(); let lines = |i: usize| list(i).iter().map(js::text).collect::<Vec<String>>();
    Ok(Some(match name {
        // roster: the names in the second question cannot start.
        "roster.restart" => { let (mut started, mut parked) = (vec![], vec![]); let bad: Vec<Value> = list(1);
            let failed = small::restart_roster(&list(0), |m| if bad.contains(&m["name"]) { Err(anyhow!("\"gemini\" was not found. Install it or set its path in Settings.")) } else { started.push(m["name"].clone()); Ok(()) }, |m| parked.push(m["name"].clone())); json!({ "started": started, "parked": parked, "failed": failed }) }
        "storage.migrate" => json!(small::migrate(&s(0))?), "bus.parse" => small::parse_message(&s(0)).unwrap_or(Value::Null),
        "workflows.parseSteps" => workflows::parse_steps(&s(0)), "workflows.serializeSteps" => json!(workflows::serialize_steps(&at(0), &at(1))), "workflows.serialize" => json!(workflows::serialize(&at(0))),
        "workflows.list" => json!(workflows::list(&s(0))), "workflows.save" => json!(workflows::save(&s(0), &at(1))?), "workflows.remove" => json!(workflows::remove(&s(0))?),
        "workflows.mountedNames" => json!(workflows::mounted_names(&at(0))), "workflows.text" => json!(workflows::describe(&at(0))), "workflows.promptFor" => json!(workflows::prompt_for(&at(0), &list(1))), "workflows.catalogueFor" => json!(workflows::catalogue_for(&list(0))),
        "skills.parseSource" => skills::parse_source(&s(0))?, "skills.frontmatter" => skills::frontmatter(&s(0)).into(),
        "skills.claudeSkills" => { let o = at(0); let t = |k: &str| o[k].as_str().filter(|x| !x.is_empty()); json!(skills::claude_skills(&js::text(&o["claudeHome"]), t("workspace"), t("codexHome"), t("agentsHome"))) }
        // One set of skills from start to end: [what, ...] steps, a preview is named by its place among the steps.
        "skills.play" => { let h = at(2); let x = skills::Skills::new(&s(0), &s(1), skills::Hub { api: js::text(&h["api"]), codeload: js::text(&h["codeload"]) }); let (mut out, mut ids): (Vec<Value>, Vec<String>) = (vec![], vec![]); let names = |v: &Value| v.as_array().into_iter().flatten().map(js::text).collect::<Vec<_>>();
            for st in list(3) { let (p, q, r) = (st[1].clone(), st[2].clone(), st[3].clone()); let pid = p.as_u64().and_then(|i| ids.get(i as usize).cloned()).unwrap_or_else(|| "none".into());
                let v: Result<Value> = (|| Ok(match st[0].as_str().unwrap_or("") {
                    "preview" => { let mut v = x.preview(&js::text(&p))?; ids.push(js::text(&v["id"])); v["id"] = format!("preview-{}", ids.len() - 1).into(); v } "install" => json!(x.install(&pid, &names(&q), &js::text(&r))?), "discard" => { x.discard(&pid); Value::Null }
                    "update" => json!(x.update(&js::text(&p), &js::text(&q))?), "setEnabled" => json!(x.set_enabled(&js::text(&p), &js::text(&q), r == json!(true))?), "remove" => json!(x.remove(&js::text(&p), &js::text(&q))?),
                    "list" => json!(x.list()), "roots" => x.roots(), "settings" => x.settings().into(), "saveSettings" => x.save_settings(&p)?, "pluginDirs" => json!(x.plugin_dirs()?), "ensurePlugin" => json!(x.ensure_plugin(&js::text(&p))?), _ => return Err(anyhow!("No such step")),
                }))(); out.push(match v { Ok(v) => json!({ "value": v }), Err(e) => json!({ "error": e.to_string() }) }); } json!(out) }
        // Custom AI providers: steps on ~/.dispatch/local-ai.json; the first question says whether a vault is there (it seals as "S:" and the key).
        "localai.play" => { let vault = if at(0) == json!(true) { local_ai::Vault { seal: Box::new(|t| Ok(format!("S:{t}"))), open: Box::new(|s| Ok(s.get(2..).unwrap_or("").to_string())) } } else { local_ai::Vault::default() }; let x = local_ai::LocalAi::new(vault); let mut out = vec![];
            for st in list(1) { let (p, q) = (st[1].clone(), st[2].clone()); let m = js::text(&p);
                let v: Result<Value> = (|| Ok(match st[0].as_str().unwrap_or("") {
                    "save" => x.save(&p)?, "list" => json!(x.list()), "read" => x.read(&m).unwrap_or(Value::Null), "apiKey" => json!(x.api_key(&m)), "label" => json!(x.label(&m)), "remove" => json!(x.remove(&m)?),
                    "probe" => json!(x.probe_responses(&p)), "detect" => json!(x.detect_api(&p)), "redetect" => json!(x.redetect()?), "check" => x.check(&p)?, "ready" => x.ready(&m),
                    "codexArgs" => json!(x.codex_args(&p)), "contextOf" => x.context_of(&m).map_or(Value::Null, Value::from), "envConfig" => json!(x.env_config(&p, q.as_str())), "viaCodex" => json!(local_ai::LocalAi::via_codex(&p)), "isLocal" => json!(local_ai::is_local(&m)),
                    "wait" => { std::thread::sleep(std::time::Duration::from_millis(p.as_u64().unwrap_or(0))); Value::Null } _ => return Err(anyhow!("No such step")),
                }))(); out.push(match v { Ok(v) => json!({ "value": v }), Err(e) => json!({ "error": e.to_string() }) }); } json!(out) }
        "lsp.rootFor" => json!(lsp::root_for(&s(0), &s(1), &s(2))), "lsp.cOptions" => lsp::c_options(&s(0), &s(1)), "lsp.setChoice" => { lsp::set_choice(&s(0), &s(1), &s(2))?; Value::Null } "lsp.resolveChoice" => json!(lsp::resolve_choice(&s(0), &s(1))),
        "lsp.pioEnvs" => json!(lsp::pio_envs(&s(0))), "lsp.databases" => json!(lsp::databases(&s(0))), "lsp.keepFlag" => json!(lsp::keep_flag(&s(0))), "lsp.expand" => json!(lsp::expand(&list(0).iter().map(js::text).collect::<Vec<_>>(), &s(1))), "lsp.targetOf" => json!(lsp::target_of(&s(0))), "lsp.sha1" => json!(lsp::sha1(s(0).as_bytes())),
        "lsp.pioCommands" => { let said = std::sync::Mutex::new(vec![]); let r = lsp::pio_commands(&s(0), &s(1), &|t| said.lock().unwrap().push(t.to_string())); json!({ "said": *said.lock().unwrap(), "dir": r? }) }
        // Starts looking for a server: what it said to the user on the way, and how to start it. Question 2: the project (C, C++), 3: where clangd is downloaded from.
        "lsp.launch" => { let said = std::sync::Mutex::new(vec![]); let c = at(1); let ws = js::text(&c["workspace"]); let root = js::text(&c["root"]); let r = lsp::launch(&s(0), &|t| said.lock().unwrap().push(t.to_string()), c.is_object().then_some((ws.as_str(), root.as_str())), &s(2));
            let said = said.lock().unwrap().clone(); match r { Ok(l) => { let mut a = vec![json!(l.file), json!(l.args)]; if let Some(o) = l.options { a.push(o); } if let Some(c) = l.choice { a.push(json!(c)); } json!({ "said": said, "launch": a }) } Err(e) => json!({ "said": said, "error": e.to_string(), "off": e.is::<lsp::Off>() }) } }
        "usage.parseClaude" => usage::parse_claude(&at(0), &at(1)), "usage.parseCodexLimits" => usage::parse_codex_limits(&at(0), &at(1)), "usage.parseCodexRollout" => usage::parse_codex_rollout(&s(0)).unwrap_or(Value::Null), "usage.parseAntigravity" => usage::parse_antigravity(&at(0)), "usage.minutesLabel" => json!(usage::minutes_label(small::number(&at(0)))), "usage.demo" => usage::demo(),
        // Steps on one reader of the limits: where Claude's address is, a file for the last readings, which CLIs there are ({ codex: { file, args } ... }).
        "usage.play" => { let x = usage::Usage::new(&s(0)); x.set_cache_file(at(1).as_str().map(std::path::Path::new)); let progs = at(2); let resolve = |n: &str| progs[n]["file"].as_str().map(|f| usage::Spec { file: f.into(), args: progs[n]["args"].as_array().into_iter().flatten().map(js::text).collect() }).ok_or_else(|| anyhow!("not found")); let mut out = vec![];
            let opts = |o: &Value| usage::Opts { resolve: Some(&resolve), force: o["force"] == json!(true), env: o["env"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), js::text(v))).collect(), account_dir: o["accountDir"].as_str().map(String::from), account_id: o["accountId"].as_str().map(String::from) };
            for st in list(3) { let o = st[2].clone(); out.push(match st[0].as_str().unwrap_or("") {
                "getUsage" => x.get_usage(&js::text(&st[1]), &opts(&o)), "setCacheFile" => { x.set_cache_file(st[1].as_str().map(std::path::Path::new)); Value::Null } "wait" => { std::thread::sleep(std::time::Duration::from_millis(st[1].as_u64().unwrap_or(0))); Value::Null }
                _ => { let p: Option<Vec<String>> = o["providers"].as_array().map(|a| a.iter().map(js::text).collect()); x.get_all(p.as_deref(), &opts(&o), &|id| (o["accounts"][id]["accountDir"].as_str().map(String::from), o["accounts"][id]["accountId"].as_str().map(String::from))) } }); } json!(out) }
        // The terminal screen: lines in, what the screen says out.
        "screen.parseMenu" => menu_json(screen::parse_menu(&lines(0))), "screen.menuKind" => screen::menu_kind(screen::parse_menu(&lines(0)).as_ref()).map_or(Value::Null, Value::from),
        "screen.isLimitMenu" => json!(screen::is_limit_menu(screen::parse_menu(&lines(0)).as_ref())), "screen.isAccountMenu" => json!(screen::is_account_menu(screen::parse_menu(&lines(0)).as_ref())),
        "screen.agyState" => json!(screen::agy_state(&lines(0))), "screen.shownMode" => json!(screen::shown_mode(&s(0), &lines(1))),
        "screen.menuKeys" => screen::parse_menu(&lines(0)).map_or(Value::Null, |m| json!(screen::menu_keys(&m, at(1).as_u64().unwrap_or(0) as usize))),
        // A headless terminal: [cols, rows, convertEol, writes, resize?] -> its lines and size after each write.
        "screen.play" => { let mut t = screen::Screen::new(at(0).as_u64().unwrap_or(100) as usize, at(1).as_u64().unwrap_or(30) as usize, at(2) == json!(true)); let mut out = vec![]; for w in list(3) { if let Some(r) = w.as_array() { t.resize(r[0].as_u64().unwrap_or(0) as usize, r[1].as_u64().unwrap_or(0) as usize); } else { t.write(js::text(&w).as_bytes()); } out.push(json!({ "lines": t.lines(), "size": [t.size().0, t.size().1] })); } json!(out) }
        // Which tool lists an agent gets: [provider, template, programs {name: {file,args}}, localConfig, opts]. A program that is not there is an error.
        "mcp.configure" | "mcp.selected" => { if name == "mcp.selected" { return Ok(Some(json!(mcp_presets::selected(&at(0))?))) } let progs = at(2); let resolve = |n: &str| progs[n]["file"].as_str().map(|f| usage::Spec { file: f.into(), args: progs[n]["args"].as_array().into_iter().flatten().map(js::text).collect() }).ok_or_else(|| anyhow!("missing"));
            let o = at(4); let remote = |id: &str| js::text(&o["remote"][id]); let env = |id: &str| if o["env"][id].is_null() { json!({}) } else { o["env"][id].clone() }; let opts = mcp_presets::Opts { memory: o["memory"] == json!(true), servers: o["servers"] == json!(true), connectors: o["connectors"].as_array().cloned().unwrap_or_default(), catalog: o["catalog"].as_array().cloned().unwrap_or_default(), apps_dir: o["appsDir"].as_str().map(String::from), agent: o["agent"].as_str().map(String::from),
                exe: js::text(&o["exe"]), bellyflop: o["bellyflop"].as_str().map(String::from), remote_url: o["remote"].is_object().then_some(&remote), builtin_env: o["env"].is_object().then_some(&env) }; mcp_presets::configure(&s(0), &at(1), &resolve, at(3).as_str(), &opts)? }
        "whisper.clean" => json!(whisper::clean(&s(0))), "whisper.installScript" => json!(whisper::install_script(&s(0))),
        // The engine of one app: [idleMs, steps]; a step is [status | ensure lang | transcribe wavBase64 lang | stop | wait ms]. Each answers { value } or { error }.
        "whisper.play" => { use base64::Engine as _; let w = whisper::Whisper::new(std::time::Duration::from_millis(at(0).as_u64().unwrap_or(600_000))); let mut out = vec![];
            for st in list(1) { let r = match st[0].as_str().unwrap_or("") { "status" => Ok(w.status()), "ensure" => w.ensure(&js::text(&st[1])).map(|_| Value::Null), "stop" => { w.stop(); Ok(Value::Null) } "wait" => { std::thread::sleep(std::time::Duration::from_millis(st[1].as_u64().unwrap_or(0))); Ok(Value::Null) }
                _ => base64::engine::general_purpose::STANDARD.decode(js::text(&st[1])).map_err(anyhow::Error::from).and_then(|b| w.transcribe(&b, &js::text(&st[2]))).map(Value::from) }; out.push(match r { Ok(v) => json!({ "value": v }), Err(e) => json!({ "error": e.to_string() }) }); } w.stop(); json!(out) }
        "lspc.calmC" => lspc::calm_c(&at(0)), "lspc.languageId" => json!(lspc::language_id(&s(0), &s(1))),
        // The editor's language servers: [releases, steps]; a step is [open|change|close|request|resolve|cOptions|cChoose|wait|stopAll|both, ...]. -> { results, notes, status }.
        "lspc.play" => { let notes: std::sync::Arc<std::sync::Mutex<Vec<Value>>> = Default::default(); let said: std::sync::Arc<std::sync::Mutex<Vec<Value>>> = Default::default(); let (n, t) = (notes.clone(), said.clone());
            let l = lspc::Lsp::new(std::sync::Arc::new(move |v| n.lock().unwrap().push(v)), std::sync::Arc::new(move |v| t.lock().unwrap().push(v)), &s(0));
            fn step(l: &lspc::Lsp, st: &Value) -> Value { let g = |i: usize| js::text(&st[i]); let r = match st[0].as_str().unwrap_or("") {
                "open" => l.open(&g(1), &g(2), &g(3), &g(4)).map(Value::from), "change" => l.change(&g(1), &g(2), &g(3), &st[4], &g(5)).map(Value::from), "close" => l.close(&g(1), &g(2), &g(3)).map(Value::from),
                "request" => l.request(&g(1), &g(2), &g(3), &g(4), &st[5]), "resolve" => l.resolve(&g(1), &g(2), &g(3), &st[4]), "cOptions" => l.c_options(&g(1), &g(2)), "cChoose" => l.c_choose(&g(1), &g(2), &g(3)).map(Value::from),
                "wait" => { std::thread::sleep(std::time::Duration::from_millis(st[1].as_u64().unwrap_or(0))); Ok(Value::Null) } "stopAll" => { l.stop_all(); Ok(Value::Null) }
                _ => { let (a, b) = std::thread::scope(|sc| { let x = sc.spawn(|| step(l, &st[1])); let y = sc.spawn(|| step(l, &st[2])); (x.join().unwrap(), y.join().unwrap()) }); Ok(json!([a, b])) } };
                match r { Ok(v) => json!({ "value": v }), Err(e) => json!({ "error": e.to_string() }) } }
            let results: Vec<Value> = list(1).iter().map(|st| step(&l, st)).collect(); l.stop_all(); std::thread::sleep(std::time::Duration::from_millis(300)); json!({ "results": results, "notes": notes.lock().unwrap().clone(), "status": said.lock().unwrap().clone() }) }
        _ => return Ok(None),
    }))
}

/// A menu as the old core gave it.
fn menu_json(m: Option<screen::Menu>) -> Value { m.map_or(Value::Null, |m| json!({ "title": m.title, "body": m.body, "question": m.question, "options": m.options, "selected": m.selected, "numbered": m.numbered })) }
