//! What the interface knows: the team, the conversation, who is working. Views read it and redraw when it changes.
use crate::core::{Core, Event, home};
use futures::{StreamExt, channel::mpsc};
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, path::PathBuf, time::{Duration, Instant}};

#[derive(Deserialize, Clone, Debug)]
pub struct Message { pub id: String, pub from: String, pub to: String, pub text: String, #[serde(default)] pub time: String, #[serde(default)] pub via: Option<String>, #[serde(default)] pub kind: Option<String> }
#[derive(Clone, Debug, PartialEq)]
pub struct Agent { pub name: String, pub provider: String, pub model: String, pub effort: String, pub permission: String, pub stopped: bool, pub lead: String }
impl Agent {
    pub fn new(name: &str, t: &Value, stopped: bool) -> Self { let g = |k: &str| t[k].as_str().unwrap_or("").to_string(); Self { name: name.into(), provider: g("provider"), model: if g("model").is_empty() { "default".into() } else { g("model") }, effort: g("effort"), permission: g("permission"), stopped, lead: String::new() } }
}
#[derive(Clone, Debug, Default)]
pub struct Step { pub kind: String, pub id: String, pub tool: String, pub text: String, pub ok: Option<bool>, pub act: String, pub target: String, pub detail: Value, pub output: Option<String> }
#[derive(Clone, Debug)]
pub struct Trail { pub steps: Vec<Step>, pub live: bool, pub since: Instant, pub took: Option<Duration>, pub followed: bool }
#[derive(Clone, PartialEq)]
pub enum Link { Starting, Ready, Failed(String) }
pub enum Feed { Terminal(String, String), Restarted(String), ProviderDone(Value), Accounts, Files(String), Note(String, Value) }

/// What is known of a project that is open behind the one in front.
#[derive(Default)]
struct Shelf {
    operation: Option<String>, title: String, agents: Vec<Agent>, selected: String, messages: Vec<Message>, trails: HashMap<String, Trail>, attention: HashMap<String, String>, words: HashMap<String, (String, String)>, questions: HashMap<String, Value>, providers: HashMap<String, String>, contexts: HashMap<String, Value>,
    starting: HashSet<String>, heard: HashMap<String, Instant>, dims: HashMap<String, (usize, usize)>, outputs: Vec<Value>, changes: Value, shells: Value, needs_folder: bool,
}

pub struct Store {
    /// The tab in front, and the others by their number. `behind` is on while news of one of those is written down.
    /// `unwoken`: read in the background, never shown yet, so their agents have not been woken.
    tab: u64, shelves: HashMap<u64, Shelf>, behind: bool, unwoken: HashSet<u64>,
    pub core: Option<Core>, pub link: Link, pub project: PathBuf, pub workspace: String, pub operation: Option<String>, pub title: String,
    pub agents: Vec<Agent>, pub selected: String, pub messages: Vec<Message>, pub trails: HashMap<String, Trail>, pub attention: HashMap<String, String>, /// What each agent asks the user, and how full its conversation is.
    /// The provider of every agent seen in this operation, kept after it leaves the team, so its old messages keep its logo.
    pub providers: HashMap<String, String>,
    /// What Claude's terminal says it is doing, in its own words, and its token count.
    pub words: HashMap<String, (String, String)>,
    pub questions: HashMap<String, Value>, pub contexts: HashMap<String, Value>,
    pub usage: Value, pub changes: Value, pub outputs: Vec<Value>, pub shells: Value, pub prefs: Value, pub pages: HashMap<String, Result<Value, String>>, pub error: Option<String>, pub toast: Option<(u64, String)>, pub templates: Value, pub tabs: Value, pub side: Value, pub recent: Vec<String>, loading: HashSet<String>, pending: u64, /// The size of each program's screen, when it last said something, whether this tab still needs a folder, and what is being opened.
    pub dims: HashMap<String, (usize, usize)>, heard: HashMap<String, Instant>, pub needs_folder: bool, pub update: Value, pub remote: Value, turn: u64, pub starting: HashSet<String>, pub opening: Option<&'static str>,
}
impl EventEmitter<Feed> for Store {}

fn agents_of(op: &Value) -> Vec<Agent> {
    op["agents"].as_array().into_iter().flatten().filter_map(|a| { let mut t = a["template"].clone(); if !t.is_object() { t = json!({}); } for k in ["provider", "model"] { if t[k].as_str().is_none_or(str::is_empty) { t[k] = a[k].clone(); } } Some(Agent { lead: a["enlistedBy"].as_str().unwrap_or("").into(), ..Agent::new(a["name"].as_str()?, &t, a["stopped"] == json!(true)) }) }).collect()
}
pub fn steps_of(v: &Value) -> Vec<Step> { v.as_array().into_iter().flatten().map(|s| { let g = |k: &str| s[k].as_str().unwrap_or("").to_string(); Step { kind: g("kind"), id: g("id"), tool: g("tool"), text: g("text"), ok: s["result"]["ok"].as_bool(), act: g("act"), target: g("target"), detail: s["detail"].clone(), output: s["result"]["output"].as_str().map(String::from) } }).collect() }

impl Store {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let home = home(); let tabs: Value = std::fs::read(home.join(".dispatch/tabs.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default(); let project = tabs["active"].as_str().or(tabs["tabs"][0].as_str()).map(String::from).filter(|_| crate::core::live()).map_or_else(|| std::fs::read_to_string(home.join("last-project")), Ok).map(PathBuf::from).ok().filter(|p| p.is_dir()).unwrap_or_else(|| home.join("project"));
        let mut s = Self { tab: 0, shelves: HashMap::new(), behind: false, core: None, link: Link::Starting, workspace: project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), project: project.clone(), operation: None, title: String::new(), agents: vec![], selected: "boss".into(), messages: vec![], trails: HashMap::new(), attention: HashMap::new(), words: HashMap::new(), questions: HashMap::new(), providers: HashMap::new(), contexts: HashMap::new(), usage: Value::Null, changes: Value::Null, outputs: vec![], shells: Value::Null, prefs: Value::Null, pages: HashMap::new(), error: None, toast: None, templates: Value::Null, tabs: Value::Null, side: Value::Null, recent: vec![], loading: HashSet::new(), pending: 0, dims: HashMap::new(), heard: HashMap::new(), needs_folder: false, update: Value::Null, remote: Value::Null, turn: 0, unwoken: HashSet::new(), starting: HashSet::new(), opening: None };
        if let Some((op, messages)) = crate::native::last_operation(&project) { s.take_operation(&op); s.messages = messages; }
        s.boot(home, project, cx); s
    }
    fn take_operation(&mut self, op: &Value) { self.operation = op["id"].as_str().map(Into::into); self.title = op["name"].as_str().unwrap_or("").into(); self.remember_providers(); self.agents = agents_of(op); self.remember_providers(); if !self.agents.iter().any(|a| a.name == self.selected) { self.selected = self.agents.first().map(|a| a.name.clone()).unwrap_or_else(|| "boss".into()); } }

