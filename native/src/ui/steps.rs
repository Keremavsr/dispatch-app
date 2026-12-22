//! What an agent does during a turn: thinking, words between the tool calls, and each call as a row ("Edited App.tsx +12 −3")
//! that turns while it runs and opens to its diff or its output.
use super::{chat::Chat, kit::*};
use crate::{model::Step, motion, theme::t};
use gpui_kit::{component::text::TextView, prelude::FluentBuilder as _, *};
use std::{cell::Cell, rc::Rc, time::{Duration, Instant}};

#[derive(Clone, Copy, PartialEq, Debug)] pub enum State { Running, Done, Failed }
pub fn state(steps: &[Step], i: usize, live: bool) -> State {
    let s = &steps[i]; match s.ok { Some(true) => State::Done, Some(false) => State::Failed, None if !live => State::Done, None if !s.id.is_empty() || i + 1 == steps.len() => State::Running, None => State::Done }
}
/// Reads, lists and searches in a row become one line.
pub fn group(steps: &[Step]) -> Vec<Vec<usize>> {
    let look = |s: &Step| s.kind == "tool" && matches!(s.act.as_str(), "read" | "list" | "search"); let mut out: Vec<Vec<usize>> = vec![];
    for (i, s) in steps.iter().enumerate() { if look(s) && out.last().is_some_and(|l| l.last() == Some(&(i.wrapping_sub(1))) && look(&steps[i - 1])) { out.last_mut().unwrap().push(i); } else { out.push(vec![i]); } } out
}
pub fn group_label(steps: &[&Step]) -> String {
    let n = |a: &str| steps.iter().filter(|s| s.act == a).count(); let mut p = vec![];
    for (act, verb, one, many) in [("read", "read", "file", "files"), ("search", "searched", "pattern", "patterns"), ("list", "listed", "folder", "folders")] { let k = n(act); if k > 0 { p.push(format!("{verb} {k} {}", if k == 1 { one } else { many })); } }
    let s = p.join(", "); let mut c = s.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}
fn base(p: &str) -> String { p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().filter(|x| !x.is_empty()).unwrap_or(p).into() }
/// The verb and what it touched.
pub fn describe(s: &Step) -> (String, String) {
    let tg = s.target.as_str(); let v = |a: &str, b: String| (a.to_string(), b);
    match s.act.as_str() {
        "edit" => v("Edited", tg.split(", ").map(base).collect::<Vec<_>>().join(", ")), "write" => v("Wrote", base(tg)), "run" => v("Ran", tg.lines().next().unwrap_or("").into()), "read" => v("Read", base(tg)), "list" => v("Listed", if tg.is_empty() { ".".into() } else { base(tg) }), "search" => v("Searched", tg.into()),
        "web" => match s.detail["url"].as_str() { Some(u) => { let x = u.split_once("://").map_or(u, |x| x.1); let x = x.split(['?', '#']).next().unwrap_or(x); v("Fetched", x.strip_prefix("www.").unwrap_or(x).trim_end_matches('/').into()) } None => v("Searched the web", tg.into()) },
        "agent" => v("Started an agent", tg.into()), "todo" => v("Updated the plan", String::new()), "ask" => v("Asked you", tg.into()),
        "other" if s.tool.ends_with("app_call") => v("Used", if tg.is_empty() { "an app".into() } else { tg.into() }), "other" if s.tool.ends_with("app_tools") => v("Looked up tools", tg.into()),
        "other" => { let x = if s.tool.starts_with("mcp__") { s.tool[5..].split_once("__").map_or(&s.tool[5..], |x| x.1) } else { &s.tool }; let x = x.replace(['_', '-'], " "); let x = x.trim(); let mut c = x.chars(); v(&c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_else(|| "Tool".into()), tg.into()) }
        _ => s.text.split_once(" · ").map(|(a, b)| v(a, b.into())).unwrap_or_else(|| v(s.text.lines().next().unwrap_or(""), String::new())),
    }
}
fn glyph(s: &Step) -> &'static str { match s.act.as_str() { "edit" => "edit", "write" => "file-plus", "run" => "terminal", "read" => "file-text", "list" => "folder", "search" => "search", "web" => "globe", "agent" => "users", "todo" => "list", "ask" => "question", _ => { let x = s.tool.to_lowercase(); if x.contains("bash") || x.contains("shell") { "terminal" } else if x.contains("edit") || x.contains("write") { "edit" } else if x.contains("read") { "file-text" } else if x.contains("grep") || x.contains("glob") { "search" } else { "wrench" } } } }
fn opens(s: &Step) -> bool { ["diff", "command", "text"].iter().any(|k| s.detail[*k].as_str().is_some_and(|x| !x.is_empty())) || s.output.as_ref().is_some_and(|x| !x.is_empty()) }
pub fn took(d: Duration) -> String { let s = d.as_secs_f64().round() as u64; if s < 60 { format!("{s}s") } else { format!("{}m {}s", s / 60, s % 60) } }

