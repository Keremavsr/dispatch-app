//! Task board: every piece of work a lead (the boss or a team lead) hands an agent becomes a card, so an agent that sits
//! half-done is seen. The cards of an operation live in <operations>/<operation id>/tasks.json.
use super::js::{cut, from_iso, iso, len, lit, read_json, text, truthy};
use serde_json::{Value, json};
use std::{fs, path::{Path, PathBuf}};
const KEEP: usize = 200;
/// Attention reasons that mean the agent is held up until someone acts.
const WAITING: [&str; 4] = ["Approve command", "Question", "Sign in", "Limit reached"];
pub fn title_of(t: &str) -> String {
    let line = t.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).map(|l| super::js::trim(l.trim_start_matches(|c| matches!(c, '#' | '>' | '*' | '-') || super::js::space(c)))).find(|l| !l.is_empty()).unwrap_or("Task");
    if len(line) > 90 { format!("{}…", cut(line, 89).trim_end_matches(super::js::space)) } else { line.into() }
}
/// file: the cards of the open operation, None without one. mirror: a fixed copy for `dispatch tasks`.
#[derive(Default)]
pub struct Board { from: Option<PathBuf>, tasks: Vec<Value>, mirror: Option<PathBuf> }
fn is(t: &Value, k: &str, v: &str) -> bool { t[k].as_str() == Some(v) }
fn open(t: &Value) -> bool { matches!(t["status"].as_str(), Some("working" | "waiting" | "stalled")) }
fn forget(t: &mut Value, keys: &[&str]) { if let Some(o) = t.as_object_mut() { for k in keys { o.shift_remove(*k); } } }
fn close(t: &mut Value, status: &str, reason: Option<&str>, now: i64) { t["status"] = status.into(); t["endedAt"] = iso(now).into(); t["reason"] = reason.map_or(Value::Null, Value::from); forget(t, &["waitReason", "waitingAt"]); }
impl Board {
    fn write(&self, f: &Option<PathBuf>) { if let Some(f) = f { if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(f, serde_json::to_string_pretty(&self.tasks).unwrap_or_default()); } }
    /// Follows the open operation; false without one.
    pub fn open(&mut self, file: Option<&Path>, mirror: Option<&Path>) -> bool {
        self.mirror = mirror.map(Into::into); if file == self.from.as_deref() { return file.is_some() } self.from = file.map(Into::into);
        self.tasks = match file.and_then(read_json) { Some(Value::Array(a)) => a, _ => vec![] }; self.write(&self.mirror); file.is_some()
    }
    fn commit(&mut self) -> bool { if self.tasks.len() > KEEP { self.tasks.drain(..self.tasks.len() - KEEP); } self.write(&self.from); self.write(&self.mirror); true }
    fn of(&mut self, name: &str) -> Option<&mut Value> { if self.from.is_none() { return None } self.tasks.iter_mut().rev().find(|t| is(t, "agent", name) && open(t)) }
    /// Every message that reaches an agent or a person. True when the board changed.
    pub fn message(&mut self, m: &Value, lead_of: impl Fn(&str) -> Option<String>, now: i64) -> bool {
        if self.from.is_none() || !truthy(m) || is(m, "from", "dispatch") { return false } let (from, to) = (lit(m.get("from")), lit(m.get("to")));
        // A lead's new work: a plain send (not a question, not an answer) to an agent it leads.
        if is(m, "kind", "send") && !truthy(&m["reply_to"]) && from != to && lead_of(&to).as_ref() == Some(&from) {
            // The same task arriving again (a replay after a restart, a resend) is the card it already has, not a new one.
            if truthy(&m["id"]) && self.tasks.iter().any(|t| t["id"] == m["id"]) { return false }
            if let Some(t) = self.of(&to) { close(t, "done", Some("Superseded"), now); } let id = if truthy(&m["id"]) { m["id"].clone() } else { format!("{to}-{now}").into() }; let body = text(&m["text"]);
            self.tasks.push(json!({ "id": id, "agent": to, "lead": from, "title": title_of(&body), "text": body, "assignedModel":m["assignedModel"], "assignedProvider":m["assignedProvider"], "startedAt": if truthy(&m["time"]) { m["time"].clone() } else { iso(now).into() }, "status": "working", "endedAt": null })); return self.commit()
        }
        // A replayed plain send can arrive after a new assignment or a restart.
        if truthy(&m["id"]) && self.tasks.iter().any(|t| t["finalMessageId"] == m["id"] && is(t,"agent",&from) && is(t,"lead",&to)) { return false }
        // Replies to known cards must not finish another task. Question IDs still fall through.
        if truthy(&m["reply_to"]) && let Some(t) = self.tasks.iter().find(|t| t["id"] == m["reply_to"])
            && (!open(t) || !is(t, "agent", &from) || !is(t, "lead", &to)) { return false }
        // The agent reported back to its lead: done. Its own questions do not end the task.
        if matches!(m["kind"].as_str(), Some("send" | "reply")) && from != to && let Some(t) = self.of(&from) && is(t, "lead", &to) {
            if let (Some(sent),Some(start))=(m["time"].as_str().and_then(super::js::from_iso),t["startedAt"].as_str().and_then(super::js::from_iso)) {
                if sent < start {return false}
            }
            if truthy(&m["id"]) {t["finalMessageId"]=m["id"].clone();}
            close(t, "done", None, now); return self.commit() } false
    }
    // A watcher can deliver its batch after the task closed. Match the
    // transcript timestamp, never the time that the watcher polled.
    pub fn observe(&mut self, agent: &str, samples: &[&super::task_usage::Sample]) -> bool {
        let mut changed = false;
        for s in samples {
            let Some(card) = self.tasks.iter_mut().rev().find(|t| is(t, "agent", agent)
                && t["startedAt"].as_str().and_then(from_iso).is_some_and(|start| start <= s.at))
                else { continue };
            if !open(card) && !card["endedAt"].as_str().and_then(from_iso).is_some_and(|end| s.at <= end) { continue }
            s.add_to(card);
            changed = true;
        }
        changed && self.commit()
    }
    pub fn attention(&mut self, name: &str, reason: &str, now: i64) -> bool {
        let Some(t) = self.of(name) else { return false }; if reason == "Exited" { close(t, "stopped", Some("Exited"), now); return self.commit() }
        if WAITING.contains(&reason) { if is(t, "status", "waiting") && is(t, "waitReason", reason) { return false } t["status"] = "waiting".into(); t["waitReason"] = reason.into(); t["waitingAt"] = iso(now).into(); forget(t, &["waitToldAt"]); return self.commit() }
        if reason.is_empty() && is(t, "status", "waiting") { t["status"] = "working".into(); forget(t, &["waitReason", "waitingAt"]); return self.commit() } false
    }
    /// Cards that waited this long and whose lead was not told yet: [{ lead, text }], each card once. A stall is told by the watchdog.
    pub fn due_notices(&mut self, ms: i64, now: i64) -> Vec<Value> {
        if self.from.is_none() { return vec![] } let mut out = vec![];
        for t in &mut self.tasks { let Some(since) = t["waitingAt"].as_str().and_then(from_iso) else { continue }; if !is(t, "status", "waiting") || truthy(&t["waitToldAt"]) || now - since < ms { continue } t["waitToldAt"] = iso(now).into();
            out.push(json!({ "lead": t["lead"], "text": format!("Task board: {} waiting {}m ({}) on {}.", lit(t.get("agent")), (now - since + 30_000) / 60_000, lit(t.get("waitReason")), lit(t.get("title"))) })); }
        if !out.is_empty() { self.commit(); } out
    }
    /// The watchdog fired: quiet for minutes while it should be working.
    pub fn stalled(&mut self, name: &str, now: i64) -> bool { let Some(t) = self.of(name).filter(|t| is(t, "status", "working")) else { return false }; t["status"] = "stalled".into(); t["stalledAt"] = iso(now).into(); self.commit() }
    /// Real progress on its screen again.
    pub fn progress(&mut self, name: &str) -> bool { let Some(t) = self.of(name).filter(|t| is(t, "status", "stalled")) else { return false }; t["status"] = "working".into(); forget(t, &["stalledAt"]); self.commit() }
    pub fn stopped(&mut self, name: &str, reason: &str, now: i64) -> bool { let Some(t) = self.of(name) else { return false }; close(t, "stopped", Some(reason), now); self.commit() }
    /// Cards still open for agents that are no longer around.
    pub fn reconcile(&mut self, gone: impl Fn(&str) -> bool, now: i64) -> bool { if self.from.is_none() { return false } let mut any = false; for t in &mut self.tasks { if open(t) && gone(t["agent"].as_str().unwrap_or("")) { close(t, "stopped", Some("Stopped"), now); any = true; } } any && self.commit() }
    pub(super) fn record_session_delta(&mut self,id:&str,points:f64){
        if let Some(c)=self.tasks.iter_mut().find(|c|c["id"]==id && c["status"]=="done"){
            c["sessionDeltaPoints"]=json!(points);self.commit();
        }
    }
    pub(super) fn routing_cards(&self)->&[Value]{&self.tasks}
    pub fn list(&self) -> Vec<Value> { self.tasks.clone() }
}

