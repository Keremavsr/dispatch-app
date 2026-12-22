//! Live activity from a CLI's own session transcript: thinking, tool calls, and whether a turn is running.
//! Claude Code: ~/.claude/projects/<cwd slug>/<session>.jsonl   Codex: ~/.codex/sessions/YYYY/MM/DD/rollout-*-<session>.jsonl
//! Antigravity: one SQLite database per conversation. OpenCode (and every local AI): one SQLite database for all sessions.
use super::{js, small::WS};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, fs, io::{Read, Seek, SeekFrom}, path::{Path, PathBuf}, sync::{LazyLock, Mutex}};

macro_rules! re { ($p:expr) => {{ static R: LazyLock<Regex> = LazyLock::new(|| Regex::new(&$p.replace("<s>", WS)).unwrap()); &*R }}; }

/// `String(v ?? '')`
fn st(v: &Value) -> String { if v.is_null() { String::new() } else { js::lit(Some(v)) } }
/// `a ?? b`
fn nn<'a>(a: &'a Value, b: &'a Value) -> &'a Value { if a.is_null() { b } else { a } }
/// The first field of `i` that is truthy, or ''.
fn first(i: &Value, keys: &[&str]) -> Value { keys.iter().map(|k| &i[*k]).find(|v| js::truthy(v)).cloned().unwrap_or_else(|| "".into()) }
/// The first field of `i` that is not null, or ''.
fn some(i: &Value, keys: &[&str]) -> Value { keys.iter().map(|k| &i[*k]).find(|v| !v.is_null()).cloned().unwrap_or_else(|| "".into()) }
/// A JavaScript number as JSON: whole numbers without a fraction.
pub fn num(x: f64) -> Value { if x.fract() == 0. && x.abs() < 9e15 { (x as i64).into() } else { json!(x) } }
/// `x || 0` for a number field.
fn n0(v: &Value) -> f64 { if js::truthy(v) { v.as_f64().unwrap_or(0.) } else { 0. } }
/// Array join: null and undefined give ''.
fn join(a: &[Value], sep: &str) -> String { a.iter().map(st).collect::<Vec<_>>().join(sep) }

/// Spaces folded, trimmed, and at most n characters.
pub fn clip(s: &str, n: usize) -> String {
    let s = re!(r"[<s>]+").replace_all(s, " "); let s = js::trim(&s);
    if js::len(s) > n { format!("{}…", js::cut(s, n - 1)) } else { s.into() }
}
fn clipv(v: &Value, n: usize) -> String { clip(&js::text(v), n) }
const DETAIL_MAX: usize = 6000;
fn head(s: &str, n: usize) -> String { if js::len(s) > n { format!("{}…", js::cut(s, n - 1)) } else { s.into() } }
fn tail_of(s: &str, n: usize) -> String { if js::len(s) > n { format!("…{}", js::last(s, n - 1)) } else { s.into() } }
fn lines(s: &str, mark: &str) -> Vec<String> {
    let s = s.replace("\r\n", "\n").replace('\r', "\n"); let s = s.strip_suffix('\n').unwrap_or(&s);
    s.split('\n').map(|l| format!("{mark}{l}")).collect()
}

pub fn tool_label(name: &Value, input: &Value) -> String {
    let name = js::lit(if name.is_null() { None } else { Some(name) });
    let mut i = input.clone();
    if let Value::String(s) = input { match serde_json::from_str::<Value>(s) { Ok(v) => i = v, Err(_) => return clip(&format!("{name} {s}"), 120) } }
    if !js::truthy(&i) { i = json!({}); }
    let arg = first(&i, &["file_path", "path", "CommandLine", "AbsolutePath", "TargetFile", "Path", "command", "cmd", "pattern", "url", "query", "description", "prompt"]);
    let arg = match &arg { Value::Array(a) => join(a, " "), v => js::lit(Some(v)) };
    clip(&if !arg.is_empty() { format!("{name} · {arg}") } else { name }, 120)
}

