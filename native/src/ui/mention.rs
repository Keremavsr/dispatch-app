//! The list over the message box while an "@" is typed: apps, tools and skills first, then the project's files.
use crate::pic::img;
use super::{extensions::picture, kit::*};
use crate::{model::Store, motion, theme::t};
use gpui_kit::{prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::{sync::Arc, time::{Duration, Instant}};

#[derive(Clone)] pub enum Mark { File(SharedString), Tint(SharedString), Data(Arc<Image>), Kind }
#[derive(Clone)] pub struct Tag { pub name: String, pub kind: &'static str, pub mark: Mark }
#[derive(Clone)] pub enum Pick { Tag(String), Path(String) }
pub struct Picked(pub Pick);
pub struct Mention { store: Entity<Store>, tags: Vec<Tag>, paths: Vec<(String, bool)>, read: Option<Instant>, loading: bool, query: String, at: usize, scroll: ScrollHandle }
impl EventEmitter<Picked> for Mention {}

/// The "@word" the caret stands in: where the "@" is and what follows it.
pub fn typed(text: &str, caret: usize) -> Option<(usize, &str)> { let head = text.get(..caret)?; let i = head.rfind('@')?; let q = &head[i + 1..]; (!q.contains(char::is_whitespace) && head[..i].chars().next_back().is_none_or(char::is_whitespace)).then_some((i, q)) }
/// Files plus every folder above them, folders first.
pub fn with_folders(files: Vec<String>) -> Vec<(String, bool)> {
    let mut dirs = std::collections::BTreeSet::new(); for f in &files { let mut f = f.as_str(); while let Some(i) = f.rfind('/').filter(|i| *i > 0) { f = &f[..i]; if !dirs.insert(f.to_string()) { break } } }
    dirs.into_iter().map(|d| (d + "/", true)).chain(files.into_iter().map(|f| (f, false))).collect()
}
pub fn rank_paths<'a>(items: &'a [(String, bool)], query: &str) -> Vec<&'a (String, bool)> {
    let q = query.to_lowercase().replace('\\', "/"); if q.is_empty() { return items.iter().filter(|i| !i.0.trim_end_matches('/').contains('/')).take(8).collect() }
    let mut l: Vec<(usize, &(String, bool))> = items.iter().filter_map(|i| { let p = i.0.to_lowercase(); let name = p.trim_end_matches('/').rsplit('/').next().unwrap_or(""); let s = if name.starts_with(&q) { 0 } else if name.contains(&q) { 1 } else if p.contains(&q) { 2 } else { return None }; Some((s * 1000 + p.len().min(999), i)) }).collect(); l.sort_by_key(|x| x.0); l.into_iter().take(8).map(|x| x.1).collect()
}
fn rank_tags<'a>(items: &'a [Tag], query: &str) -> Vec<&'a Tag> {
    let q = query.to_lowercase(); if q.is_empty() { return items.iter().filter(|t| t.kind != "Skill").take(5).collect() }
    let mut l: Vec<(usize, &Tag)> = items.iter().filter_map(|i| { let n = i.name.to_lowercase().replace(char::is_whitespace, ""); let s = if n.starts_with(&q) { 0 } else if n.contains(&q) { 1 } else { return None }; Some((s * 100 + n.len(), i)) }).collect(); l.sort_by_key(|x| x.0); l.into_iter().take(5).map(|x| x.1).collect()
}

