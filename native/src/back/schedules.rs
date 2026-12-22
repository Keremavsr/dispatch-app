//! Schedules: tasks Dispatch sends to an agent on a timer ("make today's video at 09:00"), in <project>/.dispatch/schedules.json.
//! Only the boss and team leads (agents that enlisted others) may manage them; a lead's schedule waits for approval.
use super::js::{cut, filled, now, read_json, write_json};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

const MINUTE: i64 = 60_000; const DAY: i64 = 24 * 60 * MINUTE;
pub fn parse_every(text: &str) -> Result<i64> {
    if text.is_empty() { return Ok(0) } let t = text.trim().to_lowercase(); let digits = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len(); let (n, unit) = (t[..digits].parse::<f64>(), t[digits..].trim_start());
    let ms = match (n, unit) { (Ok(n), "m" | "min" | "mins" | "minute" | "minutes") => n * 60e3, (Ok(n), "h" | "hour" | "hours") => n * 3600e3, (Ok(n), "d" | "day" | "days") => n * 86400e3, (Ok(n), "w" | "week" | "weeks") => n * 7. * 86400e3, _ => bail!("\"{text}\" is not an interval. Use 30m, 2h, 1d or 1w.") };
    if ms < 5. * 60e3 { bail!("The shortest interval is 5 minutes.") } Ok(ms as i64)
}
fn local(date: jiff::civil::DateTime) -> Option<i64> { Some(date.to_zoned(jiff::tz::TimeZone::system()).ok()?.timestamp().as_millisecond()) }
/// null, { time: "HH:MM" } or { once: ms }.
pub fn parse_at(text: &str) -> Result<Value> {
    if text.is_empty() { return Ok(Value::Null) } let t = text.trim(); let wrong = || anyhow!("\"{text}\" is not a time. Use HH:MM, or YYYY-MM-DD HH:MM for a single run.");
    let clock = |s: &str| -> Option<(i8, i8)> { let (h, m) = s.split_once(':')?; if !(1..=2).contains(&h.len()) || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) { return None } Some((h.parse().ok()?, m.parse().ok()?)) };
    if let Some((h, m)) = clock(t) { return if h < 24 && m < 60 { Ok(json!({ "time": format!("{h:02}:{m:02}") })) } else { Err(wrong()) } }
    let when = || -> Option<i64> { let (d, c) = (t.get(..10)?, t.get(11..)?); if !matches!(t.as_bytes()[10], b' ' | b'T') || !d.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() }) { return None }
        let (h, m) = clock(c)?; let (y, mo, da): (i16, i8, i8) = (d[..4].parse().ok()?, d[5..7].parse().ok()?, d[8..].parse().ok()?); if !(1..=12).contains(&mo) || !(1..=31).contains(&da) || m > 59 || h > 24 || (h == 24 && m > 0) { return None }
        // A day the month does not have (31 February) runs on into the next month, 24:00 into the next day.
        local(jiff::civil::date(y, mo, 1).at(0, 0, 0, 0).checked_add(jiff::Span::new().days(i64::from(da) - 1).hours(i64::from(h)).minutes(i64::from(m))).ok()?) };
    when().map(|w| json!({ "once": w })).ok_or_else(wrong)
}
fn num(s: &Value, k: &str) -> i64 { s[k].as_i64().or_else(|| s[k].as_f64().map(|f| f as i64)).unwrap_or(0) }
fn text<'a>(s: &'a Value, k: &str) -> &'a str { s[k].as_str().unwrap_or("") }
/// The next run after `from`, in ms.
pub fn next_run(s: &Value, from: i64) -> Option<i64> {
    let once = num(s, "once"); if once != 0 { return (once > from).then_some(once) } let every = num(s, "every");
    if let Some((h, m)) = text(s, "time").split_once(':').and_then(|(h, m)| Some((h.parse().ok()?, m.parse().ok()?))) {
        let day = jiff::Timestamp::from_millisecond(from).ok()?.to_zoned(jiff::tz::TimeZone::system()).date(); let mut t = local(day.at(h, m, 0, 0))?; let step = if every > 0 { every } else { DAY }; while t <= from { t += step; } return Some(t)
    } Some(from + every)
}
pub fn describe(s: &Value) -> String {
    let e = num(s, "every"); let every = if e != 0 { [(7 * DAY, "week"), (DAY, "day"), (60 * MINUTE, "hour"), (MINUTE, "minute")].iter().find(|(u, _)| e % u == 0).map(|(u, l)| if e / u == 1 { format!("every {l}") } else { format!("every {} {l}s", e / u) }).unwrap_or_default() } else { String::new() };
    if num(s, "once") != 0 { return format!("once on {}", super::js::local_string(num(s, "once"))) } let time = text(s, "time");
    format!("{}{}", if every.is_empty() { "every day" } else { &every }, if time.is_empty() { String::new() } else { format!(" at {time}") })
}
/// Who may manage schedules: the boss and the user everything, a team lead its own team's, anyone else (null) nothing.
pub fn access(from: &str, agents: &Value) -> Value {
    if ["boss", "you", "user"].contains(&from) { return json!({ "role": if from == "boss" { "boss" } else { "user" }, "team": null }) }
    let kids = |n: &str| agents.as_array().into_iter().flatten().filter(|a| a["enlistedBy"] == n).filter_map(|a| a["name"].as_str()).map(String::from).collect::<Vec<_>>();
    let mut queue = std::collections::VecDeque::from(kids(from)); if queue.is_empty() { return Value::Null } let mut team = vec![from.to_string()];
    while let Some(n) = queue.pop_front() { if team.contains(&n) { continue } queue.extend(kids(&n)); team.push(n); } json!({ "role": "lead", "team": team })
}

