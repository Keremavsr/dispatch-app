//! Reads from an agent's terminal whether it waits for somebody: a trust menu, an approval, a login, a question, a limit. Only complete,
//! known menus count; text that merely speaks of trust, approvals or logins held queues and flooded leads with notices.
use super::js::{self, trim, truthy};
use regex::Regex;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::{LazyLock, Mutex}};

/// A pattern by its text, compiled once. \b counts plain letters only, as the JavaScript patterns did.
fn re(p: &'static str) -> Regex { static ALL: LazyLock<Mutex<HashMap<&str, Regex>>> = LazyLock::new(Default::default); ALL.lock().unwrap().entry(p).or_insert_with(|| Regex::new(&p.replace(r"\b", r"(?-u:\b)").replace(r"\d", "[0-9]")).expect(p)).clone() }
fn has(t: &str, p: &'static str) -> bool { re(p).is_match(t) }
const ASKS: &str = r"(?:do you want to|would you like to) (?:proceed|run|make|create|allow|apply|delete|overwrite|execute|write|edit)[^?]{0,200}\?|allow (?:execution|this|command|tool)[^?]{0,200}\?|apply this change\?";
/// Terminal text without its colours and cursor moves.
fn plain(t: &str, also: Option<&'static str>) -> String { let t = re(r"\x1b\[\d*C").replace_all(t, " "); let t = re(r"\x1b\[[0-9;?]*[ -/]*[@-~]").replace_all(&t, ""); let t = re(r"\x1b\][^\x07]*(?:\x07|\x1b\\)").replace_all(&t, ""); match also { Some(p) => re(p).replace_all(&t, " ").into_owned(), None => t.into_owned() } }
fn one_space(t: &str) -> String { re(r"[\s\x{FEFF}]+").replace_all(t, " ").into_owned() }
pub fn normalize(t: &str) -> String { one_space(&plain(t, None)).to_lowercase() }

/// The programs' own approval menus: a question and numbered Yes / No choices.
pub fn approval_prompt(t: &str) -> bool {
    let Some(m) = re(ASKS).find(t) else { return false };
    // Codex prints the whole command between the question and the choices: a long script runs past 1200 characters.
    let rest = js::cut(&t[m.start()..], 4000); has(&rest, r"\b1\.\s*yes\b") && has(&rest, r"\b[2-4]\.\s*no\b|\bno,? (?:and )?(?:tell|suggest)|\bno \((?:esc|n)\)")
}
/// What a piece of terminal text says once spinners and running clocks are gone. A stuck program repaints the same line for ever: the
/// same key again and again. Anything new gives a new key, which is progress.
pub fn progress_key(data: &str) -> String {
    let t = normalize(data); let t = re(r"[⠀-⣿✢-✽·…●◐-◓∙*•]").replace_all(&t, ""); let t = re(r"\b\d+h\b|\b\d+m\b|\b\d+(?:\.\d+)?s\b").replace_all(&t, ""); re(r"[^a-z0-9]+").replace_all(&t, " ").trim().into()
}
/// Once an agent has worked, its replies often mention logins: from then on only the program's real logged-out screen counts.
fn sign_in(t: &str, provider: &str, had_turn: bool) -> bool {
    if !had_turn { return (provider == "copilot" && has(t, r"github credential authority error|run the '/login' command")) || has(t, r"select login method|sign[ -]?in with|(?:sign|log)[ -]?in to continue|please (?:sign|log)[ -]?in|not (?:logged|signed) in|waiting for authentication|authentication required|run /login|notlogin") }
    match provider {
        "claude" => has(t, r"invalid api key\s*(?:·|[^a-z0-9_])*\s*(?:please )?run /login") || (has(t, "select login method") && has(t, r"1\.\s*claude account")),
        "codex" => (has(t, "sign in with chatgpt") && has(t, r"(?:device code|api key|1\.\s*sign in)")) || has(t, r#"please run ['"`]?codex login['"`]?"#),
        _ => false,
    }
}
/// The form Claude Code shows when a plugin asks for input.
fn plugin_question(t: &str) -> bool { has(t, r#"mcp server ["“][^"”\n]{1,80}["”] requests your input"#) && t.contains("esc to cancel") && (has(t, r"accept\s+decline") || t.contains("↑/↓ to navigate")) }
/// Claude's question menu (2.1.35x) on its screen: the line "Ask", numbered answers, and the keys on the very last line. Talk about such a
/// menu has other lines below it.
pub fn claude_asks(lines: &[String]) -> bool {
    let l: Vec<&str> = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect(); let Some(a) = l.iter().rposition(|l| has(l, r"^Ask(?:\s+·)?\s+\S")) else { return false };
    let keys = l[l.len().saturating_sub(3)..].join(" "); l[l.len() - 1].ends_with("esc to cancel") && keys.contains("↑/↓ to navigate") && l[a..].iter().any(|l| has(l, r"^(?:[❯>]\s*)?1\.\s"))
}
/// The last step of several questions, or of several choices: Enter sends the answers.
pub fn claude_review(lines: &[String]) -> bool { claude_asks(lines) && lines.iter().any(|l| has(l, r"^\s*[❯>]\s*1\.\s*Submit answers\s*$")) }
/// What the agent waits for, if anything.
pub fn from(text: &str, provider: &str, had_turn: bool) -> Option<&'static str> {
    // Antigravity greets with this and then signs in by itself; a real logout makes it quit.
    let t = normalize(text).replace("you are currently not signed in", "");
    if has(&t, r"trust (?:the files in )?this (?:folder|workspace|directory|project)\?|yes, i trust this folder|accessing\s*workspace.*safety\s*check") { return Some("Trust folder") }
    if (t.contains("chat about this") && t.contains("enter to select") && t.contains("arrow keys to navigate")) || has(&t, r"ready to submit your answers\?|review your answers(?s:.*)submit answers") { return Some("Question") }
    if plugin_question(&t) { return Some("Plugin question") } if sign_in(&t, provider, had_turn) { return Some("Sign in") } if approval_prompt(&t) { return Some("Approve command") }
    has(&t, r"(?:rate limit|usage limit|quota).{0,80}(?:reached|exceeded|exhausted|try again)|(?:reached|exceeded|exhausted).{0,80}(?:rate limit|usage limit|quota)|too many requests|(?:hit|reached) your (?:usage|rate) limit").then_some("Limit reached")
}
/// These wait for a key: nothing may be pasted into them. Anything else is only shown.
pub const BLOCKING: [&str; 5] = ["Trust folder", "Sign in", "Approve command", "Question", "Plugin question"];
/// An old notice must not hold the queue for ever once the program is back at its prompt. Only a login can be proven old by the
/// conversation file: tool steps are written before their approval menu shows.
pub fn should_clear(attention: &str, turn: Option<bool>, has_steps: bool, codex: &str) -> bool { !attention.is_empty() && (turn == Some(false) || codex == "idle" || codex == "done" || (attention == "Sign in" && (turn == Some(true) || has_steps || codex == "working"))) }
/// Menus with one safe answer: Codex keeps its model, the feedback survey is skipped.
pub fn nudge_answer(provider: &str, text: &str) -> Option<&'static str> {
    let t = normalize(text); if provider == "codex" && t.contains("approaching rate limits") && has(&t, r"1\.\s*switch to") && has(&t, r"2\.\s*keep current model") { return Some("\x1b[B\r") }
    (["antigravity", "gemini"].contains(&provider) && has(&t, "how.s the cli experience") && has(&t, r"\[0\]\s*skip")).then_some("0")
}
pub fn trust_answer(provider: &str, text: &str) -> Option<&'static str> {
    let t = normalize(text); let files = t.contains("do you trust the files in this folder?");
    let yes = match provider {
        "claude" | "antigravity" => t.contains("yes, i trust this folder") && t.contains("no, exit"),
        "codex" => t.contains("trust this folder?") && has(&t, r"1\.\s*trust and continue") && has(&t, r"2\.\s*(?:quit|back to agent command center|keep current directory)"),
        "qoder" => files && has(&t, r"1\.\s*trust folder") && has(&t, r"2\.\s*don.t trust and exit"),
        // Enter takes 1: trusted for this session only.
        "copilot" => files && has(&t, r"1\.\s*yes\b") && has(&t, r"2\.\s*yes, and remember this folder") && has(&t, r"3\.\s*no\b"),
        "gemini" => files && has(&t, r"1\.\s*trust folder") && has(&t, r"2\.\s*trust parent folder") && has(&t, r"3\.\s*don.t trust"),
        _ => false,
    };
    yes.then_some(if provider == "claude" { "\x1b[B\r" } else { "\r" })
}
/// What an approval asks, readable on a phone: the command before the question, and the question.
pub fn approval_summary(text: &str) -> String {
    static ANY: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){ASKS}")).unwrap()); let t = one_space(&plain(text, Some("[─-╿▀-▟]"))); let Some(m) = ANY.find_iter(&t).last() else { return String::new() };
    let before = js::last(&t[..m.start()], 300); let before = re(r"[❯›●]|\(esc\)").split(before).last().map(trim).unwrap_or("").to_string(); js::last(&format!("{before}{}{}", if before.is_empty() { "" } else { "\n" }, trim(m.as_str())), 400).into()
}

/// A plugin's form read from the screen: its title, words and fields, and whether all of it was seen.
pub fn parse_plugin_question(text: &str) -> Option<Value> {
    let t = re(r"\x1b\[(\d+);(\d+)H").replace_all(text, "\n"); let t = plain(&t, None); let boxes = re("[─-╿]"); let lines: Vec<String> = t.split(['\r', '\n']).map(|l| trim(&boxes.replace_all(l, " ")).to_string()).filter(|l| !l.is_empty() && l != "●").collect();
    let head = re(r#"(?i)^MCP server ["“]([^"”\n]{1,80})["”] requests your input$"#); let start = lines.iter().rposition(|l| head.is_match(l))?; let server = trim(&head.captures(&lines[start])?[1]).to_string();
    let (mut words, mut fields, mut more, mut down, mut closed) = (vec![], Vec::<Value>::new(), false, 0f64, false);
    for line in &lines[start + 1..] {
        if has(line, r"(?i)^(?:>\s*)?Accept\b") || has(line, r"(?i)^Esc to cancel\b") { break }
        if let Some(m) = re(r"(?i)^([↑↓])\s+(\d+)\s+more$").captures(line) { more = true; if &m[1] == "↓" { down += m[2].parse().unwrap_or(0.); } continue }
        if let Some(m) = re(r"^(?:>\s*)?(√\s*)?(\*\s*)?([^:\n]{1,80}):\s*(.*)$").captures(line) {
            let (set, must, label, raw) = (m.get(1).is_some(), m.get(2).is_some(), trim(&m[3]), trim(&m[4]));
            if (!raw.is_empty() || set || must) && (fields.is_empty() || set || must || has(raw, r"(?i)^(?:not set|type something…|\[[ ×x]\]|▸|-?\d)") || has(label, r"(?i)\b(?:string|boolean|integer|number|enum)\b")) {
                let unset = has(raw, r"(?i)^(?:not set|type something…)$"); let mut kind = "text"; let mut value = json!(if unset { "" } else { raw });
                if has(raw, r"(?i)^\[[ ×x]\]$") || (unset && has(label, r"(?i)\bboolean\b")) { kind = "boolean"; value = has(raw, r"(?i)^\[[×x]\]$").into(); } else if let Some(r) = raw.strip_prefix('▸') { kind = "enum"; value = trim(r).into(); closed = true; } else if has(label, r"(?i)\b(?:integer|number)\b") || (set && has(raw, r"^-?\d+(?:\.\d+)?$")) { kind = "number"; }
                fields.push(json!({ "label": label, "description": "", "kind": kind, "required": must, "hasValue": set, "value": value })); continue
            }
        }
        match fields.last_mut() { None => words.push(line.clone()), Some(f) if f["description"] == "" => { f["description"] = line.as_str().into(); if f["kind"] == "text" && f["hasValue"] == false && has(line, r"(?i)\bboolean\b") { f["kind"] = "boolean".into(); f["value"] = false.into(); } } _ => {} }
    }
    let n = fields.len(); Some(json!({ "server": server, "title": lines[start], "message": words.join(" "), "parseable": n > 0 && !more && !closed, "totalFields": n as u64 + down as u64, "fields": fields }))
}
/// The keys that answer the form from its first field on.
pub fn plugin_question_keys(q: &Value, answer: &Value) -> String {
    const DOWN: &str = "\x1b[B"; if answer["action"] == "decline" { return "\x1b".into() } let values = &answer["values"]; if !truthy(&q["parseable"]) || !truthy(values) { return DOWN.repeat(q["totalFields"].as_u64().unwrap_or(0) as usize) + "\r" }
    let mut keys = String::new(); let say = |v: &Value| if v.is_null() { String::new() } else { js::lit(Some(v)) };
    for (i, f) in q["fields"].as_array().into_iter().flatten().enumerate() {
        if let Some(next) = values.get(i.to_string()).or_else(|| values.get(i)) {
            if f["kind"] == "boolean" { if truthy(next) != truthy(&f["value"]) { keys.push(' '); } } else { let s = re(r"[\r\n\t\x1b]+").replace_all(&say(next), " ").into_owned(); let s = trim(&s); if s != say(&f["value"]) { if truthy(&f["hasValue"]) { keys.push('\x7f'); } keys.push_str(s); } }
        } keys.push_str(DOWN);
    } keys + "\r"
}

#[cfg(test)] mod claude_question {
    fn l(t: &str) -> Vec<String> { t.lines().map(String::from).collect() }
    const ONE: &str = "────────\n  Ask  Hesap köprüsü   Başlangıç   Submit\n\n  │ Nasıl davransın?\n  > 1. Hepsini bağla\n       Önerilen.\n    2. Type something else\n\n  ↑/↓ to navigate · ←/→ to switch · enter to select · esc to cancel\n";
    #[test] fn its_menu_is_seen() {
        assert!(super::claude_asks(&l(ONE))); assert!(super::claude_asks(&l("  Ask · Renk\n\n  Hangi renk?\n  ❯ 1. Mavi\n    2. Type something else\n\n  ↑/↓ to navigate · enter to select · esc to cancel")));
        assert!(super::claude_asks(&l("  Ask  Renk ✔   Boy   Submit\n  Hangi boy?\n    1. Kucuk\n  ❯ 2. Mor\n  ↑/↓ to navigate · enter to submit · ctrl+g to edit in Notepad · esc to cancel"))); assert!(!super::claude_review(&l(ONE)));
    }
    #[test] fn the_last_step_is_seen() { let t = "  Ask  Renk ✔   Boy ✔   Submit\n  Renk:  Mavi\n  ❯ 1. Submit answers\n    2. Cancel\n  ↑/↓ to navigate · ←/→ to switch · enter to select · esc to cancel"; assert!(super::claude_review(&l(t))); }
    #[test] fn talk_about_one_is_not_one() { assert!(!super::claude_asks(&l(&format!("{ONE}\n● Düzelttim.\n────\n❯ \n────\n  ⏵⏵ bypass permissions on")))); }
}
