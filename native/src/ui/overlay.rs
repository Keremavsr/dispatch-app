//! What floats above the window: menus, questions, the side chat and the automations.
use super::{Shell, kit::*};
use crate::{model::Store, motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::{input::{Input, InputEvent, InputState, Textarea, TextareaState}, text::{TextView, TextViewState}}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::{collections::HashMap, rc::Rc};

pub type Act = Rc<dyn Fn(&mut Shell, &mut Window, &mut Context<Shell>)>;
#[derive(Clone)]
pub struct Item { pub label: String, pub on: bool, pub danger: bool, pub provider: Option<String>, pub icon: &'static str, pub hint: String, pub under: String, pub line: bool, pub act: Act }
impl Item {
    pub fn new(label: impl Into<String>, act: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static) -> Self { Self { label: label.into(), on: false, danger: false, provider: None, icon: "", hint: String::new(), under: String::new(), line: false, act: Rc::new(act) } }
    pub fn icon(mut self, name: &'static str) -> Self { self.icon = name; self }
    /// Small words at the end of the line, such as its keys.
    pub fn hint(mut self, text: &str) -> Self { self.hint = text.into(); self }
    /// A small second line.
    pub fn under(mut self, text: String) -> Self { self.under = text; self }
    /// A thin line above it, where another group starts.
    pub fn line(mut self, on: bool) -> Self { self.line = on; self }
    pub fn on(mut self, on: bool) -> Self { self.on = on; self }
    pub fn danger(mut self) -> Self { self.danger = true; self }
    pub fn provider(mut self, p: &str) -> Self { self.provider = Some(p.into()); self }
}
#[derive(Clone)]
pub struct Menu { pub at: Point<Pixels>, pub items: Vec<Item>, pub id: u64, /// The field it belongs to: the list is as wide and opens right under it.
    pub under: Option<Bounds<Pixels>>, pub scroll: ScrollHandle }
#[derive(Clone)]
pub struct Confirm { pub title: String, pub text: String, pub button: &'static str, pub danger: bool, pub act: Act }

/// What a page asks of the window around it.
#[derive(Clone)]
pub enum Ask { Menu(Point<Pixels>, Vec<Item>), Drop(Bounds<Pixels>, Vec<Item>), Confirm(Confirm), Go(&'static str), Project(String), Moved(String) }

/// A drop-down field. Its list opens right under it, as wide as the field.
pub fn select<T: EventEmitter<Ask>>(id: impl Into<ElementId>, label: impl Into<SharedString>, now: String, options: Vec<(String, String)>, width: Option<f32>, put: impl Fn(&mut T, String, &mut Window, &mut Context<T>) + 'static, cx: &mut Context<T>) -> AnyElement {
    let th = t(cx); let line = th.text_3; let name = options.iter().find(|o| o.0 == now).map(|o| o.1.clone()).unwrap_or_else(|| now.clone()); let me = cx.entity().downgrade(); let put = Rc::new(put); let id: ElementId = id.into(); let key: SharedString = format!("{}-{id}", cx.entity_id()).into(); let key2 = key.clone();
    row().relative().id(id).control(label).map(|d| match width { Some(w) => d.w(px(w)).flex_none(), None => d.w_full() }).h(px(34.)).px(px(12.)).gap(px(8.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).cursor_pointer().hover(move |s| s.border_color(line)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
        .child(place(key2)).child(div().flex_1().min_w_0().truncate().child(tr(name))).child(icon("chevron-down", 12., th.text_3))
        .on_click(cx.listener(move |_, _, _, cx| {
            let items = options.iter().map(|(v, n)| { let (me, put, v2) = (me.clone(), put.clone(), v.clone()); Item::new(n.clone(), move |_, w, cx| { let _ = me.update(cx, |s, cx| put(s, v2.clone(), w, cx)); }).on(*v == now) }).collect();
            cx.emit(Ask::Drop(placed(&key), items));
        })).into_any_element()
}

/// A small window over everything, opened by a page. Escape or a click beside it closes it.
pub fn modal<T: 'static>(id: &'static str, title: String, width: f32, body: AnyElement, foot: AnyElement, close: Rc<dyn Fn(&mut Window, &mut App)>, window: &Window, cx: &mut Context<T>) -> AnyElement {
    let th = t(cx); let size = window.viewport_size(); let (c1, c2, c3) = (close.clone(), close.clone(), close);
    let card = col().w(px(width)).max_h(size.height * 0.88).rounded(px(24.)).bg(th.surface).shadow_lg().overflow_hidden().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(row().flex_none().pl(px(20.)).pr(px(14.)).pt(px(14.)).pb(px(10.)).child(display(title, 24., cx).flex_1()).when(id != "trust", |d| d.child(round("modal-x", "x", "Close", cx).on_click(move |_, w, cx| c1(w, cx)))))
        .child(div().id("modal-body").flex_1().min_h_0().overflow_y_scroll().px(px(20.)).py(px(8.)).child(body)).child(div().flex_none().px(px(20.)).pt(px(12.)).pb(px(16.)).child(foot));
    deferred(anchored().position(point(px(0.), px(0.))).child(div().id(id).w(size.width).h(size.height).occlude().bg(black().opacity(0.66)).flex().items_center().justify_center()
        .on_mouse_down(MouseButton::Left, move |_, w, cx| c2(w, cx)).on_key_down(move |e, w, cx| if e.keystroke.key == "escape" { c3(w, cx); cx.stop_propagation(); }).child(motion::rise(card, (id, 1usize), 16., 0, cx)))).with_priority(1).into_any_element()
}
/// A terminal that rises from the bottom of a page while something installs, signs in or runs.
pub fn drawer<T: 'static>(words: String, hint: &str, close: AnyElement, view: Entity<crate::term::TerminalView>, cx: &mut Context<T>) -> AnyElement { drawer_in(false, words, hint, close, view, cx) }
/// `fills`: the place it is put in sets its height, so a page can fold it away.
pub fn drawer_in<T: 'static>(fills: bool, words: String, hint: &str, close: AnyElement, view: Entity<crate::term::TerminalView>, cx: &mut Context<T>) -> AnyElement {
    let th = t(cx);
    motion::rise(col().when(!fills, |d| d.h(relative(0.42)).min_h(px(220.)).flex_none()).when(fills, |d| d.size_full()).border_t_1().border_color(th.line).bg(th.term_bg)
        .child(row().flex_none().gap(px(12.)).pl(px(20.)).pr(px(12.)).py(px(8.)).bg(th.surface).child(div().flex_none().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(words)).child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(th.text_3).child(hint.to_string())).child(close))
        .child(div().flex_1().min_h_0().child(view)), "drawer-in", 16., 0, cx).into_any_element()
}

fn scrim(id: &'static str, dark: f32) -> Stateful<Div> { div().id(id).absolute().inset_0().occlude().bg(black().opacity(dark)) }

pub fn menu(m: &Menu, window: &Window, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let th = t(cx); let hover = th.hover;
    let rows = m.items.iter().enumerate().map(|(i, it)| {
        let act = it.act.clone();
        let d = row().id(("menu", i)).control(it.label.clone()).map(|d| if it.under.is_empty() { d.h(px(34.)) } else { d.py(px(6.)) }).px(px(12.)).gap(px(10.)).rounded(px(10.)).cursor_pointer().text_size(px(13.)).text_color(if it.danger { th.danger } else { th.text }).soft(hover)
            .when_some(it.provider.clone(), |d, p| d.child(provider(&p, 15.))).when(!it.icon.is_empty(), |d| d.child(icon(it.icon, 15., th.text_2))).child(col().flex_1().min_w_0().child(div().truncate().child(tr(it.label.clone()))).when(!it.under.is_empty(), |d| d.child(div().truncate().text_size(px(11.5)).text_color(th.text_3).child(tr(it.under.clone()))))).when(!it.hint.is_empty(), |d| d.child(div().flex_none().pl(px(14.)).text_size(px(11.5)).text_color(th.text_3).child(it.hint.clone()))).when(it.on, |d| d.child(icon("check", 13., th.text)))
            .on_click(cx.listener(move |s, _, w, cx| { s.menu = None; act(s, w, cx); cx.notify(); }));
        col().flex_none().when(it.line, |c| c.child(div().h(px(1.)).mx(px(6.)).my(px(5.)).bg(th.line))).child(d)
    }).collect::<Vec<_>>();
    // Under its field, or above it when there is more room there; a list never covers the field it belongs to.
    let tall = (m.items.iter().map(|i| (if i.under.is_empty() { 34. } else { 47. }) + if i.line { 11. } else { 0. }).sum::<f32>() + 14.).min(420.); let view = window.viewport_size(); let (below, above) = m.under.map(|b| (f32::from(view.height - b.bottom()) - 14., f32::from(b.top()) - 14.)).unwrap_or((420., 0.));
    let up = below < tall && above > below; let high = if m.under.is_some() { tall.min(if up { above } else { below }).max(90.) } else { 420. };
    let card = col().id("menu-card").track_scroll(&m.scroll).min_w(m.under.map(|b| b.size.width).unwrap_or_default().max(px(200.))).max_w(m.under.map(|b| b.size.width).unwrap_or_default().max(px(460.))).max_h(px(high)).overflow_y_scroll().p(px(6.)).rounded(px(16.)).bg(th.overlay).border_1().border_color(th.line_strong).shadow_lg().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).children(rows);
    scrim("menu-scrim", 0.).on_mouse_down(MouseButton::Left, cx.listener(|s, _, _, cx| { s.menu = None; cx.notify(); }))
        .child(match m.under { Some(b) => anchored().position(if up { point(b.left(), b.top() - px(6.)) } else { point(b.left(), b.bottom() + px(6.)) }).anchor(if up { Anchor::BottomLeft } else { Anchor::TopLeft }), None => anchored().position(m.at) }.snap_to_window_with_margin(px(8.)).child(motion::rise(card, ("menu-in", m.id), if up { 8. } else { -8. }, 0, cx)))
}

pub fn confirm(c: &Confirm, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let th = t(cx); let act = c.act.clone(); let (bg, fg) = if c.danger { (th.danger, white()) } else { (th.primary, th.on_primary) };
    let buttons = row().pt(px(10.)).gap(px(8.)).justify_end()
        .child(pill("confirm-no", "Cancel", false, cx).on_click(cx.listener(|s, _, _, cx| { s.confirm = None; cx.notify(); })))
        .child(row().id("confirm-yes").control(c.button).h(px(30.)).px(px(16.)).rounded_full().bg(bg).text_color(fg).text_size(px(13.)).font_weight(FontWeight::MEDIUM).cursor_pointer().hover(|s| s.opacity(0.88)).child(tr(c.button))
            .on_click(cx.listener(move |s, _, w, cx| { s.confirm = None; act(s, w, cx); cx.notify(); })));
    let card = col().w(px(420.)).p(px(24.)).gap(px(10.)).rounded(px(th.shape.lg)).bg(th.overlay).border_1().border_color(th.line_strong).shadow_lg().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(display(c.title.clone(), 22., cx)).child(div().text_size(px(13.)).line_height(relative(1.5)).text_color(th.text_2).child(tr(c.text.clone()))).child(buttons);
    scrim("confirm-scrim", 0.55).flex().items_center().justify_center().on_mouse_down(MouseButton::Left, cx.listener(|s, _, _, cx| { s.confirm = None; cx.notify(); })).child(motion::rise(card, "confirm-in", 14., 0, cx))
}

/// "Ask": a quick question beside the team, answered by a model that changes nothing.
pub struct Aside { store: Entity<Store>, input: Entity<TextareaState>, texts: HashMap<String, (String, Entity<TextViewState>)>, scroll: ScrollHandle, _subs: Vec<Subscription> }
pub enum AsideEvent { Close, Pick(Point<Pixels>) }
impl EventEmitter<AsideEvent> for Aside {}
impl Aside {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        store.update(cx, |s, cx| s.load_side(cx));
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 6).submit_on_enter(true).placeholder(crate::lang::literal("Ask a quick question…")));
        let subs = vec![
            cx.observe(&store, |s: &mut Self, _, cx| { s.sync(cx); cx.notify(); }),
            cx.subscribe_in(&input, window, |s: &mut Self, _, e: &InputEvent, w, cx| match e { InputEvent::PressEnter { shift: false, .. } => s.ask(w, cx), InputEvent::Change => cx.notify(), _ => {} }),
        ];
        let mut s = Self { store, input, texts: HashMap::new(), scroll: ScrollHandle::new(), _subs: subs };
        s.sync(cx); s
    }
    pub fn focus(&self, w: &mut Window, cx: &mut App) { self.input.update(cx, |i, cx| i.focus(w, cx)); }
    /// Answers grow in place: only the new letters are added, so the text does not jump.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let list: Vec<(String, String)> = self.store.read(cx).side["messages"].as_array().into_iter().flatten().filter(|m| m["role"] == json!("ai")).map(|m| (m["id"].as_str().unwrap_or("").into(), m["text"].as_str().unwrap_or("").into())).collect();
        for (id, text) in list {
            if let Some((old, view)) = self.texts.get_mut(&id) {
                if *old == text { continue }
                match text.strip_prefix(old.as_str()).map(String::from) { Some(more) => view.update(cx, |v, cx| { v.push_str(&more, cx); }), None => view.update(cx, |v, cx| { v.set_text(&text, cx); }) }
                *old = text;
            } else { let view = cx.new(|cx| TextViewState::markdown(&text, cx)); self.texts.insert(id, (text, view)); }
            self.scroll.scroll_to_bottom();
        }
    }
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let q = self.input.read(cx).value().trim().to_string(); if q.is_empty() { return }
        self.input.update(cx, |i, cx| i.set_value("", window, cx));
        self.store.update(cx, |s, cx| s.call("side:ask", json!([q]), cx, |s, _, cx| s.load_side(cx))); self.scroll.scroll_to_bottom();
    }
    fn message(&self, i: usize, m: &Value, cx: &App) -> AnyElement {
        let th = t(cx); let id = m["id"].as_str().unwrap_or(""); let text = m["text"].as_str().unwrap_or("").to_string(); let pending = m["pending"] == json!(true);
        let body = if m["role"] == json!("you") {
            row().justify_end().child(div().max_w(relative(0.86)).px(px(14.)).py(px(9.)).rounded_tl(px(16.)).rounded_tr(px(16.)).rounded_bl(px(16.)).rounded_br(px(4.)).bg(th.selected).text_size(px(13.)).line_height(relative(1.5)).child(text))
        } else {
            div().text_size(px(13.)).line_height(relative(1.6)).when(text.is_empty() && pending, |d| d.child(motion::wave("aside-wave", th.text_2)))
                .when_some(self.texts.get(id).filter(|_| !text.is_empty()), |d, v| d.child(TextView::new(&v.1).selectable(true).stream_fade(pending)))
                .when_some(m["error"].as_str().filter(|e| !e.is_empty()), |d, e| d.child(div().text_color(th.danger).child(e.to_string())))
        };
        motion::rise(body, ("aside", i), 8., 0, cx).into_any_element()
    }
}
impl Render for Aside {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let side = self.store.read(cx).side.clone(); let msgs = side["messages"].as_array().cloned().unwrap_or_default();
        let busy = msgs.iter().any(|m| m["pending"] == json!(true)); let has = !self.input.read(cx).value().trim().is_empty(); let hover = th.selected;
        let list: AnyElement = if msgs.is_empty() {
            col().flex_1().justify_center().px(px(22.)).gap(px(6.)).child(display("Ask anything.", 26., cx))
                .child(div().max_w(px(240.)).text_size(px(12.)).line_height(relative(1.5)).text_color(th.text_3).child(crate::lang::literal("A command you forgot, what an error means, a word for a commit message. The answer stays here."))).into_any_element()
        } else {
            div().id("aside-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).child(col().px(px(18.)).py(px(12.)).gap(px(14.)).children(msgs.iter().enumerate().map(|(i, m)| self.message(i, m, cx)).collect::<Vec<_>>())).into_any_element()
        };
        let provider_id = side["provider"].as_str().unwrap_or("claude").to_string(); let model = side["model"].as_str().filter(|m| !m.is_empty()).unwrap_or("Default model").to_string();
        let send = row().id("aside-send").control(if busy { "Stop answer" } else { "Send question" }).size(px(32.)).flex_none().justify_center().rounded_full().bg(th.text).cursor_pointer().opacity(if has || busy { 1. } else { 0.3 }).child(icon(if busy { "stop" } else { "arrow-up" }, if busy { 14. } else { 15. }, th.bg))
            .on_click(cx.listener(move |s, _, w, cx| if busy { s.store.update(cx, |s, cx| s.act("side:stop", json!([]), cx)) } else { s.ask(w, cx) }));
        let head = row().items_start().pl(px(18.)).pr(px(12.)).pt(px(20.)).pb(px(12.)).gap(px(4.))
            .child(col().flex_1().min_w_0().gap(px(3.)).child(display("Ask aside", 21., cx)).child(div().text_size(px(11.)).line_height(relative(1.45)).text_color(th.text_3).child(crate::lang::literal("Starts with no project context. Reads files only when a question needs it; changes nothing."))))
            .child(round("aside-new", "plus", "New conversation", cx).on_click(cx.listener(|s, _, _, cx| { s.texts.clear(); s.store.update(cx, |s, cx| s.call("side:reset", json!([]), cx, |s, v, _| s.side = v)); })))
            .child(round("aside-close", "x", "Close side chat", cx).on_click(cx.listener(|_, _, _, cx| cx.emit(AsideEvent::Close))));
        let model = row().id("aside-model").control("Side chat model").h(px(46.)).px(px(12.)).gap(px(11.)).rounded_full().bg(th.bg).border_1().border_color(th.line_strong).cursor_pointer().soft(hover).child(provider(&provider_id, 22.))
            .child(col().flex_1().child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(super::pages::provider_name(&provider_id))).child(mono(model, 11., cx).text_color(th.text_2))).child(icon("chevron-down", 13., th.text_2))
            .on_click(cx.listener(|_, e: &ClickEvent, _, cx| cx.emit(AsideEvent::Pick(e.position()))));
        col().size_full().rounded(px(th.shape.lg)).bg(th.raised).border_1().border_color(th.line_strong).shadow_lg().overflow_hidden().occlude()
            .child(head).child(div().px(px(14.)).pb(px(10.)).child(model)).child(div().h(px(1.)).flex_none().bg(th.line)).child(list)
            .child(row().items_end().mx(px(12.)).mb(px(12.)).pl(px(14.)).pr(px(8.)).py(px(8.)).gap(px(8.)).rounded(px(18.)).bg(th.bg).border_1().border_color(th.line_strong)
                .child(div().flex_1().min_w_0().pb(px(3.)).text_size(px(13.)).child(Textarea::new(&self.input).appearance(false).bordered(false))).child(send))
    }
}