pub struct Store { dir: PathBuf }
fn view(s: &Value) -> Value { let mut v = s.clone(); v["when"] = describe(s).into(); v }
fn find(all: &[Value], id: &str) -> Result<usize> { all.iter().position(|s| !id.is_empty() && text(s, "id").starts_with(id)).ok_or_else(|| anyhow!("No schedule {id}.")) }
/// What the form gives, checked: interval, time of day, single time.
fn timing(i: &Value, none: &str, both: &str) -> Result<(i64, String, i64)> {
    let (ms, at) = (parse_every(text(i, "every"))?, parse_at(text(i, "at"))?); if ms == 0 && at.is_null() { bail!("{none}") } let once = num(&at, "once"); if once != 0 && ms != 0 { bail!("{both}") }
    let time = text(&at, "time").to_string(); Ok((if ms != 0 { ms } else if time.is_empty() { 0 } else { DAY }, time, once))
}
impl Store {
    pub fn new(dir: &Path) -> Self { Self { dir: dir.into() } }
    fn read(&self) -> Vec<Value> { match read_json(&self.dir.join("schedules.json")) { Some(Value::Array(a)) => a, _ => vec![] } }
    fn write(&self, all: &[Value]) -> Result<()> { write_json(&self.dir.join("schedules.json"), &json!(all)) }
    pub fn list(&self) -> Vec<Value> { self.read().iter().map(view).collect() }
    /// who: { by, approved }
    pub fn add(&self, i: &Value, who: &Value) -> Result<Value> {
        let by = text(who, "by"); if !filled(&i["task"]) { bail!("--task is required: the message the agent gets each run.") }
        if !filled(&i["why"]) && by != "you" { bail!("--why is required: one line the user sees, saying why this schedule exists.") }
        let (every, time, once) = timing(i, "Give --every (30m, 2h, 1d, 1w) and/or --at (HH:MM or YYYY-MM-DD HH:MM).", "Use either a single date-time or --every, not both.")?; let title = if text(i, "title").is_empty() { text(i, "task") } else { text(i, "title") };
        let why = if i["why"].is_null() { if i.get("why").is_some() { "null" } else { "undefined" } } else { text(i, "why") }; // written so by the old core when the user leaves it out
        let mut s = json!({ "id": super::js::hex(4), "title": cut(title.trim(), 80), "why": cut(why.trim(), 300), "task": text(i, "task").trim(), "to": if text(i, "to").is_empty() { by } else { text(i, "to") }, "by": by, "every": every, "time": time, "once": once, "status": if who["approved"] == json!(true) { "active" } else { "pending" }, "created": now(), "runs": 0, "last": 0, "lastNote": "" });
        let next = next_run(&s, now()).ok_or_else(|| anyhow!("That time is already in the past."))?; s["next"] = next.into(); let mut all = self.read(); all.push(s.clone()); self.write(&all)?; Ok(view(&s))
    }
    fn update(&self, id: &str, f: impl FnOnce(&mut Value) -> Result<()>) -> Result<Value> { let mut all = self.read(); let i = find(&all, id)?; f(&mut all[i])?; self.write(&all)?; Ok(view(&all[i])) }
    pub fn get(&self, id: &str) -> Result<Value> { let all = self.read(); Ok(view(&all[find(&all, id)?])) }
    pub fn remove(&self, id: &str) -> Result<bool> { let mut all = self.read(); let i = find(&all, id)?; all.remove(i); self.write(&all)?; Ok(true) }
    pub fn set_status(&self, id: &str, status: &str) -> Result<Value> { self.update(id, |s| { s["status"] = status.into(); if status == "active" && let Some(n) = next_run(s, now()) { s["next"] = n.into(); } Ok(()) }) }
    /// The schedules due now, as they were. Runs missed while the app was closed run once, then move on to the next time.
    pub fn due(&self, now: i64) -> Result<Vec<Value>> {
        let mut all = self.read(); let mut out = vec![];
        for s in &mut all { if text(s, "status") != "active" || num(s, "next") == 0 || num(s, "next") > now { continue } out.push(s.clone());
            s["runs"] = (num(s, "runs") + 1).into(); s["last"] = now.into(); let once = num(s, "once") != 0; s["next"] = if once { 0.into() } else { next_run(s, now).map_or(Value::Null, Value::from) }; if once { s["status"] = "done".into(); } }
        if !out.is_empty() { self.write(&all)?; } Ok(out)
    }
    /// Each run leaves a line; the last ten are kept.
    pub fn note(&self, id: &str, line: &str) { let _ = self.update(id, |s| { s["lastNote"] = line.into(); let mut h = vec![json!({ "t": now(), "text": line })]; h.extend(s["history"].as_array().cloned().unwrap_or_default()); h.truncate(10); s["history"] = h.into(); Ok(()) }); }
    pub fn edit(&self, id: &str, i: &Value) -> Result<Value> {
        if !filled(&i["task"]) { bail!("Write the task the agent gets each run.") } let (every, time, once) = timing(i, "Choose how often it runs, or a time.", "Use either a single date-time or a repeat, not both.")?;
        self.update(id, |s| {
            let title = if text(i, "title").is_empty() { text(i, "task") } else { text(i, "title") }; let to = if text(i, "to").is_empty() { text(s, "to") } else { text(i, "to") }.to_string();
            let new: Map<String, Value> = json!({ "title": cut(title.trim(), 80), "why": cut(text(i, "why").trim(), 300), "task": text(i, "task").trim(), "to": to, "every": every, "time": time, "once": once }).as_object().cloned().unwrap_or_default(); for (k, v) in new { s[k] = v; }
            s["next"] = next_run(s, now()).ok_or_else(|| anyhow!("That time is already in the past."))?.into(); if text(s, "status") == "done" { s["status"] = "active".into(); } Ok(())
        })
    }
    pub fn run_now(&self, id: &str) -> Result<Value> { self.update(id, |s| { match text(s, "status") { "pending" => bail!("Approve it first."), "done" => bail!("It already ran."), _ => {} } s["status"] = "active".into(); s["next"] = now().into(); Ok(()) }) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn store() -> (Store, PathBuf) { let d = std::env::temp_dir().join(format!("dispatch schedules {}", super::super::js::hex(4))); std::fs::create_dir_all(&d).unwrap(); (Store::new(&d), d) }
    fn change(d: &Path, f: impl FnOnce(&mut Value)) { let file = d.join("schedules.json"); let mut v = read_json(&file).unwrap(); f(&mut v[0]); write_json(&file, &v).unwrap(); }
    #[test] fn runs_missed_while_dispatch_was_closed_run_once() {
        let (s, d) = store(); let id = text(&s.add(&json!({ "task": "video", "every": "1d", "at": "09:00" }), &json!({ "by": "you", "approved": true })).unwrap(), "id").to_string();
        assert!(s.due(now()).unwrap().is_empty()); change(&d, |x| x["next"] = (now() - 3 * DAY).into()); assert_eq!(s.due(now()).unwrap().len(), 1); assert!(s.due(now()).unwrap().is_empty(), "three missed days are one run");
        let x = s.get(&id).unwrap(); let next = num(&x, "next"); assert!(next > now() && next <= now() + DAY); assert_eq!((num(&x, "runs"), text(&x, "when")), (1, "every day at 09:00")); let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn a_single_run_is_done_after_it_and_one_that_waits_for_approval_does_not_run() {
        let (s, d) = store(); let far = json!({ "task": "x", "why": "y", "at": "2099-01-01 10:00" }); let id = text(&s.add(&far, &json!({ "by": "lead", "approved": false })).unwrap(), "id").to_string();
        change(&d, |x| x["next"] = 1.into()); assert!(s.due(now()).unwrap().is_empty() && s.run_now(&id).is_err()); s.set_status(&id, "active").unwrap(); change(&d, |x| x["next"] = 1.into());
        assert_eq!(s.due(now()).unwrap().len(), 1); assert_eq!(text(&s.get(&id).unwrap(), "status"), "done"); assert!(s.due(i64::MAX).unwrap().is_empty() && s.run_now(&id).is_err()); let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn what_is_no_time_is_refused_and_no_id_is_no_schedule() {
        for x in ["1m", "x", "5", "-5m"] { assert!(parse_every(x).is_err(), "{x}"); } for x in ["24:00", "9", "12:60", "2026-13-01 10:00", "tomorrow", "2026-1-1 10:00"] { assert!(parse_at(x).is_err(), "{x}"); } assert_eq!(parse_every("2 h").unwrap(), 7_200_000); assert_eq!(parse_at("9:05").unwrap()["time"], "09:05");
        let (s, d) = store(); let me = json!({ "by": "you", "approved": true }); assert!(s.add(&json!({ "task": "x", "at": "2020-01-01 10:00" }), &me).is_err(), "in the past"); s.add(&json!({ "task": "x", "every": "1h" }), &me).unwrap(); assert!(s.remove("").is_err()); assert_eq!(s.list().len(), 1); let _ = std::fs::remove_dir_all(&d);
    }
}