    fn boot(&mut self, home: PathBuf, project: PathBuf, cx: &mut Context<Self>) {
        let (tx, mut rx) = mpsc::unbounded::<Event>();
        let start = cx.background_spawn(async move {
            let core = Core::start(&home, &project)?; core.wait()?;
            let c = core.clone(); std::thread::spawn(move || c.events(tx));
            let mut info = core.invoke("info", json!([]))?;
            if !crate::core::live() && std::env::var_os("DISPATCH_NATIVE_REAL").is_none() && info["operations"].as_array().is_none_or(|o| o.is_empty()) { core.invoke("dev:mock", json!([]))?; info = core.invoke("info", json!([]))?; }
            if let Some(w) = info["workspace"].as_str() { if !crate::core::live() { let _ = std::fs::write(home.join("last-project"), w); } }
            let op = match info["operations"][0]["id"].as_str() { Some(id) => core.invoke("operations:resume", json!([id]))?, None => Value::Null };
            let tab = core.invoke("tabs:list", json!([])).ok().and_then(|t| t["tabs"].as_array()?.iter().find(|t| t["active"] == json!(true))?["id"].as_u64()).unwrap_or(0);
            let c = core.clone(); std::thread::spawn(move || { let _ = c.invoke("core:restore-tabs", json!([])); });
            anyhow::Ok((core, info, op, tab))
        });
        cx.spawn(async move |this, cx| {
            let got = start.await;
            let ok = this.update(cx, |s, cx| {
                match got {
                    Ok((core, info, r, tab)) => {
                        s.tab = tab; s.core = Some(core); s.link = Link::Ready;
                        if let Some(w) = info["workspace"].as_str() { s.project = w.into(); crate::core::set_project(Some(&s.project)); s.workspace = s.project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(); }
                        s.needs_folder = info["needsFolder"] == json!(true) || std::env::var_os("DISPATCH_NATIVE_GATE").is_some(); cx.emit(Feed::Note("opened".into(), json!(!r.is_null()))); if !r.is_null() { s.take_operation(&r["operation"]); if let Ok(m) = serde_json::from_value::<Vec<Message>>(r["messages"].clone()) { s.messages = m; } }
                        for a in s.agents.clone() { s.started(a.name, cx); }
                        s.refresh(cx); true
                    }
                    Err(e) if e.to_string() == crate::core::OTHER => { cx.quit(); false }
                    Err(e) => { s.link = Link::Failed(e.to_string()); cx.notify(); false }
                }
            }).unwrap_or(false);
            if !ok { return }
            while let Some(e) = rx.next().await { if this.update(cx, |s, cx| s.on_event(e, cx)).is_err() { break } }
        }).detach();
        // Small data that the old interface also asked for every few seconds. Nobody sees it while the window is hidden: then it waits, and is read at once when the window is back.
        cx.spawn(async move |this, cx| { let (mut n, mut seen) = (0u32, true); loop { cx.background_executor().timer(Duration::from_secs(1)).await; n += 1; let now = crate::shell::shown(); let back = now && !std::mem::replace(&mut seen, now); let (all, who, limits) = beat(n, now, back); if this.update(cx, |s, cx| { s.follow_quiet(cx); if all { s.refresh(cx); } if who { s.who_works(cx); } if limits { s.limits(cx); } }).is_err() { break } } }).detach();
    }
    fn started(&mut self, name: String, cx: &mut Context<Self>) { cx.emit(Feed::Restarted(name.clone())); self.wake(name, cx); }
    /// Some programs draw nothing after their first question until their screen changes size (Claude's "trust this
    /// folder"). So in its first seconds an agent that went quiet gets its size again: one column more and back.
    pub fn wake(&self, name: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| for wait in [1500u64, 2500, 3000, 4000, 6000] {
            cx.background_executor().timer(Duration::from_millis(wait)).await;
            for more in [1, 0] {
                let ok = this.update(cx, |s, cx| { if s.heard.get(&name).is_some_and(|h| more == 1 && h.elapsed() < Duration::from_millis(900)) || s.working(&name) { return } let (c, r) = s.dims.get(&name).copied().unwrap_or((118, 34)); if let Some(core) = s.core.clone() { let n = name.clone(); cx.background_spawn(async move { let _ = core.send("resize", json!([n, c + more, r])); }).detach(); } });
                if ok.is_err() { return } cx.background_executor().timer(Duration::from_millis(150)).await;
            }
        }).detach();
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.pages.contains_key("routing:get"){ self.load_page("routing:get",cx); }
        self.limits(cx);
        if self.templates.is_null() { self.fetch("templates:list", json!([]), cx, |s, v| { s.learn(v); true }); }
        self.fetch("tabs:list", json!([]), cx, |s, v| { let v = std::env::var("DISPATCH_NATIVE_TABS").ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(v); let new = s.tabs != v; s.tabs = v; new });
        if self.remote.is_null() { self.fetch("remote:state", json!([]), cx, |s, v| { s.remote = v; true }); }
        if self.update.is_null() { self.fetch("update:status", json!([]), cx, |s, v| { s.update = std::env::var("DISPATCH_NATIVE_UPDATE").ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(v); true }); }
        if self.prefs.is_null() { self.fetch("ui:get", json!([]), cx, |s, v| { s.prefs = v; true }); }
        self.fetch("git:changes", json!([]), cx, |s, v| { let new = s.changes != v; s.changes = v; new });
        self.fetch("shell:list", json!([]), cx, |s, v| { let new = s.shells != v; s.shells = v; new });
        self.fetch("schedules:list", json!([]), cx, |s, v| { let new = s.pages.get("schedules:list").and_then(|r| r.as_ref().ok()) != Some(&v); s.pages.insert("schedules:list".into(), Ok(v)); new });
        self.fetch("outputs:list", json!([]), cx, |s, v| { let v = v.as_array().cloned().unwrap_or_default(); let new = s.outputs != v; s.outputs = v; new });
        if std::env::var_os("DISPATCH_NATIVE_REHEARSAL").is_some() { return } // a played conversation has no agent behind it to ask
        self.fetch("questions:list", json!([]), cx, |s, v| { let v: HashMap<String, Value> = serde_json::from_value(v).unwrap_or_default(); let new = s.questions != v; s.questions = v; new });
        self.fetch("context:list", json!([]), cx, |s, v| { let v: HashMap<String, Value> = serde_json::from_value(v).unwrap_or_default(); let new = s.contexts != v; s.contexts = v; new });
        self.fetch("attention:list", json!([]), cx, |s, v| { let v: HashMap<String, String> = serde_json::from_value(v).unwrap_or_default(); let new = s.attention != v; s.attention = v; new });
        self.who_works(cx);
    }
    /// The limits of the providers. Also read while nobody looks: new workers go where there is room, and numbers older than ten minutes do not count.
    fn limits(&mut self, cx: &mut Context<Self>) { self.fetch("usage:get", json!([]), cx, |s, v| { let v = keep_usage(&s.usage, v, false); let new = s.usage != v; s.usage = v; new }); }
    /// Shown at once and saved; what the core answers is what counts.
    pub fn prefer(&mut self, patch: Value, cx: &mut Context<Self>) { if let (Some(v), Some(p)) = (self.prefs.as_object_mut(), patch.as_object()) { for (k, x) in p { v.insert(k.clone(), x.clone()); } } cx.notify(); }
    /// Makes everything in the window bigger, smaller or normal again.
    pub fn zoom(&mut self, dir: i32, cx: &mut Context<Self>) { let z = crate::zoom::next(crate::zoom::now(), dir); if z == crate::zoom::now() { return } crate::zoom::set(z); self.call("zoom:step", json!([dir]), cx, |_, _, _| {}); self.prefer(json!({ "zoom": z as f64 / 100. }), cx); }
    /// The templates, models and added providers as they are now.
    pub fn learn(&mut self, v: Value) { crate::assets::learn_icons(&v); self.templates = v; }
    /// Runs a call off the UI thread and redraws only when `put` says something changed.
    pub fn fetch(&mut self, channel: &'static str, args: Value, cx: &mut Context<Self>, put: impl FnOnce(&mut Self, Value) -> bool + 'static) {
        let Some(core) = self.core.clone() else { return }; if !self.loading.insert(channel.into()) { return }
        let job = cx.background_spawn(async move { core.invoke(channel, args) }); let turn = self.turn;
        cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| { if s.turn != turn { return } /* another project's answer */ s.loading.remove(channel); if let Ok(v) = r && put(s, v) { cx.notify(); } }); }).detach();
    }
    pub fn load_page(&mut self, channel: &'static str, cx: &mut Context<Self>) {
        let Some(core) = self.core.clone() else { return }; let key = format!("page:{channel}"); if !self.loading.insert(key.clone()) { return }
        let job = cx.background_spawn(async move { core.invoke(channel, json!([])) }); let turn = self.turn;
        cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| { if s.turn != turn { return } s.loading.remove(&key); s.pages.insert(channel.into(), r.map_err(|e| e.to_string())); cx.notify(); }); }).detach();
    }
    /// The core knows who works. Whoever does and is not shown working here (its news was missed, the chat was read again) is shown again.
    fn who_works(&mut self, cx: &mut Context<Self>) {
        if std::env::var_os("DISPATCH_NATIVE_REHEARSAL").is_some() { return }
        self.fetch("working:list", json!([]), cx, |s, v| {
            let mut new = false;
            for (name, ms) in v.as_object().into_iter().flatten() {
                // A turn that ended a moment ago may not have ended for the core yet.
                if s.trails.get(name).is_some_and(|t| t.live || t.since.elapsed().saturating_sub(t.took.unwrap_or_default()) < Duration::from_secs(4)) { continue }
                let since = Instant::now().checked_sub(Duration::from_millis(ms.as_u64().unwrap_or(0))).unwrap_or_else(Instant::now);
                s.trails.insert(name.clone(), Trail { steps: vec![], live: true, since, took: None, followed: false }); new = true;
            } new
        });
    }
    /// Agents whose CLI reports no steps: ask whether they still work.
    fn follow_quiet(&mut self, cx: &mut Context<Self>) {
        let names: Vec<(String, Instant)> = self.trails.iter().filter(|(_, t)| t.live && !t.followed && t.since.elapsed() > Duration::from_secs(2)).map(|(n, t)| (n.clone(), t.since)).collect();
        let Some(core) = self.core.clone() else { return };
        for (name, since) in names { let (c, n) = (core.clone(), name.clone()); let job = cx.background_spawn(async move { c.invoke("agent:working", json!([n])) });
            cx.spawn(async move |this, cx| { if let Ok(v) = job.await && v == json!(false) { let _ = this.update(cx, |s, cx| if s.trails.get(&name).is_some_and(|t| !t.followed && t.since == since) /* not a newer turn */ { s.end_turn(&name); cx.notify(); }); } }).detach(); }
    }
    fn end_turn(&mut self, name: &str) { if let Some(t) = self.trails.get_mut(name) && t.live { t.live = false; t.took = Some(t.since.elapsed()); } }

    /// The helpers an agent's own CLI started (Claude Code's sub-agents, Codex's spawned agents): kind, what it does, how it ended
    /// (None while it runs), newest last. They belong to the turn: when it is over they are gone, they do not stay until the next one.
    pub fn helpers(&self, name: &str) -> Vec<(String, String, Option<bool>)> {
        let Some(t) = self.trails.get(name).filter(|t| t.live) else { return vec![] };
        let l: Vec<_> = t.steps.iter().filter(|s| s.act == "agent").map(|s| { let kind = s.detail["agent"].as_str().filter(|k| !k.is_empty()).unwrap_or("sub-agent").to_string(); (kind, s.target.clone(), s.ok) }).collect();
        let skip = l.len().saturating_sub(5); l.into_iter().skip(skip).collect()
    }
    /// Keeps each agent's provider after the agent is dismissed or the team changes: a message of an agent that has left must not
    /// fall back to the generic logo (which was OpenCode's), it keeps the logo it had in Team.
    pub fn remember_providers(&mut self) { for a in &self.agents { if !a.provider.is_empty() && self.providers.get(&a.name) != Some(&a.provider) { self.providers.insert(a.name.clone(), a.provider.clone()); } } }
    pub fn on_event(&mut self, e: Event, cx: &mut Context<Self>) {
        self.remember_providers(); let v = e.value; let name = v["name"].as_str().unwrap_or("").to_string();
        match e.channel.as_str() {
            "terminal" => { self.heard.insert(name.clone(), Instant::now()); cx.emit(Feed::Terminal(name, v["data"].as_str().unwrap_or("").into())); return }
            "message" => if let Ok(m) = serde_json::from_value::<Message>(v) {
                if self.messages.iter().any(|x| x.id == m.id) { return }
                if m.to == "you" && self.trails.get(&m.from).is_some_and(|t| !t.followed) { self.end_turn(&m.from); }
                match self.messages.iter_mut().find(|x| x.id.starts_with("pending-") && x.to == m.to && x.text == m.text) { Some(p) => *p = m, None => self.messages.push(m) }
            },
            "activity" => {
                let t = self.trails.entry(name).or_insert_with(|| Trail { steps: vec![], live: true, since: Instant::now(), took: None, followed: true });
                t.followed = true;
                if v["turn"] == json!(true) { if !t.live || !t.steps.is_empty() { t.since = Instant::now(); } t.steps.clear(); t.live = true; t.took = None; }
                let steps = steps_of(&v["steps"]); if !t.live && !steps.is_empty() && v["turn"].is_null() { t.live = true; t.took = None; } // it goes on
                t.steps.extend(steps);
                for r in v["results"].as_array().into_iter().flatten() { if let Some(s) = t.steps.iter_mut().find(|s| !s.id.is_empty() && Some(s.id.as_str()) == r["id"].as_str()) { s.ok = r["ok"].as_bool(); s.output = r["output"].as_str().map(String::from); } }
                if v["dropLastText"] == json!(true) && let Some(i) = t.steps.iter().rposition(|s| s.kind == "text") { t.steps.remove(i); }
                let extra = t.steps.len().saturating_sub(80); t.steps.drain(..extra);
                if v["turn"] == json!(false) { t.live = false; t.took = Some(t.since.elapsed()); }
            }
            "attention" => { match v["reason"].as_str() { Some(r) => { self.attention.insert(name, r.into()); } None => { self.attention.remove(&name); } } }
            "question" => { if v["question"].is_null() { self.questions.remove(&name); } else { self.questions.insert(name, v["question"].clone()); } }
            // The same team in a new chat. Without its id the next look at this project took the chat for another one and dropped what was going on in it.
            "operation-reset" => { self.operation = v["id"].as_str().map(Into::into); self.title = v["title"].as_str().unwrap_or("").into(); self.clear_chat(); }
            "core:gone" => { cx.quit(); return }
            "tab-shown" => { self.show_tab(&v, cx); return }
            "tab-loaded" => {
                let Some(id) = v["id"].as_u64().filter(|id| *id != self.tab && self.shelves.get(id).is_none_or(|o| o.operation.is_none())) else { return };
                let mut o = self.shelves.remove(&id).unwrap_or_else(|| Shelf { selected: "boss".into(), ..Default::default() }); self.swap(&mut o);
                let early = std::mem::take(&mut self.messages); self.take_operation(&v["operation"]); self.take_messages(&v["messages"]); for m in early { if !self.messages.iter().any(|x| x.id == m.id) { self.messages.push(m); } }
                self.swap(&mut o); self.shelves.insert(id, o); self.unwoken.insert(id); return
            }
            "behind" => { if let Some(id) = v["id"].as_u64() && id != self.tab { self.note_behind(id, Event { channel: v["channel"].as_str().unwrap_or("").into(), value: v["value"].clone() }, cx); } return }
            "desk" => { if v["op"] == json!("panel") { cx.emit(Feed::Note(e.channel, v)); } else if let Some(c) = self.core.clone() { crate::desk::on(v, c); } return }
            "window:show" => { crate::shell::show(); return }
            "window:badge" => { use base64::Engine as _; crate::shell::badge(base64::engine::general_purpose::STANDARD.decode(v["png"].as_str().unwrap_or("")).unwrap_or_default(), v["text"].as_str().unwrap_or("")); return }
            "window:hide" => { crate::shell::hide(); return }
            "moved-in" => { crate::lang::load(); cx.refresh_windows(); }
            "update" => self.update = v,
            // Another computer is there now, or this one again: everything on screen belongs to it.
            "remote:state" => { crate::core::set_away(&v); let was = std::mem::replace(&mut self.remote, v); let now = self.remote["state"].as_str().unwrap_or(""); if (now == "connected" || now == "local") && was["state"].as_str().is_some_and(|w| w != now) { self.shelves.clear(); self.unwoken.clear(); self.tab = 0; self.operation = None; self.clear_chat(); self.reopen(cx); } }
            "status-line" => { let new = v["word"].as_str().map(|w| (w.to_string(), v["tokens"].as_str().unwrap_or("").to_string())); if self.words.get(&name) == new.as_ref() { return } match new { Some(x) => { self.words.insert(name, x); } None => { self.words.remove(&name); } } }
            "starting" => { if v["on"] == json!(true) { self.starting.insert(name); } else { self.starting.remove(&name); } }
            "context" => { self.contexts.insert(name, v["context"].clone()); }
            "enlisted" => if !self.agents.iter().any(|a| a.name == name) { let t = &v["template"]; self.agents.push(Agent::new(&name, t, false)); if !self.behind { self.wake(name, cx); } },
            "agent-action" => match v["action"].as_str() { Some("dismiss") => self.agents.retain(|a| a.name != name), Some(a) => { let stop = a == "stop"; if let Some(x) = self.agents.iter_mut().find(|x| x.name == name) { x.stopped = stop; } if a == "restart" && !self.behind { self.started(name, cx); } } None => {} },
            "agent-setting-applied" => { let x = v["value"].as_str().unwrap_or("").to_string(); self.set_field(&name, v["field"].as_str().unwrap_or(""), x); }
            "tabs" => { self.shelves.retain(|id, _| v["tabs"].as_array().is_some_and(|l| l.iter().any(|t| t["id"].as_u64() == Some(*id)))); self.tabs = v; }
            "side-chat" => { self.load_side(cx); return }
            "provider:done" => { cx.emit(Feed::ProviderDone(v)); return }
            "templates-changed" | "teams-changed" | "workflows-changed" => { if e.channel == "templates-changed" { self.fetch("templates:list", json!([]), cx, |s, v| { s.learn(v); true }); } cx.emit(Feed::Files(e.channel)); return }
            "schedules" => { self.pages.insert("schedules:list".into(), Ok(v.clone())); cx.emit(Feed::Note(e.channel, v)); }
            "files-changed" | "tool:done" | "custom-tools-changed" | "connectors-changed" | "telegram" | "skills-changed" | "memory-changed" | "servers-changed" | "vpns-changed" | "servers-log" | "memory-candidates" | "move-clone" | "pack-open" | "tray-nav" | "voice-toggle" | "voice-live" | "voice-result" | "media:update" | "mobile:status" | "remote:dialog" => { cx.emit(Feed::Note(e.channel, v)); return }
            "accounts-changed" => { cx.emit(Feed::Accounts); return }
            "routing:update" => { self.pages.insert("routing:get".into(),Ok(v)); },
            "routing:decision" => if let Some(t)=v.as_str(){self.say_toast(t.to_owned(),cx);},
            "usage:update" => self.usage = keep_usage(&self.usage, v, true),
            "tasks" => { self.pages.insert("tasks:list".into(), Ok(v)); }
            "outputs" => self.outputs.extend(v.as_array().cloned().unwrap_or_default()),
            "shells-changed" => { self.fetch("shell:list", json!([]), cx, |s, v| { s.shells = v; true }); return }
            "send-error" => self.error = Some(v.as_str().unwrap_or("The message was not sent").into()),
            _ => return,
        }
        if !self.behind { cx.notify(); }
    }
    pub fn say(&mut self, to: String, text: String, cx: &mut Context<Self>) {
        self.pending += 1; let id = format!("pending-{}", self.pending);
        self.messages.push(Message { id: id.clone(), from: "you".into(), to: to.clone(), text: text.clone(), time: jiff::Timestamp::now().to_string(), via: None, kind: None });
        self.trails.insert(to.clone(), Trail { steps: vec![], live: true, since: Instant::now(), took: None, followed: false });
        cx.notify();
        let Some(core) = self.core.clone() else { self.error = Some("Dispatch is still starting".into()); return };
        if let Some(file) = std::env::var_os("DISPATCH_NATIVE_REHEARSAL") { return self.rehearse(file.into(), to, cx) }
        let agent = to.clone(); let job = cx.background_spawn(async move { if text.trim() == "/compact" { core.invoke("context:compact", json!([to])) } else { core.invoke("send", json!([to, text])) } });
        cx.spawn(async move |this, cx| { if let Err(e) = job.await { let _ = this.update(cx, |s, cx| { s.error = Some(e.to_string()); s.messages.retain(|m| m.id != id); s.end_turn(&agent); cx.notify(); }); } }).detach();
    }
    /// Preview only: plays a recorded turn (steps, then the answer) through the same path as real events, because the
    /// sample agents do not report steps. Lines: {"after": ms, "channel": "...", "value": {...}}.
    fn rehearse(&mut self, file: PathBuf, to: String, cx: &mut Context<Self>) {
        let lines: Vec<Value> = std::fs::read_to_string(file).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect(); self.pending += 1; let n = self.pending;
        cx.spawn(async move |this, cx| for mut l in lines {
            cx.background_executor().timer(Duration::from_millis(l["after"].as_u64().unwrap_or(0))).await; let mut v = l["value"].take(); let channel = l["channel"].as_str().unwrap_or("").to_string();
            if channel == "message" { v["id"] = json!(format!("rehearsal-{n}")); v["from"] = json!(to); v["to"] = json!("you"); v["time"] = json!(jiff::Timestamp::now().to_string()); } else { v["name"] = json!(to); }
            if this.update(cx, |s, cx| s.on_event(Event { channel, value: v }, cx)).is_err() { break }
        }).detach();
    }
    pub fn load_side(&mut self, cx: &mut Context<Self>) { self.fetch("side:state", json!([]), cx, |s, v| { let new = s.side != v; s.side = v; new }); }
    fn set_field(&mut self, name: &str, field: &str, value: String) { if let Some(a) = self.agents.iter_mut().find(|a| a.name == name) { match field { "model" => a.model = value, "effort" => a.effort = value, "permission" => a.permission = value, _ => {} } } }
    /// A short note that goes away by itself.
    pub fn say_toast(&mut self, text: String, cx: &mut Context<Self>) {
        self.pending += 1; let n = self.pending; self.toast = Some((n, text)); cx.notify();
        cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_secs(5)).await; let _ = this.update(cx, |s, cx| if s.toast.as_ref().is_some_and(|t| t.0 == n) { s.toast = None; cx.notify(); }); }).detach();
    }
    /// Calls the core and hands the answer to `then`; a failure shows as the error note.
    pub fn call(&mut self, channel: &'static str, args: Value, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, Value, &mut Context<Self>) + 'static) {
        let Some(core) = self.core.clone() else { self.error = Some("Dispatch is still starting".into()); cx.notify(); return }; let job = cx.background_spawn(async move { core.invoke(channel, args) });
        cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| { match r { Ok(v) => then(s, v, cx), Err(e) => s.error = Some(e.to_string()) } cx.notify(); }); }).detach();
    }
    /// field: model, effort or permission. The core says whether it applied at once, waits, or restarted the agent.
    pub fn set(&mut self, name: String, field: &'static str, value: String, cx: &mut Context<Self>) {
        let channel = match field { "model" => "agent:set-model", "effort" => "agent:set-effort", _ => "agent:set-permission" };
        self.call(channel, json!([name, value]), cx, move |s, r, cx| { let mode = r["mode"].as_str().unwrap_or("").to_string(); let chosen = if field == "model" { format!(" ({value})") } else { String::new() }; if mode != "queued" { s.set_field(&name, field, value); }
            let how = match mode.as_str() { "applied" => "switched right away", "queued" => "queued; it applies when the agent is idle", "restarted" => "it restarted in the same conversation", "fresh" => "it cannot reopen this conversation, so it starts a new one", _ => "it applies when the agent starts" };
            let field = match field { "model" => "Model", "effort" => "Effort", _ => "Permission mode" }; s.say_toast(format!("{field} changed for {name}{chosen}: {how}."), cx); });
    }
    /// A new operation: a boss, or a whole team.
    pub fn start(&mut self, args: Value, cx: &mut Context<Self>) { self.call("start", args, cx, |s, _, cx| s.reopen(cx)); }
    pub fn resume(&mut self, id: String, cx: &mut Context<Self>) { self.call("operations:resume", json!([id]), cx, |s, r, cx| { s.trails.clear(); s.attention.clear(); s.questions.clear(); s.contexts.clear(); s.selected = "boss".into(); s.take_operation(&r["operation"]); if let Ok(m) = serde_json::from_value::<Vec<Message>>(r["messages"].clone()) { s.messages = m; } for a in s.agents.clone() { s.started(a.name, cx); } }); }
    /// Workspaces opened before, without the ones in temporary folders.
    pub fn load_recent(&mut self, cx: &mut Context<Self>) { self.fetch("info", json!([]), cx, |s, v| { let l: Vec<String> = v["workspaces"].as_array().into_iter().flatten().filter_map(|w| w.as_str()).filter(|w| !w.split(['/', '\\']).any(|p| p.eq_ignore_ascii_case("temp") || p.eq_ignore_ascii_case("tmp"))).map(String::from).collect(); let new = s.recent != l; s.recent = l; new }); }
    /// Same agents, empty conversation.
    /// The boss runs on something else now; `gone` is the agent that took its place.
    pub fn new_boss(&mut self, template: &Value, gone: Option<String>, cx: &mut Context<Self>) {
        if let Some(g) = gone { self.agents.retain(|a| a.name != g); } if let Some(a) = self.agents.iter_mut().find(|a| a.name == "boss") { *a = Agent::new("boss", template, false); }
        self.selected = "boss".into(); self.trails.remove("boss"); self.questions.remove("boss"); self.contexts.remove("boss"); self.started("boss".into(), cx); self.refresh(cx); cx.notify();
    }
    pub fn new_chat(&mut self, cx: &mut Context<Self>) {
        let (tab, old) = (self.tab, self.operation.clone());
        self.call("operation:reset", json!([]), cx, move |s, r, cx| {
            if s.tab != tab { return } // another project is in front now
            s.remember_providers(); s.agents = agents_of(&json!({ "agents": r })); s.remember_providers(); if s.operation == old { s.clear_chat(); } for a in s.agents.clone() { s.started(a.name, cx); } if !s.agents.iter().any(|a| a.name == s.selected && !a.stopped) { s.selected = "boss".into(); }
            let bad: Vec<_> = r.as_array().into_iter().flatten().filter_map(|a| a["error"].as_str()).collect(); if !bad.is_empty() { s.error = Some(bad.join(" ")); }
        });
    }
    fn clear_chat(&mut self) { self.messages.clear(); self.trails.clear(); self.attention.clear(); self.questions.clear(); self.contexts.clear(); }
    fn swap(&mut self, o: &mut Shelf) {
        use std::mem::swap; swap(&mut self.operation, &mut o.operation); swap(&mut self.title, &mut o.title); swap(&mut self.agents, &mut o.agents); swap(&mut self.selected, &mut o.selected); swap(&mut self.messages, &mut o.messages); swap(&mut self.trails, &mut o.trails); swap(&mut self.attention, &mut o.attention); swap(&mut self.words, &mut o.words); swap(&mut self.questions, &mut o.questions); swap(&mut self.providers, &mut o.providers); swap(&mut self.contexts, &mut o.contexts); swap(&mut self.starting, &mut o.starting); swap(&mut self.heard, &mut o.heard); swap(&mut self.dims, &mut o.dims); swap(&mut self.outputs, &mut o.outputs); swap(&mut self.changes, &mut o.changes); swap(&mut self.shells, &mut o.shells); swap(&mut self.needs_folder, &mut o.needs_folder);
    }
    /// News of a project behind the one in front goes to its own shelf.
    fn note_behind(&mut self, id: u64, e: Event, cx: &mut Context<Self>) {
        let mut o = self.shelves.remove(&id).unwrap_or_else(|| Shelf { selected: "boss".into(), ..Default::default() });
        self.swap(&mut o); self.behind = true; self.on_event(e, cx); self.behind = false; self.swap(&mut o); self.shelves.insert(id, o);
    }
    /// Another tab came to the front. What is known of it is there at once, with the steps and the time of whoever works; the
    /// rest is read again behind it.
    fn show_tab(&mut self, v: &Value, cx: &mut Context<Self>) {
        let (id, path) = (v["id"].as_u64().unwrap_or(0), PathBuf::from(v["path"].as_str().unwrap_or("")));
        if id != self.tab && id != 0 && !(self.tab == 0 && path == self.project) {
            let mut o = self.shelves.remove(&id).unwrap_or_else(|| Shelf { selected: "boss".into(), ..Default::default() });
            self.swap(&mut o); if self.tab != 0 { self.shelves.insert(self.tab, o); }
            self.needs_folder = v["needsFolder"] == json!(true); self.take_folder(path); self.pages.clear(); self.templates = Value::Null;
            if self.operation.is_some() { cx.emit(Feed::Note("opened".into(), json!(true))); } if self.unwoken.remove(&id) { for a in self.agents.clone() { self.started(a.name, cx); } } cx.notify();
        }
        if id != 0 { self.tab = id; } self.reopen(cx);
    }
    fn take_folder(&mut self, p: PathBuf) { self.project = p; crate::core::set_project(Some(&self.project)); self.workspace = self.project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(); }
    /// The messages as they are written down; one that is still on its way stays.
    fn take_messages(&mut self, v: &Value) {
        let Ok(mut m) = serde_json::from_value::<Vec<Message>>(v.clone()) else { return };
        let wait: Vec<_> = std::mem::take(&mut self.messages).into_iter().filter(|x| x.id.starts_with("pending-") && !m.iter().rev().take(20).any(|y| y.to == x.to && y.text == x.text && y.time >= x.time)).collect(); m.extend(wait); self.messages = m;
    }
    /// Reads the team and the conversation of the project in front. What is on screen stays when it is still the same one.
    pub fn reopen(&mut self, cx: &mut Context<Self>) {
        self.turn += 1; let turn = self.turn; self.loading.clear();
        self.call("info", json!([]), cx, move |s, info, cx| {
            if s.turn != turn { return } // yet another tab came to the front meanwhile
            s.needs_folder = info["needsFolder"] == json!(true); let any = info["operations"][0]["id"].is_string(); let same = any && info["operations"][0]["id"].as_str() == s.operation.as_deref() && info["workspace"].as_str().is_some_and(|w| s.project == std::path::Path::new(w));
            // The first look at a project: what its agents told meanwhile is about the conversation that is read now.
            let first = s.operation.is_none() && any; if !same { s.operation = None; cx.emit(Feed::Note("opened".into(), json!(any))); if !any { s.opening = None; }
            if let Some(w) = info["workspace"].as_str() { s.take_folder(w.into()); }
            s.agents.clear(); if first { s.messages.clear(); } else { s.clear_chat(); } s.pages.clear(); s.templates = Value::Null; s.selected = "boss".into(); } s.refresh(cx);
            if let Some(id) = info["operations"][0]["id"].as_str() { if s.opening.is_some() { s.opening = Some("Resuming operation"); } s.call("operations:resume", json!([id]), cx, move |s, r, cx| { if s.turn != turn { return } s.opening = None; s.take_operation(&r["operation"]); s.take_messages(&r["messages"]); if !same { for a in s.agents.clone() { s.started(a.name, cx); } } }); }
        });
    }
    pub fn act(&mut self, channel: &'static str, args: Value, cx: &mut Context<Self>) {
        let Some(core) = self.core.clone() else { return }; let job = cx.background_spawn(async move { core.invoke(channel, args) });
        cx.spawn(async move |this, cx| { if let Err(e) = job.await { let _ = this.update(cx, |s, cx| { s.error = Some(e.to_string()); cx.notify(); }); } }).detach();
    }
    pub fn working(&self, name: &str) -> bool { self.trails.get(name).is_some_and(|t| t.live) }
}