/// Old and new text of one or more replacements as diff lines ("-old", "+new"); counts are of the whole edit.
fn diff_of(edits: &[(Value, Value)]) -> Map<String, Value> {
    let (mut out, mut added, mut removed) = (Vec::<String>::new(), 0, 0);
    for (old, new) in edits {
        let del = if js::truthy(old) { lines(&st(old), "-") } else { vec![] }; let add = if js::truthy(new) { lines(&st(new), "+") } else { vec![] };
        removed += del.len(); added += add.len();
        if !out.is_empty() { out.push("@@".into()); }
        out.extend(del); out.extend(add);
    }
    let mut m = Map::new(); m.insert("diff".into(), head(&out.join("\n"), DETAIL_MAX).into()); m.insert("added".into(), added.into()); m.insert("removed".into(), removed.into()); m
}
/// A patch in the apply_patch format (Codex): the files it touches and its +/- lines.
fn patch_of(text: &str) -> (Vec<String>, String, usize, usize) {
    let files = re!(r"(?m)^\*\*\* (?:Update|Add|Delete) File: (.+)$").captures_iter(text).map(|c| js::trim(c[1].trim_end_matches('\r')).to_string()).collect::<Vec<_>>();
    let norm = text.replace("\r\n", "\n").replace('\r', "\n");
    let ls: Vec<&str> = norm.split('\n').filter(|l| !re!(r"^\*\*\* (Begin|End) Patch").is_match(l)).collect();
    let added = ls.iter().filter(|l| l.starts_with('+')).count(); let removed = ls.iter().filter(|l| l.starts_with('-')).count();
    (files, head(&ls.join("\n"), DETAIL_MAX), added, removed)
}
fn patch_detail(p: &(Vec<String>, String, usize, usize), path: Value) -> Value { json!({ "path": path, "diff": p.1, "added": p.2, "removed": p.3 }) }
fn input_of(input: &Value) -> Value {
    let obj = |v: Value| match v { Value::Array(a) => Value::Object(a.into_iter().enumerate().map(|(k, v)| (k.to_string(), v)).collect()), v => v };
    match input { Value::String(s) => match serde_json::from_str::<Value>(s) { Ok(v @ (Value::Object(_) | Value::Array(_))) => obj(v), _ => json!({ "raw": s }) }, v @ (Value::Object(_) | Value::Array(_)) => obj(v.clone()), _ => json!({}) }
}
fn command_of(cmd: &Value) -> String {
    match cmd {
        Value::Array(a) => {
            let t = |i: usize| a.get(i).map(js::text).unwrap_or_default();
            if re!(r"(?i)^(ba|z)?sh$|^(pwsh|powershell)(\.exe)?$").is_match(&t(0)) && re!(r"(?i)^-(l?c|Command)$").is_match(&t(1)) { join(&a[2.min(a.len())..], " ") } else { join(a, " ") }
        }
        v => st(v),
    }
}
/// A quoted string in JavaScript source that starts at `at` (the quote): its body, as the old regex read it.
fn quoted(src: &str, at: usize, newlines: bool) -> Option<&str> {
    let q = src[at..].chars().next()?; let body = at + q.len_utf8();
    let term = |c: char| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}');
    let (mut it, mut last_escaped_quote) = (src[body..].char_indices().peekable(), None);
    while let Some((i, c)) = it.next() {
        if c == q { return Some(&src[body..body + i]) }
        if c == '\\' { if let Some(&(_, n)) = it.peek() && !term(n) { if n == q { last_escaped_quote = Some(i + 1); } it.next(); continue } }
        if !newlines && term(c) { break }
    }
    last_escaped_quote.map(|i| &src[body..body + i])
}
/// `<call>(\s*\{\s*<key>\s*:\s*'...'` anywhere in the source.
fn call_arg<'a>(src: &'a str, call: &str, key: &str, newlines: bool) -> Option<&'a str> {
    let pat = format!(r"{}\([<s>]*\{{[<s>]*{}[<s>]*:[<s>]*[\x22'`]", regex::escape(call), key); let r = Regex::new(&pat.replace("<s>", WS)).unwrap();
    r.find_iter(src).find_map(|m| quoted(src, m.end() - 1, newlines))
}
/// Codex runs most of its tools from a small script (custom tool "exec"): the first tool the script calls says what it does.
fn codex_script(src: &str) -> (String, Value, Value) {
    if let Some(at) = src.find("*** Begin Patch") {
        let rest = &src[at..]; let p = patch_of(match rest.find("*** End Patch") { Some(e) => &rest[..e + 13], None => rest });
        let path = p.0.first().cloned().map(Value::from).unwrap_or(Value::Null);
        let target = if p.0.is_empty() { "files".to_string() } else { p.0.join(", ") };
        let mut d = patch_detail(&p, path); if d["path"].is_null() { d.as_object_mut().unwrap().shift_remove("path"); }
        return ("edit".into(), target.into(), d)
    }
    if let Some(c) = call_arg(src, "exec_command", "cmd", true) { let c = re!(r#"\\(["'`\\])"#).replace_all(c, "$1").into_owned(); return ("run".into(), c.clone().into(), json!({ "command": head(&c, DETAIL_MAX) })) }
    if let Some(p) = call_arg(src, "view_image", "path", false) { return ("read".into(), p.into(), json!({ "path": p })) }
    if re!(r"web__run|web_search|tools\.web").is_match(src) { return ("web".into(), "the web".into(), json!({ "text": head(src, DETAIL_MAX) })) }
    ("run".into(), "a script".into(), json!({ "command": head(src, DETAIL_MAX) }))
}
const ACTS: [(&str, &str); 9] = [
    ("edit", r"^(edit|multiedit|str_replace\w*|replace_file_content|multi_replace_file_content|notebookedit|apply_patch|patch|edit_file)$"),
    ("write", r"^(write|write_file|write_to_file|create_file|create)$"),
    ("run", r"^(bash|shell|local_shell|exec_command|run_command|run_shell_command|powershell|run_in_terminal|terminal|command_status|send_command_input|bashoutput|write_stdin)$"),
    ("read", r"^(read|read_file|view_file|view_image|view_code_item|notebookread|read_many_files|view_file_outline)$"),
    ("list", r"^(ls|list|list_dir|list_directory|list_files)$"),
    ("search", r"^(grep|glob|grep_search|find_by_name|codebase_search|search_files|search|find|lsp)$"),
    ("web", r"^(webfetch|websearch|web_search|read_url_content|search_web|fetch|web_fetch|google_web_search|read_browser_page)$"),
    ("agent", r"^(task|agent|spawn_agent|invoke_subagent)$"),
    ("todo", r"^(todowrite|todoread|update_plan|todo_write|todo)$"),
];
static ACT_RES: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| ACTS.iter().map(|(a, r)| (*a, Regex::new(&r.replace(r"\w", "[A-Za-z0-9_]")).unwrap())).collect());

/// One tool call → (act, target, detail) for its row in the chat.
pub fn describe_tool(name: &Value, input: &Value) -> (String, Value, Value) {
    let n = js::text(name).to_lowercase();
    let i = input_of(input);
    if n == "exec" && !i["raw"].is_null() { return codex_script(i["raw"].as_str().unwrap_or("")) }
    let act = ACT_RES.iter().find(|(_, r)| r.is_match(&n)).map(|(a, _)| *a).unwrap_or("other");
    let file = first(&i, &["file_path", "filePath", "notebook_path", "AbsolutePath", "TargetFile", "path", "Path", "SearchPath", "DirectoryPath"]);
    let command = command_of(&some(&i, &["command", "cmd", "CommandLine"]));
    let o = |a: &str, t: Value, d: Value| (a.to_string(), t, d);
    match act {
        "edit" => {
            if i["raw"].is_string() || i["patch"].is_string() || i["input"].is_string() {
                let p = patch_of(&js::text(nn(nn(&i["raw"], &i["patch"]), &i["input"])));
                let target = if !p.0.is_empty() { p.0.join(", ").into() } else if js::truthy(&file) { file.clone() } else { "files".into() };
                let path = p.0.first().cloned().map(Value::from).unwrap_or(file);
                return o(act, target, patch_detail(&p, path))
            }
            let chunks = if let Value::Array(a) = &i["edits"] { a.clone() } else if let Value::Array(a) = &i["ReplacementChunks"] { a.clone() } else { vec![i.clone()] };
            let edits: Vec<(Value, Value)> = chunks.iter().map(|c| (some(c, &["old_string", "oldString", "TargetContent", "old_str"]), some(c, &["new_string", "newString", "ReplacementContent", "new_str", "new_source"]))).collect();
            let mut d = Map::new(); d.insert("path".into(), file.clone()); d.extend(diff_of(&edits));
            o(act, file, d.into())
        }
        "write" => { let mut d = Map::new(); d.insert("path".into(), file.clone()); d.extend(diff_of(&[("".into(), some(&i, &["content", "contents", "CodeContent", "file_text"]))])); o(act, file, d.into()) }
        "run" => {
            let c = if !command.is_empty() { command.into() } else { first(&i, &["bash_id", "shell_id", "CommandId"]) };
            let mut d = Map::new(); d.insert("command".into(), head(&st(&c), DETAIL_MAX).into()); if js::truthy(&i["description"]) { d.insert("text".into(), clipv(&i["description"], 200).into()); }
            o(act, c, d.into())
        }
        "read" | "list" => o(act, if js::truthy(&file) { file.clone() } else { first(&i, &["url"]) }, json!({ "path": file })),
        "search" => { let q = some(&i, &["pattern", "Pattern", "query", "Query", "glob"]); o(act, q.clone(), json!({ "query": q, "path": file })) }
        "web" => {
            let (u, q) = (some(&i, &["url", "Url"]), some(&i, &["query", "Query"]));
            let d = if js::truthy(&u) { let mut d = Map::new(); d.insert("url".into(), u.clone()); if js::truthy(&i["prompt"]) { d.insert("text".into(), head(&st(&i["prompt"]), 600).into()); } Value::Object(d) } else { json!({ "query": q }) };
            o(act, if js::truthy(&u) { u } else { q }, d)
        }
        "agent" => { let mut d = json!({ "text": head(&st(&first(&i, &["prompt", "description"])), DETAIL_MAX) }); let kind = first(&i, &["subagent_type", "agent_type", "agent"]); if js::truthy(&kind) { d["agent"] = kind; } o(act, first(&i, &["description", "subagent_type"]), d) }
        "todo" => {
            let todos = if let Value::Array(a) = &i["todos"] { a.clone() } else if let Value::Array(a) = &i["plan"] { a.clone() } else { vec![] };
            let text = todos.iter().map(|t| { let s = js::lit(Some(&t["status"])); format!("{} {}", if s.contains("complete") { "[x]" } else if s.contains("progress") { "[~]" } else { "[ ]" }, st(&some(t, &["content", "step", "activeForm"]))) }).collect::<Vec<_>>().join("\n");
            o(act, "".into(), json!({ "text": head(&text, DETAIL_MAX) }))
        }
        // A tool of a connected app comes through the gateway: name the app and the tool, not the gateway.
        _ if n.ends_with("app_call") || n.ends_with("app_tools") => {
            let more = first(&i, &["tool", "query"]); let more = if js::truthy(&more) { format!(" · {}", js::lit(Some(&more)).replace(['_', '-'], " ")) } else { String::new() };
            let text = if i["arguments"].as_object().is_some_and(|a| !a.is_empty()) { serde_json::to_string_pretty(&i["arguments"]).unwrap_or_default() } else { String::new() };
            o("other", format!("{}{more}", js::text(&i["app"])).into(), json!({ "text": head(&text, DETAIL_MAX) }))
        }
        _ => {
            let arg = if js::truthy(&file) { file } else if !command.is_empty() { command.into() } else { first(&i, &["url", "query", "pattern", "description"]) };
            let mut rest = i.as_object().cloned().unwrap_or_default(); rest.shift_remove("raw");
            let text = if let Value::String(r) = &i["raw"] { r.clone() } else if !rest.is_empty() { serde_json::to_string_pretty(&rest).unwrap_or_default() } else { String::new() };
            o("other", match &arg { Value::Array(a) => join(a, " ").into(), v => js::lit(Some(v)).into() }, json!({ "text": head(&text, DETAIL_MAX) }))
        }
    }
}
/// A tool call as a step: the old one-line text (mobile, older windows) plus what the chat row needs.
pub fn tool_step(name: &Value, input: &Value, id: &Value) -> Value {
    let (act, target, detail) = describe_tool(name, input);
    let mut m = Map::new(); m.insert("kind".into(), "tool".into()); m.insert("text".into(), tool_label(name, input).into());
    if js::truthy(id) { m.insert("id".into(), js::lit(Some(id)).into()); }
    m.insert("tool".into(), js::text(name).into()); m.insert("act".into(), act.into()); m.insert("target".into(), clipv(&target, 300).into()); m.insert("detail".into(), detail);
    m.into()
}
/// What a tool returned, as plain text: Claude gives a string or text blocks, Codex text blocks or a JSON string.
fn output_text(o: &Value) -> String {
    match o {
        Value::Null => String::new(),
        Value::String(s) => { if let Ok(j @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str::<Value>(s) && let Some(out) = j["output"].as_str() { return out.into() } s.clone() }
        Value::Array(a) => a.iter().map(|b| match b { Value::String(s) => s.clone(), _ => match b["type"].as_str() { Some("text" | "input_text" | "output_text") => js::text(&b["text"]), Some("image" | "input_image") => "[image]".into(), _ => String::new() } }).collect::<Vec<_>>().join("\n"),
        Value::Object(_) => o["output"].as_str().unwrap_or("").into(),
        _ => String::new(),
    }
}
fn codex_result(call_id: &Value, output: &Value) -> Value {
    let text = output_text(output);
    let failed = re!(r"^(Script failed|Error|error:)").is_match(&text) || re!(r"(?:^|\n)(?:Exit code|Process exited with code):? ([1-9][0-9]*)").is_match(&text);
    let text = re!(r"^Script completed[<s>]*\nWall time [^\n]*\n(?:Output:\n)?").replace(&text, "");
    json!({ "id": js::lit(Some(call_id)), "ok": !failed, "output": tail_of(js::trim(&text), DETAIL_MAX) })
}

/// Claude's AskUserQuestion: the questions and options it shows in its terminal, so the chat can show them too.
pub fn ask_from(b: &Value) -> Option<Value> {
    let input = match &b["input"] { Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null), v => v.clone() };
    let questions: Vec<Value> = input["questions"].as_array().into_iter().flatten().map(|q| {
        let options: Vec<Value> = q["options"].as_array().into_iter().flatten().map(|o| {
            let label = if !o["label"].is_null() { st(&o["label"]) } else { st(o) };
            json!({ "label": js::trim(&label), "description": js::trim(&js::text(&o["description"])) })
        }).filter(|o| o["label"] != "").collect();
        json!({ "question": js::trim(&js::text(&q["question"])), "header": js::trim(&js::text(&q["header"])), "multiSelect": js::truthy(&q["multiSelect"]), "options": options })
    }).filter(|q| q["question"] != "" && q["options"].as_array().is_some_and(|o| !o.is_empty())).collect();
    (!questions.is_empty()).then(|| json!({ "id": js::text(&b["id"]), "questions": questions }))
}

/// What a Claude agent really runs with, as its transcript says: permission mode, model and effort.
pub fn claude_live(o: &Value) -> Option<Value> {
    if !o.is_object() || js::truthy(&o["isSidechain"]) { return None }
    let t = o["type"].as_str();
    if t == Some("permission-mode") && js::truthy(&o["permissionMode"]) { return Some(json!({ "permission": js::lit(Some(&o["permissionMode"])) })) }
    if t == Some("assistant") && js::truthy(&o["message"]["model"]) && o["message"]["model"] != "<synthetic>" {
        let mut m = Map::new(); m.insert("model".into(), js::lit(Some(&o["message"]["model"])).into()); if js::truthy(&o["effort"]) { m.insert("effort".into(), js::lit(Some(&o["effort"])).into()); } return Some(m.into())
    }
    if t == Some("user") {
        let c = &o["message"]["content"];
        let text = match c { Value::String(s) => s.clone(), Value::Array(a) => join(&a.iter().filter(|x| x["type"] == "text").map(|x| x["text"].clone()).collect::<Vec<_>>(), " "), _ => String::new() };
        if let Some(e) = re!(r"<local-command-stdout>[^<]*?Set effort level to ([A-Za-z0-9_]+)").captures(&text) { return Some(json!({ "effort": &e[1] })) }
        if let Some(m) = re!(r"(?i)<local-command-stdout>[^<]*?Set model to[^<]*?\b(claude-[a-z0-9-]+)").captures(&text) { return Some(json!({ "model": &m[1] })) }
        if js::truthy(&o["permissionMode"]) && !js::truthy(&o["isMeta"]) { return Some(json!({ "permission": js::lit(Some(&o["permissionMode"])) })) }
    }
    None
}
/// The last `max` bytes of a file as text.
fn tail_text(file: &Path, max: u64) -> Option<String> {
    let mut f = fs::File::open(file).ok()?; let size = f.metadata().ok()?.len(); let len = size.min(max);
    f.seek(SeekFrom::Start(size - len)).ok()?; let mut buf = vec![0; len as usize]; f.read_exact(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}
/// The latest of each live setting near the end of a transcript (a resumed agent starts reading at the end).
pub fn last_live(file: &Path) -> Option<Value> {
    let mut out = Map::new();
    if let Some(text) = tail_text(file, 600000) {
        for l in text.split('\n').rev() {
            if !re!(r#"permission|"model"|local-command-stdout"#).is_match(l) { continue }
            let Ok(o) = serde_json::from_str::<Value>(l) else { continue }; let Some(Value::Object(v)) = claude_live(&o) else { continue };
            for (k, x) in v { out.entry(k).or_insert(x); }
            if ["permission", "model", "effort"].iter().all(|k| out.contains_key(*k)) { break }
        }
    }
    (!out.is_empty()).then(|| out.into())
}

/// One Claude transcript line → { steps, usage?, ask?, turn?, final?, answered?, results? }
// Claude excludes both cache buckets from input_tokens. Keep fresh inclusive
// of writes for existing consumers, but expose the two parts separately.
pub(super) fn claude_usage(u: &Value) -> Value {
    let input = n0(&u["input_tokens"]);
    let read = n0(&u["cache_read_input_tokens"]);
    let write = n0(&u["cache_creation_input_tokens"]);
    json!({"used":num(input + read + write), "cached":num(read), "fresh":num(input + write),
           "uncachedInput":num(input), "cacheWrite":num(write), "output":num(n0(&u["output_tokens"]))})
}

pub fn parse_claude(o: &Value) -> Value {
    let mut out = Map::new(); out.insert("steps".into(), json!([]));
    let c = &o["message"]["content"];
    if js::truthy(&o["isSidechain"]) || js::truthy(&o["isMeta"]) || js::truthy(&o["isCompactSummary"]) { return out.into() }
    // Claude shortens a full conversation by itself in the middle of a turn and goes on working. Only /compact ends there.
    if o["type"] == "system" && o["subtype"] == "compact_boundary" { if o["compactMetadata"]["trigger"] != "auto" { out.insert("turn".into(), false.into()); } return out.into() }
    if o["type"] == "user" {
        if let Value::Array(a) = c {
            let rs: Vec<&Value> = a.iter().filter(|x| x["type"] == "tool_result" && js::truthy(&x["tool_use_id"])).collect();
            if !rs.is_empty() {
                out.insert("answered".into(), rs.iter().map(|x| Value::from(js::lit(Some(&x["tool_use_id"])))).collect());
                out.insert("results".into(), rs.iter().map(|x| json!({ "id": js::lit(Some(&x["tool_use_id"])), "ok": !js::truthy(&x["is_error"]), "output": tail_of(js::trim(&output_text(&x["content"])), DETAIL_MAX) })).collect());
            }
        }
        let has_text = matches!(c, Value::String(_)) || c.as_array().is_some_and(|a| a.iter().any(|x| x["type"] == "text"));
        if has_text {
            let text = match c { Value::String(s) => s.clone(), _ => join(&c.as_array().unwrap().iter().filter(|x| x["type"] == "text").map(|x| x["text"].clone()).collect::<Vec<_>>(), " ") };
            if re!(r"^[<s>]*<(local-command|command-name|command-message|task-notification)").is_match(&text) { return out.into() }
            out.insert("turn".into(), (!text.starts_with("[Request interrupted")).into());
        }
        return out.into()
    }
    let Some(blocks) = c.as_array().filter(|_| o["type"] == "assistant") else { return out.into() };
    let msg = &o["message"]; let u = &msg["usage"];
    if js::truthy(u) && msg["model"] != "<synthetic>" && u["input_tokens"].as_f64().is_some_and(f64::is_finite) {
        let mut usage = claude_usage(u);
        if n0(&usage["used"]) > 0. {
            usage["model"] = js::text(&msg["model"]).into();
            out.insert("usage".into(), usage);
        }
    }
    let done = msg["stop_reason"] == "end_turn" || msg["stop_reason"] == "stop_sequence";
    let mut steps = vec![]; let mut ask = None;
    for b in blocks {
        match b["type"].as_str() {
            Some("thinking") => steps.push(json!({ "kind": "thinking", "text": clipv(&b["thinking"], 160) })),
            Some("tool_use") if b["name"] == "AskUserQuestion" => {
                let a = ask_from(b);
                let qs: Vec<Value> = a.as_ref().map(|a| a["questions"].as_array().cloned().unwrap_or_default()).unwrap_or_default();
                let joined = qs.iter().map(|q| js::lit(Some(&q["question"]))).collect::<Vec<_>>().join(" · ");
                let mut s = Map::new(); s.insert("kind".into(), "tool".into()); s.insert("text".into(), clip(&format!("Asks you · {}", if a.is_some() && !joined.is_empty() { joined.as_str() } else { "a question" }), 120).into());
                if js::truthy(&b["id"]) { s.insert("id".into(), js::lit(Some(&b["id"])).into()); }
                s.insert("tool".into(), b["name"].clone()); s.insert("act".into(), "ask".into());
                s.insert("target".into(), qs.first().map(|q| q["question"].clone()).filter(js::truthy).unwrap_or_else(|| "a question".into()));
                s.insert("detail".into(), json!({ "text": qs.iter().map(|q| format!("{}\n{}", js::lit(Some(&q["question"])), q["options"].as_array().into_iter().flatten().map(|o| format!("- {}", js::lit(Some(&o["label"])))).collect::<Vec<_>>().join("\n"))).collect::<Vec<_>>().join("\n\n") }));
                if a.is_some() { ask = a; }
                steps.push(s.into());
            }
            Some("tool_use") => steps.push(tool_step(&b["name"], &b["input"], &b["id"])),
            Some("text") if !done && !js::trim(&js::text(&b["text"])).is_empty() => steps.push(json!({ "kind": "text", "text": js::cut(js::trim(&js::lit(Some(&b["text"]))), 4000) })),
            _ => {}
        }
    }
    out.insert("steps".into(), steps.into());
    if let Some(a) = &ask { out.insert("ask".into(), a.clone()); }
    if done && ask.is_none() {
        out.insert("turn".into(), false.into());
        out.insert("final".into(), js::trim(&join(&blocks.iter().filter(|b| b["type"] == "text").map(|b| b["text"].clone()).collect::<Vec<_>>(), "\n\n")).into());
    }
    out.into()
}
pub fn parse_codex(o: &Value) -> Value {
    let mut out = Map::new(); let mut steps = vec![]; let p = &o["payload"]; let (ev, item) = (o["type"] == "event_msg", o["type"] == "response_item"); let t = p["type"].as_str().unwrap_or("");
    if ev && t == "task_started" { out.insert("turn".into(), true.into()); }
    if ev && (t == "task_complete" || t == "turn_aborted") {
        out.insert("turn".into(), false.into()); let mut fin = js::trim(&js::text(&p["last_agent_message"])).to_string();
        if fin.is_empty() && js::truthy(&p["error"]["message"]) { fin = format!("Codex error: {}", js::trim(&js::lit(Some(&p["error"]["message"])))); }
        out.insert("final".into(), fin.into());
    }
    if ev && t == "token_count" && js::truthy(&p["info"]["last_token_usage"]) {
        let (l, tot) = (&p["info"]["last_token_usage"], &p["info"]["total_token_usage"]); let cached = n0(&l["cached_input_tokens"]);
        let window = if js::truthy(&p["info"]["model_context_window"]) { p["info"]["model_context_window"].clone() } else { Value::Null };
        out.insert("usage".into(), json!({ "used": num(n0(&l["input_tokens"])), "cached": num(cached), "fresh": num((n0(&l["input_tokens"]) - cached).max(0.)), "output": num(n0(&l["output_tokens"])), "window": window,
            "session": { "input": num(n0(&tot["input_tokens"])), "cached": num(n0(&tot["cached_input_tokens"])), "output": num(n0(&tot["output_tokens"])) } }));
    }
    if ev && t == "agent_reasoning" { steps.push(json!({ "kind": "thinking", "text": clipv(&p["text"], 160) })); }
    if ev && t == "agent_message" && !js::trim(&js::text(&p["message"])).is_empty() { steps.push(json!({ "kind": "text", "text": js::cut(js::trim(&js::lit(Some(&p["message"]))), 4000) })); }
    if item && t == "reasoning" {
        let empty = match &p["summary"] { Value::Array(a) => a.is_empty(), Value::String(s) => s.is_empty(), _ => true };
        if empty { steps.push(json!({ "kind": "thinking", "text": "" })); }
    }
    if item && (t == "function_call" || t == "custom_tool_call") { steps.push(tool_step(&p["name"], nn(&p["arguments"], &p["input"]), &p["call_id"])); }
    if item && (t == "function_call_output" || t == "custom_tool_call_output") && js::truthy(&p["call_id"]) { out.insert("results".into(), json!([codex_result(&p["call_id"], &p["output"])])); }
    let mut m = Map::new(); m.insert("steps".into(), steps.into()); m.extend(out); m.into()
}

fn codex_home(account_dir: Option<&str>) -> PathBuf { account_dir.filter(|d| !d.is_empty()).map(PathBuf::from).or_else(|| std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()).map(PathBuf::from)).unwrap_or_else(|| js::home().join(".codex")) }
pub fn claude_file(cwd: &str, session: &str, account_dir: Option<&str>) -> PathBuf {
    let base = account_dir.filter(|d| !d.is_empty()).map(PathBuf::from).or_else(|| std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()).map(PathBuf::from)).unwrap_or_else(|| js::home().join(".claude"));
    let slug: String = js::full(cwd).chars().map(|c| if c.is_ascii_alphanumeric() { c.to_string() } else { "-".repeat(c.len_utf16()) }).collect();
    base.join("projects").join(slug).join(format!("{session}.jsonl"))
}
/// Names of a folder in JavaScript's default sort, newest (largest) first.
fn names_desc(dir: &Path) -> Option<Vec<String>> {
    let mut n: Vec<String> = fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    n.sort_by(|a, b| b.encode_utf16().cmp(a.encode_utf16())); Some(n)
}
pub fn codex_file(session: &str, account_dir: Option<&str>) -> Option<PathBuf> {
    fn walk(dir: &Path, depth: u8, end: &str) -> Option<PathBuf> {
        for n in names_desc(dir)? { let full = dir.join(&n); if depth < 3 { if let Some(hit) = walk(&full, depth + 1, end) { return Some(hit) } } else if n.ends_with(end) { return Some(full) } }
        None
    }
    walk(&codex_home(account_dir).join("sessions"), 0, &format!("{session}.jsonl"))
}
/// The first line of a rollout (session_meta) carries the instructions too: 20 KB and more in newer Codex versions.
fn first_line(file: &Path) -> Option<String> {
    let mut f = fs::File::open(file).ok()?; let mut parts = vec![]; let mut buf = vec![0u8; 65536];
    while parts.len() < 4 * 1024 * 1024 {
        let len = f.read(&mut buf).ok()?; if len == 0 { break }
        if let Some(nl) = buf[..len].iter().position(|b| *b == b'\n') { parts.extend_from_slice(&buf[..nl]); break }
        parts.extend_from_slice(&buf[..len]);
    }
    Some(String::from_utf8_lossy(&parts).into_owned())
}
static CLAIMED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
fn claimed(k: &str) -> bool { CLAIMED.lock().unwrap().contains(k) }
fn claim(k: &str) { CLAIMED.lock().unwrap().insert(k.into()); }
fn unclaim(k: &str) { CLAIMED.lock().unwrap().remove(k); }
fn ms(t: std::io::Result<std::time::SystemTime>) -> f64 { t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0., |d| d.as_secs_f64() * 1000.) }
fn day_dir(home: &Path, at: i64) -> PathBuf {
    let z = jiff::Timestamp::from_millisecond(at).unwrap_or(jiff::Timestamp::UNIX_EPOCH).to_zoned(jiff::tz::TimeZone::system());
    home.join("sessions").join(z.year().to_string()).join(format!("{:02}", z.month())).join(format!("{:02}", z.day()))
}
/// A new Codex session has no id until its rollout file appears: the first unclaimed one for this cwd created after start.
pub fn new_codex_file(cwd: &str, since: i64, account_dir: Option<&str>) -> Option<(PathBuf, String)> {
    let home = codex_home(account_dir); let mut dirs = vec![day_dir(&home, since)]; let today = day_dir(&home, js::now()); if today != dirs[0] { dirs.push(today); }
    let files: Vec<PathBuf> = dirs.iter().flat_map(|d| js::names(d, ".jsonl").unwrap_or_default().into_iter().filter(|n| n.starts_with("rollout-")).map(|n| d.join(n)).collect::<Vec<_>>()).collect();
    for full in files {
        let key = full.to_string_lossy().into_owned(); if claimed(&key) { continue }
        let Ok(meta) = fs::metadata(&full) else { continue }; if ms(meta.created()) < since as f64 - 2000. { continue }
        let Some(m) = first_line(&full).and_then(|l| serde_json::from_str::<Value>(&l).ok()) else { continue };
        if m["type"] == "session_meta" && js::full(&js::text(&m["payload"]["cwd"])) == js::full(cwd) { claim(&key); return Some((full, js::lit(Some(&m["payload"]["id"])))) }
    }
    None
}

