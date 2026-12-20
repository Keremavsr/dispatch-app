//! Telegram in a project tab: messages from the phone for this project, replies going back, command approvals and questions on
//! the phone, and the agents' `dispatch telegram` commands.
use super::{attention, engine::{Engine, now}, engine_agent::{Agent, TgApproval}, js, screen};
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

fn s(v: &Value) -> String { js::text(v) }
fn bg(f: impl FnOnce() + Send + 'static) { std::thread::spawn(f); }

impl Engine {
    fn tg(&self) -> Option<Arc<super::telegram::Telegram>> { self.host.telegram() }
    fn project(&self) -> String { Path::new(&self.workspace).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }
    /// Who answers Telegram in this operation: the boss unless the boss or the user handed it to another agent.
    pub fn tg_owner(&self) -> Option<String> { let o = self.operation.as_ref().map(|op| s(&op["telegramOwner"])).unwrap_or_default(); Some(if !o.is_empty() && self.saved(&o).is_some() { o } else { "boss".into() }) }
    pub fn owner(&self) -> String { self.tg_owner().unwrap_or_else(|| "boss".into()) }
    pub fn tg_connected(&self) -> bool { self.tg().is_some_and(|t| t.connected()) }
    fn tg_send(&self, text: String, buttons: Value) { if let Some(t) = self.tg() { bg(move || { let _ = t.send(&text, &buttons); }); } }
    /// Replies and Dispatch's own notices go to the phone only while a Telegram conversation with this project is going (30 min).
    pub fn tg_will_forward(&self, from: &str) -> bool { let owner = self.owner(); self.tg_connected() && now() - self.tg_waiting < 30 * 60000 && (from == owner || from == "dispatch") }
    pub fn tg_forward(&mut self, msg: &Value) {
        let from = s(&msg["from"]); if !self.tg_will_forward(&from) { return }
        let owner = self.owner(); let where_ = format!("[{}{}]", self.project(), if owner != "boss" { format!(" · {owner}") } else { String::new() });
        let (text, more) = self.tg_short(&s(&msg["text"]), js::truthy(&msg["long"])); self.tg_send(if from == owner { format!("{where_} {text}") } else { format!("{where_} Dispatch: {text}") }, more);
    }
    /// What an agent wrote, short enough for a phone; the whole of it waits behind a button.
    fn tg_short(&mut self, text: &str, long: bool) -> (String, Value) {
        if long { return (super::telegram::whole(text), Value::Null) }
        let (short, left) = super::telegram::phone(text); if !left { return (short, Value::Null) }
        let id = js::hex(6); self.tg_whole.push((id.clone(), super::telegram::whole(text))); if self.tg_whole.len() > 30 { self.tg_whole.remove(0); } (short, json!([[{ "text": "Show all", "data": format!("all:{id}") }]]))
    }
    pub fn telegram_help(&self, name: &str) -> String {
        if !self.tg_connected() { return String::new() } let owner = self.owner();
        format!("\nTelegram: the user is on their phone; {}. Messages starting with [via Telegram] come from there (files they send are listed with their paths); your reply goes back automatically. Answer those as you would text a friend: 1 to 3 short sentences in the user's language, only what they need to know. No Markdown, lists, code, file paths, commit ids, logs or technical steps unless they ask for them; details stay in Dispatch. What is longer than 500 letters is cut off. Only when the user asks for it (a long answer, details, a full list, code), start your reply with [long]: it then goes whole, as long as it needs to be; the mark is not shown. Never use it on your own. Send a file with dispatch telegram send --text \"<message>\" --file <path>; bot profile: dispatch telegram profile [--photo <jpg|png>] [--name \"<name>\"] [--description \"<text>\"] [--about \"<short text>\"].{}", if owner == name { "you answer it".to_string() } else { format!("{owner} answers it now") }, if name == "boss" { " Hand Telegram to another agent with dispatch telegram owner <agent>, back with dispatch telegram owner boss." } else { "" })
    }
    pub fn set_tg_owner(&mut self, name: &str) -> Result<String> {
        if self.saved(name).is_none() { bail!("No agent {name} in this operation.") }
        let before = self.owner();
        if let Some(op) = self.operation.as_mut() { if name == "boss" { if let Some(o) = op.as_object_mut() { o.shift_remove("telegramOwner"); } } else { op["telegramOwner"] = name.into(); } }
        self.save_operation(); let o = self.owner(); self.notify("telegram-owner", o.clone().into());
        if before != name {
            self.quiet_notes.remove(&before);
            let help = self.telegram_help(name); self.quiet_notes.insert(name.into(), format!("You now answer the user's Telegram messages.{help}"));
            if self.tg_connected() { self.tg_send(format!("[{}] Telegram is now answered by {name}.", self.project()), Value::Null); }
        }
        Ok(o)
    }
    /// Telegram was connected or cut: the boss learns it can hand Telegram over, once, with its next message.
    pub fn on_telegram_change(&mut self) {
        let on = self.tg_connected();
        if on && !self.tg_told_boss && self.processes.has("boss") { self.tg_told_boss = true; let h = self.telegram_help("boss"); self.quiet_notes.insert("boss".into(), format!("Telegram is connected now.{h}")); }
        if !on { self.tg_told_boss = false; self.quiet_notes.remove("boss"); }
    }
    /// A message from the phone for this project. `files`: what Telegram described; downloaded into .dispatch/telegram.
    pub fn telegram_in(&mut self, text: &str, files: Vec<Value>, done: impl FnOnce(&mut Engine, Result<()>) + Send + 'static) {
        let owner = self.owner();
        if self.saved(&owner).is_none() { return done(self, Err(anyhow::anyhow!("No team is open in {}. Start a chat with the boss in Dispatch first.", self.project()))) }
        if !self.processes.has(&owner) { let _ = self.agent_action(&owner, "restart"); }
        self.tg_waiting = now();
        let asking = self.agent(&owner).and_then(|a| a.question.clone());
        if let Some(q) = asking.filter(|_| files.is_empty() && !js::trim(text).is_empty()) {
            let t = js::trim(text).to_lowercase(); let p = self.project();
            if q["kind"] == "plugin" {
                if regex::Regex::new(r"^(?:accept|yes|ok)$").unwrap().is_match(&t) { return self.answer_question(&owner, json!({ "action": "accept" }), "Telegram", Box::new(move |e, r| done(e, r.map(|_| ())))) }
                if regex::Regex::new(r"^(?:decline|cancel|no)$").unwrap().is_match(&t) { return self.answer_question(&owner, json!({ "action": "decline" }), "Telegram", Box::new(move |e, r| done(e, r.map(|_| ())))) }
                self.tg_send(format!("[{p}] {owner} is waiting on a plugin form; tap Accept/Decline, reply \"accept\" / \"decline\", or answer it in Dispatch."), Value::Null); return done(self, Ok(()))
            }
            let qs = q["questions"].as_array().cloned().unwrap_or_default();
            if qs.len() > 1 { self.tg_send(format!("[{p}] {owner} asked several questions at once; answer them in Dispatch."), Value::Null); return done(self, Ok(())) }
            let ans = Self::reply_as_answer(&qs.first().cloned().unwrap_or(Value::Null), text);
            return self.answer_question(&owner, json!([ans]), "Telegram", Box::new(move |e, r| done(e, r.map(|_| ()))))
        }
        let (Some(t), me, dir, text) = (self.tg(), self.me.clone(), self.dot().join("telegram"), text.to_string()) else { return done(self, Ok(())) };
        bg(move || {
            let saved: Vec<String> = files.iter().map(|f| t.download(f, &dir).unwrap_or_else(|e| format!("(not received: {e})"))).collect();
            let body = [text, if saved.is_empty() { String::new() } else { format!("Files from the user (open them with your tools): {}", saved.join(", ")) }].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n");
            me.post(move |e| { let owner = e.owner(); e.send_message(&owner, &format!("[via Telegram: answer like a text message, 1 to 3 short sentences in plain words, no Markdown, code, paths or lists; only if this message asks for a long or detailed answer, begin with (long) in square brackets and write as much as needed] {body}"), "you", "", move |e, r| done(e, r)); });
        });
    }
    // ── Command approvals on the phone: a menu still open after 20 s (nobody at the desk) goes to Telegram with Approve / Deny.
    // Every menu of the three CLIs starts on "1. Yes": Enter approves, Esc declines. ──
    pub fn tg_approval_soon(&mut self, name: &str, a: &mut Agent) {
        if a.tg_approval.is_some() || !self.tg_connected() { return }
        let nonce = js::hex(5); let serial = a.serial; let (n, nn) = (name.to_string(), nonce.clone());
        let timer = self.later(20_000, move |e| {
            let project = e.project(); let tg = e.tg(); let me = e.me.clone();
            let Some(a) = e.agent_mut(&n).filter(|a| a.serial == serial) else { return };
            if a.tg_approval.as_ref().map(|x| &x.nonce) != Some(&nn) { return }
            if a.attention.as_deref() != Some("Approve command") { a.tg_approval = None; return }
            let sig = super::engine_agent::menu_sig(a.menu.as_ref());
            if screen::menu_kind(a.menu.as_ref()) != Some("Approve command") || (a.tg_sig == sig && now() - a.tg_sig_at < 10 * 60000) { a.tg_approval = None; return }
            a.tg_sig = sig; a.tg_sig_at = now();
            let from_menu = a.menu.as_ref().filter(|m| !m.question.is_empty()).map(|m| { let t = [m.title.clone(), m.body.clone(), m.question.clone()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n"); let u: Vec<u16> = t.encode_utf16().collect(); String::from_utf16_lossy(&u[u.len().saturating_sub(400)..]) }).filter(|x| !x.is_empty());
            let summary = from_menu.unwrap_or_else(|| { let x = attention::approval_summary(&a.prompt_buffer); if x.is_empty() { "A command waits for approval.".into() } else { x } });
            let head = format!("[{project} · {n}] needs your approval:");
            if let Some(x) = a.tg_approval.as_mut() { x.summary = summary.clone(); x.head = head.clone(); }
            let Some(t) = tg else { return }; let (n2, nn2) = (n.clone(), nn.clone());
            bg(move || { let r = t.send(&format!("{head}\n{summary}"), &json!([[{ "text": "Approve", "data": format!("ap:{nn2}:y") }, { "text": "Deny", "data": format!("ap:{nn2}:n") }]])); me.post(move |e| { let Some(a) = e.agent_mut(&n2).filter(|a| a.serial == serial) else { return }; match r { Ok(id) => if let Some(x) = a.tg_approval.as_mut().filter(|x| x.nonce == nn2) { x.message_id = Some(id); }, Err(_) => a.tg_approval = None } }); });
        });
        a.tg_approval = Some(TgApproval { nonce, summary: String::new(), head: String::new(), message_id: None, answered: false, timer: Some(timer) });
    }
    /// The menu went away. Checked again after a moment: the detection flickers while the TUI redraws.
    pub fn tg_approval_gone(&mut self, name: &str, a: &mut Agent) {
        let Some(x) = a.tg_approval.as_ref().filter(|x| !x.answered) else { return }; let (nonce, serial, n) = (x.nonce.clone(), a.serial, name.to_string());
        self.later(3000, move |e| {
            let Some(a) = e.agent(&n).filter(|a| a.serial == serial) else { return };
            if a.tg_approval.as_ref().map(|x| &x.nonce) != Some(&nonce) || a.attention.as_deref() == Some("Approve command") { return }
            let x = e.agent_mut(&n).unwrap().tg_approval.take().unwrap(); e.clear(x.timer);
            if let (Some(id), Some(t)) = (x.message_id, e.tg()) { bg(move || { t.edit(&id, &format!("{}\n{}\n\nAnswered in Dispatch.", x.head, x.summary), &Value::Null); }); }
        });
    }
    /// A button tapped on the phone: Approve / Deny on a command, Accept / Decline on a plugin form.
    pub fn telegram_button(&mut self, data: &str) -> Option<Value> {
        if let Some(id) = data.strip_prefix("all:") { return self.tg_whole.iter().find(|w| w.0 == id).map(|w| json!({ "reply": w.1 })) }
        if let Some(c) = regex::Regex::new(r"^pq:([0-9a-f]+):([ad])$").unwrap().captures(data) {
            let name = self.processes.keys().into_iter().find(|n| self.agent(n).and_then(|a| a.question.as_ref()).is_some_and(|q| q["kind"] == "plugin" && s(&q["tgNonce"]) == c[1]))?;
            let accept = &c[2] == "a"; let title = self.agent(&name).and_then(|a| a.question.as_ref()).map(|q| s(&q["title"])).filter(|t| !t.is_empty()).unwrap_or_else(|| "Plugin question".into());
            self.answer_question(&name, json!({ "action": if accept { "accept" } else { "decline" } }), "Telegram", Box::new(|_, _| {}));
            let w = if accept { "Accepted" } else { "Declined" }; return Some(json!({ "toast": w, "text": format!("{title}\n\n{w} from Telegram.") }))
        }
        let c = regex::Regex::new(r"^ap:([0-9a-f]+):([yn])$").unwrap().captures(data)?;
        let name = self.processes.keys().into_iter().find(|n| self.agent(n).and_then(|a| a.tg_approval.as_ref()).is_some_and(|x| x.nonce == c[1]))?;
        let yes = &c[2] == "y"; let a = self.agent_mut(&name).unwrap(); let x = a.tg_approval.as_mut().unwrap(); let (head, summary) = (x.head.clone(), x.summary.clone());
        if a.attention.as_deref() != Some("Approve command") || x.answered { a.tg_approval = None; return Some(json!({ "toast": "Already answered.", "text": format!("{head}\n{summary}\n\nAlready answered.") })) }
        x.answered = true; let timer = x.timer.take(); let (nonce, serial, lead) = (x.nonce.clone(), a.serial, a.enlisted_by.clone()); self.clear(timer);
        self.menu_answered(&name); self.type_keys(&name, if yes { "\r" } else { "\x1b" }, 0);
        let n = name.clone(); self.later(5000, move |e| { if let Some(a) = e.agent_mut(&n).filter(|a| a.serial == serial) && a.tg_approval.as_ref().is_some_and(|x| x.nonce == nonce) { a.tg_approval = None; } });
        let first = summary.split('\n').next().unwrap_or("").to_string();
        self.emit_message("you", &name, &format!("[via Telegram] {}: {first}", if yes { "Approved" } else { "Denied" }), "send");
        if !yes && name != "boss" { let lead = lead.filter(|l| self.processes.has(l)).or_else(|| self.processes.has("boss").then(|| "boss".to_string())); if let Some(l) = lead { self.send_message(&l, &format!("{name}: the user denied its command from Telegram ({first}). It has stopped; give it new instructions."), "dispatch", "", |_, _| {}); } }
        let w = if yes { "Approved" } else { "Denied" }; Some(json!({ "toast": w, "text": format!("{head}\n{summary}\n\n{w} from Telegram.") }))
    }
    /// One line per agent for /status on Telegram.
    pub fn team_status_lines(&self) -> Value {
        self.operation.as_ref().and_then(|o| o["agents"].as_array()).into_iter().flatten().map(|a| { let n = s(&a["name"]); let st = match self.agent(&n) { Some(p) => p.attention.as_ref().map(|x| x.to_lowercase()).unwrap_or_else(|| if self.is_working(&n) { "working".into() } else { "idle".into() }), None => "stopped".into() }; json!({ "name": n, "state": st }) }).collect::<Vec<_>>().into()
    }
    /// A question shown in the chat is asked on the phone too while a conversation from there goes on with this agent.
    pub fn tg_ask(&mut self, name: &str, ask: &Value) {
        if ask["kind"] == "menu" || !self.tg_connected() || self.owner() != name || now() - self.tg_waiting >= 30 * 60000 { return }
        let tag = format!("[{}{}]", self.project(), if name != "boss" { format!(" · {name}") } else { String::new() });
        if ask["kind"] == "plugin" {
            let fields = ask["fields"].as_array().into_iter().flatten().take(8).map(|f| { let v = &f["value"]; format!("- {}{}{}", s(&f["label"]), if js::truthy(&f["required"]) { " *" } else { "" }, if *v != json!("") && *v != json!(false) { format!(": {}", js::lit(Some(v))) } else { String::new() }) }).collect::<Vec<_>>().join("\n");
            let title = if js::truthy(&ask["title"]) { s(&ask["title"]) } else { format!("MCP server \"{}\" requests your input", if js::truthy(&ask["server"]) { s(&ask["server"]) } else { "plugin".into() }) };
            let body = [title, s(&ask["message"]), fields].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n"); let nonce = s(&ask["tgNonce"]);
            self.tg_send(format!("{tag} {name} asks:\n{body}\n\nTap Accept or Decline, or reply \"accept\" / \"decline\"."), json!([[{ "text": "Accept", "data": format!("pq:{nonce}:a") }, { "text": "Decline", "data": format!("pq:{nonce}:d") }]]));
        } else {
            let text = ask["questions"].as_array().into_iter().flatten().map(|q| format!("{}{}\n{}", s(&q["question"]), if js::truthy(&q["multiSelect"]) { " (several allowed: 1,3)" } else { "" }, q["options"].as_array().into_iter().flatten().enumerate().map(|(i, o)| format!("{}. {}{}", i + 1, s(&o["label"]), if js::truthy(&o["description"]) { format!(" ({})", js::cut(&s(&o["description"]), 90)) } else { String::new() })).collect::<Vec<_>>().join("\n"))).collect::<Vec<_>>().join("\n\n");
            self.tg_send(format!("{tag} {name} asks:\n{text}\n\nReply with a number, or write your own answer."), Value::Null);
        }
    }
    /// dispatch telegram send|owner|profile from an agent.
    pub fn handle_telegram(&mut self, msg: &Value) {
        let req: Value = serde_json::from_str(&s(&msg["text"])).unwrap_or(json!({})); let id = s(&msg["id"]); let from = s(&msg["from"]);
        let boss = ["boss", "user", "you"].contains(&from.as_str()); let owner = from == self.owner();
        let r: Result<Option<String>> = (|| {
            if req["action"] == "owner" { if !boss { bail!("Only the boss can hand Telegram to another agent.") } let a = if js::truthy(&req["agent"]) { js::lit(Some(&req["agent"])) } else { "boss".into() }; return Ok(Some(format!("Telegram is now answered by {}.", self.set_tg_owner(&a)?))) }
            if req["action"] == "profile" && !boss && !owner { bail!("Only the boss or the Telegram owner can change the bot.") }
            if req["action"] != "profile" && !boss && !owner { bail!("Only the boss or the Telegram owner can send to Telegram.") }
            Ok(None)
        })();
        let out = match r { Ok(Some(t)) => return self.reply_schedule(&id, &t), Ok(None) => (), Err(e) => return self.reply_schedule(&id, &format!("ERROR: {e}")) }; let _ = out;
        let Some(t) = self.tg() else { return self.reply_schedule(&id, "ERROR: Telegram is not connected. Connect it in Dispatch under Tools, Telegram.") };
        let ws = self.workspace.clone(); let me = self.me.clone(); let (short, more) = if req["action"] == "profile" { Default::default() } else { let t = js::text(&req["text"]); let (long, t) = super::telegram::asked_long(&t); self.tg_short(t, long) }; let has = js::truthy(&req["text"]);
        bg(move || {
            let r: Result<String> = (|| {
                if req["action"] == "profile" {
                    let photo = if js::truthy(&req["photo"]) { js::resolve(&ws, &js::lit(Some(&req["photo"]))) } else { String::new() }; if !photo.is_empty() && !Path::new(&photo).exists() { bail!("No file {photo}.") }
                    return t.set_profile(&photo, &js::text(&req["name"]), &js::text(&req["description"]), &js::text(&req["about"]))
                }
                if js::truthy(&req["file"]) { let f = js::resolve(&ws, &js::lit(Some(&req["file"]))); if !Path::new(&f).exists() { bail!("No file {f}.") } t.send_file(&f, if has { &short } else { "" })?; } else { t.send(if has { &short } else { "" }, &more)?; }
                Ok(if more.is_null() { "Sent to Telegram.".into() } else { "Sent to Telegram, shortened: the user reads on a phone, so write 1 to 3 short sentences without code or tables.".into() })
            })();
            me.post(move |e| e.reply_schedule(&id, &match r { Ok(t) => t, Err(e) => format!("ERROR: {e}") }));
        });
    }
}
