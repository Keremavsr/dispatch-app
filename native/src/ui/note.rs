//! One note of the second brain: read it or edit it, its properties, and whether it stays. Saved only over the version that was read.
use super::{kit::*, overlay::{Ask, Confirm, Item, select}, vault::{Done, done_line}};
use crate::{brain::{self, Note}, model::Store, motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::{input::{InputState, TextareaState}, text::{TextView, TextViewState}}, prelude::FluentBuilder as _, *};
use serde_json::{Map as Json, Value, json};
use std::rc::Rc;

fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
#[derive(Clone, Copy, PartialEq)] pub enum Act { Pin, Unpin, Archive, Restore, Lesson, Private, Internal, Trash }
impl Act {
    fn word(self) -> &'static str { match self { Self::Pin => "pin", Self::Unpin => "unpin", Self::Archive => "archive", Self::Restore => "restore", Self::Lesson => "lesson", Self::Private => "private", Self::Internal => "internal", Self::Trash => "trash" } }
    fn done(self) -> &'static str { match self { Self::Pin => "Pinned.", Self::Unpin => "Unpinned.", Self::Archive => "Moved to Arsiv.", Self::Restore => "Restored.", Self::Lesson => "Shared as a lesson: other projects see it at start.", Self::Private => "Made private: no session sees it.", Self::Internal => "Visible to sessions again.", Self::Trash => "Moved to the trash." } }
}
/// What became of each note: its old path, and where it is now (nothing once it is in the trash).
pub type Moved = Vec<(String, Option<String>)>;
/// Does something to notes; the trash asks first.
pub fn act_on<T: EventEmitter<Ask>>(store: &Entity<Store>, act: Act, paths: Vec<String>, sha: Value, then: impl Fn(&mut T, Result<(Done, Moved), String>, &mut Window, &mut Context<T>) + 'static, window: &mut Window, cx: &mut Context<T>) {
    if paths.is_empty() { return } let then = Rc::new(then); let body = if act == Act::Trash { json!([{ "paths": paths, "sha": sha }]) } else { json!([{ "action": act.word(), "paths": paths, "sha": sha }]) };
    let run = { let store = store.clone(); move |w: &mut Window, cx: &mut Context<T>| { let then = then.clone(); ask(&store, if act == Act::Trash { "vault-ui:trash" } else { "vault-ui:bulk" }, body.clone(), w, cx, move |s: &mut T, r, w, cx| {
        let r = r.map_err(|e| e.to_string()).map(|v| (Done::read(act.done(), &v), v["done"].as_array().into_iter().flatten().map(|d| match d.as_str() { Some(p) => (p.to_string(), None), None => { let (p, from) = (g(d, "path"), g(d, "from")); (if from.is_empty() { p.clone() } else { from }, Some(p)) } }).collect())); then(s, r, w, cx); }); } };
    if act != Act::Trash { return run(window, cx) } let me = cx.entity().downgrade();
    cx.emit(Ask::Confirm(Confirm { title: "Move to the trash?".into(), text: "The notes go to the system trash, not deleted for good. You can put them back from there.".into(), button: "Move to trash", danger: true, act: Rc::new(move |_, w, cx| { let _ = me.update(cx, |_, cx| run(w, cx)); }) }));
}