// ── Antigravity (agy): one SQLite database per conversation, ~/.gemini/antigravity-cli/conversations/<id>.db. Each row of
// `steps` is a protobuf message without a published schema, read generically: type 14 = user message, type 15 = model step
// (20.1 text, 20.3 thinking, 20.7.2/20.7.3 tool call).
pub fn agy_dir(account_dir: Option<&str>) -> PathBuf { account_dir.filter(|d| !d.is_empty()).map(PathBuf::from).or_else(|| std::env::var_os("ANTIGRAVITY_APP_DATA_DIR").filter(|v| !v.is_empty()).map(PathBuf::from)).unwrap_or_else(|| js::home().join(".gemini").join("antigravity-cli")).join("conversations") }
pub fn agy_file(session: &str, account_dir: Option<&str>) -> PathBuf { agy_dir(account_dir).join(format!("{session}.db")) }
fn varint(buf: &[u8], i: &mut usize) -> Result<f64, ()> { let (mut r, mut s) = (0f64, 0i32); loop { let b = *buf.get(*i).ok_or(())?; *i += 1; r += (b & 0x7f) as f64 * 2f64.powi(s); s += 7; if b & 0x80 == 0 { return Ok(r) } } }
/// Readable strings of a protobuf message by field path ('20.1'). Fails on bytes that are not protobuf.
fn pb_fields(buf: &[u8], depth: u8) -> Result<HashMap<String, Vec<String>>, ()> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new(); let mut i = 0;
    while i < buf.len() {
        let key = varint(buf, &mut i)?; let (f, w) = ((key / 8.).floor(), key % 8.); if f == 0. { return Err(()) }
        match w as u8 {
            0 => { varint(buf, &mut i)?; }
            1 => i += 8,
            5 => i += 4,
            2 => {
                let len = varint(buf, &mut i)? as usize; let sub = &buf[i.min(buf.len())..(i.saturating_add(len)).min(buf.len())]; i = i.saturating_add(len); if i > buf.len() { return Err(()) }
                if depth < 6 && len > 0 && let Ok(nested) = pb_fields(sub, depth + 1) { for (k, v) in nested { out.entry(format!("{f}.{k}")).or_default().extend(v); } }
                if len > 0 && let Ok(s) = std::str::from_utf8(sub) && !s.chars().any(|c| matches!(c, '\0'..='\u{8}' | '\u{e}'..='\u{1f}' | '\u{fffd}')) { out.entry(format!("{f}")).or_default().push(s.into()); }
            }
            _ => return Err(()),
        }
    }
    Ok(out)
}
const AGY_ENDED: [i64; 3] = [6, 7, 9]; // a step that was cancelled (Esc) or failed
pub fn parse_agy_step(kind: i64, payload: &[u8], status: i64) -> Value {
    let mut out = Map::new(); out.insert("steps".into(), json!([]));
    let Ok(f) = pb_fields(payload, 0) else { return out.into() };
    let get = |k: &str| f.get(k).and_then(|v| v.first()).cloned();
    if kind == 14 || kind == 101 { out.insert("turn".into(), true.into()); }
    if kind == 17 {
        let msg = get("24.3.1").or_else(|| get("24.3.2")).unwrap_or_else(|| "the turn failed".into());
        out.insert("turn".into(), false.into()); out.insert("error".into(), true.into()); out.insert("final".into(), format!("Antigravity error: {}", js::cut(js::trim(&msg), 1000)).into()); return out.into()
    }
    if kind != 15 { return out.into() }
    let (thinking, text, tools) = (get("20.3"), get("20.1"), f.get("20.7.2").cloned().unwrap_or_default());
    let mut steps = vec![];
    if let Some(t) = thinking.filter(|t| !t.is_empty()) { steps.push(json!({ "kind": "thinking", "text": clip(&t, 160) })); }
    if AGY_ENDED.contains(&status) {
        if let Some(t) = text.as_ref().filter(|t| !js::trim(t).is_empty()) { steps.push(json!({ "kind": "text", "text": js::cut(js::trim(t), 4000) })); }
        out.insert("steps".into(), steps.into()); out.insert("turn".into(), false.into()); out.insert("interrupted".into(), true.into()); return out.into()
    }
    if !tools.is_empty() {
        out.insert("turn".into(), true.into());
        if let Some(t) = text.as_ref().filter(|t| !t.is_empty()) { steps.push(json!({ "kind": "text", "text": js::cut(js::trim(t), 4000) })); }
        let inputs = f.get("20.7.3").cloned().unwrap_or_default();
        for (i, tool) in tools.iter().enumerate() { steps.push(tool_step(&tool.as_str().into(), &inputs.get(i).map(|s| Value::from(s.as_str())).unwrap_or(Value::Null), &Value::Null)); }
    } else if let Some(t) = text.filter(|t| !t.is_empty()) { out.insert("turn".into(), false.into()); out.insert("final".into(), js::trim(&t).into()); }
    out.insert("steps".into(), steps.into());
    out.into()
}
fn latin1(b: &[u8]) -> String { b.iter().map(|&c| c as char).collect() }
/// decodeURIComponent, or None where it would throw.
fn decode_uri(s: &str) -> Option<String> {
    let b = s.as_bytes(); let mut out = Vec::with_capacity(b.len()); let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' { let h = s.get(i + 1..i + 3)?; out.push(u8::from_str_radix(h, 16).ok()?); i += 3; } else { out.push(b[i]); i += 1; }
    }
    String::from_utf8(out).ok()
}
/// agy stores the folder as a percent-encoded URI ("file:///D:/Kodlar/Peach%20Cord"): each one is decoded and compared as a path.
pub fn agy_meta_has_folder(data: &[u8], cwd: &str) -> bool {
    let nfc = icu_normalizer::ComposingNormalizerBorrowed::new_nfc();
    let norm = |p: &str| { let p = nfc.normalize(p).replace('\\', "/"); p.trim_end_matches('/').trim_start_matches('/').to_lowercase() };
    let want = norm(&js::full(cwd));
    for text in [String::from_utf8_lossy(data).into_owned(), latin1(data)] {
        for m in re!(r#"file:///([^\x00-\x20"'<>]+)"#).captures_iter(&text) { let p = decode_uri(&m[1]).unwrap_or_else(|| m[1].to_string()); if norm(&p) == want { return true } }
    }
    false
}
pub fn agy_matches_agent(payload: &[u8], name: &str) -> bool {
    let text = latin1(payload).replace('\0', "");
    !re!(r"You are [A-Za-z0-9_-]+\. You report to").is_match(&text) || text.contains(&format!("You are {name}. You report to"))
}
/// What the engine knows about an Antigravity agent, for `antigravity_working`.
#[derive(Default, Clone)]
pub struct AgyLook { pub turn: bool, pub delivered_at: f64, pub turn_end_at: f64, pub screen_state: String, pub screen_at: f64, pub spin_at: f64, pub at_prompt: bool, pub event_at: f64, pub last_output: f64 }
/// Is an Antigravity agent working? Its screen wins over every guess; the spinner and the prompt only count once a turn started.
pub fn antigravity_working(a: &AgyLook, now: f64) -> bool {
    let asked = a.delivered_at > a.turn_end_at;
    if !a.turn && !asked { return false }
    if a.screen_state == "loading" { return false }
    if a.screen_state == "busy" { return true }
    if a.screen_state == "idle" && now - a.screen_at > 2500. && now - a.delivered_at > 5000. { return false }
    if now - a.spin_at < 3000. { return true }
    !(a.at_prompt && now - a.event_at.max(a.last_output).max(a.delivered_at) > 20000.)
}
/// The number at a field path of a protobuf message (first match).
pub fn pb_number(buf: &[u8], path: &[u64]) -> Option<f64> {
    let mut i = 0;
    while i < buf.len() {
        let key = varint(buf, &mut i).ok()?; let (f, w) = ((key / 8.).floor(), key % 8.);
        match w as u8 {
            0 => { let v = varint(buf, &mut i).ok()?; if f == path[0] as f64 && path.len() == 1 { return Some(v) } }
            1 => i += 8, 5 => i += 4,
            2 => { let len = varint(buf, &mut i).ok()? as usize; let sub = &buf[i.min(buf.len())..i.saturating_add(len).min(buf.len())]; i = i.saturating_add(len); if f == path[0] as f64 && path.len() > 1 && let Some(v) = pb_number(sub, &path[1..]) { return Some(v) } }
            _ => return None,
        }
    }
    None
}
fn agy_usage(db: &rusqlite::Connection) -> Option<Value> {
    let data: Vec<u8> = db.query_row("select data from gen_metadata order by idx desc limit 1", [], |r| r.get::<_, Option<Vec<u8>>>(0)).ok()??;
    if data.is_empty() { return None }
    let n = |p: &[u64]| pb_number(&data, p).filter(|v| *v != 0.).unwrap_or(0.);
    let (fresh, cached) = (n(&[1, 4, 2]), n(&[1, 4, 5])); let used = { let u = n(&[1, 9, 10, 1]); if u != 0. { u } else { fresh + cached } };
    let window = n(&[1, 9, 10, 4]);
    (used != 0.).then(|| json!({ "used": num(used), "cached": num(cached.min(used)), "fresh": num(fresh), "output": num(n(&[1, 4, 3])), "window": if window != 0. { num(window) } else { Value::Null } }))
}
fn open_db(file: &Path) -> rusqlite::Result<rusqlite::Connection> { rusqlite::Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX) }
#[derive(Default)] struct Memo { dir_at: Option<f64>, open: bool }
/// Several Antigravity agents started together in one folder: the first message ("You are <name>.") says whose a conversation is.
fn new_agy_db(cwd: &str, since: i64, name: &str, account_dir: Option<&str>, memo: &mut Memo) -> Option<(PathBuf, String)> {
    let dir = agy_dir(account_dir); let dir_at = ms(fs::metadata(&dir).ok()?.modified());
    if memo.dir_at == Some(dir_at) && !memo.open { return None }
    memo.dir_at = Some(dir_at); memo.open = false;
    let names: Vec<String> = fs::read_dir(&dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| re!(r"^[A-Za-z0-9_-]+\.db$").is_match(n)).collect();
    for n in names {
        let full = dir.join(&n); let key = full.to_string_lossy().into_owned(); if claimed(&key) { continue }
        let Ok(meta) = fs::metadata(&full) else { continue }; if ms(meta.created()) < since as f64 - 2000. { continue }
        memo.open = true;
        let Ok(db) = open_db(&full) else { continue };
        let Ok(data) = db.query_row("select data from trajectory_metadata_blob where id = 'main'", [], |r| r.get::<_, Vec<u8>>(0)) else { continue };
        if !agy_meta_has_folder(&data, cwd) { continue }
        if !name.is_empty() {
            let Ok(Some(first)) = db.query_row("select step_payload from steps where step_type = 14 order by idx limit 1", [], |r| r.get::<_, Option<Vec<u8>>>(0)) else { continue };
            if first.is_empty() || !agy_matches_agent(&first, name) { continue }
        }
        claim(&key); return Some((full, n[..n.len() - 3].to_string()))
    }
    None
}

