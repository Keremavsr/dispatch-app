//! The mock workspace of the preview and the tests: fills every screen with believable data, then a saved demo operation.
use super::{engine::Engine, js, teams, templates};
use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, path::Path};

fn w(f: &Path, d: impl AsRef<[u8]>) { if let Some(p) = f.parent() { let _ = fs::create_dir_all(p); } let _ = fs::write(f, d); }
fn tpl(name: &str, desc: &str, provider: &str, model: &str, body: &str, extra: &str) -> String { format!("---\nname: {name}\ndescription: {desc}\nprovider: {provider}\nmodel: {model}\n{extra}---\n\n{body}\n") }
fn ago(m: f64) -> i64 { js::now() - (m * 60e3) as i64 }
/// A soft two-colour gradient as PNG, so Outputs has real thumbnails.
fn image(width: u32, height: u32, a: [u8; 3], b: [u8; 3]) -> Vec<u8> {
    let mut img = image::RgbaImage::new(width, height);
    for y in 0..height { for x in 0..width { let t = (x as f64 / width as f64 + y as f64 / height as f64) / 2.; let c = |i: usize| (a[i] as f64 + (b[i] as f64 - a[i] as f64) * t).round() as u8; img.put_pixel(x, y, image::Rgba([c(0), c(1), c(2), 255])); } }
    let mut out = std::io::Cursor::new(vec![]); let _ = img.write_to(&mut out, image::ImageFormat::Png); out.into_inner()
}
pub fn seed(ws: &Path) {
    for _ in 0..5 { if fs::remove_dir_all(ws).is_ok() || !ws.exists() { break } std::thread::sleep(std::time::Duration::from_millis(200)); }
    let d = ws.join(".dispatch");
    w(&ws.join("README.md"), "# Daily Shorts Studio\n\nMock workspace for Dispatch development.\n");
    w(&ws.join("src").join("pipeline.ts"), "export const steps = [\"script\", \"voice\", \"edit\", \"thumbnail\", \"upload\"];\n");
    let ag = d.join("agents");
    w(&ag.join("studio-lead.md"), tpl("studio-lead", "Runs the daily video pipeline and leads the production team.", "claude", "claude-sonnet-5-5", "Own the daily short from script to upload. Enlist writer, editor and designer as needed.", ""));
    w(&ag.join("writer.md"), tpl("writer", "Writes 60-second scripts in the channel voice.", "claude", "claude-sonnet-5-5", "Write tight scripts with a hook in the first 3 seconds.", ""));
    w(&ag.join("editor.md"), tpl("editor", "Cuts video, adds captions and music.", "codex", "gpt-6.1-terra", "Edit vertical 9:16 video, burn captions, normalise audio.", "dispatch_mcp: comfyui\n"));
    w(&ag.join("designer.md"), tpl("designer", "Makes thumbnails and title cards.", "claude", "claude-haiku-5-5", "Bold, readable thumbnails; three options per video.", "dispatch_mcp: comfyui\n"));
    let snap = |n: &str, desc: &str, p: &str, m: &str| json!({ "name": n, "description": desc, "provider": p, "model": m, "effort": "", "extra": {}, "body": desc });
    w(&d.join("teams").join("daily-studio.json"), js::json_pretty(&json!({ "name": "Daily studio", "description": "One short video every morning.", "boss": { "template": "boss", "provider": "", "model": "", "notes": "Upload before 10:00." }, "members": [
        { "name": "studio-lead", "template": "studio-lead", "snapshot": snap("studio-lead", "Runs the daily video pipeline", "claude", "claude-sonnet-5-5") },
        { "name": "writer", "template": "writer", "snapshot": snap("writer", "Writes scripts", "claude", "claude-sonnet-5-5") },
        { "name": "editor", "template": "editor", "snapshot": snap("editor", "Cuts video", "codex", "gpt-6.1-terra") },
        { "name": "designer", "template": "designer", "snapshot": snap("designer", "Makes thumbnails", "claude", "claude-haiku-5-5") } ] })));
    let mut seedn = js::now() as u64;
    let mut rnd = move || { seedn ^= seedn << 13; seedn ^= seedn >> 7; seedn ^= seedn << 17; (seedn % 3000) as f64 };
    let mut ent = |name: &str, ty: &str, summary: &str, obs: &[&str], pinned: bool| { let mut e = json!({ "type": "entity", "name": name, "entityType": ty, "observations": obs, "summary": summary, "updatedAt": js::iso(ago(rnd())) }); if pinned { e["pinned"] = true.into(); } e.to_string() };
    let lines = [
        ent("Video format", "convention", "Vertical 9:16, 55-60 s, captions burned in", &["Vertical 9:16 at 1080x1920", "Length 55-60 seconds", "Captions burned in, max 2 lines", "Hook in the first 3 seconds"], true),
        ent("Upload time", "preference", "Upload before 10:00 local time", &["User wants the video live before 10:00", "Weekends: 11:00 is fine"], false),
        ent("Thumbnail style", "convention", "Big face, 3 words max, yellow on dark", &["Max three words", "Yellow text on a dark background", "Designer makes three options, user picks"], false),
        ent("Music licence", "gotcha", "Only tracks from the /music folder are cleared", &["Two uploads were muted for unlicensed music in October", "Use only files from /music"], false),
        ent("Channel", "project", "Tech explainers for beginners, Turkish voice-over", &["Audience: beginners", "Voice-over in Turkish, subtitles in English"], false),
        json!({ "type": "relation", "from": "Thumbnail style", "to": "Video format", "relationType": "part of" }).to_string(),
        json!({ "type": "relation", "from": "Music licence", "to": "Channel", "relationType": "applies to" }).to_string(),
    ];
    w(&d.join("memory").join("project.jsonl"), lines.join("\n") + "\n");
    w(&d.join("memory-candidates.json"), js::json_pretty(&json!({ "items": [
        { "id": "demo1", "t": js::iso(ago(2.)), "by": "boss", "tool": "add_observations", "scope": "project", "status": "pending", "note": "Küçük resimlerde yüz her zaman sağda olsun; geçen iki videoda en çok tıklanan düzen buydu.", "args": { "observations": [{ "entityName": "Thumbnail style", "contents": ["Face on the right third, text on the left", "Chosen after the last two videos had the best click rate"] }] } },
        { "id": "demo2", "t": js::iso(ago(1.)), "by": "boss", "tool": "delete_observations", "scope": "project", "status": "pending", "note": "Hafta sonu 11:00 kuralı artık geçerli değil, onu unutayım.", "args": { "deletions": [{ "entityName": "Upload time", "observations": ["Weekends: 11:00 is fine"] }] } } ] })));
    let log = [json!({ "t": js::iso(ago(90.)), "by": "boss", "tool": "memory_search", "scope": "project", "detail": "video format upload", "ok": true, "tokens": 180, "results": 2 }), json!({ "t": js::iso(ago(80.)), "by": "boss", "tool": "memory_open", "scope": "project", "detail": "Video format", "ok": true, "tokens": 95, "results": 1 }),
        json!({ "t": js::iso(ago(30.)), "by": "boss", "tool": "add_observations", "scope": "project", "detail": "Thumbnail style", "ok": true, "tokens": 40 }), json!({ "t": js::iso(ago(5.)), "by": "boss", "tool": "create_entities", "scope": "project", "detail": "Music licence", "ok": true, "tokens": 60 })];
    w(&d.join("memory-log.jsonl"), log.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("\n") + "\n");
    let sk = d.join("skills");
    w(&sk.join(".claude-plugin").join("plugin.json"), json!({ "name": "dispatch-project", "version": "1.0.0" }).to_string());
    w(&sk.join("skills").join("youtube-upload").join("SKILL.md"), "---\nname: youtube-upload\ndescription: Uploads a finished short with title, tags and schedule.\n---\nSteps.");
    w(&sk.join("skills").join("youtube-upload").join("upload.py"), "print(\"upload\")");
    w(&sk.join("disabled").join("trend-scout").join("SKILL.md"), "---\nname: trend-scout\ndescription: Finds trending topics for tomorrow.\n---\nSteps.");
    w(&sk.join("sources.json"), js::json_pretty(&json!({ "youtube-upload": { "kind": "github", "owner": "example", "repo": "creator-skills", "ref": "main", "sub": "skills", "skillPath": "youtube-upload", "url": "https://github.com/example/creator-skills", "installedAt": js::iso(ago(2000.)) } })));
    let day = 86_400_000i64;
    let at = |h: i8, m: i8| { let now = jiff::Zoned::now(); let t = now.with().hour(h).minute(m).second(0).subsec_nanosecond(0).build().map(|z| z.timestamp().as_millisecond()).unwrap_or(js::now()); if t <= js::now() { t + day } else { t } };
    w(&d.join("schedules.json"), js::json_pretty(&json!([
        { "id": "a1b2c3d4", "title": "Daily video", "why": "The user wants one short video live every morning", "task": "Make and upload today's short.", "to": "boss", "by": "boss", "every": day, "time": "08:00", "once": 0, "status": "active", "created": ago(5000.), "runs": 12, "last": ago(600.), "lastNote": "Sent to boss yesterday 08:00", "next": at(8, 0) },
        { "id": "e5f6a7b8", "title": "Trend check", "why": "Pick tomorrow's topic from what is trending", "task": "List 5 trending beginner tech topics.", "to": "writer", "by": "studio-lead", "every": day, "time": "18:00", "once": 0, "status": "pending", "created": ago(20.), "runs": 0, "last": 0, "lastNote": "", "next": at(18, 0) },
        { "id": "c9d0e1f2", "title": "Weekly stats", "why": "Weekly view count report for the user", "task": "Summarise this week's views and retention.", "to": "boss", "by": "boss", "every": 7 * day, "time": "09:00", "once": 0, "status": "paused", "created": ago(9000.), "runs": 3, "last": ago(4000.), "lastNote": "Paused by the user", "next": at(9, 0) + 3 * day } ])));
    let out = d.join("outputs"); let mut log: Vec<Value> = vec![];
    let fstr = |p: &Path| p.to_string_lossy().into_owned();
    for (file, a, b, m) in [("thumb-option-1.png", [255, 196, 0], [40, 40, 60], 50.), ("thumb-option-2.png", [255, 90, 90], [30, 30, 50], 48.), ("thumb-option-3.png", [80, 200, 255], [20, 20, 40], 46.)] {
        let f = out.join("designer").join(file); w(&f, image(320, 180, a, b)); log.push(json!({ "time": ago(m), "tool": "agent", "kind": "file", "agent": "designer", "file": fstr(&f), "size": fs::metadata(&f).map(|m| m.len()).unwrap_or(0) }));
    }
    for (agent, file, text, m) in [("writer", "script-2026-11-10.md", "# Why your Wi-Fi is slow\n\nHook: Your router is lying to you...\n", 70.), ("editor", "final-cut.mp4", "mock video", 12.)] {
        let f = out.join(agent).join(file); w(&f, text); log.push(json!({ "time": ago(m), "tool": "agent", "kind": "file", "agent": agent, "file": fstr(&f), "size": js::len(text) }));
    }
    log.push(json!({ "time": ago(8.), "tool": "comfyui", "kind": "download", "agent": "designer", "file": fstr(&out.join("models").join("flux-schnell.safetensors")), "bytes": 3.1e9, "total": 5.2e9, "done": false }));
    log.push(json!({ "time": ago(3.), "tool": "comfyui", "kind": "job", "agent": "designer", "status": "queued", "files": [] }));
    w(&d.join("outputs.jsonl"), log.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("\n") + "\n");
}
pub const MESSAGES: [(&str, &str, &str); 10] = [
    ("you", "boss", "Make today's short: why Wi-Fi gets slow at night. Upload before 10."),
    ("boss", "studio-lead", "Today: \"Why your Wi-Fi is slow at night\". Format and music rules are in your task notes. Upload before 10:00."),
    ("studio-lead", "writer", "Write a 60 s script, beginner level, hook in 3 s."),
    ("writer", "studio-lead", "Script ready: outputs/writer/script-2026-11-10.md (148 words, 57 s read)."),
    ("studio-lead", "designer", "Three thumbnail options, max 3 words, yellow on dark."),
    ("designer", "studio-lead", "Done: three options in outputs/designer."),
    ("studio-lead", "editor", "Cut the video from the script and voice-over, captions burned in, music from /music only."),
    ("editor", "studio-lead", "Rendering 1080x1920, 58 s. ETA 4 min."),
    ("studio-lead", "boss", "Script and thumbnails done, edit rendering. On track for 09:40."),
    ("boss", "you", "On track: script and thumbnails are ready, the edit is rendering. Pick a thumbnail under Outputs when you have a minute."),
];

