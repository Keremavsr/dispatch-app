//! "New agent": pick a template, or a provider and model and say who the agent is.
use super::{kit::*, pages::provider_name, picker::{Changed, Choice, Picker, strings}};
use crate::{model::{Agent, Store}, motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::input::{Input, InputEvent, InputState, Textarea, TextareaState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::collections::HashMap;

pub enum EnlistEvent { Close, Done, Providers }
/// Which connected apps the agent gets.
#[derive(Clone, Copy, PartialEq)] enum Apps { All, Pick, None }
pub struct Enlist { store: Entity<Store>, choice: Option<Value>, picker: Entity<Picker>, filter: Entity<InputState>, name: Entity<InputState>, identity: Entity<TextareaState>, task: Entity<TextareaState>, health: HashMap<String, Option<Value>>, tools: Vec<String>, approve: bool, apps: Apps, picked: Vec<String>, accounts: Vec<Value>, account: Option<(String, String)>, more: bool, busy: bool, scroll: ScrollHandle, _subs: Vec<Subscription> }
impl EventEmitter<EnlistEvent> for Enlist {}
pub const TOOLS: [(&str, &str, &str); 7] = [
    ("bellyflop", "Bellyflop", "Use this computer: open apps, click, type and read any window (Windows)"), ("rustxng", "RustXNG", "Web search and page reading"), ("ddgs", "DDGS", "Images, videos and news"), ("comfyui", "ComfyUI", "Generate images, video, audio, music and 3D with local workflows"),
    ("voicestudio", "VoiceStudio", "Clone voices, generate speech, transcribe audio"), ("blender", "Blender", "Clean up, texture and export 3D models in Blender"), ("unreal", "Unreal Engine", "Work in the open Unreal editor: Blueprints, actors, levels, C++ and tests"),
];
const HINT: &str = "Who is this agent? e.g. A careful reviewer who reads diffs for bugs, security holes and missing tests, and reports findings ranked by severity.";
const REPORT: &str = "Report back with dispatch send when you finish.";
fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
/// The apps the user has signed in to: id and name.
pub fn connected(s: &Store) -> Vec<(String, String)> {
    let Some(Ok(v)) = s.pages.get("connectors:list") else { return vec![] }; let l = if v.is_array() { v } else { &v["connections"] };
    l.as_array().into_iter().flatten().filter(|c| c["status"] != json!("expired")).map(|c| (g(c, "id"), if g(c, "label").is_empty() { g(c, "name") } else { format!("{} · {}", g(c, "name"), g(c, "label")) })).collect()
}
/// The signed-in accounts of a provider; empty when there is only one, so nothing is asked.
fn choices(all: &[Value], provider: &str) -> Vec<Value> { let l: Vec<Value> = all.iter().filter(|a| a["provider"] == provider && a["signedIn"] == json!(true)).cloned().collect(); if l.len() > 1 { l } else { vec![] } }
/// `coder-1`, then `coder-2`…, as the old dialog named them.
pub fn next_name(base: &str, taken: &[String]) -> String { (1..).map(|i| format!("{base}-{i}")).find(|n| !taken.contains(n)).unwrap_or_default() }
fn first_sentence(s: &str) -> String { let end = s.char_indices().zip(s.chars().skip(1).chain([' '])).find(|((_, c), n)| matches!(c, '.' | '!' | '?') && n.is_whitespace()).map(|((i, c), _)| i + c.len_utf8()); s[..end.unwrap_or(s.len())].to_string() }
/// What is sent to the core for a template, or for an agent made here (`quick`).
pub fn template(base: Option<&Value>, name: &str, identity: &str, c: &Choice, tools: &[String], approve: bool, apps: &str) -> Value {
    let quick = base.is_none(); let mut v = base.cloned().unwrap_or_else(|| json!({ "file": "" }));
    if quick { let id = identity.trim(); v["name"] = json!(name); v["description"] = json!(first_sentence(id)); v["body"] = json!(format!("{}\n\n{REPORT}", if id.is_empty() { "You are a focused specialist." } else { id })); for (k, x) in [("provider", &c.provider), ("model", &c.model), ("effort", &c.effort), ("permission", &c.permission)] { v[k] = json!(x); } }
    if !v["extra"].is_object() { v["extra"] = json!({}); } let mut put = |k: &str, x: &str| { if let Some(o) = v["extra"].as_object_mut() { if x.is_empty() { o.remove(k); } else { o.insert(k.into(), json!(x)); } } };
    put("dispatch_mcp", &tools.join(",")); put("dispatch_approve", if approve { "auto" } else { "" }); put("dispatch_apps", apps); if quick { put("codex_fast", &c.speed); } v
}

impl Enlist {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        store.update(cx, |s, cx| { s.load_page("connectors:list", cx); s.fetch("templates:list", json!([]), cx, |s, v| { s.learn(v); true }); });
        let first = strings(&store.read(cx).templates["models"]["claude"]).first().cloned().unwrap_or_default(); let s2 = store.clone();
        let picker = cx.new(|cx| Picker::new(s2, Choice { provider: "claude".into(), model: first, ..Default::default() }, window, cx));
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(crate::lang::literal("Filter templates"))); let name = cx.new(|cx| InputState::new(window, cx));
        let identity = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 7));
        let task = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 7).placeholder(crate::lang::literal("What should this agent start with?")));
        let subs = vec![
            cx.observe(&store, |_, _, cx| cx.notify()), cx.observe(&filter, |_, _, cx| cx.notify()), cx.observe(&name, |_, _, cx| cx.notify()), cx.observe(&identity, |_, _, cx| cx.notify()),
            cx.subscribe(&picker, |s: &mut Self, p, _: &Changed, cx| { let p = p.read(cx).value.provider.clone(); s.check(p, cx); cx.notify(); }),
            cx.subscribe_in(&name, window, |s: &mut Self, _, e: &InputEvent, _, cx| if matches!(e, InputEvent::PressEnter { .. }) { s.submit(cx) }),
        ];
        let mut s = Self { store, choice: None, picker, filter, name, identity, task, health: HashMap::new(), tools: vec![], approve: false, apps: Apps::All, picked: vec![], accounts: vec![], account: None, more: false, busy: false, scroll: ScrollHandle::new(), _subs: subs };
        s.load_accounts(cx); s.pick(None, window, cx); s.name.update(cx, |n, cx| n.focus(window, cx)); s
    }
    /// Escape closes the model list first. Says whether there was one to close.
    pub fn escape(&mut self, cx: &mut Context<Self>) -> bool { self.picker.update(cx, |p, cx| p.close(cx)) }
    fn load_accounts(&mut self, cx: &mut Context<Self>) {
        let Some(core) = self.store.read(cx).core.clone() else { return }; let job = cx.background_spawn(async move { core.invoke("accounts:list", json!([])) });
        cx.spawn(async move |this, cx| { if let Ok(Value::Array(l)) = job.await { let _ = this.update(cx, |s, cx| { s.accounts = l; cx.notify(); }); } }).detach();
    }
    /// The account chosen for the provider shown now; none means the one in use.
    fn chosen(&self, cx: &App) -> Option<String> { let p = self.provider(cx); let id = self.account.as_ref().filter(|a| a.0 == p).map(|a| a.1.clone())?; choices(&self.accounts, &p).iter().any(|a| g(a, "id") == id).then_some(id) }
    fn account_field(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let th = t(cx); let hover = th.hover; let hi = th.text; let p = self.provider(cx); let l = choices(&self.accounts, &p); if l.is_empty() { return None } let now = self.chosen(cx);
        let pills = l.into_iter().enumerate().map(|(i, a)| { let (id, name, mail, active) = (g(&a, "id"), g(&a, "label"), g(&a, "email"), a["active"] == json!(true)); let on = now.as_ref().map_or(active, |n| *n == id); let p = p.clone();
            row().id(("enlist-account", i)).control(name.clone()).h(px(30.)).max_w(px(220.)).px(px(12.)).rounded_full().cursor_pointer().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).bg(if on { th.text } else { th.raised }).text_color(if on { th.bg } else { th.text_2 }).when(!on, |d| d.soft(hover).hover(move |s| s.text_color(hi))).child(div().min_w_0().truncate().child(name))
                .when(!mail.is_empty(), |d| d.tooltip(move |_, cx| super::picker::hint(mail.clone(), cx))).on_click(cx.listener(move |s, _, _, cx| { s.account = (!active).then(|| (p.clone(), id.clone())); cx.notify(); })) }).collect::<Vec<_>>();
        Some(col().gap(px(6.)).child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(th.text_2).child(crate::lang::literal("Account"))).child(row().flex_wrap().gap(px(6.)).children(pills)).into_any_element())
    }
    /// Asks once per provider whether its CLI is installed and signed in.
    fn check(&mut self, p: String, cx: &mut Context<Self>) {
        if self.health.contains_key(&p) { return } let Some(core) = self.store.read(cx).core.clone() else { return }; self.health.insert(p.clone(), None); let q = p.clone(); let job = cx.background_spawn(async move { core.invoke("providers:check", json!([q])) });
        cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| { match r { Ok(v) => { s.health.insert(p, Some(v)); } Err(_) => { s.health.remove(&p); } } cx.notify(); }); }).detach();
    }
    fn pick(&mut self, x: Option<Value>, window: &mut Window, cx: &mut Context<Self>) {
        let taken: Vec<String> = self.store.read(cx).agents.iter().map(|a| a.name.clone()).collect(); let base = x.as_ref().map(|v| g(v, "name")).unwrap_or_else(|| "agent".into()); let p = x.as_ref().map(|v| g(v, "provider")).unwrap_or_else(|| self.picker.read(cx).value.provider.clone());
        let extra = x.as_ref().map(|v| v["extra"].clone()).unwrap_or(Value::Null); let list = |k: &str| g(&extra, k).split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect::<Vec<_>>();
        self.tools = list("dispatch_mcp"); self.approve = extra["dispatch_approve"] == json!("auto"); self.picked = list("dispatch_apps"); self.apps = match g(&extra, "dispatch_apps").as_str() { "" | "all" => Apps::All, "none" => Apps::None, _ => Apps::Pick }; self.account = Some((p.clone(), g(&extra, "dispatch_account"))).filter(|a| !a.1.is_empty());
        self.choice = x; self.name.update(cx, |n, cx| n.set_value(next_name(&base, &taken), window, cx)); self.check(p, cx); self.scroll.set_offset(point(px(0.), px(0.))); cx.notify();
    }
    fn provider(&self, cx: &App) -> String { self.choice.as_ref().map(|v| g(v, "provider")).unwrap_or_else(|| self.picker.read(cx).value.provider.clone()) }
    fn blocked(&self, cx: &App) -> bool { self.busy || self.name.read(cx).value().trim().is_empty() || self.health.get(&self.provider(cx)).and_then(|h| h.as_ref()).is_some_and(|h| h["installed"] == json!(false)) }
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.blocked(cx) { return } let name = self.name.read(cx).value().trim().to_string(); let apps = match self.apps { Apps::All => String::new(), Apps::Pick if !self.picked.is_empty() => self.picked.join(","), _ => "none".into() };
        let mut v = template(self.choice.as_ref(), &name, &self.identity.read(cx).value(), &self.picker.read(cx).value, &self.tools, self.approve, &apps); if let Some(o) = v["extra"].as_object_mut() { match self.chosen(cx) { Some(id) => { o.insert("dispatch_account".into(), json!(id)); } None => { o.remove("dispatch_account"); } } } let task = self.task.read(cx).value().to_string(); self.busy = true; cx.notify();
        let Some(core) = self.store.read(cx).core.clone() else { return }; let args = json!([name, v, task]); let job = cx.background_spawn(async move { core.invoke("enlist", args) });
        cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| { s.busy = false; let ok = r.is_ok(); s.store.update(cx, |s, cx| { match r { Ok(r) => { if !s.agents.iter().any(|a| a.name == name) { s.agents.push(Agent::new(&name, &r["template"], false)); } s.selected = name; } Err(e) => s.error = Some(e.to_string()) } cx.notify(); }); if ok { cx.emit(EnlistEvent::Done); } cx.notify(); }); }).detach();
    }
    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let hover = th.hover; let q = self.filter.read(cx).value().to_lowercase(); let items: Vec<Value> = self.store.read(cx).templates["items"].as_array().into_iter().flatten().filter(|x| format!("{} {} {}", g(x, "name"), g(x, "description"), g(x, "provider")).to_lowercase().contains(&q)).cloned().collect(); let quick = self.choice.is_none(); let now = self.choice.as_ref().map(|v| g(v, "file"));
        let line = |id: ElementId, name: String, on: bool| row().id(id).control(name).w_full().flex_none().px(px(8.)).py(px(6.)).gap(px(10.)).rounded(px(12.)).cursor_pointer().when(on, |d| d.bg(th.selected)).when(!on, |d| d.soft(hover));
        let words = |a: String, b: String| col().flex_1().min_w_0().child(div().truncate().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(a)).child(div().truncate().text_size(px(12.)).text_color(th.text_3).child(b));
        let rows = items.into_iter().enumerate().map(|(i, x)| { let on = now.as_ref() == Some(&g(&x, "file")); let note = if g(&x, "description").is_empty() { "No description".into() } else { g(&x, "description") }; motion::rise(line(("tpl", i).into(), g(&x, "name"), on).child(provider(&g(&x, "provider"), 18.)).child(words(g(&x, "name"), note)).on_click(cx.listener(move |s, _, w, cx| s.pick(Some(x.clone()), w, cx))), ("tpl-in", i), 8., 20 * i.min(12) as u64, cx) }).collect::<Vec<_>>();
        col().w(px(300.)).flex_none().h_full().px(px(8.)).py(px(12.)).gap(px(8.)).border_r_1().border_color(th.line)
            .child(row().h(px(34.)).flex_none().pl(px(10.)).gap(px(4.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).text_size(px(13.)).child(icon("search", 14., th.text_3)).child(div().flex_1().child(Input::new(&self.filter).appearance(false).bordered(false))))
            .child(div().id("tpl-list").flex_1().min_h_0().overflow_y_scroll().child(col().gap(px(1.)).child(line("tpl-new".into(), "New agent template".into(), quick).child(row().size(px(18.)).flex_none().justify_center().child(icon("plus", 14., th.text))).child(words("New agent".into(), "Choose a provider and model".into())).on_click(cx.listener(|s, _, w, cx| s.pick(None, w, cx))))
                .when(rows.is_empty(), |d| d.child(div().px(px(8.)).py(px(6.)).text_size(px(12.5)).text_color(th.text_3).child(crate::lang::literal("No templates match.")))).children(rows))).into_any_element()
    }
    fn health_line(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let p = self.provider(cx); let n = provider_name(&p); let own = self.chosen(cx).is_some(); let h = self.health.get(&p).and_then(|h| h.as_ref()); let dot = |c: Hsla, x: String| row().flex_1().min_w_0().gap(px(6.)).text_size(px(12.5)).text_color(th.text_2).child(div().size(px(6.)).flex_none().rounded_full().bg(c)).child(div().min_w_0().child(x));
        let go = |label: &'static str, cx: &mut Context<Self>| button("enlist-fix", label, false, false, cx).bg(t(cx).raised).on_click(cx.listener(|_, _, _, cx| cx.emit(EnlistEvent::Providers)));
        let line = match h { None => dot(th.idle, format!("Checking {n}…")), Some(h) if h["installed"] == json!(false) => dot(th.danger, format!("{n} is not installed on this computer.")), Some(h) => match if own { "" } else { h["auth"].as_str().unwrap_or("") } { "signed-out" => dot(th.waiting, format!("{n} is not signed in. The agent will stop at the sign-in screen.")), "unknown" => dot(th.idle, format!("{n} is installed. If it asks you to sign in, open its Terminal.")), _ => dot(th.working, format!("{n} is ready")) } };
        row().min_h(px(30.)).gap(px(10.)).child(line).when(h.is_some_and(|h| h["installed"] == json!(false)), |d| d.child(go("Install", cx))).when(!own && h.is_some_and(|h| h["auth"] == json!("signed-out")), |d| d.child(go("Sign in", cx))).into_any_element()
    }
    fn settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let hover = th.hover; let head = |x: &'static str| div().mb(px(8.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(th.text_3).child(x);
        let option = |i: usize, name: &'static str, note: &'static str, on: bool, cx: &App| (row().id(("opt", i)).gap(px(12.)).px(px(10.)).py(px(8.)).mx(px(-10.)).rounded(px(12.)).cursor_pointer().soft(hover).child(col().flex_1().min_w_0().child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(name)).child(div().text_size(px(12.)).text_color(th.text_3).child(note))), switch(name, name, on, cx));
        let tools = TOOLS.iter().enumerate().map(|(i, (id, name, note))| { let (r, k) = option(i, name, note, self.tools.iter().any(|x| x == id), cx); r.child(k.on_click(cx.listener(move |s, _, _, cx| { if s.tools.iter().any(|x| x == id) { s.tools.retain(|x| x != id); } else { s.tools.push((*id).into()); } cx.notify(); }))) }).collect::<Vec<_>>();
        let (r, k) = option(90, "Auto-approve commands", "Runs commands and edits files without stopping for a yes/no in its terminal.", self.approve, cx); let approve = r.child(k.on_click(cx.listener(|s, _, _, cx| { s.approve = !s.approve; cx.notify(); })));
        let conns = connected(self.store.read(cx));
        let all: Vec<String> = conns.iter().map(|c| c.0.clone()).collect();
        let seg = row().relative().w(px(380.)).h(px(34.)).p(px(3.)).rounded_full().bg(th.bg).border_1().border_color(th.line_strong).child(motion::glide_x(div().top(px(3.)).h(px(26.)).rounded_full().bg(th.text), "apps-seg", 3. + 124. * self.apps as usize as f32, 124., cx))
            .children([(Apps::All, "All apps"), (Apps::Pick, "Only these"), (Apps::None, "None")].into_iter().enumerate().map(|(i, (a, n))| { let all = all.clone(); row().id(("apps", i)).control(n).relative().w(px(124.)).h(px(26.)).justify_center().rounded_full().cursor_pointer().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if self.apps == a { th.bg } else { th.text_3 }).child(n).on_click(cx.listener(move |s, _, _, cx| { if a == Apps::Pick && s.apps != a { s.picked = all.clone(); } s.apps = a; cx.notify(); })) }));
        let list = if conns.is_empty() { div().text_size(px(12.5)).text_color(th.text_3).child(crate::lang::literal("No apps are connected yet. Connect them under Extensions, Plugins.")).into_any_element() } else { row().flex_wrap().gap(px(6.)).children(conns.into_iter().enumerate().map(|(i, (id, n))| { let on = self.picked.contains(&id); let th = th.clone();
            motion::rise(row().id(("app", i)).control(n.clone()).h(px(38.)).px(px(12.)).gap(px(9.)).rounded(px(12.)).bg(if on { th.selected } else { th.bg }).border_1().border_color(if on { th.text_3 } else { th.line }).cursor_pointer().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if on { th.text } else { th.text_2 }).child(row().size(px(14.)).when(on, |d| d.child(icon("check", 14., th.text)))).child(n).on_click(cx.listener(move |s, _, _, cx| { if s.picked.contains(&id) { s.picked.retain(|x| *x != id); } else { s.picked.push(id.clone()); } cx.notify(); })), ("app-in", i), 6., 18 * i.min(12) as u64, cx) })).into_any_element() };
        motion::rise(col().gap(px(18.)).child(col().child(head("TOOLS")).children(tools)).child(col().child(head("APPROVALS")).child(approve)).child(col().child(head("CONNECTED APPS")).gap(px(4.)).child(seg).when(self.apps == Apps::Pick, |d| d.child(div().pt(px(6.)).child(list)))), "enlist-more-in", -8., 0, cx).into_any_element()
    }
    fn form(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let label = |x: &'static str| div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(th.text_2).child(x); let field = || div().px(px(4.)).py(px(1.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).text_size(px(13.5));
        let name = |x: &'static str| col().max_w(px(400.)).gap(px(6.)).child(label(x)).child(field().child(Input::new(&self.name).appearance(false).bordered(false))); let more = self.more; let key = self.choice.as_ref().map(|v| SharedString::from(format!("form-{}", g(v, "file")))).unwrap_or("form".into());
        let mut d = col().gap(px(14.)).px(px(18.)).py(px(16.));
        if let Some(v) = &self.choice {
            let scope = match g(v, "scope").as_str() { "project" => " · Project", "global" => " · Global", "claude" => " · Claude Code", "built-in" => " · Built-in", _ => "" }.to_string();
            d = d.child(row().gap(px(10.)).child(provider(&g(v, "provider"), 28.)).child(col().child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(g(v, "name"))).child(div().text_size(px(12.)).text_color(th.text_3).child(format!("{} · {}{scope}", provider_name(&g(v, "provider")), if g(v, "model").is_empty() { "default".into() } else { g(v, "model") })))))
                .when(!g(v, "description").is_empty(), |d| d.child(div().text_size(px(13.5)).line_height(relative(1.5)).text_color(th.text_2).child(g(v, "description"))));
        } else {
            d = d.child(name("Name")).child(col().max_w(px(400.)).gap(px(6.)).child(label("Model")).child(self.picker.clone())).child(col().gap(px(6.)).child(label("Identity")).child(field().relative().child(Textarea::new(&self.identity).appearance(false).bordered(false)).when(self.identity.read(cx).value().is_empty(), |d| d.child(div().absolute().top(px(9.)).left(px(17.)).right(px(16.)).line_height(px(20.)).text_color(th.text_3).child(HINT)))));
        }
        d = d.children(self.account_field(cx)).child(self.health_line(cx)); if self.choice.is_some() { d = d.child(name("Agent name")); }
        let chev = icon("chevron-down", 14., th.text_3).with_spring(("enlist-chev", 0usize), SpringAnimation::new(motion::spring(cx)).to(if more { 180f32 } else { 0f32 }), |e, v| e.with_transformation(Transformation::rotate(radians(v.to_radians()))));
        let d = d.child(col().gap(px(6.)).child(row().gap(px(6.)).child(label("First task")).child(div().text_size(px(12.)).text_color(th.text_3).child("optional"))).child(field().child(Textarea::new(&self.task).appearance(false).bordered(false))))
            .child(row().id("enlist-more").control("All settings").gap(px(10.)).pt(px(10.)).pb(px(4.)).border_t_1().border_color(th.line).cursor_pointer().child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(crate::lang::literal("All settings"))).child(div().flex_1().text_size(px(11.5)).text_color(th.text_3).child(crate::lang::literal("Tools, approvals, connected apps"))).child(chev).on_click(cx.listener(|s, _, _, cx| { s.more = !s.more; if s.more { s.scroll.scroll_to_bottom(); } cx.notify(); })))
            .when(more, |d| d.child(self.settings(cx)));
        motion::rise(d, key, 8., 0, cx).into_any_element()
    }
}
impl Render for Enlist {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let high = (f32::from(window.viewport_size().height) * 0.74).min(640.); let off = self.blocked(cx);
        let foot = row().justify_end().gap(px(8.)).px(px(18.)).pt(px(10.)).pb(px(14.)).child(button("enlist-no", "Cancel", false, false, cx).on_click(cx.listener(|_, _, _, cx| cx.emit(EnlistEvent::Close)))).child(button("enlist-yes", if self.busy { "Enlisting…" } else { "Enlist" }, true, off, cx).on_click(cx.listener(|s, _, _, cx| s.submit(cx))));
        let side = col().flex_1().min_w_0().h_full().child(div().id("enlist-form").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).child(self.form(cx))).child(foot);
        let card = col().w(px(860.)).rounded(px(24.)).bg(th.surface).shadow_lg().overflow_hidden().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(row().pl(px(18.)).pr(px(14.)).pt(px(14.)).pb(px(12.)).child(display("New agent", 24., cx).flex_1()).child(round("enlist-close", "x", "Close", cx).on_click(cx.listener(|_, _, _, cx| cx.emit(EnlistEvent::Close)))))
            .child(div().flex().h(px(high)).min_h_0().border_t_1().border_color(th.line).child(self.list(cx)).child(side));
        div().id("enlist-scrim").absolute().inset_0().occlude().bg(black().opacity(0.66)).flex().items_center().justify_center().on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(EnlistEvent::Close))).child(motion::rise(card, "enlist-card", 16., 0, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn names_count_up() { assert_eq!(next_name("agent", &["agent-1".into()]), "agent-2"); assert_eq!(next_name("coder", &[]), "coder-1"); }
    #[::core::prelude::v1::test] fn one_account_is_no_choice() {
        let a = |p: &str, id: &str, on: bool| json!({ "provider": p, "id": id, "signedIn": on }); let l = [a("claude", "default", true), a("claude", "acc-1", true), a("codex", "default", true), a("codex", "acc-2", false)];
        assert_eq!(choices(&l, "claude").len(), 2); assert!(choices(&l, "codex").is_empty()); assert!(choices(&l, "antigravity").is_empty());
    }
    #[::core::prelude::v1::test] fn an_agent_made_here_carries_its_identity() {
        let c = Choice { provider: "codex".into(), model: "gpt-6".into(), effort: "high".into(), speed: "on".into(), ..Default::default() }; let v = template(None, "kod-1", "Bir kod yazarı. Testleri de yazar.", &c, &["ddgs".into()], true, "none");
        assert_eq!(v["name"], "kod-1"); assert_eq!(v["description"], "Bir kod yazarı."); assert_eq!(v["body"], format!("Bir kod yazarı. Testleri de yazar.\n\n{REPORT}")); assert_eq!(v["extra"], json!({ "dispatch_mcp": "ddgs", "dispatch_approve": "auto", "dispatch_apps": "none", "codex_fast": "on" })); assert_eq!(v["effort"], "high");
    }
    #[::core::prelude::v1::test] fn a_template_keeps_its_own_words() { let b = json!({ "file": "x.md", "name": "coder", "provider": "claude", "body": "B", "extra": { "role": "x", "dispatch_mcp": "ddgs" } }); let v = template(Some(&b), "coder-1", "", &Choice::default(), &[], false, ""); assert_eq!(v["name"], "coder"); assert_eq!(v["body"], "B"); assert_eq!(v["extra"], json!({ "role": "x" })); }
}