// ── OpenCode (also every custom / local AI): one SQLite database for all sessions, ~/.local/share/opencode/opencode.db.
pub fn opencode_db() -> PathBuf { std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| js::home().join(".local").join("share")).join("opencode").join("opencode.db") }
fn same_path(p: &str) -> String { p.replace('\\', "/").trim_end_matches('/').to_lowercase() }
pub fn opencode_has(session: &str) -> bool { open_db(&opencode_db()).ok().is_some_and(|db| db.query_row("select 1 from session where id = ?", [session], |_| Ok(())).is_ok()) }
/// One assistant message with its parts → steps not seen yet, and how the turn stands.
pub fn parse_opencode(data: &Value, parts: &[(String, Value)], seen: &mut HashSet<String>) -> Value {
    let mut out = Map::new(); let mut steps = vec![]; let mut results: Option<Vec<Value>> = None;
    let done = js::truthy(&data["time"]["completed"]); let err = &data["error"]; let mut texts = vec![];
    for (id, p) in parts {
        let mut add = |key: &str, step: Value, seen: &mut HashSet<String>| if seen.insert(key.into()) { steps.push(step) };
        let t = p["type"].as_str();
        if t == Some("reasoning") && !js::trim(&js::text(&p["text"])).is_empty() && (js::truthy(&p["time"]["end"]) || done) { add(id, json!({ "kind": "thinking", "text": clipv(&p["text"], 160) }), seen); }
        else if t == Some("tool") && p["state"]["input"].as_object().is_some_and(|o| !o.is_empty()) || t == Some("tool") && p["state"]["input"].as_array().is_some_and(|a| !a.is_empty()) || t == Some("tool") && p["state"]["input"].as_str().is_some_and(|s| !s.is_empty()) {
            add(id, tool_step(&p["tool"], &p["state"]["input"], &id.as_str().into()), seen);
            let s = p["state"]["status"].as_str();
            if matches!(s, Some("completed" | "error")) && seen.insert(format!("{id}:done")) {
                let o = if s == Some("error") { js::text(&p["state"]["error"]) } else { js::text(&p["state"]["output"]) };
                results.get_or_insert_with(Vec::new).push(json!({ "id": id, "ok": s == Some("completed"), "output": tail_of(js::trim(&o), DETAIL_MAX) }));
            }
        }
        else if t == Some("text") && !js::truthy(&p["synthetic"]) && !js::trim(&js::text(&p["text"])).is_empty() {
            let x = js::trim(&js::lit(Some(&p["text"]))).to_string(); texts.push(x.clone());
            if done && data["finish"] == "tool-calls" { add(id, json!({ "kind": "text", "text": js::cut(&x, 4000) }), seen); }
        }
    }
    if let Some(r) = results { out.insert("results".into(), r.into()); }
    if !done { out.insert("turn".into(), true.into()); }
    else if js::truthy(err) {
        out.insert("turn".into(), false.into());
        if re!(r"(?i)abort").is_match(&js::text(&err["name"])) { out.insert("interrupted".into(), true.into()); for t in &texts { steps.push(json!({ "kind": "text", "text": js::cut(t, 4000) })); } }
        else { out.insert("error".into(), true.into()); let m = if js::truthy(&err["data"]["message"]) { js::lit(Some(&err["data"]["message"])) } else if js::truthy(&err["name"]) { js::lit(Some(&err["name"])) } else { "the turn failed".into() }; out.insert("final".into(), format!("OpenCode error: {}", js::cut(js::trim(&m), 1000)).into()); }
    }
    else if data["finish"] == "tool-calls" { out.insert("turn".into(), true.into()); }
    else { out.insert("turn".into(), false.into()); out.insert("final".into(), texts.join("\n\n").into()); }
    let t = &data["tokens"];
    if js::truthy(t) && (js::truthy(&t["total"]) || js::truthy(&t["input"]) || js::truthy(&t["cache"]["read"])) {
        let (i, r, w) = (n0(&t["input"]), n0(&t["cache"]["read"]), n0(&t["cache"]["write"]));
        out.insert("usage".into(), json!({ "used": num(i + r + w), "cached": num(r), "fresh": num(i + w), "output": num(n0(&t["output"])), "model": js::text(&data["modelID"]), "cost": if js::truthy(&data["cost"]) { data["cost"].clone() } else { 0.into() } }));
    }
    let mut m = Map::new(); m.insert("steps".into(), steps.into()); m.extend(out); m.into()
}
fn parts_of(db: &rusqlite::Connection, message: &str) -> Vec<(String, Value)> {
    let Ok(mut q) = db.prepare("select id, data from part where message_id = ? order by time_created, id") else { return vec![] };
    q.query_map([message], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map(|rows| rows.flatten().filter_map(|(id, d)| Some((id, serde_json::from_str(&d).ok()?))).collect()).unwrap_or_default()
}

/// What the newest lines of a transcript say about the context, for an agent that just resumed.
fn last_usage(provider: &str, file: &Path, meter: &mut super::task_usage::Meter) -> Option<Value> {
    let text = tail_text(file, 400000)?;
    // Prime duplicate detection and turn metadata without charging historical usage.
    let mut last = None;
    for l in text.lines() {
        if !re!(r#""usage"|token_count|turn_context"#).is_match(l) { continue }
        let Ok(o) = serde_json::from_str::<Value>(l) else { continue };
        if provider == "codex" { meter.context(&o); }
        let e = if provider == "claude" { parse_claude(&o) } else { parse_codex(&o) };
        if !e["usage"].is_null() { let _ = meter.observe(provider=="claude", &o, 0); last = Some(e["usage"].clone()); }
    }
    last
}

/// What a watcher saw since it was last asked.
#[derive(Debug, Clone)]
pub enum Seen { Sample(super::task_usage::Sample), Event(Value), Session(String), Usage(Value), Live(Value) }
impl Seen { pub fn json(&self) -> Value { match self { Seen::Sample(s) => json!({"sampleAt":s.at}), Seen::Event(v) => json!({ "event": v }), Seen::Session(s) => json!({ "session": s }), Seen::Usage(v) => json!({ "usage": v }), Seen::Live(v) => json!({ "live": v }) } } }
enum Kind { Lines { claude: bool, file: Option<PathBuf>, pos: Option<u64>, rest: Vec<u8>, searched_at: i64 }, Agy { file: Option<PathBuf>, last: Option<i64>, ended_at: i64, sig: String, read_at: i64, last_usage: String, memo: Memo }, Open { id: Option<String>, from: Option<i64>, sig: String, read_at: i64, states: HashMap<String, (HashSet<String>, bool, bool)> }, Nothing }
/// Follows one agent's transcript. `tick` reads what is new (the engine calls it every second or so); `stop` lets go of it.
pub struct Watch { meter: super::task_usage::Meter, kind: Kind, cwd: String, session: Option<String>, name: String, account_dir: Option<String>, since: i64, live: bool }
impl Watch {
    pub fn new(provider: &str, cwd: &str, session: Option<&str>, name: &str, account_dir: Option<&str>, live: bool) -> Self {
        let session = session.filter(|s| !s.is_empty()).map(String::from); let account = account_dir.filter(|s| !s.is_empty()).map(String::from);
        let kind = match provider {
            "antigravity" => { let file = session.as_ref().map(|s| agy_file(s, account.as_deref())); if let Some(f) = &file { claim(&f.to_string_lossy()); } Kind::Agy { file, last: None, ended_at: -1, sig: String::new(), read_at: 0, last_usage: String::new(), memo: Memo::default() } }
            p if p == "opencode" || p == "local" || p.starts_with("local:") => { if let Some(s) = &session { claim(&format!("opencode:{s}")); } Kind::Open { id: session.clone(), from: if session.is_some() { None } else { Some(0) }, sig: String::new(), read_at: 0, states: HashMap::new() } }
            "claude" if session.is_some() => Kind::Lines { claude: true, file: None, pos: None, rest: vec![], searched_at: 0 },
            "codex" => Kind::Lines { claude: false, file: None, pos: None, rest: vec![], searched_at: 0 },
            _ => Kind::Nothing,
        };
        Self { meter: Default::default(), kind, cwd: cwd.into(), session, name: name.into(), account_dir: account, since: js::now(), live }
    }
    pub fn tick(&mut self) -> Vec<Seen> { let mut out = vec![]; let _ = self.read(&mut out); out }
    fn read(&mut self, out: &mut Vec<Seen>) -> Option<()> {
        let acc = self.account_dir.clone(); let acc = acc.as_deref();
        match &mut self.kind {
            Kind::Nothing => None,
            Kind::Lines { claude, file, pos, rest, searched_at } => {
                if file.is_none() && *claude { *file = Some(claude_file(&self.cwd, self.session.as_deref().unwrap_or(""), acc)); }
                if file.is_none() && let Some(s) = &self.session && js::now() - *searched_at > 4000 { *searched_at = js::now(); *file = codex_file(s, acc); }
                if file.is_none() && self.session.is_none() && let Some((f, id)) = new_codex_file(&self.cwd, self.since, acc) { *file = Some(f); *pos = Some(0); self.session = Some(id.clone()); out.push(Seen::Session(id)); }
                let path = file.clone()?;
                let size = match fs::metadata(&path) { Ok(m) => m.len(), Err(_) => { if pos.is_none() && *claude { *pos = Some(0); } if !*claude { *file = None; } return None } };
                let Some(at) = *pos else {
                    *pos = Some(size);
                    if let Some(u) = last_usage(if *claude { "claude" } else { "codex" }, &path, &mut self.meter) { out.push(Seen::Usage(u)); }
                    if self.live && *claude && let Some(l) = last_live(&path) { out.push(Seen::Live(l)); }
                    return None
                };
                let at = if size < at { rest.clear(); self.meter = Default::default(); 0 } else { at }; if size == at { *pos = Some(at); return None }
                let mut f = fs::File::open(&path).ok()?; f.seek(SeekFrom::Start(at)).ok()?; let mut buf = vec![0; (size - at) as usize]; f.read_exact(&mut buf).ok()?; *pos = Some(size);
                // Only whole lines become text: the file may end in the middle of a letter that takes several bytes.
                rest.append(&mut buf); let Some(end) = rest.iter().rposition(|b| *b == b'\n') else { return Some(()) }; let tail = rest.split_off(end + 1); let whole = std::mem::replace(rest, tail); let text = String::from_utf8_lossy(&whole);
                for line in text.split('\n') {
                    if js::trim(line).is_empty() { continue } let Ok(o) = serde_json::from_str::<Value>(line) else { continue };
                    if !*claude { self.meter.context(&o); }
                    if self.live && *claude && let Some(l) = claude_live(&o) { out.push(Seen::Live(l)); }
                    let e = if *claude { parse_claude(&o) } else { parse_codex(&o) };
                    if !e["usage"].is_null() {
                        if let Some(sample) = self.meter.observe(*claude, &o, self.since) { out.push(Seen::Sample(sample)); }
                        out.push(Seen::Usage(e["usage"].clone()));
                    }
                    if e["steps"].as_array().is_some_and(|s| !s.is_empty()) || e.get("turn").is_some() || e.get("answered").is_some() || e["results"].as_array().is_some_and(|r| !r.is_empty()) { out.push(Seen::Event(e)); }
                }
                Some(())
            }
            Kind::Agy { file, last, ended_at, sig, read_at, last_usage, memo } => {
                if file.is_none() { let (f, id) = new_agy_db(&self.cwd, self.since, &self.name, acc, memo)?; *file = Some(f); *last = Some(-1); out.push(Seen::Session(id)); }
                let path = file.clone()?;
                let m = fs::metadata(&path).ok()?; let mut now = format!("{}:{}", ms(m.modified()), m.len());
                if let Ok(w) = fs::metadata(format!("{}-wal", path.display())) { now += &format!(":{}:{}", ms(w.modified()), w.len()); }
                if now == *sig && js::now() - *read_at < 5000 { return None }
                *sig = now; *read_at = js::now();
                let db = open_db(&path).ok()?;
                if let Some(u) = agy_usage(&db) { let s = u.to_string(); if s != *last_usage { *last_usage = s; out.push(Seen::Usage(u)); } }
                let Some(from) = *last else { *last = Some(db.query_row("select coalesce(max(idx), -1) from steps", [], |r| r.get::<_, i64>(0)).ok()?); return None };
                let rows: Vec<(i64, i64, i64, Option<Vec<u8>>)> = { let mut q = db.prepare("select idx, step_type, status, step_payload from steps where idx > ? order by idx").ok()?; q.query_map([from], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).ok()?.flatten().collect() };
                let count = rows.len();
                for (i, (idx, kind, status, payload)) in rows.into_iter().enumerate() {
                    if kind == 15 && status != 3 && !AGY_ENDED.contains(&status) && i == count - 1 { sig.clear(); break }
                    *last = Some(idx); let Some(p) = payload.filter(|p| !p.is_empty()) else { continue };
                    let e = parse_agy_step(kind, &p, status); if e["steps"].as_array().is_some_and(|s| !s.is_empty()) || e.get("turn").is_some() { out.push(Seen::Event(e)); }
                }
                if let Ok((idx, kind, status)) = db.query_row("select idx, step_type, status from steps order by idx desc limit 1", [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)))
                    && kind == 132 && AGY_ENDED.contains(&status) && idx != *ended_at { *ended_at = idx; out.push(Seen::Event(json!({ "steps": [], "turn": false }))); }
                Some(())
            }
            Kind::Open { id, from, sig, read_at, states } => {
                let file = opencode_db(); let m = fs::metadata(&file).ok()?; let mut now = format!("{}:{}", ms(m.modified()), m.len());
                if let Ok(w) = fs::metadata(format!("{}-wal", file.display())) { now += &format!(":{}:{}", ms(w.modified()), w.len()); }
                if now == *sig && js::now() - *read_at < 5000 { return None }
                *sig = now; *read_at = js::now();
                let db = open_db(&file).ok()?;
                if id.is_none() {
                    let sessions: Vec<(String, String)> = { let mut q = db.prepare("select id, directory from session where time_created >= ? and parent_id is null order by time_created").ok()?; q.query_map([self.since - 2000], |r| Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default()))).ok()?.flatten().collect() };
                    for (s, d) in sessions {
                        if claimed(&format!("opencode:{s}")) || same_path(&d) != same_path(&js::full(&self.cwd)) { continue }
                        let Ok(first) = db.query_row("select p.data from part p join message m on m.id = p.message_id where p.session_id = ? and json_extract(m.data, '$.role') = 'user' order by p.time_created limit 1", [&s], |r| r.get::<_, String>(0)) else { continue };
                        if !self.name.is_empty() && !agy_matches_agent(first.as_bytes(), &self.name) { continue }
                        claim(&format!("opencode:{s}")); *id = Some(s.clone()); out.push(Seen::Session(s)); break
                    }
                }
                let sid = id.clone()?;
                if from.is_none() { let t: Option<i64> = db.query_row("select max(time_created) from message where session_id = ?", [&sid], |r| r.get(0)).ok().flatten(); *from = Some(t.unwrap_or(0) + 1); }
                let last: Vec<String> = { let mut q = db.prepare("select data from message where session_id = ? and json_extract(data, '$.role') = 'assistant' order by time_created desc limit 12").ok()?; q.query_map([&sid], |r| r.get(0)).ok()?.flatten().collect() };
                for d in last { let d: Value = serde_json::from_str(&d).ok()?; let u = parse_opencode(&d, &[], &mut HashSet::new()); if !u["usage"].is_null() { out.push(Seen::Usage(u["usage"].clone())); break } }
                let msgs: Vec<(String, String)> = { let mut q = db.prepare("select id, data from message where session_id = ? and time_created >= ? order by time_created").ok()?; q.query_map(rusqlite::params![sid, from.unwrap_or(0)], |r| Ok((r.get(0)?, r.get(1)?))).ok()?.flatten().collect() };
                for (mid, data) in msgs {
                    let Ok(d) = serde_json::from_str::<Value>(&data) else { continue };
                    let st = states.entry(mid.clone()).or_insert_with(|| (HashSet::new(), false, false));
                    if d["role"] == "user" { if !st.2 { st.2 = true; out.push(Seen::Event(json!({ "steps": [], "turn": true }))); } continue }
                    if st.1 { continue }
                    let parts = parts_of(&db, &mid); let e = parse_opencode(&d, &parts, &mut st.0);
                    if js::truthy(&d["time"]["completed"]) { st.1 = true; }
                    if e["steps"].as_array().is_some_and(|s| !s.is_empty()) || e["results"].as_array().is_some_and(|r| !r.is_empty()) || st.1 { out.push(Seen::Event(e)); }
                }
                Some(())
            }
        }
    }
    /// The session it follows now (a new Codex, Antigravity or OpenCode session gets its id on the way).
    pub fn session(&self) -> Option<&str> { self.session.as_deref() }
    pub fn stop(&mut self) {
        match &self.kind { Kind::Lines { file: Some(f), .. } | Kind::Agy { file: Some(f), .. } => unclaim(&f.to_string_lossy()), Kind::Open { id: Some(s), .. } => unclaim(&format!("opencode:{s}")), _ => {} }
        self.kind = Kind::Nothing;
    }
}