pub enum NoteEvent { Changed, Moved(Option<String>) }
pub struct NoteView { store: Entity<Store>, pub path: String, all: Rc<Vec<Note>>, data: Value, error: String, conflict: bool, saving: bool, edit: bool, done: Option<Done>, kind: Entity<InputState>, review: Entity<InputState>, summary: Entity<InputState>, body: Entity<TextareaState>, text: Option<Entity<TextViewState>>, pinned: bool, visibility: String, validity: String, _subs: Vec<Subscription> }
impl EventEmitter<Ask> for NoteView {}
impl EventEmitter<NoteEvent> for NoteView {}
impl NoteView {
    pub fn new(store: Entity<Store>, path: String, all: Rc<Vec<Note>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut line = |h: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(h)); let (kind, review, summary) = (line("decision, rule, lesson…"), line("2026-12-31"), line("")); let body = cx.new(|cx| TextareaState::new(window, cx).auto_grow(14, 400));
        let mut subs = vec![cx.observe(&body, |_, _, cx| cx.notify())]; for e in [&kind, &review, &summary] { subs.push(cx.observe(e, |_, _, cx| cx.notify())); }
        let mut s = Self { store, path, all, data: Value::Null, error: String::new(), conflict: false, saving: false, edit: false, done: None, kind, review, summary, body, text: None, pinned: false, visibility: String::new(), validity: String::new(), _subs: subs }; s.load(window, cx); s
    }
    pub fn put_notes(&mut self, all: Rc<Vec<Note>>, cx: &mut Context<Self>) { self.all = all; cx.notify(); }
    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) { ask(&self.store, "vault-ui:read", json!([self.path]), window, cx, |s: &mut Self, r, w, cx| match r { Ok(v) => { s.data = v; s.error.clear(); s.conflict = false; s.reset(w, cx); } Err(e) => s.error = e.to_string() }); }
    fn meta(&self, k: &str) -> String { match &self.data["meta"][k] { Value::String(x) => x.clone(), Value::Null => String::new(), x => x.to_string() } }
    fn was_pinned(&self) -> bool { self.meta("pinned") == "true" }
    fn review_on(&self) -> String { let x = self.meta("review_at"); (0..x.len()).filter_map(|i| x.get(i..i + 10)).find(|d| day(d)).unwrap_or("").into() }
    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (e, x) in [(&self.kind, self.meta("kind")), (&self.review, self.review_on()), (&self.summary, self.meta("summary"))] { e.update(cx, |i, cx| i.set_value(x, window, cx)); }
        let body = g(&self.data, "body"); let text = brain::readable(&body); self.text = Some(cx.new(|cx| TextViewState::markdown(&text, cx))); self.body.update(cx, |i, cx| i.set_value(body, window, cx)); self.pinned = self.was_pinned(); self.visibility = self.meta("visibility"); self.validity = self.meta("validity"); cx.notify();
    }
    /// Only the properties that were changed; an emptied one is taken away.
    fn patch(&self, cx: &App) -> Json<String, Value> {
        let mut p = Json::new(); let val = |e: &Entity<InputState>| e.read(cx).value().to_string(); let summary = val(&self.summary); let was = self.meta("summary"); let summary = if summary == was { was.clone() } else { summary.chars().take(200).collect() };
        for (k, now, was) in [("kind", val(&self.kind), self.meta("kind")), ("summary", summary, was), ("visibility", self.visibility.clone(), self.meta("visibility")), ("validity", self.validity.clone(), self.meta("validity")), ("review_at", val(&self.review).trim().to_string(), self.review_on())] { if now != was { p.insert(k.into(), if now.is_empty() { Value::Null } else { json!(now) }); } }
        if self.pinned != self.was_pinned() { p.insert("pinned".into(), if self.pinned { json!(true) } else { Value::Null }); } p
    }
    /// The text when it was changed, with the line ends the file had.
    fn new_body(&self, cx: &App) -> Option<String> { let b = self.body.read(cx).value().replace("\r\n", "\n"); let was = g(&self.data, "body"); if b == was.replace("\r\n", "\n") { None } else if was.contains("\r\n") { Some(b.replace('\n', "\r\n")) } else { Some(b) } }
    fn dirty(&self, cx: &App) -> bool { !self.data.is_null() && (!self.patch(cx).is_empty() || self.new_body(cx).is_some()) }
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let patch = self.patch(cx); if let Some(Value::String(d)) = patch.get("review_at") && !day(d) { self.error = "Write the review date like 2026-12-31.".into(); return cx.notify() }
        self.saving = true; self.error.clear(); let mut a = json!({ "path": self.path, "sha256": self.data["sha256"], "patch": patch }); if let Some(b) = self.new_body(cx) { a["body"] = json!(b); }
        ask(&self.store, "vault-ui:save", json!([a]), window, cx, |s: &mut Self, r, w, cx| { s.saving = false; match r { Ok(_) => { s.done = Some(Done { text: "Saved.".into(), failed: vec![] }); s.load(w, cx); cx.emit(NoteEvent::Changed); } Err(e) => { s.error = e.to_string(); s.conflict = s.error.contains("Conflict"); } } }); cx.notify();
    }
    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        if self.dirty(cx) { let me = cx.entity().downgrade(); cx.emit(Ask::Confirm(Confirm { title: "Leave without saving?".into(), text: "Your changes to this note are not saved yet.".into(), button: "Leave", danger: false, act: Rc::new(move |_, w, cx| { let _ = me.update(cx, |s, cx| { s.reset(w, cx); s.act(act, w, cx); }); }) })); return }
        let sha = json!({ self.path.clone(): self.data["sha256"] }); act_on(&self.store.clone(), act, vec![self.path.clone()], sha, |s: &mut Self, r, w, cx| match r {
            Ok((d, moved)) => { let ok = d.failed.is_empty(); s.done = Some(d); if ok { match moved.first() { Some((_, None)) => cx.emit(NoteEvent::Moved(None)), Some((_, Some(p))) if *p != s.path => cx.emit(NoteEvent::Moved(Some(p.clone()))), _ => s.load(w, cx) } cx.emit(NoteEvent::Changed); } }
            Err(e) => s.done = Some(Done { text: e, failed: vec![] }) }, window, cx);
    }
    /// A [[link]] opens the note it names; one that names none says so.
    fn follow(&mut self, url: &str, cx: &mut Context<Self>) { let Some(to) = url.strip_prefix("wiki:") else { return cx.open_url(url) }; let to = brain::unhexed(to); match brain::resolve(&self.all, &to, &self.path) { Some(p) => cx.emit(NoteEvent::Moved(Some(p))), None => { self.done = Some(Done { text: format!("No note in the vault is called \"{to}\"."), failed: vec![] }); cx.notify(); } } }
    fn title(&self) -> String { let body = g(&self.data, "body"); [self.meta("name"), self.meta("title")].into_iter().find(|x| !x.is_empty()).or_else(|| body.lines().find_map(|l| l.strip_prefix("# ").map(|x| x.trim().to_string()))).unwrap_or_else(|| self.path.rsplit('/').next().unwrap_or("").into()) }
    fn actions(&self, lesson: bool, cx: &mut Context<Self>) -> Div {
        let th = t(cx); let (pinned, private, archived) = (self.was_pinned(), self.meta("visibility") == "private", self.data["archived"] == json!(true));
        let act = |id: &'static str, ic: &str, label: &'static str, a: Act, off: bool| { let d = row().id(id).control(label).h(px(30.)).px(px(10.)).gap(px(6.)).flex_none().rounded_full().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if off { th.text_3 } else { th.text_2 }); if off { d.opacity(0.6).child(icon(ic, 13., th.text_3)).child(tr(label)) } else { d.cursor_pointer().soft(th.hover).child(icon(ic, 13., th.text_2)).child(tr(label)).on_click(cx.listener(move |s, _, w, cx| s.act(a, w, cx))) } };
        let l = [if pinned { act("note-pin", "bookmark-slash", "Unpin", Act::Unpin, false) } else { act("note-pin", "bookmark", "Pin", Act::Pin, false) }, if archived { act("note-arch", "undo", "Restore", Act::Restore, false) } else { act("note-arch", "archive", "Archive", Act::Archive, false) }, act("note-lesson", "lesson", "Share as lesson", Act::Lesson, lesson || archived), if private { act("note-priv", "eye", "Make visible", Act::Internal, false) } else { act("note-priv", "padlock", "Make private", Act::Private, false) }];
        row().flex_none().flex_wrap().gap(px(2.)).pb(px(10.)).border_b_1().border_color(th.line).children(l).child(div().flex_1())
            .child(round("note-show", "folder-down", "Show in folder", cx).size(px(30.)).on_click(cx.listener(|s, _, w, cx| ask(&s.store, "vault-ui:reveal", json!([s.path]), w, cx, |_: &mut Self, _, _, _| {})))).child(round("note-trash", "trash", "Move to trash", cx).size(px(30.)).on_click(cx.listener(|s, _, w, cx| s.act(Act::Trash, w, cx))))
    }
    fn props(&self, half: bool, cx: &mut Context<Self>) -> Div {
        let th = t(cx); let me = cx.entity().downgrade(); let now = self.kind.read(cx).value().to_string(); let mut kinds = vec!["lesson".to_string(), "pattern".into()]; for (k, _) in brain::kinds(&self.all) { if k != "-" && !kinds.contains(&k) { kinds.push(k); } }
        let pick = round("note-kinds", "chevron-down", "Choose a kind", cx).size(px(26.)).on_click(cx.listener(move |_, _, _, cx| { let items = kinds.iter().map(|k| { let (me, k2) = (me.clone(), k.clone()); Item::new(k.clone(), move |_, w, cx| { let _ = me.update(cx, |s, cx| { let k = k2.clone(); s.kind.update(cx, |i, cx| i.set_value(k, w, cx)); cx.notify(); }); }).on(*k == now) }).collect(); cx.emit(Ask::Drop(placed("note-kind"), items)); }));
        let kind = div().relative().w_full().child(place("note-kind")).child(input_box(&self.kind, cx).pr(px(28.))).child(div().absolute().right(px(4.)).top(px(4.)).child(pick));
        let choices = |base: &[(&str, &str)], now: &str| { let mut v: Vec<(String, String)> = base.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(); if !v.iter().any(|x| x.0 == now) { v.push((now.into(), now.into())); } v };
        let vis = select("note-vis", "Visibility", self.visibility.clone(), choices(&[("", "Default"), ("internal", "internal"), ("private", "private: no session sees it")], &self.visibility), None, |s: &mut Self, v, _, cx| { s.visibility = v; cx.notify(); }, cx); let val = select("note-val", "Validity", self.validity.clone(), choices(&[("", "Not set"), ("current", "current"), ("tentative", "tentative"), ("rejected", "rejected: hidden")], &self.validity), None, |s: &mut Self, v, _, cx| { s.validity = v; cx.notify(); }, cx);
        let cell = |x: Div| x.w(relative(if half { 0.485 } else { 0.235 })); let scopes: Vec<&str> = self.data["scopes"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
        col().flex_none().gap(px(10.)).child(div().flex().flex_wrap().justify_between().gap_y(px(10.)).child(cell(labeled("Kind", "", kind, cx))).child(cell(labeled("Visibility", "", vis, cx))).child(cell(labeled("Validity", "", val, cx))).child(cell(labeled("Review on", "", input_box(&self.review, cx), cx))))
            .child(labeled("Summary", "One line. Lessons show it to other projects at start.", input_box(&self.summary, cx), cx))
            .child(row().id("note-pinned").control("Pinned").gap(px(10.)).cursor_pointer().text_size(px(13.)).text_color(th.text_2).child(checkbox(self.pinned, cx)).child(div().min_w_0().child(tr("Pinned: comes first among lessons and in the list"))).on_click(cx.listener(|s, _, _, cx| { s.pinned = !s.pinned; cx.notify(); })))
            .when(!scopes.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(th.text_3).child(format!("Rules here tagged [kapsam: …] load only in: {}", scopes.join(", ")))))
    }
}
fn day(d: &str) -> bool { d.len() == 10 && d.bytes().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == b'-' } else { c.is_ascii_digit() }) }
impl Render for NoteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let frame = div().id("note").size_full().rounded(px(22.)).bg(th.raised).overflow_y_scroll(); let inner = col().px(px(22.)).py(px(18.)).gap(px(14.)); let shut = cx.listener(|_: &mut Self, _: &ClickEvent, _, cx| cx.emit(NoteEvent::Moved(None)));
        if self.data.is_null() { return motion::rise(frame.child(if self.error.is_empty() { inner.child(div().text_size(px(13.)).text_color(th.text_3).child(tr("Loading…"))) } else { inner.child(div().text_size(px(13.)).text_color(th.danger).child(self.error.clone())).child(row().child(button("note-shut", "Close", false, false, cx).on_click(shut))) }), "note-in", 4., 0, cx) }
        let lesson = brain::lesson(self.kind.read(cx).value().as_ref(), &self.path); let dirty = self.dirty(cx); let half = f32::from(window.viewport_size().width) < 1500.;
        let me = cx.entity().downgrade(); let seg = segment("note-mode", &[("Preview", None), ("Edit", None)], self.edit as usize, false, move |i, _, cx| { let _ = me.update(cx, |s, cx| { s.edit = i == 1; if i == 0 { let b = brain::readable(s.body.read(cx).value().as_ref()); s.text = Some(cx.new(|cx| TextViewState::markdown(&b, cx))); } cx.notify(); }); }, cx);
        let me = cx.entity().downgrade(); let body = if self.edit { area_box(&self.body, cx).font_family(th.fonts.mono.clone()).text_size(px(12.5)) } else { div().min_h(px(120.)).px(px(18.)).py(px(14.)).rounded(px(16.)).bg(th.bg).text_size(px(13.5)).line_height(relative(1.55)).when_some(self.text.as_ref(), |d, v| d.child(TextView::new(v).selectable(true).on_link_click(move |url, _, _, cx| { let _ = me.update(cx, |s, cx| s.follow(url, cx)); }))) };
        let head = div().flex().gap(px(8.)).child(col().flex_1().min_w_0().gap(px(2.)).child(div().text_size(px(17.)).line_height(relative(1.3)).font_weight(FontWeight::SEMIBOLD).child(self.title())).child(mono(self.path.clone(), 11., cx).text_color(th.text_3))).child(round("note-x", "x", "Close note", cx).size(px(30.)).on_click(shut)); let off = !dirty || self.saving;
        let wrong = (!self.error.is_empty()).then(|| row().gap(px(12.)).px(px(14.)).py(px(8.)).rounded(px(12.)).border_1().border_color(th.danger).text_size(px(12.5)).child(div().flex_1().min_w_0().child(self.error.clone())).when(self.conflict, |d| d.child(button("note-again", "Reload the note", false, false, cx).on_click(cx.listener(|s, _, w, cx| s.load(w, cx))))));
        let foot = row().gap(px(8.)).child(div().flex_1().text_size(px(12.)).text_color(th.text_3).child(tr(if dirty { "Not saved yet." } else { "Saved on disk." }))).child(button("note-undo", "Discard", false, !dirty, cx).when(dirty, |b| b.on_click(cx.listener(|s, _, w, cx| s.reset(w, cx))))).child(button("note-save", if self.saving { "Saving…" } else { "Save" }, true, off, cx).when(!off, |b| b.on_click(cx.listener(|s, _, w, cx| s.save(w, cx)))));
        let done = self.done.clone().map(|r| done_line(&r, |s: &mut Self| s.done = None, cx)); let (bar, props) = (self.actions(lesson, cx), self.props(half, cx));
        let inner = inner.child(head).child(bar).children(done).child(props).child(div().flex().child(seg)).child(motion::rise(body, ("note-body", self.edit as usize), 4., 0, cx)).children(wrong).child(foot);
        motion::rise(frame.child(inner), "note-in", 4., 0, cx)
    }
}
