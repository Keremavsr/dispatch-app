//! Memory: what the boss remembers (entries, suggestions, activity, its index), and the scroll that asks before something is saved.
use crate::pic::img;
use super::{kit::*, overlay::{Ask, Confirm, select}};
use crate::{model::{Feed, Store}, motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::input::{InputState, TextareaState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::{rc::Rc, time::Duration};

fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] { v[k].as_array().map(|a| a.as_slice()).unwrap_or(&[]) }
const SCOPES: [&str; 2] = ["project", "global"];
fn act(tool: &str) -> &str { match tool { "memory_search" => "Searched", "memory_open" => "Opened", "memory_overview" => "Read index", "create_entities" => "Created", "add_observations" => "Added facts", "update_entity" => "Updated", "create_relations" => "Linked", "delete_observations" => "Removed facts", "delete_entities" => "Deleted", "delete_relations" => "Unlinked", "proposed" => "Suggested", "rejected" => "Skipped", "undone" => "Undone", "memory_note_create" => "Created note", "memory_note_edit" => "Edited note", "memory_session_card" => "Session card", "memory_receipt" => "Recorded outcome", "memory_recap" => "Recap", "memory_task" => "Task", "memory_learn" => "Lesson", "memory_observation" => "Observation", "memory_triage" => "Triage", "memory_audit" => "Audit", "memory_compact" => "Compacted", x => x } }
pub fn when(x: &str) -> String { x.parse::<jiff::Timestamp>().map(|x| x.to_zoned(jiff::tz::TimeZone::system()).strftime("%b %-d, %H:%M").to_string()).unwrap_or_default() }

/// One line of a suggestion: whose entry, what is written, and whether it goes away.
#[derive(Debug, PartialEq)] pub struct Change { pub name: String, pub text: String, pub gone: bool }
/// Stored facts start with a date; people read them without it.
fn tidy(x: &str) -> String {
    let x = x.trim_start(); let y = x.strip_prefix('(').unwrap_or(x); let b = y.as_bytes(); let digits = |r: std::ops::Range<usize>| b.get(r).is_some_and(|s| s.iter().all(u8::is_ascii_digit));
    if !(digits(0..4) && b.get(4) == Some(&b'-') && digits(5..7) && b.get(7) == Some(&b'-') && digits(8..10)) { return x.into() }
    y[10..].trim_start_matches(|c: char| c != ':' && c != ')' && c != ' ' && c != ',').trim_start_matches([')', ' ', ':', ',', '-']).to_string()
}
pub fn changes(c: &Value) -> Vec<Change> {
    let a = &c["args"]; let gone = g(c, "tool").starts_with("delete"); let ch = |name: String, text: String, gone: bool| Change { name, text: tidy(&text), gone };
    let each = |l: &[Value], name: &str, facts: &str| l.iter().flat_map(|o| list(o, facts).iter().enumerate().map(|(i, x)| ch(if i == 0 { g(o, name) } else { String::new() }, x.as_str().unwrap_or("").into(), gone)).collect::<Vec<_>>()).collect::<Vec<_>>();
    let first = |v: Vec<String>| v.into_iter().find(|x| !x.is_empty()).unwrap_or_default();
    match g(c, "tool").as_str() {
        "create_entities" => list(a, "entities").iter().flat_map(|e| std::iter::once(ch(g(e, "name"), g(e, "summary"), false)).chain(list(e, "observations").iter().map(|o| ch(String::new(), o.as_str().unwrap_or("").into(), false))).collect::<Vec<_>>()).collect(),
        "add_observations" => each(list(a, "observations"), "entityName", "contents"), "delete_observations" => each(list(a, "deletions"), "entityName", "observations"),
        "update_entity" => { let mut p = vec![g(a, "summary")]; if !g(a, "entityType").is_empty() { p.push(format!("type: {}", g(a, "entityType"))); } if let Some(x) = a["pinned"].as_bool() { p.push(if x { "pinned" } else { "not pinned" }.into()); } p.retain(|x| !x.is_empty()); vec![ch(g(a, "name"), p.join(" · "), false)] }
        "delete_entities" => list(a, "entityNames").iter().map(|n| ch(n.as_str().unwrap_or("").into(), "whole entry".into(), true)).collect(),
        "create_relations" | "delete_relations" => list(a, "relations").iter().map(|r| ch(g(r, "from"), format!("{} {}", g(r, "relationType"), g(r, "to")), gone)).collect(),
        "memory_note_create" => vec![ch(g(a, "path"), first(vec![g(a, "content"), g(a, "body")]).chars().take(400).collect(), false)],
        "memory_note_edit" => if list(a, "edits").is_empty() { vec![ch(g(a, "path"), g(a, "content").chars().take(400).collect(), false)] } else { list(a, "edits").iter().enumerate().flat_map(|(i, e)| [ch(if i == 0 { g(a, "path") } else { String::new() }, g(e, "old"), true), ch(String::new(), g(e, "new"), false)]).collect() },
        "memory_session_card" => vec![ch(g(a, "label"), g(a, "body"), false)], "memory_receipt" => vec![ch(g(a, "project"), g(a, "summary"), false)], "memory_learn" => vec![ch(g(a, "title"), first(vec![g(a, "summary"), g(a, "body")]), false)],
        "memory_task" => vec![ch(first(vec![g(a, "title"), g(a, "id")]), if g(a, "action") == "update" { a["changes"].as_object().into_iter().flatten().map(|(k, v)| format!("{k}: {}", v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))).collect::<Vec<_>>().join(" · ") } else { first(vec![g(a, "body"), g(a, "status")]) }, false)],
        "memory_observation" => { let mut v = vec![ch(g(a, "type"), g(a, "text"), false)]; if !g(a, "quote").is_empty() { v.push(ch(String::new(), format!("\"{}\"", g(a, "quote")), false)); } v }
        "memory_compact" => vec![ch(g(a, "file"), "old cards move to the archive, word for word".into(), false)], _ => vec![],
    }
}
fn change_lines(c: &Value, cx: &App) -> Div { let th = t(cx); col().gap(px(6.)).children(changes(c).into_iter().map(|l| col().gap(px(1.)).text_size(px(13.)).line_height(relative(1.45)).when(!l.name.is_empty(), |d| d.child(display(if l.name == "user" { "About you".into() } else { l.name.clone() }, 12., cx).text_color(th.text_3))).child(div().when(l.gone, |d| d.line_through().text_color(th.text_3)).child(l.text)))) }

