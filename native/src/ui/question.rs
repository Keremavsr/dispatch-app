//! A question an agent asks (its own choices, a menu in its terminal, or a form from a plugin), answered from the chat.
use super::kit::*;
use crate::{model::Store, motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::input::{Input, InputEvent, InputState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::{ops::Range, time::{Duration, Instant}};

pub struct InTerminal;
pub struct Question { store: Entity<Store>, agent: String, pub q: Value, picks: Vec<Vec<usize>>, flags: Vec<bool>, boxes: Vec<Entity<InputState>>, sent: Option<usize>, born: Instant, _subs: Vec<Subscription> }
impl EventEmitter<InTerminal> for Question {}
fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn many(q: &Value) -> bool { q["multiSelect"] == json!(true) }
/// What goes back to the agent: the picked numbers of each question, or the words written instead.
pub fn answers(picks: &[Vec<usize>], words: &[String]) -> Value { json!(picks.iter().zip(words).map(|(p, w)| json!({ "picks": p, "other": w })).collect::<Vec<_>>()) }

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ink { Word, Key, Text, Name, Number, Flag, Quiet, Added, Removed }
/// The colours of a shell command (Bash and PowerShell alike) or of the lines an edit adds and removes.
fn paint(code: &str) -> Vec<(Range<usize>, Ink)> {
    let sign = |l: &str| l.trim_start().trim_start_matches(|c: char| c.is_ascii_digit()).trim_start().chars().next(); let numbered = |l: &str| l.trim_start().starts_with(|c: char| c.is_ascii_digit());
    let mut out = vec![]; if code.lines().all(|l| l.trim().is_empty() || numbered(l)) { let mut at = 0; for l in code.split_inclusive('\n') { match sign(l) { Some('+') => out.push((at..at + l.len(), Ink::Added)), Some('-') => out.push((at..at + l.len(), Ink::Removed)), _ => {} } at += l.len(); } return out }
    const KEYS: [&str; 22] = ["if", "then", "else", "elif", "elseif", "fi", "for", "foreach", "in", "do", "done", "while", "until", "case", "esac", "function", "return", "try", "catch", "finally", "param", "switch"];
    let stop = |c: char| c.is_whitespace() || "|&;(){}<>\"'`,".contains(c); let mut first = true; let mut i = 0;
    while let Some(c) = code[i..].chars().next() {
        let rest = &code[i..]; let upto = |f: &dyn Fn(char) -> bool| rest.char_indices().skip(1).find(|(_, x)| f(*x)).map_or(rest.len(), |x| x.0);
        let (n, ink) = match c {
            '\n' => { first = true; (1, None) } _ if c.is_whitespace() => (c.len_utf8(), None),
            '#' => (rest.find('\n').unwrap_or(rest.len()), Some(Ink::Quiet)),
            '"' | '\'' => { let mut skip = false; let n = rest.char_indices().skip(1).find(|(_, x)| { let end = *x == c && !skip; skip = *x == '\\' && !skip && c == '"'; end }).map_or(rest.len(), |x| x.0 + 1); first = false; (n, Some(Ink::Text)) }
            '$' if rest[1..].starts_with(|x: char| x.is_alphanumeric() || "_{?".contains(x)) => { let n = if rest[1..].starts_with('{') { rest.find('}').map_or(rest.len(), |x| x + 1) } else { upto(&|x| !(x.is_alphanumeric() || x == '_' || x == '?' || x == ':')) }; first = false; (n, Some(Ink::Name)) }
            _ if stop(c) || c == '=' || c == '$' => { if "|&;({".contains(c) { first = true; } (c.len_utf8(), Some(Ink::Quiet)) }
            _ => {
                let n = upto(&stop); let w = &rest[..n]; let key = KEYS.contains(&w.to_lowercase().as_str());
                let ink = if w.starts_with('-') && w.len() > 1 { Some(Ink::Flag) } else if key { Some(Ink::Key) } else if w.chars().all(|x| x.is_ascii_digit() || x == '.') { Some(Ink::Number) } else if first && w.contains('=') { None } else if first { Some(Ink::Word) } else { None };
                first = first && (key || w.contains('=')) && !["for", "foreach", "in", "case", "function"].contains(&w); (n, ink)
            }
        };
        if let Some(k) = ink { match out.last_mut() { Some((r, last)) if *last == k && r.end == i => r.end = i + n, _ => out.push((i..i + n, k)) } } i += n;
    } out
}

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
        Self { store, agent, picks: vec![vec![]; list.len()], flags: list.iter().map(|f| f["value"] == json!(true)).collect(), q, boxes, sent: None, born: Instant::now(), _subs: subs }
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
        let d = div().id(id).control(label.clone()).flex().items_start().gap(px(10.)).w_full().px(px(12.)).py(px(8.)).rounded(px(th.shape.sm)).when(on, |d| d.bg(th.selected)).when(off, |d| d.opacity(0.6)).when(!off && !on, |d| d.soft(th.hover)).when(!off, |d| d.cursor_pointer().on_click(cx.listener(move |s, _, w, cx| act(s, w, cx))))
            .child(mono(key, 13., cx).w(px(14.)).flex_none().pt(px(1.)).text_color(th.text_3)).child(col().min_w_0().gap(px(2.)).child(div().font_weight(FontWeight::MEDIUM).child(label)).when(!about.is_empty(), |d| d.child(div().text_size(px(13.)).text_color(th.text_3).child(about))));
        if !self.fresh() { return div().w_full().child(d).into_any_element() }
        motion::slide(div().w_full().child(d), ("question-option", n), -8., 35 * (n % 1000).min(8), cx).into_any_element()
    }
    /// It comes in once; drawn again later (the list moved, the window changed) it just stands there.
    fn fresh(&self) -> bool { self.born.elapsed() < Duration::from_millis(900) }
    /// "Yes" and "No" as two plain buttons.
    fn choice(&self, i: usize, label: String, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let (off, main, lit) = (self.sent.is_some(), i == 0, th.text); let say = label.clone();
        row().id(("menu-option", i)).control(label.clone()).h(px(30.)).px(px(14.)).flex_none().justify_center().rounded_full().text_size(px(13.)).font_weight(FontWeight::MEDIUM).when(main, |d| d.bg(th.primary).text_color(th.on_primary)).when(!main, |d| d.text_color(th.text_2)).when(off && self.sent != Some(i), |d| d.opacity(0.4))
            .when(!off, |d| d.cursor_pointer().when(!main, |d| d.hover(move |s| s.text_color(lit))).feel(if main { black().opacity(0.14) } else { white().opacity(0.11) }, if main { black().opacity(0.16) } else { white().opacity(0.12) }).on_click(cx.listener(move |s, _, w, cx| s.send(i, json!({ "label": say }), w, cx)))).child(label).into_any_element()
    }
    fn field(&self, i: usize, cx: &App) -> AnyElement { let th = t(cx); div().h(px(36.)).px(px(4.)).flex().items_center().rounded(px(th.shape.sm)).bg(th.bg).border_1().border_color(th.line).child(Input::new(&self.boxes[i]).appearance(false).bordered(false)).into_any_element() }
}
impl Render for Question {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let q = self.q.clone(); let kind = g(&q, "kind"); let hint = |x: String| div().text_size(px(12.)).text_color(th.text_3).child(x); let off = self.sent.is_some(); let ready = self.ready(cx); let title = g(&q, "title");
        let agent = self.agent.clone(); let (strong, soft) = (th.text, th.text_2); let from = move |rest: String| row().gap(px(4.)).text_size(px(13.)).text_color(soft).child(div().font_weight(FontWeight::SEMIBOLD).text_color(strong).child(agent.clone())).child(rest);
        let mut card = col().w_full().max_w(px(860.)).px(px(16.)).py(px(14.)).gap(px(14.)).rounded(px(th.shape.md)).bg(th.raised);
        let terminal = button("question-terminal", "Answer in terminal", false, false, cx).when(kind == "menu", |d| d.h(px(30.)).px(px(14.))).on_click(cx.listener(|_, _, _, cx| cx.emit(InTerminal)));
        let mut foot = row().justify_end().gap(px(8.)).child(terminal);
        if kind == "menu" {
            let (code, about, note, body, ask) = (g(&q, "code"), g(&q, "about"), g(&q, "note"), g(&q, "message"), g(&q, "question")); let labels: Vec<String> = q["options"].as_array().into_iter().flatten().map(|o| o.as_str().unwrap_or("").to_string()).collect();
            let (what, why) = about.split_once('\n').unwrap_or((&about, "")); let what = if code.is_empty() { title.as_str() } else { what };
            let what = match what.strip_suffix(" command") { Some(x) => format!("wants to run a {x} command"), None if what.is_empty() => "is waiting for you".into(), None => format!("· {what}") };
            card = card.max_w(px(760.)).gap(px(10.)).px(px(14.)).py(px(12.)).child(col().gap(px(2.)).child(from(what)).when(!why.is_empty(), |d| d.child(div().text_size(px(13.)).line_height(relative(1.5)).text_color(th.text_3).child(why.to_string()))));
            let text = if code.is_empty() { body } else { code };
            if !text.is_empty() {
                let tones = paint(&text).into_iter().map(|(r, k)| (r, HighlightStyle { color: Some(match k { Ink::Word => th.ansi[4], Ink::Key => th.ansi[5], Ink::Text => th.ansi[2], Ink::Name => th.ansi[6], Ink::Number => th.ansi[3], Ink::Flag => th.text_2, Ink::Quiet => th.text_3, Ink::Added => th.diff_add, Ink::Removed => th.diff_del }), ..Default::default() })).collect::<Vec<_>>();
                let tones = if g(&q, "code").is_empty() { vec![] } else { tones };
                card = card.child(div().id("question-body").max_h(px(280.)).overflow_y_scroll().px(px(12.)).py(px(9.)).rounded(px(th.shape.sm)).bg(th.surface).border_1().border_color(th.line_strong).font_family(th.fonts.mono.clone()).text_size(px(12.5)).line_height(relative(1.6)).text_color(if tones.is_empty() { th.text_2 } else { th.text }).child(StyledText::new(text).with_highlights(tones)));
            }
            // Where the rules are changed in the terminal is of no use here.
            let note = note.lines().filter(|l| !l.starts_with('/')).collect::<Vec<_>>().join("\n"); if !note.is_empty() { card = card.child(hint(note)); }
            let (short, long) = (labels.iter().map(|l| l.chars().count()).sum::<usize>(), labels.len() > 4); let words = (!ask.is_empty()).then(|| div().min_w_0().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(ask));
            // Short answers stand on the line of the question, the first one at the end, where the eye stops.
            if !long && short < 24 { foot = row().gap(px(2.)).child(div().flex_1().min_w_0().children(words)).child(foot).children(labels.into_iter().enumerate().rev().map(|(i, l)| self.choice(i, l, cx)).collect::<Vec<_>>()); }
            else if !long && short < 70 { card = card.children(words); foot = row().gap(px(2.)).children(labels.into_iter().enumerate().map(|(i, l)| self.choice(i, l, cx)).collect::<Vec<_>>()).child(div().flex_1()).child(foot); }
            else { card = card.children(words).child(col().mx(px(-12.)).gap(px(2.)).children(labels.into_iter().enumerate().map(|(i, l)| { let v = l.clone(); self.option(("menu-option", i), (i + 1).to_string(), l, String::new(), self.sent == Some(i), cx, move |s, w, cx| s.send(i, json!({ "label": v }), w, cx)) }).collect::<Vec<_>>())); }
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
        if self.fresh() { motion::rise(card.child(foot), "question-in", 14., 0, cx).into_any_element() } else { card.child(foot).into_any_element() }
    }
}
#[cfg(test)]
mod tests { use super::*;
    #[::core::prelude::v1::test] fn a_command_is_coloured_by_its_words() {
        let c = "cd src; for f in *.txt; do echo \"ş $f\" --ok 42 # son\ndone"; let p: Vec<_> = paint(c).into_iter().filter(|x| x.1 != Ink::Quiet).map(|(r, k)| (&c[r], k)).collect();
        assert_eq!(p, [("cd", Ink::Word), ("for", Ink::Key), ("in", Ink::Key), ("do", Ink::Key), ("echo", Ink::Word), ("\"ş $f\"", Ink::Text), ("--ok", Ink::Flag), ("42", Ink::Number), ("done", Ink::Key)]);
        let d = " 1  a\n 2 -b\n 2 +ç"; assert_eq!(paint(d).into_iter().map(|(r, k)| (d[r].trim(), k)).collect::<Vec<_>>(), [("2 -b", Ink::Removed), ("2 +ç", Ink::Added)]);
    }
    #[::core::prelude::v1::test] fn an_answer_names_the_picks_or_the_words() { assert_eq!(answers(&[vec![1], vec![]], &["".into(), "kendi".into()]), json!([{ "picks": [1], "other": "" }, { "picks": [], "other": "kendi" }])); } }
