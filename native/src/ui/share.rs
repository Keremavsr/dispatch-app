//! Share: packs a trained workspace into one .dispatch file, or brings one in after showing all that is inside.
use super::{kit::*, overlay::{Ask, select}};
use crate::{model::{Feed, Store}, motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::input::{InputState, TextareaState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn list(v: &Value, k: &str) -> Vec<Value> { v[k].as_array().cloned().unwrap_or_default() }
pub fn plural(n: usize, one: &str, many: &str) -> String { let many = if many.is_empty() { format!("{one}s") } else { many.to_string() }; if n == 1 { format!("1 {one}") } else { format!("{n} {many}") } }
pub fn size(n: u64) -> String { if n > 1048576 { format!("{:.1} MB", n as f64 / 1048576.) } else { format!("{} KB", ((n as f64 / 1024.).round() as u64).max(1)) } }
fn scope(s: &str) -> String { match s { "project" => "This workspace", "global" => "Every workspace", "claude-project" => "Claude Code, this project", "claude-user" => "Claude Code, personal", "dispatch-project" => "Dispatch, this workspace", "dispatch-global" => "Dispatch, every workspace", x => x }.to_string() }
fn num(v: &Value) -> usize { v.as_u64().unwrap_or(0) as usize }
/// A trained workspace by default: what lives in this workspace. Personal and global things stay off.
fn first_pick(inv: &Value) -> HashSet<String> {
    let mut out = HashSet::new();
    for (k, scopes) in [("agents", ["project", "claude-project"]), ("teams", ["project", "project"]), ("skills", ["dispatch-project", "claude-project"])] { for x in list(inv, k) { if scopes.contains(&g(&x, "scope").as_str()) { out.insert(g(&x, "id")); } } } out
}
/// What an import brought in, in one line.
fn brought(r: &Value) -> String {
    let mut out = vec![plural(num(&r["agents"]), "agent", ""), plural(num(&r["teams"]), "team", ""), plural(num(&r["skills"]), "skill", "")];
    for (k, one, many) in [("memory", "memory entry", "memory entries"), ("schedules", "paused schedule", ""), ("outputs", "output", "")] { let n = num(&r[k]); if n > 0 { out.push(plural(n, one, many)); } }
    let skipped: Vec<String> = list(r, "skipped").iter().filter_map(|x| x.as_str().map(String::from)).collect(); if !skipped.is_empty() { out.push(format!("skipped {}", skipped.join(", "))); } out.join(" · ")
}

pub struct Share {
    store: Entity<Store>, import: bool, inv: Value, read: bool, picked: HashSet<String>, memory: HashSet<&'static str>, settings: bool, outputs: bool, busy: bool, error: String, done: Option<Value>,
    name: Entity<InputState>, author: Entity<InputState>, about: Entity<TextareaState>, finds: HashMap<&'static str, Entity<InputState>>, at: Option<usize>, turn: usize,
    pack: Option<Value>, skip: HashSet<String>, into: HashMap<String, String>, take_settings: bool, take_outputs: bool, replace: bool, target: String, scope: String, result: Option<Value>, _subs: Vec<Subscription>,
}
impl EventEmitter<Ask> for Share {}
/// Something the user can take along: what is written on its row.
struct Line { id: String, name: String, about: String, note: String, pin: Option<&'static str>, on: bool, can: bool }

impl Share {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut line = |hint: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let (name, author) = (line(""), line("Optional")); let finds: HashMap<&'static str, Entity<InputState>> = [("agents", line("Filter agents")), ("teams", line("Filter teams")), ("skills", line("Filter skills"))].into();
        let about = cx.new(|cx| TextareaState::new(window, cx).placeholder(crate::lang::literal("What this setup does and how to use it, for example: makes one YouTube video a day in my format.")).auto_grow(3, 8));
        let mut subs = vec![cx.observe(&name, |_, _, cx| cx.notify()), cx.subscribe_in(&store, window, |s: &mut Self, _, e: &Feed, w, cx| if let Feed::Note(c, v) = e && c == "pack-open" { if let Some(f) = v.as_str().or(v["file"].as_str()).map(String::from) { s.open(f, w, cx); cx.emit(Ask::Go("share")); } })];
        for f in finds.values() { subs.push(cx.observe(f, |_, _, cx| cx.notify())); }
        Self { store, import: false, inv: Value::Null, read: false, picked: HashSet::new(), memory: HashSet::new(), settings: true, outputs: false, busy: false, error: String::new(), done: None, name, author, about, finds, at: None, turn: 0,
            pack: None, skip: HashSet::new(), into: HashMap::new(), take_settings: true, take_outputs: true, replace: false, target: "here".into(), scope: "project".into(), result: None, _subs: subs }
    }
    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.at = None;
        ask(&self.store, "packs:inventory", json!([]), window, cx, |s: &mut Self, r, w, cx| match r {
            Err(e) => s.error = e.to_string(),
            Ok(v) => {
                let same = s.inv["workspace"] == v["workspace"] && s.read;
                if !same { s.picked = first_pick(&v); s.memory = if num(&v["memory"]["project"]["entities"]) > 0 { ["project"].into() } else { HashSet::new() }; s.done = None; s.error.clear(); let n = g(&v, "name"); s.name.update(cx, |i, cx| i.set_value(n, w, cx)); }
                s.inv = v; s.read = true;
            }
        });
    }
    fn part(&mut self, import: bool, cx: &mut Context<Self>) { if self.import != import { self.import = import; self.turn += 1; self.error.clear(); self.at = None; cx.notify(); } }

    // ── Export ─────────────────────────────────────────────────────────────────────────────────────────────────
    fn chosen(&self, k: &str) -> Vec<String> { list(&self.inv, k).iter().map(|x| g(x, "id")).filter(|x| self.picked.contains(x)).collect() }
    fn has_settings(&self) -> bool { !list(&self.inv, "settings").is_empty() }
    fn total(&self) -> usize { self.chosen("agents").len() + self.chosen("teams").len() + self.chosen("skills").len() + self.memory.len() + (self.settings && self.has_settings()) as usize + self.outputs as usize }
    /// Turning a team on also takes the agents it is built from, so they stay editable on the other side.
    fn pick(&mut self, ids: Vec<String>, on: bool, cx: &mut Context<Self>) {
        for id in ids {
            if !on { self.picked.remove(&id); continue }
            if self.picked.insert(id.clone()) && let Some(team) = list(&self.inv, "teams").iter().find(|t| g(t, "id") == id) { for a in list(team, "uses") { if let Some(a) = a.as_str() { self.picked.insert(a.into()); } } }
        }
        self.done = None; cx.notify();
    }
    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy { return } let name = self.name.read(cx).value().trim().to_string(); let safe: String = name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '-' } else { c }).collect();
        let what = json!({ "agents": self.chosen("agents"), "teams": self.chosen("teams"), "skills": self.chosen("skills"), "memory": self.memory.iter().collect::<Vec<_>>(), "settings": self.settings && self.has_settings(), "outputs": self.outputs });
        let meta = json!({ "name": name, "author": self.author.read(cx).value().to_string(), "description": self.about.read(cx).value().to_string() });
        save_path(&safe, window, cx, move |s, file, w, cx| { s.busy = true; s.error.clear(); s.done = None; ask(&s.store, "packs:export", json!([what, meta, file]), w, cx, |s: &mut Self, r, _, _| { s.busy = false; match r { Ok(v) if v.is_object() => s.done = Some(v), Ok(_) => {} Err(e) => s.error = e.to_string() } }); });
    }

    // ── Import ─────────────────────────────────────────────────────────────────────────────────────────────────
    pub fn open(&mut self, file: String, window: &mut Window, cx: &mut Context<Self>) {
        self.part(true, cx); self.error.clear();
        ask(&self.store, "packs:open", json!([file]), window, cx, |s: &mut Self, r, _, cx| match r {
            Err(e) => s.error = e.to_string(),
            // A file with the settings of another computer belongs to Settings.
            Ok(v) if v["settingsFile"].is_string() => cx.emit(Ask::Moved(g(&v, "settingsFile"))),
            Ok(v) if v.is_object() => { s.into = v["memory"].as_object().map(|m| m.keys().map(|k| (k.clone(), if k == "project" { "project".into() } else { String::new() })).collect()).unwrap_or_default(); s.skip.clear(); s.result = None; s.pack = Some(v); s.turn += 1; }
            Ok(_) => {}
        });
    }
    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) { pick_path(true, window, cx, |s: &mut Self, p, w, cx| s.take(&p, w, cx)); }
    fn take(&mut self, p: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dispatch")) { self.open(p.to_string_lossy().into_owned(), window, cx); } else { self.error = "Drop a .dispatch file.".into(); cx.notify(); }
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) { if let Some(p) = self.pack.take() { ask(&self.store, "packs:discard", json!([p["id"]]), window, cx, |_: &mut Self, _, _, _| {}); } self.turn += 1; self.error.clear(); cx.notify(); }
    fn inside(&self) -> Vec<(&'static str, Value)> { let Some(p) = &self.pack else { return vec![] }; [("agents", "Agent"), ("teams", "Team"), ("skills", "Skill")].iter().flat_map(|(k, n)| list(p, k).into_iter().map(|x| (*n, x))).collect() }
    fn bring(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.pack.is_none() { return }
        if self.target == "here" { return self.bring_to(None, window, cx) } pick_path(false, window, cx, |s: &mut Self, p, w, cx| s.bring_to(Some(p.to_string_lossy().into_owned()), w, cx));
    }
    fn bring_to(&mut self, folder: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.pack.clone() else { return }; self.busy = true; self.error.clear(); cx.notify();
        let keep = |k: &str| list(&p, k).iter().map(|x| g(x, "path")).filter(|x| !self.skip.contains(x)).collect::<Vec<_>>(); let memory: serde_json::Map<String, Value> = self.into.iter().map(|(k, v)| (k.clone(), if v.is_empty() { Value::Null } else { json!(v) })).collect();
        let choice = json!({ "agents": keep("agents"), "teams": keep("teams"), "skills": keep("skills"), "memory": memory, "settings": self.take_settings, "scope": self.scope, "replace": self.replace, "outputs": self.take_outputs });
        let away = folder.is_some(); let folder = folder.map(Value::from).unwrap_or(json!(false));
        ask(&self.store, "packs:import", json!([p["id"], choice, folder]), window, cx, move |s: &mut Self, r, w, cx| { s.busy = false; match r {
            Err(e) => s.error = e.to_string(), Ok(v) if v.is_object() => { let there = g(&v, "workspace"); s.result = Some(v); s.pack = None; s.turn += 1; s.read = false; if away && !there.is_empty() { cx.emit(Ask::Project(there)); } else { s.load(w, cx); } } Ok(_) => {}
        } });
    }

    // ── Pieces ─────────────────────────────────────────────────────────────────────────────────────────────────
    /// One step of the page: what it is on the left, the controls on the right. The one being worked on stays bright.
    fn step(&self, n: usize, title: &'static str, hint: &str, tools: Option<AnyElement>, body: AnyElement, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let dim = self.at.is_some_and(|a| a != n); let key = self.turn * 100 + n;
        let head = col().flex_none().map(|d| if narrow { d.w_full() } else { d.w(px(220.)) })
            .child(div().flex().items_start().gap(px(16.)).child(mono(format!("{n:02}"), 12., cx).pt(px(3.)).text_color(th.text_3)).child(display(title, 22., cx).flex_1().min_w_0())).child(div().mt(px(4.)).text_size(px(12.)).line_height(relative(1.5)).text_color(th.text_3).child(hint.to_string())).children(tools.map(|x| div().mt(px(10.)).child(x)));
        let inner = div().flex().py(px(26.)).border_t_1().border_color(th.line).map(|d| if narrow { d.flex_col().gap(px(12.)) } else { d.gap(px(28.)) }).child(head).child(col().flex_1().min_w_0().gap(px(10.)).child(body));
        div().id(("step", n)).on_mouse_down(MouseButton::Left, cx.listener(move |s, _, _, cx| { cx.stop_propagation(); if s.at != Some(n) { s.at = Some(n); cx.notify(); } }))
            .child(motion::rise(inner, ("step-in", key), 10., (n as u64 - 1).min(3) * 60, cx)).with_spring(("step-dim", n), SpringAnimation::new(motion::spring(cx)).to(if dim { 0.5f32 } else { 1. }), |e, v| e.opacity(v.clamp(0., 1.))).into_any_element()
    }
    fn rows(&self, key: &'static str, verb: &'static str, lines: Vec<Line>, press: impl Fn(&mut Self, &str, bool, &mut Context<Self>) + 'static, extra: Vec<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let press = std::rc::Rc::new(press); let count = lines.len(); let many = count + extra.len(); let mut out: Vec<AnyElement> = extra;
        for (i, l) in lines.into_iter().enumerate() {
            let press = press.clone(); let (id, on, can) = (l.id.clone(), l.on, l.can); let first = out.is_empty();
            out.push(row().id((key, i)).gap(px(12.)).px(px(12.)).py(px(10.)).when(!first, |d| d.border_t_1().border_color(th.line)).when(first, |d| d.rounded_t(px(21.))).when(i + 1 == count, |d| d.rounded_b(px(21.))).when(can, |d| d.cursor_pointer().soft(th.hover))
                .child(col().relative().flex_1().min_w_0().gap(px(1.)).when(!can, |d| d.opacity(0.5)).child(row().gap(px(6.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(div().min_w_0().truncate().child(l.name.clone())).children(l.pin.map(|p| div().flex_none().px(px(6.)).rounded(px(6.)).bg(th.raised).text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(th.text_2).child(p)))).child(div().text_size(px(12.)).line_height(relative(1.35)).line_clamp(2).text_color(th.text_3).child(if l.about.is_empty() { "No description".into() } else { l.about })))
                .when(!l.note.is_empty(), |d| d.child(div().relative().flex_none().text_size(px(12.)).text_color(th.text_3).child(l.note)))
                .child(div().relative().when(!can, |d| d.opacity(0.4)).child(switch((key, 1000 + i), format!("{verb} {}", l.name), on, cx)))
                .when(can, |d| d.on_click(cx.listener(move |s, _, _, cx| press(s, &id, !on, cx)))).into_any_element());
        }
        div().id(key).max_h(px(318.)).when(many > 5, |d| d.overflow_y_scroll()).overflow_x_hidden().rounded(px(22.)).border_1().border_color(th.line_strong).children(out).into_any_element()
    }
    fn group(&self, n: usize, key: &'static str, title: &'static str, hint: &'static str, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let all = list(&self.inv, key); let on = self.chosen(key).len(); let find = &self.finds[key]; let q = if all.len() > 8 { find.read(cx).value().trim().to_lowercase() } else { String::new() };
        let shown: Vec<&Value> = all.iter().filter(|x| q.is_empty() || format!("{} {}", g(x, "name"), g(x, "description")).to_lowercase().contains(&q)).collect(); let ids: Vec<String> = shown.iter().map(|x| g(x, "id")).collect();
        let lines: Vec<Line> = shown.iter().map(|x| { let s = g(x, "scope"); let note = match key { "agents" => format!("{}{} · {}", if x["role"] == json!("boss") { "Boss · " } else { "" }, g(x, "provider"), scope(&s)), "teams" => format!("{} · {}", plural(num(&x["members"]), "member", ""), scope(&s)), _ => { let k = num(&x["scripts"]); format!("{}{}", scope(&s), if k > 0 { format!(" · {}", plural(k, "script", "")) } else { String::new() }) } }; Line { id: g(x, "id"), name: g(x, "name"), about: g(x, "description"), note, pin: None, on: self.picked.contains(&g(x, "id")), can: true } }).collect();
        let quiet = |id: &'static str, word: &'static str, on: bool, cx: &mut Context<Self>| { let ids = ids.clone(); row().id((key, if on { 2001usize } else { 2002 })).control(id).h(px(24.)).px(px(10.)).rounded_full().cursor_pointer().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(th.text_2).soft(th.hover).child(div().relative().child(word)).on_click(cx.listener(move |s, _, _, cx| s.pick(ids.clone(), on, cx))) };
        let tools = row().justify_between().gap(px(8.)).when(narrow, |d| d.justify_start()).child(div().text_size(px(12.)).text_color(th.text_2).child(format!("{on} of {} selected", all.len()))).when(all.len() > 1, |d| d.child(row().child(quiet("Select all", "All", true, cx)).child(quiet("Select none", "None", false, cx)))).into_any_element();
        let empty = shown.is_empty(); let body = col().gap(px(10.)).when(all.len() > 8, |d| d.child(row().relative().child(input_box(find, cx))))
            .child(if empty { div().px(px(12.)).py(px(10.)).rounded(px(22.)).border_1().border_color(th.line_strong).text_size(px(12.)).text_color(th.text_3).child(format!("Nothing matches \"{q}\".")).into_any_element() } else { self.rows(key, "Export", lines, |s, id, on, cx| s.pick(vec![id.into()], on, cx), vec![], cx) });
        self.step(n, title, hint, Some(tools), body.into_any_element(), narrow, cx)
    }
    fn lead(&self, a: &'static str, b: &'static str, cx: &App) -> Div { let th = t(cx); let text = format!("{a}.dispatch{b}"); let bold = a.len()..a.len() + 9; div().max_w(px(900.)).mb(px(12.)).text_size(px(13.)).line_height(relative(1.5)).text_color(th.text_2).child(StyledText::new(text).with_highlights([(bold, HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() })])) }
    fn bar(&self, words: String, note: Option<String>, acts: Vec<AnyElement>, cx: &App) -> AnyElement {
        let th = t(cx); let bad = !self.error.is_empty();
        div().flex_none().mx(px(16.)).mb(px(16.)).px(px(16.)).min_h(px(64.)).rounded(px(22.)).bg(th.raised).flex().items_center().justify_center().child(row().w_full().max_w(px(1024.)).gap(px(8.)).py(px(10.)).px(px(12.))
            .child(col().flex_1().min_w_0().text_size(px(13.)).child(if bad { div().text_color(th.danger).child(self.error.clone()) } else { div().font_weight(FontWeight::SEMIBOLD).truncate().child(words) }).when(!bad, |d| d.children(note.map(|n| div().truncate().text_size(px(12.)).text_color(th.text_3).child(n))))).children(acts)).into_any_element()
    }
    fn export_page(&mut self, narrow: bool, cx: &mut Context<Self>) -> (Vec<AnyElement>, Option<AnyElement>) {
        let th = t(cx); if !self.read { return (if self.error.is_empty() { vec![] } else { vec![div().text_color(th.danger).text_size(px(13.)).child(self.error.clone()).into_any_element()] }, None) }
        let mut out = vec![motion::rise(self.lead("Pack what this workspace has learned into one ", " file. Whoever opens it gets the same setup. Chats, logs and sign-ins are never included.", cx), ("share-lead", self.turn), 10., 0, cx).into_any_element()];
        let two = div().flex().gap(px(14.)).when(narrow, |d| d.flex_col()).child(labeled("Name", "", input_box(&self.name, cx), cx).flex_1()).child(labeled("Author", "", input_box(&self.author, cx), cx).flex_1());
        let about = col().gap(px(14.)).child(two).child(labeled("Description", "", area_box(&self.about, cx), cx)).into_any_element(); let mut n = 1;
        out.push(self.step(n, "About the pack", "Shown to whoever opens the file, before anything is added.", None, about, narrow, cx)); let mut missing = vec![];
        for (k, title, hint, word) in [("agents", "Agents", "Agent templates: role, provider and model.", "agent templates"), ("teams", "Teams", "A boss with its members. Turning a team on also turns on the agents it is built from.", "teams"), ("skills", "Skills", "Skills installed in Dispatch or in Claude Code.", "skills")] { if list(&self.inv, k).is_empty() { missing.push(word); } else { n += 1; out.push(self.group(n, k, title, hint, narrow, cx)); } }
        if !missing.is_empty() { n += 1; let last = missing.pop().unwrap_or_default(); let words = if missing.is_empty() { last.to_string() } else { format!("{} or {last}", missing.join(", ")) }; let body = div().text_size(px(12.)).text_color(th.text_2).child(format!("This workspace has no {words} to pack.")).into_any_element(); out.push(self.step(n, "Not here yet", "Make them under Agent templates and Skills; they show up here.", None, body, narrow, cx)); }
        let mem = |k: &'static str, name: &str, about: &str| { let m = &self.inv["memory"][k]; let e = num(&m["entities"]); Line { id: k.into(), name: name.into(), about: about.into(), note: if e > 0 { format!("{} · {}", plural(e, "entry", "entries"), plural(num(&m["relations"]), "link", "")) } else { "Empty".into() }, pin: None, on: self.memory.contains(k), can: e > 0 } };
        let mut lines = vec![mem("project", "Workspace memory", "What the boss learned in this workspace."), mem("global", "Global memory", "Facts kept for every workspace. Often about you, so check it before you share.")];
        if self.has_settings() { lines.push(Line { id: "settings".into(), name: "Workspace settings".into(), about: "Boss provider choice, which templates the boss sees, memory switches and schedules (they arrive paused).".into(), note: plural(list(&self.inv, "settings").len(), "file", ""), pin: None, on: self.settings, can: true }); }
        let o = &self.inv["outputs"]; if num(&o["files"]) > 0 { lines.push(Line { id: "outputs".into(), name: "Outputs".into(), about: "Files the agents produced, as examples of the result. Up to 200 MB.".into(), note: format!("{} · {}", plural(num(&o["files"]), "file", ""), size(o["bytes"].as_u64().unwrap_or(0))), pin: None, on: self.outputs, can: true }); }
        let body = self.rows("extras", "Export", lines, |s, id, on, cx| { match id { "settings" => s.settings = on, "outputs" => s.outputs = on, k => { let k = if k == "project" { "project" } else { "global" }; if on { s.memory.insert(k); } else { s.memory.remove(k); } } } s.done = None; cx.notify(); }, vec![], cx);
        out.push(self.step(n + 1, "Memory and extras", "What the boss knows, and optional workspace files.", None, body, narrow, cx));
        let total = self.total(); let scripts: usize = list(&self.inv, "skills").iter().filter(|s| self.picked.contains(&g(s, "id"))).map(|s| num(&s["scripts"])).sum(); let off = total == 0 || self.busy || self.name.read(cx).value().trim().is_empty(); let mut acts = vec![];
        let (words, note) = match &self.done { Some(d) => { let f = g(d, "file"); acts.push(button("pack-show", "Show in folder", false, false, cx).on_click(move |_, _, cx| cx.reveal_path(std::path::Path::new(&f))).into_any_element()); (format!("Saved · {}", size(d["size"].as_u64().unwrap_or(0))), Some(g(d, "file"))) } None => (if total > 0 { format!("{} in this pack", plural(total, "item", "")) } else { "Nothing selected yet".into() }, (scripts > 0).then(|| format!("Includes {}. People who import the pack are warned.", plural(scripts, "script", "")))) };
        acts.push(big("pack-export", "upload", if self.busy { "Exporting…" } else { "Export pack" }, off, cx).when(!off, |d| d.on_click(cx.listener(|s, _, w, cx| s.export(w, cx)))).into_any_element()); (out, Some(self.bar(words, note, acts, cx)))
    }
    fn import_page(&mut self, narrow: bool, cx: &mut Context<Self>) -> (Vec<AnyElement>, Option<AnyElement>) {
        let th = t(cx);
        let Some(p) = self.pack.clone() else {
            let mut out = vec![motion::rise(self.lead("Open a ", " file someone shared. You see everything inside before anything is added.", cx), ("share-lead", self.turn), 10., 0, cx).into_any_element()];
            if let Some(r) = &self.result { out.push(motion::rise(col().gap(px(2.)).mb(px(16.)).px(px(14.)).py(px(12.)).rounded(px(22.)).border_1().border_color(th.line_strong).text_size(px(13.)).child(div().font_weight(FontWeight::SEMIBOLD).child(crate::lang::literal("Imported"))).child(div().text_size(px(12.)).text_color(th.text_2).child(brought(r))), ("share-result", self.turn), 10., 0, cx).into_any_element()); }
            let (over, line) = (th.hover, th.text_3);
            out.push(motion::rise(col().id("pack-drop").items_center().justify_center().gap(px(4.)).min_h(px(260.)).p(px(32.)).rounded(px(22.)).border_1().border_color(th.line_strong).bg(th.surface).text_center().drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(over).border_color(line)).on_drop(cx.listener(|s, p: &ExternalPaths, w, cx| if let Some(p) = p.paths().first().cloned() { s.error.clear(); s.take(&p, w, cx); }))
                .child(div().mb(px(6.)).child(icon("download", 22., th.text_3))).child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(crate::lang::literal("Drop a .dispatch file here"))).child(div().mb(px(14.)).text_size(px(12.)).text_color(th.text_3).child(crate::lang::literal("or double-click one in your folders, it opens here too")))
                .child(button("pack-choose", "Choose a file…", true, false, cx).on_click(cx.listener(|s, _, w, cx| { s.error.clear(); s.choose(w, cx); }))).when(!self.error.is_empty(), |d| d.child(div().mt(px(10.)).text_size(px(12.5)).text_color(th.danger).child(self.error.clone()))), ("pack-drop-in", self.turn), 10., 60, cx).into_any_element());
            return (out, None)
        };
        let m = &p["manifest"]; let by = [if g(m, "author").is_empty() { String::new() } else { format!("by {}", g(m, "author")) }, g(m, "created").get(..10).map(|d| d.split('-').rev().collect::<Vec<_>>().join(".")).unwrap_or_default()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
        let mut out = vec![motion::rise(col().gap(px(2.)).pb(px(20.)).child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(g(m, "name"))).child(div().text_size(px(12.)).text_color(th.text_3).child(by)).when(!g(m, "description").is_empty(), |d| d.child(div().mt(px(8.)).max_w(px(720.)).text_size(px(13.)).line_height(relative(1.5)).text_color(th.text_2).child(g(m, "description")))), ("pack-head", self.turn), 10., 0, cx).into_any_element()];
        for w in list(&p, "warnings") { out.push(div().mb(px(16.)).px(px(12.)).py(px(8.)).rounded(px(12.)).bg(th.raised).border_1().border_color(th.line_strong).text_size(px(12.)).child(w.as_str().unwrap_or_default().to_string()).into_any_element()); }
        let items = self.inside(); let taking = items.iter().filter(|(_, x)| !self.skip.contains(&g(x, "path"))).count(); let mut n = 0;
        if !items.is_empty() {
            n += 1; let lines: Vec<Line> = items.iter().map(|(kind, x)| { let mut note = kind.to_string(); if !g(x, "provider").is_empty() { note += &format!(" · {}", g(x, "provider")); } if x["members"].is_number() { note += &format!(" · {}", plural(num(&x["members"]), "member", "")); } if num(&x["scripts"]) > 0 { note += &format!(" · {}", plural(num(&x["scripts"]), "script", "")); }
                Line { id: g(x, "path"), name: g(x, "name"), about: g(x, "description"), note, pin: (x["exists"] == json!(true)).then_some(if self.replace { "Replaces yours" } else { "You have one, skipped" }), on: !self.skip.contains(&g(x, "path")), can: true } }).collect();
            let body = self.rows("inside", "Import", lines, |s, id, on, cx| { if on { s.skip.remove(id); } else { s.skip.insert(id.into()); } cx.notify(); }, vec![], cx); let count = div().text_size(px(12.)).text_color(th.text_2).child(format!("{taking} of {} selected", items.len())).into_any_element();
            out.push(self.step(n, "What comes in", "Turn off anything you do not want.", Some(count), body, narrow, cx));
        }
        let memory = p["memory"].as_object().cloned().unwrap_or_default(); let (set, outs) = (!list(&p, "settings").is_empty(), p["outputs"].is_object());
        if set || outs || !memory.is_empty() {
            n += 1; let mut extra = vec![];
            for (i, (k, m)) in memory.iter().enumerate() { let key = k.clone(); let now = self.into.get(k).cloned().unwrap_or_default(); let pick = select(("pack-mem", i), format!("Import {k} memory"), now, vec![("project".into(), "Add to this workspace's memory".into()), ("global".into(), "Add to my global memory".into()), (String::new(), "Do not import".into())], Some(280.), move |s: &mut Self, v, _, cx| { s.into.insert(key.clone(), v); cx.notify(); }, cx);
                extra.push(row().gap(px(12.)).px(px(12.)).py(px(10.)).when(i > 0, |d| d.border_t_1().border_color(th.line)).child(col().flex_1().min_w_0().gap(px(1.)).child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(if k == "project" { "Their workspace memory" } else { "Their global memory" })).child(div().text_size(px(12.)).text_color(th.text_3).child(plural(num(&m["entities"]), "entry", "entries")))).child(pick).into_any_element()); }
            let mut lines = vec![]; if set { lines.push(Line { id: "settings".into(), name: "Workspace settings".into(), about: "Boss provider choice, visible templates, memory switches.".into(), note: String::new(), pin: None, on: self.take_settings, can: true }); }
            if outs { lines.push(Line { id: "outputs".into(), name: "Outputs".into(), about: "Example results, copied to .dispatch/outputs.".into(), note: format!("{} · {}", plural(num(&p["outputs"]["files"]), "file", ""), size(p["outputs"]["bytes"].as_u64().unwrap_or(0))), pin: None, on: self.take_outputs, can: true }); }
            let body = self.rows("in-extras", "Import", lines, |s, id, on, cx| { if id == "settings" { s.take_settings = on } else { s.take_outputs = on } cx.notify(); }, extra, cx); out.push(self.step(n, "Memory and extras", "What their boss knew, and optional workspace files.", None, body, narrow, cx));
        }
        let twice = items.iter().filter(|(_, x)| x["exists"] == json!(true) && !self.skip.contains(&g(x, "path"))).count(); let about = if twice > 0 { format!("{} with a name you already have {}.", plural(twice, "item", ""), if self.replace { "will be replaced" } else { "will be skipped" }) } else { "Nothing in this pack has a name you already use.".into() };
        let into = select("pack-target", "Import target", self.target.clone(), vec![("here".into(), "This workspace".into()), ("new".into(), "A new folder…".into())], None, |s: &mut Self, v, _, cx| { s.target = v; cx.notify(); }, cx); let whom = select("pack-scope", "Import scope", self.scope.clone(), vec![("project".into(), "That workspace only".into()), ("global".into(), "Every workspace".into())], None, |s: &mut Self, v, _, cx| { s.scope = v; cx.notify(); }, cx);
        let same = self.rows("same", "Import", vec![Line { id: "replace".into(), name: "Replace mine".into(), about, note: String::new(), pin: None, on: self.replace, can: true }], |s, _, on, cx| { s.replace = on; cx.notify(); }, vec![], cx);
        let body = col().gap(px(10.)).child(div().flex().gap(px(14.)).when(narrow, |d| d.flex_col()).child(labeled("Import into", "", into, cx).flex_1()).child(labeled("Agents, teams and skills for", "", whom, cx).flex_1())).child(same).into_any_element(); out.push(self.step(n + 1, "Where it goes", "Nothing of yours is overwritten unless you say so.", None, body, narrow, cx));
        let acts = vec![button("pack-cancel", "Cancel", false, false, cx).on_click(cx.listener(|s, _, w, cx| s.close(w, cx))).into_any_element(), big("pack-import", "download", if self.busy { "Importing…" } else { "Import" }, self.busy, cx).when(!self.busy, |d| d.on_click(cx.listener(|s, _, w, cx| s.bring(w, cx)))).into_any_element()];
        (out, Some(self.bar(format!("{} to import", plural(taking, "item", "")), Some(g(&p, "file")), acts, cx)))
    }
}
/// The one big button of the page.
fn big(id: &'static str, art: &str, label: &'static str, off: bool, cx: &App) -> Press { let th = t(cx); let fg = if off { th.text_3 } else { th.on_primary }; row().id(id).control(label).h(px(44.)).px(px(22.)).gap(px(8.)).flex_none().rounded_full().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(fg).map(|d| if off { d.bg(th.selected) } else { d.bg(th.primary).cursor_pointer().hover(|s| s.opacity(0.9)).active(|s| s.opacity(0.78)) }).child(icon(art, 16., fg)).child(tr(label)) }