/// Keys that answer Claude's AskUserQuestion menu, one group per question. answers: [{ picks: [0-based], other? }] in question order.
pub fn question_keys(questions: &[Value], answers: &[Value]) -> anyhow::Result<Vec<Vec<String>>> {
    const DOWN: &str = "\x1b[B";
    questions.iter().enumerate().map(|(i, q)| {
        let a = answers.get(i).filter(|a| js::truthy(a)).cloned().unwrap_or_else(|| json!({})); let n = q["options"].as_array().map_or(0, Vec::len);
        let mut picks: Vec<usize> = vec![];
        for p in a["picks"].as_array().into_iter().flatten() { let x = super::small::number(p); if x.fract() == 0. && x >= 0. && (x as usize) < n && !picks.contains(&(x as usize)) { picks.push(x as usize); } }
        let other = js::trim(&re!(r"[\r\n\t\x1b]+").replace_all(&js::text(&a["other"]), " ")).to_string();
        let label = if js::truthy(&q["header"]) { js::lit(Some(&q["header"])) } else { js::lit(Some(&q["question"])) };
        let downs = |k: usize| vec![DOWN.to_string(); k];
        if !js::truthy(&q["multiSelect"]) {
            if !other.is_empty() { let mut v = downs(n); v.push(other); v.push("\r".into()); return Ok(v) }
            if picks.is_empty() { anyhow::bail!("Pick an answer for \"{label}\".") }
            return Ok(vec![(picks[0] + 1).to_string()])
        }
        if picks.is_empty() && other.is_empty() { anyhow::bail!("Pick at least one answer for \"{label}\".") }
        let mut v: Vec<String> = picks.iter().map(|p| (p + 1).to_string()).collect();
        if !other.is_empty() { v.extend(downs(n)); v.push(other); v.push(DOWN.into()); } else { v.extend(downs(n + 1)); }
        v.push("\r".into()); Ok(v)
    }).collect()
}

