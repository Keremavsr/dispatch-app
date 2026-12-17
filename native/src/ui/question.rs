//! A question an agent asks (its own choices, a menu in its terminal, or a form from a plugin), answered from the chat.
use super::kit::*;
use crate::{model::Store, motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::input::{Input, InputEvent, InputState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};

pub struct InTerminal;
pub struct Question { store: Entity<Store>, agent: String, pub q: Value, picks: Vec<Vec<usize>>, flags: Vec<bool>, boxes: Vec<Entity<InputState>>, sent: Option<usize>, _subs: Vec<Subscription> }
impl EventEmitter<InTerminal> for Question {}
fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn many(q: &Value) -> bool { q["multiSelect"] == json!(true) }
/// What goes back to the agent: the picked numbers of each question, or the words written instead.
pub fn answers(picks: &[Vec<usize>], words: &[String]) -> Value { json!(picks.iter().zip(words).map(|(p, w)| json!({ "picks": p, "other": w })).collect::<Vec<_>>()) }

impl Question {
    pub fn new(store: Entity<Store>, agent: String, q: Value, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let plugin = q["kind"] == json!("plugin"); let list = q[if plugin { "fields" } else { "questions" }].as_array().cloned().unwrap_or_default(); let mut subs = vec![];
        let boxes: Vec<_> = list.iter().enumerate().map(|(i, f)| {
            let hint = if !plugin { "Or write your own answer" } else if f["required"] == json!(true) { "Required" } else { "Optional" }; let now = if plugin { match &f["value"] { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), _ => String::new() } } else { String::new() };
            let b = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(now));
            subs.push(cx.subscribe_in(&b, window, move |s: &mut Self, b, e: &InputEvent, w, cx| match e {
                InputEvent::Change => { if !plugin && !b.read(cx).value().trim().is_empty() && !many(&s.q["questions"][i]) { s.picks[i].clear(); } cx.notify(); }
                InputEvent::PressEnter { .. } => if s.ready(cx) { if plugin { s.accept(w, cx); } else { s.submit(w, cx); } },
                _ => {}
            })); b
        }).collect();
        Self { store, agent, picks: vec![vec![]; list.len()], flags: list.iter().map(|f| f["value"] == json!(true)).collect(), q, boxes, sent: None, _subs: subs }
    }
    fn words(&self, cx: &App) -> Vec<String> { self.boxes.iter().map(|b| b.read(cx).value().to_string()).collect() }
    fn ready(&self, cx: &App) -> bool {
        let w = self.words(cx); if self.q["kind"] == json!("plugin") { return self.q["parseable"] != json!(true) || self.q["fields"].as_array().into_iter().flatten().enumerate().all(|(i, f)| f["required"] != json!(true) || f["kind"] == json!("boolean") || !w[i].trim().is_empty()) }
        self.picks.iter().zip(&w).all(|(p, w)| !p.is_empty() || !w.trim().is_empty())
    }
    fn send(&mut self, at: usize, payload: Value, window: &mut Window, cx: &mut Context<Self>) {
        if self.sent.is_some() { return } self.sent = Some(at); cx.notify();
        ask(&self.store.clone(), "question:answer", json!([self.agent, payload]), window, cx, |s: &mut Self, r, _, cx| if let Err(e) = r { s.sent = None; s.store.update(cx, |s, cx| { s.error = Some(e.to_string()); cx.notify(); }); });
    }
    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) { let p = answers(&self.picks, &self.words(cx)); self.send(usize::MAX, p, w, cx); }
    fn accept(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut p = json!({ "action": "accept" });
        if self.q["parseable"] == json!(true) { let words = self.words(cx); p["values"] = self.q["fields"].as_array().into_iter().flatten().enumerate().map(|(i, f)| (i.to_string(), if f["kind"] == json!("boolean") { json!(self.flags[i]) } else { json!(words[i]) })).collect::<serde_json::Map<_, _>>().into(); }
        self.send(usize::MAX, p, w, cx);
    }
    fn pick(&mut self, qi: usize, oi: usize, w: &mut Window, cx: &mut Context<Self>) {
        let several = many(&self.q["questions"][qi]); let p = &mut self.picks[qi];
        if several { if let Some(i) = p.iter().position(|x| *x == oi) { p.remove(i); } else { p.push(oi); p.sort(); } } else { *p = vec![oi]; self.boxes[qi].update(cx, |b, cx| b.set_value("", w, cx)); }
        // One question with one choice: a click answers it, like in the terminal.
        if self.picks.len() == 1 && !several { let p = answers(&self.picks, &[String::new()]); self.send(oi, p, w, cx); } cx.notify();
    }
    #[allow(clippy::too_many_arguments)]
    fn option(&self, id: (&'static str, usize), key: String, label: String, about: String, on: bool, cx: &mut Context<Self>, act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> AnyElement {
        let th = t(cx); let off = self.sent.is_some(); let n = id.1 as u64;
        let d = div().id(id).control(label.clone()).flex().items_start().gap(px(10.)).w_full().px(px(12.)).py(px(8.)).rounded(px(th.shape.sm)).border_1().border_color(if on { th.text_2 } else { th.line }).when(on, |d| d.bg(th.selected)).when(off, |d| d.opacity(0.6)).when(!off && !on, |d| d.soft(th.hover)).when(!off, |d| d.cursor_pointer().on_click(cx.listener(move |s, _, w, cx| act(s, w, cx))))
            .child(mono(key, 13., cx).w(px(14.)).flex_none().pt(px(1.)).text_color(th.text_3)).child(col().min_w_0().gap(px(2.)).child(div().font_weight(FontWeight::MEDIUM).child(label)).when(!about.is_empty(), |d| d.child(div().text_size(px(13.)).text_color(th.text_3).child(about))));
        motion::slide(div().w_full().child(d), ("question-option", n), -8., 35 * (n % 1000).min(8), cx).into_any_element()
    }
    fn field(&self, i: usize, cx: &App) -> AnyElement { let th = t(cx); div().h(px(36.)).px(px(4.)).flex().items_center().rounded(px(th.shape.sm)).bg(th.bg).border_1().border_color(th.line).child(Input::new(&self.boxes[i]).appearance(false).bordered(false)).into_any_element() }
}
impl Render for Question {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let q = self.q.clone(); let kind = g(&q, "kind"); let hint = |x: String| div().text_size(px(12.)).text_color(th.text_3).child(x); let off = self.sent.is_some(); let ready = self.ready(cx); let title = g(&q, "title");
        let agent = self.agent.clone(); let (strong, soft) = (th.text, th.text_2); let from = move |rest: String| row().gap(px(4.)).text_size(px(13.)).text_color(soft).child(div().font_weight(FontWeight::SEMIBOLD).text_color(strong).child(agent.clone())).child(rest);
        let mut card = col().w_full().max_w(px(860.)).px(px(16.)).py(px(14.)).gap(px(14.)).rounded(px(th.shape.md)).border_1().border_color(th.line_strong).bg(th.raised);
        let terminal = button("question-terminal", "Answer in terminal", false, false, cx).on_click(cx.listener(|_, _, _, cx| cx.emit(InTerminal)));
        let mut foot = row().justify_end().gap(px(8.)).child(terminal);
        if kind == "menu" {
            card = card.child(from(format!("is waiting for you{}", if title.is_empty() { String::new() } else { format!(" · {title}") }))); let body = g(&q, "message");
            if !body.is_empty() { card = card.child(div().id("question-body").max_h(px(220.)).overflow_y_scroll().px(px(10.)).py(px(8.)).rounded(px(th.shape.sm)).bg(th.bg).font_family(th.fonts.mono.clone()).text_size(px(13.)).line_height(relative(1.5)).text_color(th.text_2).child(body)); }
            let ask = g(&q, "question"); let opts: Vec<_> = q["options"].as_array().into_iter().flatten().enumerate().map(|(i, o)| { let l = o.as_str().unwrap_or("").to_string(); let v = l.clone(); self.option(("menu-option", i), (i + 1).to_string(), l, String::new(), self.sent == Some(i), cx, move |s, w, cx| s.send(i, json!({ "label": v }), w, cx)) }).collect();
            card = card.child(col().gap(px(6.)).when(!ask.is_empty(), |d| d.child(div().font_weight(FontWeight::MEDIUM).child(ask))).child(col().gap(px(4.)).children(opts)));
        } else if kind == "plugin" {
            card = card.child(from(format!("· {}", if title.is_empty() { "Plugin requests your input" } else { &title }))); let m = g(&q, "message"); if !m.is_empty() { card = card.child(hint(m)); }
            if q["parseable"] == json!(true) {
                for (i, f) in q["fields"].as_array().into_iter().flatten().enumerate() {
                    let about = g(f, "description"); let label = col().gap(px(2.)).child(div().font_weight(FontWeight::MEDIUM).child(format!("{}{}", g(f, "label"), if f["required"] == json!(true) { " *" } else { "" }))).when(!about.is_empty(), |d| d.child(div().text_size(px(13.)).text_color(th.text_3).child(about)));
                    let on = self.flags[i]; let put = if g(f, "kind") == "boolean" { self.option(("plugin-flag", i), if on { "×" } else { "" }.into(), if on { "Yes" } else { "No" }.into(), String::new(), on, cx, move |s, _, cx| { s.flags[i] = !s.flags[i]; cx.notify(); }) } else { self.field(i, cx) };
                    card = card.child(col().gap(px(5.)).child(label).child(put));
                }
            } else { let n = q["totalFields"].as_u64().unwrap_or(0); card = card.child(hint(if n > 0 { format!("{n} fields. Fill them in the terminal, or Accept defaults / Decline here.") } else { "Fill in the terminal, or Accept / Decline here.".into() })); }
            foot = foot.child(button("question-decline", "Decline", false, off, cx).when(!off, |d| d.on_click(cx.listener(|s, _, w, cx| s.send(usize::MAX, json!({ "action": "decline" }), w, cx)))))
                .child(button("question-accept", if off { "Sending…" } else { "Accept" }, true, off || !ready, cx).when(ready && !off, |d| d.on_click(cx.listener(|s, _, w, cx| s.accept(w, cx)))));
        } else {
            card = card.child(from("is waiting for your answer".into())); let qs = q["questions"].as_array().cloned().unwrap_or_default(); let instant = qs.len() == 1 && !many(&qs[0]); let words = self.words(cx);
            for (qi, x) in qs.iter().enumerate() {
                let head = g(x, "header"); let opts: Vec<_> = x["options"].as_array().into_iter().flatten().enumerate().map(|(oi, o)| self.option(("question-option", qi * 1000 + oi), (oi + 1).to_string(), g(o, "label"), g(o, "description"), self.picks[qi].contains(&oi), cx, move |s, w, cx| s.pick(qi, oi, w, cx))).collect();
                card = card.child(col().gap(px(6.)).when(!head.is_empty() && qs.len() > 1, |d| d.child(hint(head))).child(div().font_weight(FontWeight::MEDIUM).line_height(relative(1.45)).child(g(x, "question"))).when(many(x), |d| d.child(hint("Pick one or more".into()))).child(col().pt(px(2.)).gap(px(4.)).children(opts).child(self.field(qi, cx))));
            }
            let own = words.first().is_some_and(|w| !w.is_empty());
            if !instant || own { foot = foot.child(button("question-send", if off { "Sending…" } else { "Send answer" }, true, off || !ready, cx).when(ready && !off, |d| d.on_click(cx.listener(|s, _, w, cx| s.submit(w, cx))))); } else if off { foot = foot.child(hint("Sending…".into())); }
        }
        motion::rise(card.child(foot), "question-in", 14., 0, cx)
    }
}
#[cfg(test)]
mod tests { use super::*; #[::core::prelude::v1::test] fn an_answer_names_the_picks_or_the_words() { assert_eq!(answers(&[vec![1], vec![]], &["".into(), "kendi".into()]), json!([{ "picks": [1], "other": "" }, { "picks": [], "other": "kendi" }])); } }