/// The small star the CLIs turn while they think.
fn spark(color: Hsla, free: bool) -> impl IntoElement { div().relative().top(px(-1.5)).w(px(14.)).h(px(16.)).flex_none().text_size(px(14.)).line_height(px(16.)).child(motion::star("chat", free, color)) }
fn turning(id: u64, color: Hsla) -> impl IntoElement { crate::motion::ring(("spin", id), 11., color) }

pub struct Turn<'a> { pub key: u64, pub steps: &'a [Step], pub live: bool, pub since: Instant, pub took: Option<Duration> }

impl Chat {
    pub(super) fn is_open(&self, k: u64) -> bool { self.shown.contains(&k) }
    /// Open, or still closing: what is inside stays until the fold has shut.
    pub(super) fn showing(&self, k: u64) -> bool { self.shown.contains(&k) || self.shut.get(&k).is_some_and(|t| t.elapsed() < Duration::from_millis(600)) }
    pub(super) fn flip(&mut self, k: u64, cx: &mut Context<Self>) { if self.shown.remove(&k) { self.shut.insert(k, Instant::now()); } else { self.shown.insert(k); } cx.notify(); }
    pub(super) fn height(&self, k: u64, guess: f32) -> Rc<Cell<f32>> { self.heights.borrow_mut().entry(k).or_insert_with(|| Rc::new(Cell::new(guess))).clone() }
    pub(super) fn chevron(&self, k: u64, open: bool, shut: f32, turned: f32, color: Hsla, cx: &App) -> AnyElement { svg().path("icons/chevron-down.svg").size(px(12.)).flex_none().text_color(color).with_spring(("turn", k), SpringAnimation::new(motion::spring(cx)).to(if open { turned } else { shut }), |e, v| e.with_transformation(Transformation::rotate(radians(v.to_radians())))).into_any_element() }