impl Mention {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&store, |s: &mut Self, _, e: &crate::model::Feed, _| if let crate::model::Feed::Note(c, _) = e && matches!(c.as_str(), "connectors-changed" | "custom-tools-changed" | "skills-changed") { s.read = None; }).detach();
        Self { store, tags: vec![], paths: vec![], read: None, loading: false, query: String::new(), at: 0, scroll: ScrollHandle::new() }
    }
    /// Reads the project and the connected apps, at most twice a minute.
    pub fn look(&mut self, query: &str, cx: &mut Context<Self>) {
        if self.query != query { self.query = query.into(); self.at = 0; cx.notify(); } if self.loading || self.read.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) { return }
        let Some(core) = self.store.read(cx).core.clone() else { return }; self.loading = true; let assets = cx.asset_source().clone();
        let job = cx.background_spawn(async move {
            let files = with_folders(core.invoke("files:all", json!([])).ok().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default());
            let get = |c: &'static str| core.invoke(c, json!([])).unwrap_or(Value::Null); let g = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string(); let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
            let logo = |k: &str| ["svg", "png"].iter().map(|e| format!("connectors/{k}.{e}")).find(|p| matches!(assets.load(p), Ok(Some(_)))).map(|p| Mark::File(p.into())); let mut tags: Vec<Tag> = vec![];
            for c in list(&get("connectors:list")["connections"]) { let name = if g(&c, "label").is_empty() { g(&c, "name") } else { g(&c, "label") }; let mark = ["icon", "catalog", "id"].iter().find_map(|k| logo(&g(&c, k))).unwrap_or(Mark::Kind); tags.push(Tag { name, kind: "App", mark }); }
            for x in list(&get("custom-tools:list")).iter().filter(|x| x["hidden"] != json!(true)) { let mark = ["iconData", "pageIcon", "detectedIcon"].iter().find_map(|k| picture(&g(x, k))).map_or(Mark::Kind, Mark::Data); tags.push(Tag { name: g(x, "name"), kind: "Tool", mark }); }
            for (n, f, tint) in [("ComfyUI", "comfyui.svg", false), ("Blender", "blender.svg", true), ("Unreal", "unreal.svg", true), ("VoiceStudio", "voicestudio.png", false)] { let f = format!("tools/{f}").into(); tags.push(Tag { name: n.into(), kind: "Tool", mark: if tint { Mark::Tint(f) } else { Mark::File(f) } }); }
            for x in list(&get("skills:list")["skills"]).iter().filter(|x| x["enabled"] == json!(true)) { tags.push(Tag { name: g(x, "name"), kind: "Skill", mark: Mark::Kind }); }
            let mut seen = std::collections::HashSet::new(); tags.retain(|t| !t.name.is_empty() && seen.insert(t.name.to_lowercase())); (files, tags)
        });
        cx.spawn(async move |this, cx| { let (files, tags) = job.await; let _ = this.update(cx, |s, cx| { s.paths = files; s.tags = tags; s.read = Some(Instant::now()); s.loading = false; cx.notify(); }); }).detach();
    }
    fn found(&self) -> Vec<Pick> { rank_tags(&self.tags, &self.query).into_iter().map(|t| Pick::Tag(t.name.clone())).chain(rank_paths(&self.paths, &self.query).into_iter().map(|p| Pick::Path(p.0.clone()))).collect() }
    pub fn step(&mut self, by: isize, cx: &mut Context<Self>) { let n = self.found().len() as isize; if n > 0 { self.at = (self.at as isize + by).rem_euclid(n) as usize; self.scroll.scroll_to_item(self.at + 1); cx.notify(); } }
    /// The row the keyboard is on; false when nothing matches, so Enter sends the message.
    pub fn take(&mut self, cx: &mut Context<Self>) -> bool { let l = self.found(); match l.get(self.at.min(l.len().saturating_sub(1))) { Some(p) => { cx.emit(Picked(p.clone())); true } None => false } }
}
/// The name with the typed letters lit.
fn lit(text: &str, query: &str, color: Hsla) -> AnyElement {
    let low = text.to_lowercase(); let hit = if query.is_empty() || low.len() != text.len() { None } else { low.find(&query.to_lowercase()) };
    match hit { Some(i) => StyledText::new(text.to_string()).with_highlights([(i..i + query.len(), HighlightStyle { color: Some(color), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() })]).into_any_element(), None => div().child(text.to_string()).into_any_element() }
}
pub fn mark(tag: &Tag, size: f32, cx: &App) -> AnyElement {
    let th = t(cx); match &tag.mark { Mark::File(f) => img(f.clone()).size(px(size)).flex_none().into_any_element(), Mark::Tint(f) => svg().path(f.clone()).size(px(size)).flex_none().text_color(th.text_2).into_any_element(), Mark::Data(d) => img(d.clone()).size(px(size)).flex_none().into_any_element(), Mark::Kind => icon(match tag.kind { "App" => "puzzle", "Skill" => "sparkles", _ => "wrench" }, size, th.text_3).into_any_element() }
}