/// New usage numbers over the shown ones. An answer without numbers (a refresh that failed or came back empty) keeps the last good
/// numbers, so a limit does not vanish from the bar while it is being read again; "off" is taken as it is. `add`: only some providers came.
pub fn keep_usage(old: &Value, new: Value, add: bool) -> Value {
    let Some(n) = new.as_object() else { return if add { old.clone() } else { new } };
    let mut out = if add { old.as_object().cloned().unwrap_or_default() } else { serde_json::Map::new() };
    for (k, v) in n {
        let empty = v["windows"].as_array().is_none_or(|w| w.is_empty()); let had = old[k]["windows"].as_array().is_some_and(|w| !w.is_empty());
        out.insert(k.clone(), if empty && had && v["errorCode"] != json!("off") { old[k].clone() } else { v.clone() });
    }
    Value::Object(out)
}
/// What is due in second `n`: everything, only who works, the limits. While the window is hidden only what others need goes on.
fn beat(n: u32, shown: bool, back: bool) -> (bool, bool, bool) { let five = n.is_multiple_of(5); (back || shown && five, !shown && five, !shown && n.is_multiple_of(60)) }
#[cfg(test)] mod usage_kept {
    use serde_json::json;
    #[test] fn a_hidden_window_still_reads_the_limits() {
        assert_eq!(super::beat(5, true, false), (true, false, false)); assert_eq!(super::beat(7, true, true), (true, false, false)); assert_eq!(super::beat(7, true, false), (false, false, false));
        let hidden: Vec<_> = (1..=600).map(|n| super::beat(n, false, false)).collect(); assert!(hidden.iter().all(|b| !b.0)); assert_eq!((hidden.iter().filter(|b| b.1).count(), hidden.iter().filter(|b| b.2).count()), (120, 10));
    }
    #[test] fn a_failed_refresh_keeps_the_last_numbers() {
        let old = json!({ "codex": { "windows": [{ "used": 40 }] }, "antigravity": { "windows": [{ "used": 10 }] } });
        let r = super::keep_usage(&old, json!({ "codex": { "windows": [], "error": "timeout" }, "antigravity": { "windows": [{ "used": 12 }] } }), false);
        assert_eq!(r, json!({ "codex": { "windows": [{ "used": 40 }] }, "antigravity": { "windows": [{ "used": 12 }] } }));
        let off = super::keep_usage(&old, json!({ "codex": { "windows": [], "errorCode": "off" } }), true);
        assert_eq!(off["codex"]["errorCode"], "off"); assert_eq!(off["antigravity"]["windows"][0]["used"], 10);
    }
}