#[test]
fn replay_and_late_reports_after_reopening() {
    let path = std::env::temp_dir().join(super::js::uuid());
    let mut b = Board::default();
    b.open(Some(&path), None);
    let lead = |_: &str| Some(String::from("boss"));
    let job = |id: &str, to: &str| json!({"id":id,"from":"boss","to":to,"kind":"send","text":"job"});
    let report = |id: &str, from: &str| json!({"reply_to":id,"from":from,"to":"boss","kind":"reply"});
    assert!(b.message(&job("a","one"), lead, 1));
    assert!(b.message(&job("b","two"), lead, 2));
    assert!(b.message(&job("c","one"), lead, 3));
    let mut b = Board::default();
    b.open(Some(&path), None);
    assert!(!b.message(&job("a","one"), lead, 4));
    assert!(b.message(&report("b","two"), lead, 5));
    assert!(!b.message(&report("a","one"), lead, 6));
    assert_eq!(b.tasks.len(), 3);
    assert!(open(&b.tasks[2]));
    assert!(b.message(&report("c","one"), lead, 7));
    assert!(!b.message(&report("c","one"), lead, 8));
    assert!(b.message(&job("d","one"),lead,9));
    let plain=json!({"id":"result","from":"one","to":"boss","kind":"send"});
    assert!(b.message(&plain,lead,10));
    assert!(b.message(&job("e","one"),lead,11));
    let mut b=Board::default();
    b.open(Some(&path),None);
    assert!(!b.message(&plain,lead,12));
    assert!(!b.message(&json!({"id":"late","from":"one","to":"boss","kind":"send","time":"1970-01-01T00:00:00.005Z"}),lead,13));
    assert!(open(b.tasks.last().unwrap()));
    fs::remove_file(path).unwrap();
}

#[test]
fn delayed_usage_stays_with_the_original_task() {
    let path = std::env::temp_dir().join(super::js::uuid());
    let mut b = Board::default();
    b.open(Some(&path), None);
    for (id, time) in [("first", 1000), ("second", 3000)] {
        b.message(&json!({"id":id,"from":"boss","to":"worker","kind":"send","text":"job"}), |_| Some("boss".into()), time);
    }
    let s = super::task_usage::Sample { at: 2000, provider:"codex", model:None, effort:None, input:5, read:Some(1), write:None, output:2 };
    assert!(!b.observe("another", &[&s]));
    assert!(b.observe("worker", &[&s]));
    let mut restored = Board::default();
    restored.open(Some(&path), None);
    assert_eq!(restored.tasks[0]["observedUsage"]["codex"]["input"], 5);
    assert!(restored.tasks[1]["observedUsage"].is_null());
    fs::remove_file(path).unwrap();
}