impl Render for Mention {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let tags: Vec<Tag> = rank_tags(&self.tags, &self.query).into_iter().cloned().collect(); let paths: Vec<(String, bool)> = rank_paths(&self.paths, &self.query).into_iter().cloned().collect(); let n = tags.len(); let at = self.at.min((n + paths.len()).saturating_sub(1)); let q = self.query.clone();
        let line = |i: usize, label: String, cx: &mut Context<Self>| row().id(("mention", i)).control(label).h(px(32.)).flex_none().px(px(10.)).gap(px(10.)).rounded(px(th.shape.sm)).cursor_pointer().text_size(px(13.)).text_color(if i == at { th.text } else { th.text_2 }).when(i == at, |d| d.bg(th.selected)).on_mouse_move(cx.listener(move |s, _, _, cx| if s.at != i { s.at = i; cx.notify(); })).on_click(cx.listener(move |s, _, _, cx| { s.at = i; s.take(cx); }));
        let head = |x: &'static str| div().flex_none().px(px(10.)).pt(px(6.)).pb(px(4.)).text_size(px(12.)).text_color(th.text_3).child(x); let mut rows: Vec<AnyElement> = vec![];
        if n > 0 { rows.push(head("Apps and tools").into_any_element()); }
        for (i, x) in tags.iter().enumerate() { rows.push(line(i, x.name.clone(), cx).child(row().size(px(16.)).flex_none().justify_center().child(mark(x, 16., cx))).child(lit(&x.name, &q, th.focus)).child(mono(x.kind, 12., cx).text_color(th.text_3)).into_any_element()); }
        if n > 0 && !paths.is_empty() { rows.push(head("Files").into_any_element()); }
        for (j, (p, dir)) in paths.iter().enumerate() {
            let i = j + n; let clean = p.trim_end_matches('/'); let (parent, name) = clean.rsplit_once('/').unwrap_or(("", clean));
            rows.push(line(i, p.clone(), cx).child(icon(if *dir { "folder" } else { "file-text" }, 16., if *dir { th.waiting } else if i == at { th.focus } else { th.text_3 })).child(lit(&format!("{name}{}", if *dir { "/" } else { "" }), &q, th.focus)).child(mono(parent.to_string(), 12., cx).min_w_0().truncate().text_color(th.text_3)).into_any_element());
        }
        if rows.is_empty() { rows.push(div().p(px(10.)).text_size(px(13.)).text_color(th.text_3).child(if self.loading { "Reading the workspace…".into() } else if q.is_empty() { "No files in this workspace".to_string() } else { format!("Nothing matches “{q}”") }).into_any_element()); }
        let key = |k: &'static str| mono(k, 11., cx).px(px(5.)).rounded(px(4.)).border_1().border_color(th.line_strong); let high = (f32::from(window.viewport_size().height) * 0.46).min(340.);
        let foot = row().gap(px(14.)).mt(px(4.)).px(px(10.)).pt(px(8.)).pb(px(2.)).border_t_1().border_color(th.line).text_size(px(12.)).text_color(th.text_3).child(row().gap(px(4.)).child(key("↑")).child(key("↓")).child("choose")).child(row().gap(px(4.)).child(key("Enter")).child("insert")).child(row().gap(px(4.)).child(key("Esc")).child("close"));
        motion::rise(col().occlude().w_full().p(px(6.)).rounded(px(th.shape.md)).bg(th.overlay).border_1().border_color(th.line_strong).shadow_lg().child(col().id("mention-list").max_h(px(high)).overflow_y_scroll().track_scroll(&self.scroll).children(rows)).child(foot), "mention-in", 8., 0, cx)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn only_a_word_after_a_space_is_a_mention() { assert_eq!(typed("bak @sr", 7), Some((4, "sr"))); assert_eq!(typed("@", 1), Some((0, ""))); assert_eq!(typed("a@b", 3), None); assert_eq!(typed("@a b", 4), None); assert_eq!(typed("ş @ğü", 8), Some((3, "ğü"))); }
    #[::core::prelude::v1::test] fn names_come_before_paths() { let l = with_folders(vec!["src/app/main.rs".into(), "app.md".into(), "src/x.rs".into()]); assert_eq!(l[0], ("src/".into(), true)); let r: Vec<_> = rank_paths(&l, "app").into_iter().map(|p| p.0.as_str()).collect(); assert_eq!(r, ["app.md", "src/app/", "src/app/main.rs"]); assert_eq!(rank_paths(&l, "").len(), 2); }
}
