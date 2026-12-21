//! Small windows about the team: trust a folder, write a model's name, switch or change the boss, keep the team as a template.
use super::{home::{bosses, scope_name}, kit::*, overlay::{Ask, modal, select}, pages::provider_name, picker::strings};
use crate::{model::Store, motion::Soft as _, theme::t};
use gpui_kit::{component::input::{InputEvent, InputState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::{collections::HashMap, rc::Rc, time::{Duration, Instant}};

const CLIS: [&str; 7] = ["claude", "codex", "antigravity", "opencode", "qoder", "gemini", "copilot"];
fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn note(x: impl Into<SharedString>, cx: &App) -> Div { div().text_size(px(13.)).line_height(relative(1.5)).text_color(t(cx).text_2).child(x.into()) }

/// What a small window is for.
pub enum Kind { Model(Option<Rc<dyn Fn(String, &mut App)>>), Team, Boss, Switch }
pub enum Done { Closed, Model(String), Boss }
pub struct Sheet { store: Entity<Store>, kind: Kind, name: Entity<InputState>, scope: String, source: String, file: String, provider: String, model: String, by_account: bool, resume_provider: bool, accounts: Vec<Value>, account: String, busy: bool, writing: bool, _sub: Subscription }
impl EventEmitter<Done> for Sheet {}
impl EventEmitter<Ask> for Sheet {}
impl Sheet {
    pub fn new(store: Entity<Store>, kind: Kind, now: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).default_value(now)); name.update(cx, |n, cx| n.focus(window, cx)); window.on_next_frame(|w, cx| w.dispatch_action(Box::new(gpui_kit::component::input::SelectAll), cx));
        let sub = cx.subscribe_in(&name, window, |s: &mut Self, _, e: &InputEvent, w, cx| match e { InputEvent::PressEnter { .. } => s.go(w, cx), InputEvent::Change => cx.notify(), _ => {} });
        let st = store.read(cx); let boss = st.agents.iter().find(|a| a.name == "boss").cloned(); let (mut provider, mut model) = boss.map_or(("claude".into(), String::new()), |b| (b.provider, b.model)); let mut file = String::new(); let mut by_account = false;
        match kind {
            Kind::Boss => if let Some(b) = bosses(&st.templates).first() { file = g(b, "file"); provider = g(b, "provider"); model = g(b, "model"); }
            Kind::Switch => { by_account = matches!(provider.as_str(), "claude" | "codex"); let p = provider.clone(); if by_account { ask(&store.clone(), "accounts:list", json!([p]), window, cx, |s: &mut Self, r, _, _| if let Ok(v) = r { s.accounts = v["accounts"].as_array().or(v.as_array()).cloned().unwrap_or_default(); s.account = s.accounts.iter().find(|a| a["active"] == json!(true)).or(s.accounts.first()).map(|a| g(a, "id")).unwrap_or_default(); }); } model = CLIS.iter().find(|c| **c != provider).map(|c| c.to_string()).unwrap_or_default(); }
            _ => {}
        }
        Self { store, kind, name, scope: "project".into(), source: "template".into(), file, provider, model, by_account, resume_provider:false, accounts: vec![], account: String::new(), busy: false, writing: false, _sub: sub }
    }
    fn word(&self, cx: &App) -> String { self.name.read(cx).value().trim().to_string() }
    fn ready(&self, cx: &App) -> bool { !self.busy && match self.kind { Kind::Model(_) | Kind::Team => !self.word(cx).is_empty(), Kind::Boss if self.writing => !self.word(cx).is_empty(), Kind::Boss => self.source != "template" || (!self.file.is_empty() && !self.model.is_empty()), Kind::Switch => !(if self.by_account { &self.account } else { &self.model }).is_empty() } }
    fn go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready(cx) { return } let word = self.word(cx);
        let (channel, args) = match &self.kind {
            Kind::Model(None) => { cx.emit(Done::Model(word)); return }
            Kind::Model(Some(put)) => { let put = put.clone(); cx.emit(Done::Closed); cx.defer(move |cx| put(word, cx)); return }
            Kind::Boss if self.writing => { self.model = word; self.writing = false; cx.notify(); return }
            Kind::Team => ("teams:save-current", json!([word, self.scope])),
            Kind::Boss if self.source != "template" => ("boss:change", json!([null, self.source])),
            Kind::Boss => { let mut b = bosses(&self.store.read(cx).templates).into_iter().find(|b| g(b, "file") == self.file).unwrap_or_else(|| json!({})); b["provider"] = json!(self.provider); b["model"] = json!(self.model); ("boss:change", json!([b])) }
            Kind::Switch if self.by_account => ("boss:switch", json!([{ "provider": self.provider, "accountId": self.account }])),
            Kind::Switch => ("boss:switch", json!([{ "provider": self.model, "resume":self.resume_provider && matches!(self.model.as_str(),"codex"|"claude") }])),
        };
        self.busy = true; cx.notify();
        ask(&self.store.clone(), channel, args, window, cx, move |s: &mut Self, r, _, cx| { s.busy = false; match r {
            Err(e) => s.store.update(cx, |s, cx| { s.error = Some(e.to_string()); cx.notify(); }),
            Ok(_) if matches!(s.kind, Kind::Team) => { s.store.update(cx, |s, cx| { s.templates = Value::Null; s.refresh(cx); s.say_toast(format!("Saved the team \"{word}\". Start it from Home, or edit it under Agent templates, Teams."), cx); }); cx.emit(Done::Closed); }
            Ok(v) => { let tpl = if matches!(s.kind, Kind::Switch) { v["template"].clone() } else { v }; let gone = (matches!(s.kind, Kind::Boss) && s.source != "template").then(|| s.source.clone()); s.store.update(cx, |s, cx| s.new_boss(&tpl, gone, cx)); cx.emit(Done::Boss); }
        } });
    }
    /// One line of a list of which one is chosen.
    fn line(&self, i: usize, key: String, mark: Option<AnyElement>, name: String, small: String, current: bool, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let on = key == if self.by_account { self.account.clone() } else { self.model.clone() };
        row().id(("switch", i)).control(name.clone()).flex_none().w_full().px(px(12.)).py(px(9.)).gap(px(10.)).rounded(px(th.shape.sm)).cursor_pointer().when(on, |d| d.bg(th.selected)).when(!on, |d| d.soft(th.hover)).children(mark)
            .child(col().min_w_0().gap(px(2.)).child(row().gap(px(8.)).text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(name).when(current, |d| d.child(div().px(px(7.)).rounded_full().border_1().border_color(th.line_strong).text_size(px(11.)).text_color(th.text_2).child("Current")))).when(!small.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(th.text_3).child(small)))).child(div().flex_1()).when(on, |d| d.child(icon("check", 14., th.text)))
            .on_click(cx.listener(move |s, _, _, cx| { if s.busy { return } if s.by_account { s.account = key.clone(); } else { s.model = key.clone(); s.resume_provider=false; } cx.notify(); })).into_any_element()
    }
}
impl Render for Sheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.store.read(cx); let team = st.agents.clone(); let tpl = st.templates.clone(); let me = cx.entity().downgrade(); let ready = self.ready(cx);
        let close: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, cx| { let _ = me.update(cx, |s, cx| if !s.busy { cx.emit(Done::Closed) }); });
        let (title, width, main) = match self.kind { Kind::Model(_) => ("Custom model", 420., "Save"), Kind::Team => ("Save as team template", 460., "Save team"), Kind::Boss if self.writing => ("Custom model", 460., "Save"), Kind::Boss => ("Change boss", 460., "Change boss"), Kind::Switch => ("Switch boss", 480., if self.busy { "Switching…" } else { "Switch & restart" }) };
        let mut body = col().w_full().gap(px(14.)).pb(px(4.));
        match self.kind {
            Kind::Model(_) => body = body.child(labeled("Model id", "", input_box(&self.name, cx), cx)),
            Kind::Boss if self.writing => body = body.child(labeled("Model id", "", input_box(&self.name, cx), cx)),
            Kind::Team => {
                let n = team.len().saturating_sub(1); let where_to = select("team-scope", "Team scope", self.scope.clone(), vec![("project".into(), "This workspace".into()), ("global".into(), "Every workspace".into())], None, |s: &mut Self, v, _, cx| { s.scope = v; cx.notify(); }, cx);
                body = body.child(note(format!("The boss and its {n} {} are saved as a team you can start again with one click. Chats and tasks are not part of it.", if n == 1 { "agent" } else { "agents" }), cx)).child(labeled("Team name", "", input_box(&self.name, cx), cx)).child(labeled("Available in", "", where_to, cx));
            }
            Kind::Boss => {
                let mut from = vec![("template".to_string(), "Boss template".to_string())]; from.extend(team.iter().filter(|a| a.name != "boss").map(|a| (a.name.clone(), a.name.clone())));
                let from = select("boss-from", "Choose from", self.source.clone(), from, None, |s: &mut Self, v, _, cx| { s.source = v; cx.notify(); }, cx); body = body.child(labeled("Choose from", "", from, cx));
                if self.source == "template" {
                    let all = bosses(&tpl); let files = all.iter().map(|b| (g(b, "file"), format!("{} · {}", g(b, "name"), scope_name(&g(b, "scope"))))).collect();
                    let file = select("boss-file", "Boss template", self.file.clone(), files, None, move |s: &mut Self, v, _, cx| { if let Some(b) = all.iter().find(|b| g(b, "file") == v) { s.provider = g(b, "provider"); s.model = Some(g(b, "model")).filter(|m| !m.is_empty()).unwrap_or_else(|| "default".into()); } s.file = v; cx.notify(); }, cx);
                    let mut who: Vec<(String, String)> = CLIS.iter().map(|c| (c.to_string(), provider_name(c).to_string())).collect(); who.extend(tpl["localProviders"].as_array().into_iter().flatten().map(|p| (g(p, "id"), g(p, "name")))); let models = tpl["models"].clone();
                    let who = select("boss-provider", "Provider", self.provider.clone(), who, None, move |s: &mut Self, v, _, cx| { s.model = strings(&models[&v]).first().cloned().unwrap_or_else(|| "default".into()); s.provider = v; cx.notify(); }, cx);
                    let mut list = strings(&tpl["models"][&self.provider]); if !self.model.is_empty() && !list.contains(&self.model) { list.push(self.model.clone()); } let mut list: Vec<_> = list.into_iter().map(|m| (m.clone(), m)).collect(); list.push(("__custom".into(), "Custom…".into()));
                    let model = select("boss-model", "Model", self.model.clone(), list, None, |s: &mut Self, v, w, cx| { if v == "__custom" { s.writing = true; let now = s.model.clone(); s.name.update(cx, |n, cx| { n.set_value(now, w, cx); n.focus(w, cx); }); } else { s.model = v; } cx.notify(); }, cx);
                    body = body.child(labeled("Boss template", "", file, cx)).child(labeled("Provider", "", who, cx)).child(labeled("Model", "", model, cx));
                }
            }
            Kind::Switch => {
                let p = self.provider.clone(); let can = matches!(p.as_str(), "claude" | "codex");
                body = body.child(note(if self.by_account { format!("Restart boss on {p} with another account (resumes the session if available).") } else { if self.resume_provider {"Restore this provider’s previous chat, model, tools and permissions for the same account.".into()} else {"Start a new chat on a different provider.".into()} }, cx));
                if can { let me = cx.entity().downgrade(); let first = format!("Switch {p} account"); body = body.child(div().flex().child(segment("switch-mode", &[(&first, None), ("Switch provider", None)], if self.by_account { 0 } else { 1 }, false, move |i, _, cx| { let _ = me.update(cx, |s, cx| if !s.busy { s.by_account = i == 0; cx.notify(); }); }, cx))); }
                let mut lines = vec![];
                if !self.by_account && matches!(self.model.as_str(),"claude"|"codex") {
                    let me=cx.entity().downgrade();
                    body=body.child(div().flex().child(segment("switch-session",&[("New chat",None),("Resume previous",None)],usize::from(self.resume_provider),false,move |i,_,cx| {let _=me.update(cx,|s,cx|if !s.busy{s.resume_provider=i==1;cx.notify();});},cx)));
                }
                if self.by_account { for (i, a) in self.accounts.clone().iter().enumerate() { let small = [g(a, "email"), g(a, "plan")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "); lines.push(self.line(i, g(a, "id"), None, g(a, "label"), small, a["active"] == json!(true), cx)); } if self.accounts.len() <= 1 { lines.push(note(format!("Add more {p} accounts in Providers to switch between them here."), cx).px(px(12.)).py(px(6.)).text_color(t(cx).text_3).into_any_element()); } }
                else { for (i, c) in CLIS.iter().filter(|c| **c != p).enumerate() { lines.push(self.line(i, c.to_string(), Some(provider(c, 18.).into_any_element()), provider_name(c).into(), String::new(), false, cx)); } }
                body = body.child(col().id("switch-list").w_full().gap(px(4.)).max_h(px(320.)).overflow_y_scroll().children(lines));
            }
        }
        let foot = row().justify_end().gap(px(8.)).child(button("sheet-cancel", "Cancel", false, self.busy, cx).on_click(cx.listener(|s, _, _, cx| if s.writing { s.writing = false; cx.notify(); } else if !s.busy { cx.emit(Done::Closed) }))).child(button("sheet-go", main, true, !ready, cx).when(ready, |b| b.on_click(cx.listener(|s, _, w, cx| s.go(w, cx)))));
        modal("sheet", title.into(), width, body.into_any_element(), foot.into_any_element(), close, window, cx)
    }
}

/// "Trust this folder?": the question every CLI asks first, answered once for all agents.
pub struct Trust { store: Entity<Store>, sent: HashMap<String, Instant>, manual: Vec<String>, pub later: Option<String>, busy: bool, seen: Vec<String>, _sub: Subscription }
pub struct Open(pub String);
impl EventEmitter<Open> for Trust {}
/// Answered agents are left out for ten seconds: their screen is still redrawing.
fn waiting(attention: &HashMap<String, String>, sent: &HashMap<String, Instant>) -> Vec<String> { let mut l: Vec<String> = attention.iter().filter(|(n, r)| *r == "Trust folder" && sent.get(*n).is_none_or(|t| t.elapsed() >= Duration::from_secs(10))).map(|(n, _)| n.clone()).collect(); l.sort(); l }
impl Trust {
    pub fn open(&self) -> bool { !self.seen.is_empty() && self.later.is_none() }
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self { let sub = cx.observe(&store, |s: &mut Self, _, cx| { let now = waiting(&s.store.read(cx).attention, &s.sent); if now != s.seen { if now.iter().any(|n| !s.seen.contains(n)) { s.later = None; } if now.is_empty() { s.manual.clear(); s.later = None; } s.manual.retain(|n| now.contains(n)); s.seen = now; cx.notify(); } }); Self { store, sent: HashMap::new(), manual: vec![], later: None, busy: false, seen: vec![], _sub: sub } }
    fn all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true; cx.notify(); let who = self.seen.clone();
        ask(&self.store.clone(), "attention:trust", json!([]), window, cx, move |s: &mut Self, r, _, cx| { s.busy = false; match r {
            Ok(v) => { s.manual = strings(&v); for n in who { if !s.manual.contains(&n) { s.store.update(cx, |s, cx| s.wake(n.clone(), cx)); s.sent.insert(n, Instant::now()); } } s.seen = waiting(&s.store.read(cx).attention, &s.sent); cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_millis(10200)).await; let _ = this.update(cx, |s, cx| { s.seen = waiting(&s.store.read(cx).attention, &s.sent); cx.notify(); }); }).detach(); }
            Err(e) => s.store.update(cx, |s, cx| { s.error = Some(e.to_string()); cx.notify(); }),
        } });
    }
}
impl Render for Trust {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.seen.is_empty() || self.later.is_some() { return div().into_any_element() } let th = t(cx); let by_hand = !self.manual.is_empty(); let who = if by_hand { &self.manual } else { &self.seen }; let path = self.store.read(cx).project.to_string_lossy().into_owned(); let n = path.chars().count(); let path = if n > 50 { format!("…{}", path.chars().skip(n - 49).collect::<String>()) } else { path };
        let text = if by_hand { "These agents did not take the answer automatically. Open their terminal and pick the trust option there." } else { "Agents can read and edit files in this folder and run commands in it. They cannot start until you trust it." };
        let body = col().w_full().gap(px(14.)).child(note(text, cx)).child(row().gap(px(8.)).px(px(12.)).py(px(10.)).rounded(px(th.shape.sm)).border_1().border_color(th.line).bg(th.raised).child(icon("folder", 16., th.text_2)).child(mono(path, 12.5, cx).min_w_0().truncate())).child(note(format!("{} {} waiting.", who.join(", "), if who.len() == 1 { "is" } else { "are" }), cx));
        let first = self.manual.first().cloned(); let go = if let Some(n) = first { button("trust-open", "Open terminal", true, false, cx).on_click(cx.listener(move |s, _, _, cx| { s.later = Some(n.clone()); cx.emit(Open(n.clone())); cx.notify(); })) } else { button("trust-go", if self.busy { "Trusting…" } else { "Trust this folder" }, true, self.busy, cx).when(!self.busy, |b| b.on_click(cx.listener(|s, _, w, cx| s.all(w, cx)))) };
        modal("trust", "Trust this folder?".into(), 460., body.into_any_element(), row().justify_end().child(go).into_any_element(), Rc::new(|_, _| {}), window, cx)
    }
}
#[cfg(test)]
mod tests { use super::*; #[::core::prelude::v1::test] fn an_answered_agent_does_not_ask_twice() { let a = HashMap::from([("boss".to_string(), "Trust folder".to_string()), ("x".into(), "Trust folder".into()), ("y".into(), "Approval".into())]); assert_eq!(waiting(&a, &HashMap::new()), ["boss", "x"]); assert_eq!(waiting(&a, &HashMap::from([("x".to_string(), Instant::now())])), ["boss"]); } }