struct Draft { new: bool, pinned: bool, name: String }
pub struct Memory { store: Entity<Store>, data: Value, pending: Vec<Value>, quiet: Vec<Value>, error: String, scope: usize, tab: usize, turn: u64, query: Entity<InputState>, draft: Option<Draft>, name: Entity<InputState>, kind: Entity<InputState>, summary: Entity<InputState>, facts: Entity<TextareaState>, word: Entity<InputState>, to: String, _subs: Vec<Subscription> }
impl EventEmitter<Ask> for Memory {}
impl Memory {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut line = |h: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(h)); let (query, name, kind, summary, word) = (line("Filter"), line("build-system"), line("decision, preference, gotcha…"), line(""), line("depends on")); let facts = cx.new(|cx| TextareaState::new(window, cx).auto_grow(10, 24));
        let mut subs = vec![cx.subscribe_in(&store, window, |s: &mut Self, _, e: &Feed, w, cx| if let Feed::Note(c, _) = e && (c == "memory-changed" || c == "memory-candidates" || c == "opened") { s.load(w, cx); })]; for e in [&query, &name, &word] { subs.push(cx.observe(e, |_, _, cx| cx.notify())); }
        Self { store, data: Value::Null, pending: vec![], quiet: vec![], error: String::new(), scope: 0, tab: 0, turn: 0, query, draft: None, name, kind, summary, facts, word, to: String::new(), _subs: subs }
    }
    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ask(&self.store, "memory:get", json!([]), window, cx, |s: &mut Self, r, _, _| match r { Ok(v) => s.data = v, Err(e) => s.error = e.to_string() });
        ask(&self.store, "memory:candidates", json!([]), window, cx, |s: &mut Self, r, _, _| if let Ok(Value::Array(l)) = r { s.pending = l; });
        ask(&self.store, "memory:quiet", json!([]), window, cx, |s: &mut Self, r, _, _| if let Ok(Value::Array(l)) = r { s.quiet = l; });
    }
    fn run(&mut self, channel: &'static str, args: Value, then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static, window: &mut Window, cx: &mut Context<Self>) { self.error.clear(); ask(&self.store, channel, args, window, cx, move |s: &mut Self, r, w, cx| { match r { Ok(_) => then(s, w, cx), Err(e) => s.error = e.to_string() } s.load(w, cx); }); }
    fn open(&mut self, e: Option<&Value>, window: &mut Window, cx: &mut Context<Self>) {
        let none = json!({ "entityType": "note" }); let v = e.unwrap_or(&none); for (f, k) in [(&self.name, "name"), (&self.kind, "entityType"), (&self.summary, "summary")] { let x = g(v, k); f.update(cx, |i, cx| i.set_value(x, window, cx)); }
        let facts = list(v, "observations").iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("\n"); self.facts.update(cx, |i, cx| i.set_value(facts, window, cx)); self.draft = Some(Draft { new: e.is_none(), pinned: v["pinned"] == json!(true), name: g(v, "name") }); self.to.clear(); self.turn += 1; if e.is_none() { self.name.update(cx, |i, cx| i.focus(window, cx)); } cx.notify();
    }
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &self.draft else { return }; let val = |e: &Entity<InputState>| e.read(cx).value().to_string(); let name = if d.new { val(&self.name) } else { d.name.clone() }; if name.trim().is_empty() { return } let facts: Vec<String> = self.facts.read(cx).value().split('\n').map(String::from).collect();
        let args = json!([SCOPES[self.scope], { "name": name, "entityType": val(&self.kind), "summary": val(&self.summary).chars().take(200).collect::<String>(), "pinned": d.pinned, "observations": facts }, d.new]); self.run("memory:save", args, move |s, _, _| if let Some(d) = &mut s.draft { d.new = false; d.name = name; }, window, cx);
    }
    fn remove(&self, cx: &mut Context<Self>) { let Some(d) = &self.draft else { return }; let (name, scope, me) = (d.name.clone(), SCOPES[self.scope], cx.entity().downgrade()); cx.emit(Ask::Confirm(Confirm { title: format!("Delete \"{name}\"?"), text: "Its facts and relations are removed from memory.".into(), button: "Delete", danger: true, act: Rc::new(move |_, w, cx| { let n = name.clone(); let _ = me.update(cx, |s, cx| s.run("memory:delete", json!([scope, n]), |s, _, _| s.draft = None, w, cx)); }) })); }
    fn entries(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let cur = &self.data["scopes"][SCOPES[self.scope]]; let q = self.query.read(cx).value().trim().to_lowercase(); let mut rows: Vec<&Value> = list(cur, "entities").iter().collect(); rows.sort_by(|a, b| (b["pinned"] == json!(true)).cmp(&(a["pinned"] == json!(true))).then(g(b, "updatedAt").cmp(&g(a, "updatedAt"))));
        rows.retain(|e| q.is_empty() || format!("{} {} {} {}", g(e, "name"), g(e, "entityType"), g(e, "summary"), list(e, "observations").iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" ")).to_lowercase().contains(&q)); let (hover, sel) = (th.hover, th.selected); let soft = |x: &'static str| div().px(px(4.)).py(px(12.)).text_size(px(13.)).line_height(relative(1.5)).text_color(th.text_3).child(x); let empty = rows.is_empty();
        let items = rows.into_iter().enumerate().map(|(i, e)| { let on = self.draft.as_ref().is_some_and(|d| !d.new && d.name == g(e, "name")); let e2 = e.clone(); let note = if !g(e, "summary").is_empty() { g(e, "summary") } else { e["observations"][0].as_str().unwrap_or("No facts yet").into() };
            row().id(("mem", i)).control(g(e, "name")).gap(px(10.)).px(px(10.)).py(px(8.)).rounded(px(12.)).cursor_pointer().when(on, |d| d.bg(sel)).when(!on, |d| d.soft(hover)).child(col().flex_1().min_w_0().child(row().gap(px(6.)).child(div().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(g(e, "name"))).when(e["pinned"] == json!(true), |d| d.child(tag("Pinned", cx)))).child(div().truncate().text_size(px(12.)).text_color(th.text_2).child(note))).child(div().flex_none().text_size(px(12.)).text_color(th.text_3).child(format!("{} · {}", g(e, "entityType"), list(e, "observations").len()))).on_click(cx.listener(move |s, _, w, cx| s.open(Some(&e2), w, cx))) }).collect::<Vec<_>>();
        let left = col().w(px(320.)).flex_none().h_full().p(px(10.)).rounded(px(18.)).bg(th.raised).child(row().mb(px(8.)).gap(px(8.)).child(find(&self.query, cx)).child(round("mem-new", "plus", "New entry", cx).on_click(cx.listener(|s, _, w, cx| s.open(None, w, cx))))).child(div().id("mem-rows").flex_1().min_h_0().overflow_y_scroll().child(col().gap(px(2.)).children(items).when(empty, |d| d.child(soft(if q.is_empty() { "No entries yet. The boss adds them while it works." } else { "No entries match." })))));
        let right = match &self.draft {
            None => row().flex_1().h_full().justify_center().child(display("Choose an entry to see and edit its facts.", 18., cx).text_color(th.text_3)).into_any_element(),
            Some(d) => {
                let name = d.name.clone(); let rel: Vec<Value> = if d.new { vec![] } else { list(cur, "relations").iter().filter(|r| g(r, "from") == name || g(r, "to") == name).cloned().collect() }; let others: Vec<(String, String)> = list(cur, "entities").iter().map(|e| g(e, "name")).filter(|n| *n != name).map(|n| (n.clone(), n)).collect(); let scope = SCOPES[self.scope]; let pinned = d.pinned; let off = d.new && self.name.read(cx).value().trim().is_empty();
                let rels = rel.into_iter().enumerate().map(|(i, r)| { let b = |x: String| div().font_weight(FontWeight::MEDIUM).text_color(th.text).child(x); let line = row().flex_1().min_w_0().flex_wrap().gap(px(5.)).child(b(g(&r, "from"))).child(g(&r, "relationType")).child(b(g(&r, "to"))); row().gap(px(8.)).pl(px(12.)).pr(px(4.)).py(px(3.)).rounded(px(12.)).bg(th.bg).text_size(px(13.)).text_color(th.text_2).child(line).child(round(("rel-x", i), "x", "Remove relation", cx).size(px(26.)).on_click(cx.listener(move |s, _, w, cx| s.run("memory:relation", json!([scope, r, true]), |_, _, _| {}, w, cx)))) }).collect::<Vec<_>>(); let none = rels.is_empty();
                let can = !self.to.is_empty() && !self.word.read(cx).value().trim().is_empty(); let has = !others.is_empty(); let from = name.clone(); let pick = select("rel-to", "Related entry", self.to.clone(), std::iter::once((String::new(), "Choose entry".to_string())).chain(others).collect(), None, |s: &mut Self, v, _, cx| { s.to = v; cx.notify(); }, cx);
                let link = button("rel-add", "Link", false, !can, cx).when(can, |b| b.on_click(cx.listener(move |s, _, w, cx| { let v = json!({ "from": from, "to": s.to, "relationType": s.word.read(cx).value().to_string() }); s.run("memory:relation", json!([scope, v]), |s, w, cx| { s.to.clear(); s.word.update(cx, |i, cx| i.set_value("", w, cx)); }, w, cx); })));
                let body = col().gap(px(14.)).child(div().flex().gap(px(12.)).child(labeled("Name", "", if d.new { input_box(&self.name, cx) } else { input_box(&self.name, cx).opacity(0.5).child(div().absolute().inset_0().occlude()).relative() }, cx).flex_1()).child(labeled("Type", "", input_box(&self.kind, cx), cx).flex_1()))
                    .child(labeled("Summary", "One line. This is what the boss sees at start.", input_box(&self.summary, cx), cx)).child(labeled("Facts", "One per line. The boss gets matching lines when it searches.", area_box(&self.facts, cx).font_family(th.fonts.mono.clone()).text_size(px(12.5)), cx))
                    .child(row().id("mem-pin").control("Pin this entry").gap(px(10.)).cursor_pointer().text_size(px(13.)).text_color(th.text_2).child(checkbox(pinned, cx)).child(crate::lang::literal("Pin: give the boss every fact of this entry at start")).on_click(cx.listener(|s, _, _, cx| { if let Some(d) = &mut s.draft { d.pinned = !d.pinned; } cx.notify(); })))
                    .when(!d.new, |x| x.child(labeled("Relations", "", col().gap(px(6.)).children(rels).when(none, |d| d.child(div().text_size(px(12.5)).text_color(th.text_3).child(tr("None")))).when(has, |d| d.child(div().flex().gap(px(8.)).child(input_box(&self.word, cx)).child(div().flex_1().min_w_0().child(pick)).child(link))), cx)))
                    .child(row().gap(px(8.)).pt(px(4.)).when(!d.new, |x| x.child(button("mem-del", "Delete", false, false, cx).text_color(th.danger).on_click(cx.listener(|s, _, _, cx| s.remove(cx))))).child(div().flex_1()).child(button("mem-close", "Close", false, false, cx).on_click(cx.listener(|s, _, _, cx| { s.draft = None; cx.notify(); }))).child(button("mem-save", if d.new { "Create" } else { "Save" }, true, off, cx).on_click(cx.listener(|s, _, w, cx| s.save(w, cx)))));
                motion::rise(div().id("mem-editor").flex_1().min_w_0().max_h_full().px(px(24.)).py(px(22.)).rounded(px(22.)).bg(th.raised).overflow_y_scroll().child(body), ("mem-in", self.turn), 12., 0, cx).into_any_element()
            }
        };
        div().flex().flex_1().min_h_0().gap(px(20.)).pb(px(12.)).child(left).child(right).into_any_element()
    }
    fn suggestions(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let ask_first = self.data["settings"]["askBeforeSave"] == json!(true);
        col().gap(px(10.)).child(div().text_size(px(12.5)).text_color(th.text_3).child(tr(if ask_first && self.data["settings"]["askOnlyImportant"] == json!(true) && self.data["settings"]["vaultEnabled"] == json!(true) { "Important changes wait here until you press Save. Routine notes are saved at once and listed below." } else if ask_first { "What the boss wants to remember or forget. Nothing here is saved until you press Save." } else { "Ask before saving is off, so the boss writes to memory directly." }))).children(self.pending.iter().enumerate().map(|(i, c)| { let id = c["id"].clone(); let id2 = id.clone();
            motion::rise(col().gap(px(8.)).px(px(16.)).py(px(14.)).rounded(px(18.)).bg(th.raised).child(div().flex().gap(px(10.)).child(div().flex_1().min_w_0().text_size(px(14.)).line_height(relative(1.5)).child(g(c, "note"))).child(div().flex_none().text_size(px(11.5)).text_color(th.text_3).child(format!("{} · {}", if g(c, "scope") == "global" { "All workspaces" } else { "This workspace" }, when(&g(c, "t")))))).child(change_lines(c, cx))
                .child(row().id(("cand", i)).justify_end().gap(px(6.)).child(button("cand-no", "Not now", false, false, cx).on_click(cx.listener(move |s, _, w, cx| s.run("memory:resolve", json!([id, false]), |_, _, _| {}, w, cx)))).child(button("cand-yes", "Save", true, false, cx).on_click(cx.listener(move |s, _, w, cx| s.run("memory:resolve", json!([id2, true]), |_, _, _| {}, w, cx))))), ("cand-in", i), 8., 40 * i as u64, cx) }).collect::<Vec<_>>())
            .when(self.pending.is_empty(), |d| d.child(div().py(px(12.)).text_size(px(13.)).text_color(th.text_3).child(tr("No suggestions waiting."))))
            .when(!self.quiet.is_empty(), |d| d.child(display("Saved without asking", 17., cx).mt(px(14.))).child(col().children(self.quiet.iter().enumerate().map(|(i, c)| { let id = c["id"].clone(); let undone = c["undone"] == json!(true); let paths = list(c, "paths").iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ");
                row().id(("quiet", i)).gap(px(12.)).py(px(8.)).border_b_1().border_color(th.line).child(div().w(px(96.)).flex_none().text_size(px(12.)).text_color(th.text_3).child(when(&g(c, "t")))).child(col().flex_1().min_w_0().child(div().text_size(px(13.)).line_height(relative(1.45)).when(undone, |d| d.line_through().text_color(th.text_3)).child(g(c, "note"))).child(div().text_size(px(11.5)).text_color(th.text_3).child(format!("{} · {paths}", tr(act(&g(c, "tool")).to_string())))))
                    .child(if undone { div().flex_none().text_size(px(12.)).text_color(th.text_3).child(tr("Undone")).into_any_element() } else { button("quiet-undo", "Undo", false, false, cx).on_click(cx.listener(move |s, _, w, cx| s.run("memory:undo", json!([id]), |_, _, _| {}, w, cx))).into_any_element() }) }).collect::<Vec<_>>()))).into_any_element()
    }
    fn activity(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let log = list(&self.data, "activity"); let wide = [110., 70., 120., 70.];
        let head = row().py(px(6.)).px(px(8.)).gap(px(12.)).border_b_1().border_color(th.line).children(["Time", "Who", "Action", "Scope", "Details", "Gave"].iter().enumerate().map(|(i, x)| { let d = display(*x, 13., cx).text_color(th.text_3); match i { 0..=3 => d.w(px(wide[i])).flex_none(), 4 => d.flex_1(), _ => d.w(px(90.)).flex_none() } }));
        let rows = log.iter().enumerate().map(|(i, a)| { let ok = a["ok"] == json!(true); let detail = if ok { format!("{}{}", g(a, "detail"), a["results"].as_i64().map(|n| format!(" · {n} results")).unwrap_or_default()) } else { format!("Failed: {}", g(a, "error")) }; let cell = |i: usize, x: String| div().w(px(wide[i])).flex_none().child(x);
            let r = div().flex().py(px(7.)).px(px(8.)).gap(px(12.)).border_b_1().border_color(th.line).text_size(px(12.5)).text_color(th.text_2).child(cell(0, when(&g(a, "t")))).child(cell(1, g(a, "by"))).child(cell(2, act(&g(a, "tool")).into())).child(cell(3, g(a, "scope"))).child(div().flex_1().min_w_0().text_color(if ok { th.text } else { th.danger }).child(detail)).child(div().w(px(90.)).flex_none().child(a["tokens"].as_i64().filter(|n| *n > 0).map(|n| format!("~{n} tokens")).unwrap_or_default()));
            if i < 12 { motion::rise(r, ("mem-log", i), 6., 30 * i.min(3) as u64, cx).into_any_element() } else { r.into_any_element() } }).collect::<Vec<_>>();
        col().child(row().gap(px(12.)).mb(px(8.)).child(div().flex_1().text_size(px(12.5)).text_color(th.text_3).child(crate::lang::literal("What the boss and you did with memory in this workspace, newest first. \"Gave\" is the size of what memory returned to the boss."))).when(!log.is_empty(), |d| d.child(button("mem-clear", "Clear", false, false, cx).on_click(cx.listener(|s, _, w, cx| s.run("memory:clear-activity", json!([]), |_, _, _| {}, w, cx)))))).child(head).children(rows).when(log.is_empty(), |d| d.child(div().py(px(12.)).text_size(px(13.)).text_color(th.text_3).child(crate::lang::literal("Nothing yet.")))).into_any_element()
    }
}
/// A quiet word in a list row.
pub fn tag(x: &'static str, cx: &App) -> Div { let th = t(cx); div().flex_none().px(px(6.)).rounded(px(6.)).bg(th.overlay).text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(th.text_2).child(x) }
/// A search field.
pub fn find(e: &Entity<InputState>, cx: &App) -> Div { let th = t(cx); row().flex_1().min_w_0().h(px(34.)).pl(px(10.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).text_size(px(13.)).child(icon("search", 14., th.text_3)).child(div().flex_1().min_w_0().child(gpui_kit::component::input::Input::new(e).appearance(false).bordered(false))) }
impl Render for Memory {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let d = &self.data; if d.is_null() { return col().size_full().px(px(32.)).pt(px(14.)).child(display("Memory", 46., cx)) }
        let name = SCOPES[self.scope]; let cur = &d["scopes"][name]; let count = |i: usize| list(&d["scopes"][SCOPES[i]], "entities").len(); let n = count(self.scope); let start = &d["overview"]["tokens"]; let vault = &d["vault"];
        let lead = if !vault.is_null() { format!("Vault {}: {}, {n} of them. The boss starts with about {start} tokens of notes and searches the rest of the vault.", g(vault, "root"), if self.scope == 0 { format!("entries of projeler/{}/hafiza", g(vault, "project")) } else { format!("entries of {}/hafiza", g(vault, "companionDir")) }) } else if cur["enabled"] != json!(true) { format!("{} memory is off, so the boss cannot see these entries. Turn it on in Settings.", ["Project", "Global"][self.scope]) } else { format!("Only the boss reads and writes this. {n} entries, about {} tokens in full; the boss starts with about {start} tokens and searches for the rest.", cur["tokens"]) };
        let (m1, m2) = (cx.entity().downgrade(), cx.entity().downgrade()); let wait = Some(self.pending.len()).filter(|n| *n > 0);
        let head = col().flex_none().child(row().mb(px(8.)).child(display("Memory", 46., cx)).child(div().flex_1()).child(round("mem-show", "folder-down", "Show memory file in folder", cx).on_click(cx.listener(move |s, _, w, cx| { let n = SCOPES[s.scope]; s.run("memory:reveal", json!([n]), |_, _, _| {}, w, cx) })))).child(div().mb(px(14.)).text_size(px(13.5)).line_height(relative(1.5)).text_color(th.text_2).child(lead))
            .child(row().mb(px(16.)).gap(px(12.)).child(segment("mem-scope", &[("Project", Some(count(0))), ("Global", Some(count(1)))], self.scope, false, move |i, _, cx| { let _ = m1.update(cx, |s, cx| { s.scope = i; s.draft = None; cx.notify(); }); }, cx)).child(segment("mem-tab", &[("Entries", None), ("Suggestions", wait), ("Activity", None), ("Boss index", None)], self.tab, false, move |i, _, cx| { let _ = m2.update(cx, |s, cx| { s.tab = i; cx.notify(); }); }, cx)))
            .when(!self.error.is_empty(), |x| x.child(div().mb(px(10.)).text_size(px(13.)).text_color(th.danger).child(tr(self.error.clone()))));
        let scroll = |x: AnyElement| div().id(("mem-scroll", self.tab)).flex_1().min_h_0().overflow_y_scroll().pb(px(24.)).child(x).into_any_element();
        let body = match self.tab { 0 => self.entries(cx), 1 => scroll(self.suggestions(cx)), 2 => scroll(self.activity(cx)), _ => { let o = &d["overview"]; let text = g(o, "text"); let off = d["settings"]["autoInject"] != json!(true);
            scroll(col().child(div().text_size(px(12.5)).text_color(th.text_3).child(format!("Exactly what is added to the boss prompt when it starts: {} of {} entries, about {} tokens.{}", o["shown"], o["total"], o["tokens"], if off { " Giving the index at start is off, so the boss gets none of this." } else { "" }))).child(div().mt(px(10.)).px(px(16.)).py(px(14.)).rounded(px(16.)).bg(th.bg).child(mono(if text.trim().is_empty() { "Memory is empty.".into() } else { text.trim().to_string() }, 12.5, cx).line_height(relative(1.6)))).into_any_element()) } };
        col().size_full().child(col().size_full().max_w(px(1104.)).mx_auto().px(px(32.)).pt(px(14.)).child(head).child(motion::rise(col().flex_1().min_h_0().child(body), ("mem-part", self.tab * 2 + self.scope), 8., 0, cx)))
    }
}

/// The scroll at the bottom right: one suggestion at a time, Save or Not now. Folded to the brain until the pointer comes.
#[derive(Clone, Copy, PartialEq)] enum Phase { In, Saved, Out }
pub struct Bubble { place: std::path::PathBuf, store: Entity<Store>, items: Vec<Value>, shown: Option<Value>, phase: Phase, open: bool, over: bool, approved: bool, exact: bool, error: String, ready: bool, turn: usize, nudge: usize, _subs: Vec<Subscription> }
impl Bubble {
    pub fn waits(&self) -> bool { self.shown.is_some() }
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subs = vec![cx.observe_in(&store, window, |s: &mut Self, st, w, cx| {
            if !s.ready && st.read(cx).core.is_some() { s.ready = true; s.place = st.read(cx).project.clone(); s.load(w, cx); }
            // Every project has suggestions of its own: those of the one before must not be answered here.
            else if s.ready && s.place != st.read(cx).project { s.place = st.read(cx).project.clone(); s.items.clear(); s.shown = None; s.phase = Phase::In; s.open = false; s.approved = false; s.error.clear(); s.load(w, cx); cx.notify(); }
        }), cx.subscribe_in(&store, window, |s: &mut Self, _, e: &Feed, w, cx| if let Feed::Note(c, _) = e && (c == "memory-changed" || c == "memory-candidates") { s.load(w, cx); })];
        cx.spawn(async move |this, cx| loop { cx.background_executor().timer(Duration::from_millis(2700)).await; if this.update(cx, |s: &mut Self, cx| if s.open || s.shown.is_none() { s.nudge = 0; } else { s.nudge += 1; cx.notify(); }).is_err() { break } }).detach();
        Self { place: Default::default(), store, items: vec![], shown: None, phase: Phase::In, open: false, over: false, approved: false, exact: false, error: String::new(), ready: false, turn: 0, nudge: 0, _subs: subs }
    }
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) { let place = self.place.clone(); ask(&self.store, "memory:candidates", json!([]), window, cx, move |s: &mut Self, r, _, _| if let Ok(Value::Array(l)) = r && s.place == place { s.items = l; if s.phase == Phase::In { s.settle(); } }); }
    /// Shows the oldest one that waits; keeps the one on screen while it is still there.
    fn settle(&mut self) { if let Some(x) = &self.shown && self.items.iter().any(|c| c["id"] == x["id"]) { return } self.shown = self.items.first().cloned(); self.phase = Phase::In; self.error.clear(); self.exact = false; self.turn += 1; }
    fn hover(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.over = on; if on { if !self.open { self.open = true; self.turn += 1; } cx.notify(); return }
        cx.spawn_in(window, async move |this, cx| { cx.background_executor().timer(Duration::from_millis(450)).await; let _ = this.update(cx, |s, cx| if !s.over && s.phase == Phase::In { s.open = false; cx.notify(); }); }).detach();
    }
    fn decide(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.phase != Phase::In { return } let Some(c) = self.shown.clone() else { return }; let Some(core) = self.store.read(cx).core.clone() else { return }; self.error.clear(); self.approved = yes; let id = c["id"].clone(); let job = cx.background_spawn({ let id = id.clone(); async move { core.invoke("memory:resolve", json!([id, yes])) } });
        cx.spawn_in(window, async move |this, cx| { let exec = cx.background_executor().clone(); let wait = move |ms| exec.timer(Duration::from_millis(ms)); if let Err(e) = job.await { let _ = this.update_in(cx, |s, w, cx| { if s.shown.as_ref().is_some_and(|c| c["id"] == id) { s.error = e.to_string(); } s.load(w, cx); cx.notify(); }); return }
            if yes { let _ = this.update(cx, |s, cx| { s.phase = Phase::Saved; cx.notify(); }); wait(650).await; } let _ = this.update(cx, |s, cx| { s.phase = Phase::Out; cx.notify(); }); wait(320).await;
            let _ = this.update_in(cx, |s, w, cx| { if s.shown.as_ref().is_some_and(|c| c["id"] != id) { return } s.items.retain(|x| x["id"] != id); s.phase = Phase::In; s.approved = false; s.settle(); if !s.over { s.open = false; } s.load(w, cx); cx.notify(); }); }).detach();
    }
}
impl Render for Bubble {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let Some(c) = self.shown.clone() else { return div().into_any_element() }; let n = self.items.len().max(1); let forget = g(&c, "tool").starts_with("delete"); let art = |s: f32| img("rail/brain.png").size(px(s));
        if !self.open {
            // It comes in rolling from the right, then fidgets now and then while it waits.
            let turn = self.nudge; let scroll = div().relative().size(px(56.)); let scroll = if turn == 0 { scroll.with_animation("mb-tuck", Animation::new(Duration::from_millis(520)).with_easing(motion::bezier([0.16, 1., 0.3, 1.])), |e, v| e.left(px(70. * (1. - v))).opacity(v).child(motion::turned_scroll(30. * (1. - v), 56.))).into_any_element() } else { scroll.with_animation(("mb-nudge", turn), Animation::new(Duration::from_millis(918)), |e, v| { let (x, y, d) = motion::nudge(v * 918.); e.left(px(x)).top(px(y)).child(motion::turned_scroll(d, 56.)) }).into_any_element() };
            let badge = row().absolute().right(px(-2.)).bottom(px(0.)).min_w(px(24.)).h(px(24.)).px(px(5.)).justify_center().rounded_full().border_2().border_color(th.bg).bg(th.danger).text_color(white()).text_size(px(11.)).line_height(px(11.)).font_weight(FontWeight::BOLD).child(n.to_string());
            return deferred(row().id("mb-pill").control("Show memory suggestion").absolute().right(px(12.)).bottom(px(84.)).size(px(60.)).justify_center().cursor_pointer().child(scroll).child(badge).on_hover(cx.listener(|s, h: &bool, w, cx| if *h { s.hover(true, w, cx) })).on_click(cx.listener(|s, _, w, cx| s.hover(true, w, cx)))).with_priority(2).into_any_element()
        }
        let at = self.items.iter().position(|x| x["id"] == c["id"]).unwrap_or(0) + 1; let off = self.phase != Phase::In; let where_ = format!("{}{}", if g(&c, "scope") == "global" { "All workspaces" } else { "This workspace" }, if n > 1 { format!(" · {at}/{n}") } else { String::new() }); let exact = self.exact; let note = if g(&c, "note").is_empty() { "The boss wants to change memory.".into() } else { g(&c, "note") };
        let seal = (self.approved && off).then(|| row().absolute().left(px(22.)).bottom(px(13.)).justify_center().rounded(px(9.)).bg(th.danger).text_color(white()).text_size(px(20.)).font_weight(FontWeight::BOLD).child(if forget { "消" } else { "記" }).with_spring("mb-seal", SpringAnimation::new(SpringConfig::new(520., 20., 1.)).to(1f32).from(1.9f32), |e, v| e.size(px(38. * v)).opacity((2.2 - v).clamp(0., 1.))));
        let sheet = col().w(px(400.)).gap(px(12.)).px(px(22.)).pt(px(18.)).pb(px(16.)).rounded(px(20.)).bg(th.raised).border_1().border_color(th.line_strong).shadow_lg()
            .child(col().gap(px(4.)).pr(px(52.)).child(display(if forget { "Forget this?" } else { "Remember this?" }, 20., cx)).child(div().text_size(px(11.5)).text_color(th.text_3).child(where_))).child(div().pr(px(18.)).text_size(px(15.5)).line_height(relative(1.5)).child(note))
            .child(div().id("mb-exact").control("Exact wording").cursor_pointer().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if exact { th.text_2 } else { th.text_3 }).underline().child(if exact { "Hide exact wording" } else { "Exact wording" }).on_click(cx.listener(|s, _, _, cx| { s.exact = !s.exact; cx.notify(); })))
            .when(exact, |d| d.child(motion::rise(div().id("mb-lines").max_h(px(190.)).overflow_y_scroll().child(change_lines(&c, cx)), "mb-more", -6., 0, cx))).when(!self.error.is_empty(), |d| d.child(div().text_size(px(12.5)).text_color(th.danger).child(self.error.clone())))
            .child(row().justify_end().gap(px(4.)).when(off, |d| d.opacity(0.35)).child(button("mb-no", "Not now", false, false, cx).on_click(cx.listener(|s, _, w, cx| s.decide(false, w, cx)))).child(button("mb-yes", if forget { "Forget" } else { "Save" }, true, false, cx).on_click(cx.listener(|s, _, w, cx| s.decide(true, w, cx))))).children(seal);
        let out = self.phase == Phase::Out; let sheet = div().relative().child(sheet).child(div().absolute().right(px(-16.)).top(px(-30.)).child(art(76.)));
        deferred(div().id("mb").absolute().right(px(18.)).bottom(px(70.)).occlude().on_hover(cx.listener(|s, h: &bool, w, cx| s.hover(*h, w, cx))).child(sheet.with_spring(("mb-roll", self.turn), SpringAnimation::new(SpringConfig::new(260., 30., 1.)).to(if out { 0f32 } else { 1f32 }).from(0f32), |e, v| e.left(px(90. * (1. - v))).opacity(v.clamp(0., 1.))))).with_priority(2).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn dates_are_left_out_of_facts() { assert_eq!(tidy("2026-12-01: likes tea"), "likes tea"); assert_eq!(tidy("(2026-12-01) likes tea"), "likes tea"); assert_eq!(tidy("likes tea"), "likes tea"); assert_eq!(tidy("2026-12-01"), ""); assert_eq!(tidy("çay"), "çay"); }
    #[::core::prelude::v1::test]
    fn a_suggestion_reads_line_by_line() {
        let c = json!({ "tool": "create_entities", "args": { "entities": [{ "name": "user", "summary": "s", "observations": ["a", "b"] }] } }); assert_eq!(changes(&c).len(), 3); assert_eq!(changes(&c)[0].name, "user");
        let d = json!({ "tool": "delete_observations", "args": { "deletions": [{ "entityName": "x", "observations": ["1", "2"] }] } }); assert!(changes(&d).iter().all(|l| l.gone)); assert_eq!(changes(&d)[1].name, ""); assert!(changes(&json!({ "tool": "odd" })).is_empty());
    }
}