impl Render for Share {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = window.viewport_size().width < px(1100.); let (body, bar) = if self.import { self.import_page(narrow, cx) } else { self.export_page(narrow, cx) }; let me = cx.entity().downgrade();
        let head = row().gap(px(22.)).child(display("Share", 46., cx)).child(segment("share-part", &[("Export", None), ("Import", None)], self.import as usize, false, move |i, _, cx| { let _ = me.update(cx, |s, cx| s.part(i == 1, cx)); }, cx));
        let key = ("share-scroll", self.turn);
        col().size_full().on_mouse_down(MouseButton::Left, cx.listener(|s, _, _, cx| if s.at.take().is_some() { cx.notify(); }))
            .child(div().flex_none().px(px(28.)).pt(px(24.)).pb(px(12.)).flex().justify_center().child(div().w_full().max_w(px(1024.)).child(head)))
            .child(div().id(key).flex_1().min_h_0().overflow_y_scroll().px(px(28.)).child(div().flex().justify_center().child(col().w_full().max_w(px(1024.)).pb(px(8.)).children(body)))).children(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn words() { assert_eq!(plural(1, "entry", "entries"), "1 entry"); assert_eq!(plural(0, "agent", ""), "0 agents"); assert_eq!(size(10), "1 KB"); assert_eq!(size(3 * 1048576), "3.0 MB"); }
    #[::core::prelude::v1::test]
    fn personal_things_stay_off() {
        let inv = json!({ "agents": [{ "id": "a", "scope": "project" }, { "id": "b", "scope": "global" }], "teams": [{ "id": "c", "scope": "project" }], "skills": [{ "id": "d", "scope": "claude-user" }, { "id": "e", "scope": "dispatch-project" }] });
        let p = first_pick(&inv); assert_eq!(p, ["a", "c", "e"].map(String::from).into());
        assert_eq!(brought(&json!({ "agents": 1, "teams": 0, "skills": 2, "memory": 1, "skipped": ["x"] })), "1 agent · 0 teams · 2 skills · 1 memory entry · skipped x");
    }
}