const EVERY: [(&str, &str); 5] = [("30m", "30 min"), ("1h", "Hourly"), ("6h", "6 hours"), ("1d", "Daily"), ("1w", "Weekly")];
/// Button, name, task, how often, at.
const PRESETS: [(&str, &str, &str, &str, &str); 3] = [
    ("Morning summary", "Morning summary", "Summarise what changed in this project since yesterday: commits, open problems, and what you suggest doing next. Keep it short.", "1d", "09:00"),
    ("Nightly tests", "Nightly tests", "Run the test suite. If anything fails, find the cause and report it with the failing output. Do not change code.", "1d", "02:00"),
    ("Weekly dependencies", "Weekly dependency check", "Check the project's dependencies for updates and known security advisories. Report what to update and the risk of each.", "1w", "10:00"),
];
pub struct Automations { store: Entity<Store>, title: Entity<InputState>, task: Entity<TextareaState>, at: Entity<InputState>, date: Entity<InputState>, to: String, every: &'static str, once: bool, sel: Option<String>, _subs: Vec<Subscription> }
pub struct Closed;
impl EventEmitter<Closed> for Automations {}
fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }

impl Automations {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        store.update(cx, |s, cx| s.load_page("schedules:list", cx));
        let title = cx.new(|cx| InputState::new(window, cx).placeholder(crate::lang::literal("Morning summary")));
        let task = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 8).placeholder(crate::lang::literal("What the agent gets each time, as you would write it in chat.")));
        let at = cx.new(|cx| InputState::new(window, cx).default_value("09:00")); let date = cx.new(|cx| InputState::new(window, cx).placeholder("2026-12-31 09:00"));
        let subs = vec![cx.observe(&store, |_, _, cx| cx.notify()), cx.observe(&title, |_, _, cx| cx.notify()), cx.observe(&task, |_, _, cx| cx.notify()), cx.observe(&date, |_, _, cx| cx.notify())];
        Self { store, title, task, at, date, to: "boss".into(), every: "1d", once: false, sel: None, _subs: subs }
    }
    fn run(&self, channel: &'static str, args: Value, cx: &mut Context<Self>) { self.store.update(cx, |s, cx| s.call(channel, args, cx, |s, _, cx| s.load_page("schedules:list", cx))); }
    fn values(&self, cx: &App) -> (String, String, String, String) { let v = |e: &Entity<InputState>| e.read(cx).value().trim().to_string(); (v(&self.title), self.task.read(cx).value().trim().to_string(), v(&self.at), v(&self.date)) }
    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (title, task, at, date) = self.values(cx); if title.is_empty() || task.is_empty() || (self.once && date.is_empty()) { return }
        self.run("schedules:add", json!([{ "title": title, "why": "", "task": task, "to": self.to, "every": if self.once { "" } else { self.every }, "at": if self.once { date } else { at } }]), cx);
        self.title.update(cx, |i, cx| i.set_value("", window, cx)); self.task.update(cx, |i, cx| i.set_value("", window, cx));
    }
    fn chip(id: &'static str, label: &'static str, on: bool, cx: &App) -> Press {
        let th = t(cx); let h = th.hover;
        row().id(id).control(label).h(px(32.)).px(px(14.)).flex_none().rounded_full().border_1().border_color(if on { th.primary } else { th.line_strong }).bg(if on { th.primary } else { th.bg }).text_color(if on { th.on_primary } else { th.text_2 }).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).cursor_pointer().when(!on, |d| d.soft(h)).child(tr(label))
    }
    fn half(&self, label: &'static str, once: bool, cx: &mut Context<Self>) -> Press {
        let th = t(cx); let on = self.once == once;
        row().id(label).control(label).flex_1().h(px(26.)).justify_center().rounded_full().cursor_pointer().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).bg(if on { th.primary } else { transparent_black() }).text_color(if on { th.on_primary } else { th.text_2 }).child(tr(label)).on_click(cx.listener(move |s, _, _, cx| { s.once = once; cx.notify(); }))
    }
    fn detail(&self, s: &Value, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let id = g(s, "id"); let status = g(s, "status"); let (a, b) = (id.clone(), id.clone());
        let turn = |label: &'static str, next: &'static str, cx: &mut Context<Self>| { let id = id.clone(); pill(label, label, false, cx).on_click(cx.listener(move |s, _, _, cx| s.run("schedules:status", json!([id, next]), cx))) };
        let mut buttons = row().gap(px(8.));
        match status.as_str() { "pending" => buttons = buttons.child(turn("Approve", "active", cx)), "active" => buttons = buttons.child(turn("Pause", "paused", cx)), "paused" => buttons = buttons.child(turn("Resume", "active", cx)), _ => {} }
        if status != "pending" && status != "done" { buttons = buttons.child(pill("auto-run", "Run now", false, cx).on_click(cx.listener(move |s, _, _, cx| s.run("schedules:run-now", json!([a]), cx)))); }
        let buttons = buttons.child(pill("auto-del", "Delete", false, cx).text_color(th.danger).on_click(cx.listener(move |s, _, _, cx| { s.sel = None; s.run("schedules:remove", json!([b]), cx); })));
        col().gap(px(14.)).child(display(g(s, "title"), 24., cx)).child(div().text_size(px(13.)).text_color(th.text_2).child(g(s, "why")))
            .child(div().p(px(14.)).rounded(px(12.)).bg(th.bg).text_size(px(13.)).line_height(relative(1.5)).child(g(s, "task")))
            .child(mono(format!("To {} · {} runs · {}", g(s, "to"), s["runs"], g(s, "lastNote")), 11.5, cx).text_color(th.text_3)).child(buttons).into_any_element()
    }
    fn form(&self, agents: Vec<String>, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let once = self.once; let (title, task, _, date) = self.values(cx); let ready = !title.is_empty() && !task.is_empty() && (!once || !date.is_empty());
        let label = |x: &'static str| div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(th.text_2).child(x);
        let field = || div().px(px(6.)).py(px(1.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong);
        let i = agents.iter().position(|a| *a == self.to).unwrap_or(0); let next = agents.get((i + 1) % agents.len().max(1)).cloned().unwrap_or_else(|| "boss".into());
        let presets = PRESETS.iter().map(|p| Self::chip(p.0, p.0, false, cx).h(px(28.)).on_click(cx.listener(move |s, _, w, cx| {
            s.title.update(cx, |i, cx| i.set_value(p.1, w, cx)); s.task.update(cx, |i, cx| i.set_value(p.2, w, cx)); s.at.update(cx, |i, cx| i.set_value(p.4, w, cx)); s.every = p.3; s.once = false; cx.notify();
        }))).collect::<Vec<_>>();
        let every = EVERY.iter().map(|e| Self::chip(e.0, e.1, self.every == e.0, cx).on_click(cx.listener(move |s, _, _, cx| { s.every = e.0; cx.notify(); }))).collect::<Vec<_>>();
        let to = row().id("auto-to").control("Send to").h(px(34.)).px(px(12.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).cursor_pointer().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(div().flex_1().child(self.to.clone())).child(icon("chevron-down", 13., th.text_3)).on_click(cx.listener(move |s, _, _, cx| { s.to = next.clone(); cx.notify(); }));
        let repeat = row().h(px(34.)).p(px(3.)).rounded_full().bg(th.bg).border_1().border_color(th.line_strong).child(self.half("Repeats", false, cx)).child(self.half("Once", true, cx));
        let create = row().id("auto-create").control("Create").h(px(32.)).px(px(16.)).rounded_full().cursor_pointer().text_size(px(13.)).font_weight(FontWeight::MEDIUM).bg(if ready { th.primary } else { th.raised }).text_color(if ready { th.on_primary } else { th.text_3 }).child(tr("Create")).on_click(cx.listener(|s, _, w, cx| s.create(w, cx)));
        col().gap(px(16.)).child(row().gap(px(7.)).child(div().pr(px(3.)).text_size(px(11.)).text_color(th.text_3).child(crate::lang::literal("START FROM"))).children(presets))
            .child(col().gap(px(7.)).child(label("Name")).child(field().child(Input::new(&self.title).appearance(false).bordered(false))))
            .child(col().gap(px(7.)).child(label("Task")).child(field().child(Textarea::new(&self.task).appearance(false).bordered(false))))
            .child(row().gap(px(12.)).child(col().flex_1().gap(px(7.)).child(label("Send to")).child(to)).child(col().flex_1().gap(px(7.)).child(label("Repeat")).child(repeat)))
            .child(row().items_end().gap(px(7.)).when(!once, |d| d.children(every)).child(col().when(!once, |d| d.ml(px(5.))).gap(px(7.)).w(px(if once { 220. } else { 120. })).child(label("At")).child(field().child(Input::new(if once { &self.date } else { &self.at }).appearance(false).bordered(false)))))
            .child(row().child(create)).into_any_element()
    }
}
impl Render for Automations {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let store = self.store.read(cx); let agents: Vec<String> = store.agents.iter().map(|a| a.name.clone()).collect();
        let list = store.pages.get("schedules:list").and_then(|r| r.as_ref().ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let current = self.sel.as_ref().and_then(|id| list.iter().find(|s| s["id"].as_str() == Some(id)).cloned()); let fresh = current.is_none(); let ink = if fresh { th.on_primary } else { th.text };
        let rows = list.iter().enumerate().map(|(i, s)| {
            let id = g(s, "id"); let on = self.sel.as_deref() == Some(&id); let h = th.hover;
            let r = col().id(("auto", i)).control(g(s, "title")).px(px(16.)).py(px(10.)).gap(px(2.)).rounded(px(14.)).cursor_pointer().bg(if on { th.selected } else { th.raised }).soft(h).child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(g(s, "title"))).child(mono(format!("{} {}", g(s, "time"), g(s, "status")), 11., cx).text_color(th.text_3)).on_click(cx.listener(move |s, _, _, cx| { s.sel = Some(id.clone()); cx.notify(); }));
            motion::rise(r, ("auto-in", i), 8., 24 * i as u64, cx)
        }).collect::<Vec<_>>();
        let left = col().id("auto-list").w(px(258.)).h_full().flex_none().gap(px(6.)).overflow_y_scroll()
            .child(row().id("auto-new").control("New automation").h(px(42.)).flex_none().px(px(16.)).gap(px(10.)).rounded(px(14.)).cursor_pointer().text_size(px(13.)).font_weight(FontWeight::MEDIUM).bg(if fresh { th.primary } else { th.raised }).text_color(ink).child(icon("plus", 14., ink)).child(crate::lang::literal("New automation")).on_click(cx.listener(|s, _, _, cx| { s.sel = None; cx.notify(); })))
            .when(rows.is_empty(), |d| d.child(div().pt(px(8.)).text_size(px(12.)).line_height(relative(1.5)).text_color(th.text_3).child(crate::lang::literal("Nothing runs on a timer yet. Start from a preset, or ask the boss: \"every morning, summarise yesterday\".")))).children(rows);
        let right = match &current { Some(s) => self.detail(s, cx), None => self.form(agents, cx) };
        let card = col().w(px(920.)).h(px(690.)).max_h(relative(0.9)).px(px(18.)).pt(px(14.)).pb(px(18.)).gap(px(10.)).rounded(px(th.shape.lg)).bg(th.surface).border_1().border_color(th.line_strong).shadow_lg().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(row().child(display("Automations", 24., cx)).child(div().flex_1()).child(round("auto-close", "x", "Close automations", cx).on_click(cx.listener(|_, _, _, cx| cx.emit(Closed)))))
            .child(row().items_start().flex_1().min_h_0().gap(px(24.)).child(left).child(div().id("auto-form").flex_1().min_w_0().h_full().overflow_y_scroll().child(right)))
            .child(div().px(px(18.)).text_size(px(11.)).line_height(relative(1.5)).text_color(th.text_3).child(crate::lang::literal("Automations send the task to an agent of the open team, with nobody at the keyboard. Check your providers' terms: unattended runs may expect an API key rather than a personal subscription.")));
        scrim("auto-scrim", 0.6).flex().items_center().justify_center().on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(Closed))).child(motion::rise(card, "auto-card", 16., 0, cx))
    }
}