    /// The whole turn: its head ("Thinking… 12s · 3 steps"), the newest rows while it runs, and all of them when opened.
    pub(super) fn trail(&self, turn: Turn, who: &str, me: &Entity<Self>, cx: &App) -> AnyElement {
        let th = t(cx); let Turn { key, steps, live, since, took: time } = turn; let head_key = key * 1000 + 999; let open = self.is_open(head_key); let tools = steps.iter().filter(|s| s.kind == "tool").count();
        let word = if live && self.is_starting(cx) { format!("Starting {}", super::pages::provider_name(who)) } else { match steps.last().map(|s| s.kind.as_str()) { None | Some("thinking") => "Thinking", Some("tool") => "Working", _ => "Writing" }.to_string() }; let (word, tokens) = self.own_words(who, cx).filter(|_| live && !self.is_starting(cx)).unwrap_or((word, String::new())); let m = me.clone(); let any = !steps.is_empty();
        let free = self.bare; let mark = if !live { icon("check", 14., th.text_3).into_any_element() } else if who == "claude" { spark(th.agents[0], free).into_any_element() } else { div().relative().flex_none().child(provider(who, 14.)).child(motion::veil("chat", "trail-icon", free, th.surface, 0.45, 1400)).into_any_element() };
        let title = if live { let word = SharedString::from(format!("{word}…")); div().relative().min_w_0().text_size(px(13.)).child(word.clone()).child(motion::shine("chat", word, free, cx)).into_any_element() } else { div().font_weight(FontWeight::MEDIUM).child(time.filter(|t| t.as_secs() > 0).map_or("Done".to_string(), |t| format!("Worked for {}", took(t)))).into_any_element() };
        let head = row().id(("trail-head", key)).control("Steps").group("trail").gap(px(7.)).h(px(24.)).text_size(px(13.)).text_color(th.text_2).when(any, |d| d.cursor_pointer().hover(|s| s.text_color(th.text)).on_click(move |_, _, cx| m.update(cx, |s, cx| s.flip(head_key, cx)))).child(mark).child(title)
            .when(live, |d| d.child(mono(took(since.elapsed()), 11.5, cx).text_color(th.text_3))).when(!tokens.is_empty(), |d| d.child(mono(format!("· {tokens}"), 11.5, cx).text_color(th.text_3))).when(tools > 0, |d| d.child(mono(format!("· {tools} {}", if tools == 1 { "step" } else { "steps" }), 11.5, cx).text_color(th.text_3))).when(any, |d| d.child(self.chevron(head_key, open, -90., 0., th.text_3, cx)));
        let groups = group(steps);
        let rows = |all: bool| { let mut l: Vec<&Vec<usize>> = groups.iter().filter(|g| all || g.len() > 1 || steps[g[0]].kind != "thinking" || g[0] + 1 == steps.len()).collect(); if !all { let cut = l.len().saturating_sub(4); l.drain(..cut); } col().pl(px(21.)).pt(px(4.)).gap(px(5.)).children(l.into_iter().map(|g| self.item(key, steps, g, live, me, cx)).collect::<Vec<_>>()) };
        // The last thing the agent said stays on top until it says something new; what it does since then runs below it.
        let said = steps.iter().rposition(|s| s.kind == "text" && !s.text.trim().is_empty()).filter(|_| live && !open);
        let body = if let Some(t) = said {
            let since: Vec<&Vec<usize>> = groups.iter().filter(|g| g[0] > t && (g.len() > 1 || steps[g[0]].kind != "thinking" || g[0] + 1 == steps.len())).collect(); let n = since.len(); let skip = n.saturating_sub(4);
            let list = col().gap(px(5.)).children(since.into_iter().skip(skip).map(|g| self.item(key, steps, g, live, me, cx)).collect::<Vec<_>>());
            let list = if n <= 4 { list.into_any_element() } else { list.relative().with_spring(("shift", key * 1000 + (t * 100 + n) as u64), SpringAnimation::new(SpringConfig::new(340., 34., 1.)).to(0f32).from(27f32), |e, v| e.top(px(v))).into_any_element() };
            let all = col().pl(px(21.)).pt(px(4.)).gap(px(5.)).child(self.item(key, steps, &[t], live, me, cx)).when(n > 0, |d| d.child(div().overflow_hidden().child(list)));
            motion::settle(("trail-said", key), self.height(key * 1000 + 998, 0.), all.into_any_element()).into_any_element()
        } else if live { let n = groups.len(); let list = rows(open); if open || n <= 4 { list.into_any_element() } else {
                // A fifth row pushes the oldest out: the others glide up into its place instead of jumping.
                list.relative().with_spring(("shift", key * 1000 + n as u64), SpringAnimation::new(SpringConfig::new(340., 34., 1.)).to(0f32).from(27f32), |e, v| e.top(px(v))).into_any_element() } }
            else if self.showing(head_key) { motion::unfold(("trail-fold", key), open, 0., self.height(head_key, 0.), rows(true).into_any_element()).into_any_element() } else { div().into_any_element() };
        col().w_full().min_w_0().child(div().flex().child(head)).when(any, |d| d.child(body)).into_any_element()
    }
    fn item(&self, key: u64, steps: &[Step], g: &[usize], live: bool, me: &Entity<Self>, cx: &App) -> AnyElement {
        let th = t(cx); let i = g[0]; let id = key * 1000 + i as u64; let s = &steps[i];
        let el = if g.len() > 1 {
            let k = id + 500; let l: Vec<&Step> = g.iter().map(|i| &steps[*i]).collect(); let st = g.iter().map(|i| state(steps, *i, live)).fold(State::Done, |a, b| if a == State::Running || b == State::Running { State::Running } else if a == State::Failed || b == State::Failed { State::Failed } else { a });
            let name = if l.iter().any(|s| s.act == "search") { "search" } else { "file-text" }; let inner = self.showing(k).then(|| motion::unfold(("group-fold", k), self.is_open(k), 0., self.height(k, 0.), col().pl(px(20.)).pt(px(2.)).pb(px(4.)).gap(px(2.)).children(g.iter().map(|i| self.call(key * 1000 + *i as u64, &steps[*i], state(steps, *i, live), me, cx))).into_any_element()));
            col().child(self.line(k, name, group_label(&l), String::new(), None, st, true, me, cx)).children(inner).into_any_element()
        } else if s.kind == "tool" { self.call(id, s, state(steps, i, live), me, cx) }
        else if s.kind == "text" { div().py(px(3.)).text_size(px(14.)).line_height(relative(1.5)).text_color(th.text_2).child(match self.notes.get(&id) { Some((_, v)) => TextView::new(v).selectable(true).into_any_element(), None => div().child(s.text.clone()).into_any_element() }).into_any_element() }
        else { div().text_size(px(13.)).italic().text_color(if live && i + 1 == steps.len() { th.text_2 } else { th.text_3 }).truncate().child(if s.text.is_empty() { "Thinking".into() } else { s.text.lines().next().unwrap_or("").to_string() }).into_any_element() };
        motion::slide(div().w_full().min_w_0().child(el), ("step", id), -10., 0, cx).into_any_element()
    }
    #[allow(clippy::too_many_arguments)]
    fn line(&self, k: u64, glyph: &'static str, verb: String, target: String, count: Option<(u64, u64)>, st: State, can: bool, me: &Entity<Self>, cx: &App) -> AnyElement {
        let th = t(cx); let open = self.is_open(k); let m = me.clone(); let hot = SharedString::from(format!("step-{k}")); let chev = self.chevron(k, open, -90., 0., th.text_3, cx);
        row().id(("step-line", k)).control(format!("{verb} {target}").trim().to_string()).group(hot.clone()).gap(px(7.)).h(px(22.)).w_full().min_w_0().text_size(px(13.)).text_color(th.text_3).when(can, |d| d.cursor_pointer().on_click(move |_, _, cx| m.update(cx, |s, cx| s.flip(k, cx))))
            .child(icon(glyph, 13., if st == State::Failed { th.danger } else { th.text_3 })).child(div().flex_none().max_w(relative(0.8)).truncate().font_weight(FontWeight::MEDIUM).text_color(if st == State::Running { th.text } else { th.text_2 }).when(can, |d| d.group_hover(hot.clone(), |s| s.text_color(th.text))).child(verb))
            .when(!target.is_empty(), |d| d.child(mono(target, 12., cx).min_w_0().truncate())).when_some(count, |d, (a, b)| d.child(mono(format!("+{a}"), 12., cx).flex_none().text_color(th.diff_add)).child(mono(format!("−{b}"), 12., cx).flex_none().text_color(th.diff_del)))
            .when(st == State::Running, |d| d.child(turning(k, th.text_2))).when(st == State::Failed, |d| d.child(div().flex_none().text_size(px(12.)).text_color(th.danger).child(crate::lang::literal("Failed"))))
            .when(can, |d| d.child(div().flex_1()).child(div().flex_none().when(!open, |d| d.opacity(0.).group_hover(hot, |s| s.opacity(1.))).child(chev))).into_any_element()
    }
    fn call(&self, k: u64, s: &Step, st: State, me: &Entity<Self>, cx: &App) -> AnyElement {
        let (verb, target) = describe(s); let n = |x: &str| s.detail[x].as_u64().unwrap_or(0); let count = (n("added") + n("removed") > 0).then(|| (n("added"), n("removed"))); let can = opens(s);
        let inner = self.showing(k).then(|| motion::unfold(("call-fold", k), self.is_open(k), 0., self.height(k, 0.), detail(k, s, cx)));
        col().w_full().min_w_0().child(self.line(k, glyph(s), verb, target, count, st, can, me, cx)).children(inner).into_any_element()
    }
}
/// The diff of an edit, a command with its output, or what a tool was given and gave back.
fn detail(k: u64, s: &Step, cx: &App) -> AnyElement {
    let th = t(cx); let d = |x: &str| s.detail[x].as_str().filter(|x| !x.is_empty()).map(String::from); let edit = matches!(s.act.as_str(), "edit" | "write");
    let sheet = |n: usize| div().id(("sheet", k * 4 + n as u64)).max_h(px(320.)).overflow_y_scroll().px(px(10.)).py(px(8.)).rounded(px(th.shape.sm)).border_1().border_color(th.line).bg(th.bg).font_family(th.fonts.mono.clone()).text_size(px(12.)).line_height(relative(1.5)).text_color(th.text_2);
    let mut out = col().pl(px(20.)).pt(px(4.)).pb(px(8.)).gap(px(6.)); let note = |x: String| div().text_size(px(12.)).text_color(th.text_3).child(x);
    if edit && let Some(p) = d("path") { out = out.child(note(p).font_family(th.fonts.mono.clone())); }
    if let Some(x) = d("diff") { out = out.child(sheet(0).children(x.split('\n').map(|l| { let (c, l) = if l.starts_with("@@") { (th.text_3, if l.len() > 2 { l.to_string() } else { "⋯".into() }) } else if let Some(r) = l.strip_prefix('+') { (th.diff_add, format!("+ {r}")) } else if let Some(r) = l.strip_prefix('-') { (th.diff_del, format!("− {r}")) } else { (th.text_2, format!("  {}", l.strip_prefix(' ').unwrap_or(l))) }; div().text_color(c).child(l) }).collect::<Vec<_>>())); }
    if s.act == "run" && let Some(x) = d("text") { out = out.child(note(x)); }
    if let Some(x) = d("command") { out = out.child(sheet(1).text_color(th.text).child(format!("$ {x}"))); }
    if d("diff").is_none() && s.act != "run" && let Some(x) = d("text") { out = out.child(sheet(2).child(x)); }
    if let Some(x) = s.output.as_ref().filter(|x| !x.is_empty()) && (!edit || s.ok == Some(false)) { out = out.child(sheet(3).when(s.ok == Some(false), |d| d.text_color(th.danger)).child(x.clone())); }
    out.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(act: &str, target: &str) -> Step { Step { kind: "tool".into(), act: act.into(), target: target.into(), ..Step::default() } }
    #[::core::prelude::v1::test] fn looks_in_a_row_become_one_line() {
        let l = [s("read", "a"), s("read", "b"), s("search", "x"), s("edit", "c"), s("read", "d")]; let g = group(&l); assert_eq!(g, vec![vec![0, 1, 2], vec![3], vec![4]]);
        assert_eq!(group_label(&g[0].iter().map(|i| &l[*i]).collect::<Vec<_>>()), "Read 2 files, searched 1 pattern");
    }
    #[::core::prelude::v1::test] fn a_call_says_what_it_touched() {
        assert_eq!(describe(&s("edit", "src/App.tsx, b/c.ts")), ("Edited".into(), "App.tsx, c.ts".into())); let old = Step { kind: "tool".into(), text: "Bash · npm test".into(), ..Step::default() }; assert_eq!(describe(&old), ("Bash".into(), "npm test".into()));
        let mcp = Step { act: "other".into(), tool: "mcp__mcp_canva__create-design".into(), ..Step::default() }; assert_eq!(describe(&mcp).0, "Create design"); let app = Step { act: "other".into(), tool: "mcp__dispatch_apps__app_call".into(), target: "vercel · list projects".into(), ..Step::default() }; assert_eq!(describe(&app), ("Used".into(), "vercel · list projects".into())); let web = Step { act: "web".into(), detail: serde_json::json!({ "url": "https://www.a.b/c/?q=1" }), ..Step::default() }; assert_eq!(describe(&web).1, "a.b/c");
    }
    #[::core::prelude::v1::test] fn a_call_runs_until_its_result() { let mut a = s("run", "x"); a.id = "1".into(); let mut l = vec![a, s("run", "y"), s("run", "z")]; assert_eq!([0, 1, 2].map(|i| state(&l, i, true)), [State::Running, State::Done, State::Running]); l[0].ok = Some(false); assert_eq!(state(&l, 0, true), State::Failed); assert_eq!(state(&l, 2, false), State::Done); }
    #[::core::prelude::v1::test] fn durations_read_like_the_old_app() { assert_eq!(took(Duration::from_secs(7)), "7s"); assert_eq!(took(Duration::from_secs(125)), "2m 5s"); }
}