impl Engine {
    /// The preview's mock workspace full of data and a saved demo operation; the window then resumes it.
    pub fn dev_mock(&mut self) -> Result<Value> {
        let target = std::env::temp_dir().join(format!("dispatch-mock-{}", js::hex(3))); let target_s = target.to_string_lossy().into_owned();
        if !Self::is_mock(&self.workspace) { self.mock_previous = Some(self.workspace.clone()); }
        self.finish_operation(); self.stop_agents(); self.demo = true;
        seed(&target);
        self.workspace = target_s.clone();
        if let Ok(r) = fs::read_dir(std::env::temp_dir()) { for e in r.flatten() { let p = e.path().to_string_lossy().into_owned(); if Self::is_mock(&p) && p != target_s { let _ = fs::remove_dir_all(&p); } } }
        self.remember_workspace(); self.watch();
        let ws = Path::new(&self.workspace).to_path_buf();
        let team = teams::list(&ws).into_iter().find(|t| t["scope"] == "project").unwrap_or(Value::Null);
        let r = teams::resolve(&team, &templates::list(&ws))?;
        self.new_operation(); if let Some(o) = self.operation.as_mut() { o["name"] = "Daily short · Wi-Fi at night".into(); }
        let logp = self.log_path(); if let Some(p) = logp.parent() { let _ = fs::create_dir_all(p); }
        let mut text = String::new();
        if let Some(f) = std::env::var_os("DISPATCH_MOCK_LOG") && let Ok(t) = fs::read_to_string(f) { text.push_str(&t); }
        for (from, to, t) in MESSAGES { text.push_str(&json!({ "id": js::hex(8), "from": from, "to": to, "text": t, "kind": "send", "time": js::iso(js::now()) }).to_string()); text.push('\n'); }
        { use std::io::Write as _; if let Ok(mut f) = fs::OpenOptions::new().append(true).create(true).open(&logp) { let _ = f.write_all(text.as_bytes()); } }
        let mut roster: Vec<(String, Value, Option<String>)> = vec![("boss".into(), r["boss"].clone(), None)];
        for m in r["members"].as_array().into_iter().flatten() { let n = js::text(&m["name"]); let by = if n == "studio-lead" { "boss" } else { "studio-lead" }; roster.push((n, m["template"].clone(), Some(by.into()))); }
        for (name, template, by) in roster {
            let mut saved = json!({ "name": name, "template": template, "provider": template["provider"], "model": if js::truthy(&template["model"]) { template["model"].clone() } else { json!("") } });
            if let Some(b) = by { saved["enlistedBy"] = b.into(); }
            if let Some(o) = self.operation.as_mut() && let Some(l) = o["agents"].as_array_mut() { l.push(saved); }
            self.create_chat(&name);
        }
        self.finish_operation();
        Ok(target_s.into())
    }
}