/// Recent transcript steps for one agent, without a watcher.
pub fn read_steps(provider: &str, cwd: &str, session: &str, account_dir: Option<&str>, limit: usize) -> Vec<Value> {
    let mut out = vec![];
    let push = |out: &mut Vec<Value>, mut s: Value, time: &Value| { if js::truthy(time) && let Some(m) = s.as_object_mut() { m.insert("time".into(), time.clone()); } out.push(s) };
    let local = provider == "opencode" || provider == "local" || provider.starts_with("local:");
    if (provider == "claude" || provider == "codex") && !session.is_empty() {
        let file = if provider == "claude" { (!cwd.is_empty()).then(|| claude_file(cwd, session, account_dir)) } else { codex_file(session, account_dir) };
        let Some(file) = file.filter(|f| f.exists()) else { return out };
        const TAIL: u64 = 2 * 1024 * 1024; let size = fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        let Some(text) = tail_text(&file, TAIL) else { return out }; let mut ls: Vec<&str> = text.split('\n').collect(); if size > TAIL && !ls.is_empty() { ls.remove(0); }
        for line in ls {
            if js::trim(line).is_empty() { continue } let Ok(o) = serde_json::from_str::<Value>(line) else { continue };
            let e = if provider == "claude" { parse_claude(&o) } else { parse_codex(&o) };
            for s in e["steps"].as_array().cloned().unwrap_or_default() { push(&mut out, s, &o["timestamp"]); }
        }
    } else if provider == "antigravity" && !session.is_empty() {
        let file = agy_file(session, account_dir); if !file.exists() { return out }
        let Ok(db) = open_db(&file) else { return out };
        let rows: Vec<(i64, i64, Option<Vec<u8>>)> = db.prepare("select step_type, status, step_payload from steps order by idx").and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|r| r.flatten().collect())).unwrap_or_default();
        for (kind, status, payload) in rows { let Some(p) = payload.filter(|p| !p.is_empty()) else { continue }; for s in parse_agy_step(kind, &p, status)["steps"].as_array().cloned().unwrap_or_default() { push(&mut out, s, &Value::Null); } }
    } else if local && !session.is_empty() {
        let file = opencode_db(); if !file.exists() { return out }
        let Ok(db) = open_db(&file) else { return out }; let mut seen = HashSet::new();
        let msgs: Vec<(String, Option<i64>, String)> = db.prepare("select id, time_created, data from message where session_id = ? order by time_created").and_then(|mut q| q.query_map([session], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|r| r.flatten().collect())).unwrap_or_default();
        for (id, t, data) in msgs {
            let Ok(d) = serde_json::from_str::<Value>(&data) else { continue }; if d["role"] == "user" { continue }
            let e = parse_opencode(&d, &parts_of(&db, &id), &mut seen);
            let time = t.filter(|t| *t != 0).map(|t| Value::from(js::iso(t))).unwrap_or(Value::Null);
            for s in e["steps"].as_array().cloned().unwrap_or_default() { push(&mut out, s, &time); }
        }
    }
    let keep = limit.max(1); if out.len() > keep { out.drain(..out.len() - keep); }
    out
}
#[test]
fn provider_usage_keeps_cache_writes_separate() {
    let event = parse_claude(&json!({"type":"assistant","message":{"model":"test","content":[],
        "usage":{"input_tokens":11,"cache_creation_input_tokens":5,"cache_read_input_tokens":24,"output_tokens":7,"private":"ignored"}}}));
    let u = &event["usage"];
    assert_eq!(u, &json!({"model":"test","used":40,"fresh":16,"uncachedInput":11,"cacheWrite":5,"cached":24,"output":7}));
    let event = parse_codex(&json!({"type":"event_msg","payload":{"type":"token_count",
        "info":{"last_token_usage":{"input_tokens":40,"cached_input_tokens":24,"output_tokens":7}}}}));
    assert_eq!(event["usage"]["fresh"], 16);
    assert!(event["usage"]["cacheWrite"].is_null());
}

#[test]
fn watch_counts_new_worker_events_once_without_rebilling_history() {
    use std::io::Write;
    for provider in ["claude", "codex"] {
        let dir = std::env::temp_dir().join(js::uuid());
        let base = dir.to_str().unwrap();
        let file = if provider == "claude" {
            claude_file(base, "trial", Some(base))
        } else {
            dir.join("sessions/2026/01/01/trial.jsonl")
        };
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let event = |id: u64| if provider == "claude" {
            json!({"timestamp":js::iso(js::now()),"type":"assistant","message":{"id":id.to_string(),"model":"test",
                "content":[],"usage":{"input_tokens":5,"output_tokens":2}}})
        } else {
            json!({"timestamp":js::iso(js::now()),"type":"event_msg","payload":{"type":"token_count","info":{
                "total_token_usage":{"total_tokens":id*7},"last_token_usage":{"input_tokens":5,"cached_input_tokens":1,"output_tokens":2}}}})
        };
        let mut f = fs::File::create(&file).unwrap();
        writeln!(f,"{}",event(1)).unwrap();
        let mut watch = Watch::new(provider,base,Some("trial"),"worker",Some(base),false);
        let count = |events: Vec<Seen>| events.iter().filter(|e| matches!(e, Seen::Sample(_))).count();
        assert_eq!(count(watch.tick()),0);
        let row = event(2);
        writeln!(f,"{row}").unwrap();
        writeln!(f,"{row}").unwrap();
        assert_eq!(count(watch.tick()),1, "{provider}");
        assert_eq!(count(watch.tick()),0);
        let mut restarted = Watch::new(provider,base,Some("trial"),"worker",Some(base),false);
        assert_eq!(count(restarted.tick()),0);
        writeln!(f,"{}",event(2)).unwrap();
        writeln!(f,"{}",event(3)).unwrap();
        assert_eq!(count(restarted.tick()),1, "{provider}");
        drop(f);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_letter_written_in_two_parts_stays_whole() {
    use std::io::Write;
    let dir = std::env::temp_dir().join(js::uuid()); let base = dir.to_str().unwrap(); let file = claude_file(base, "s", Some(base)); fs::create_dir_all(file.parent().unwrap()).unwrap(); fs::write(&file, "").unwrap();
    let mut w = Watch::new("claude", base, Some("s"), "boss", Some(base), true); w.tick();
    let line = format!("{}\n", json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "çalışıyor" }] } })); let cut = line.find('ş').unwrap() + 1;
    let mut f = fs::OpenOptions::new().append(true).open(&file).unwrap(); f.write_all(&line.as_bytes()[..cut]).unwrap(); let first = w.tick(); f.write_all(&line.as_bytes()[cut..]).unwrap(); let second = w.tick(); let _ = fs::remove_dir_all(&dir);
    let said: Vec<String> = first.iter().chain(&second).filter_map(|s| if let Seen::Event(e) = s { e["steps"][0]["text"].as_str().map(String::from) } else { None }).collect(); assert_eq!(said, ["çalışıyor"]);
}
#[cfg(test)] mod turns {
    #[test] fn a_summary_claude_makes_by_itself_does_not_end_the_turn() {
        let l = |by: &str| super::parse_claude(&serde_json::json!({ "type": "system", "subtype": "compact_boundary", "compactMetadata": { "trigger": by } }));
        assert!(l("auto").get("turn").is_none()); assert_eq!(l("manual")["turn"], false);
    }
}
