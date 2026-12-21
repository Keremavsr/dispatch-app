//! Files: the project's tree, a code editor with tabs, the comparison with the last commit, search and quick open.
use crate::pic::{Pic, img};
use super::{kit::*, overlay::{Ask, Confirm, Item}, picker::hint};
use crate::{term::TerminalView, model::{Feed, Link, Store}, motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::{diff::{Diff, DiffFile, DiffState}, input::{Editor, EditorState, Input, InputEvent, InputState, Position}}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, path::{Path, PathBuf}, rc::Rc, sync::Arc};

fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn base(p: &str) -> &str { p.rsplit('/').next().unwrap_or(p) }
fn parent(p: &str) -> &str { p.rsplit_once('/').map_or("", |x| x.0) }
fn size_text(n: u64) -> String { if n < 1024 { format!("{n} B") } else if n < 1 << 20 { format!("{:.0} KB", n as f64 / 1024.) } else { format!("{:.1} MB", n as f64 / 1048576.) } }
fn ext(p: &str) -> String { base(p).rsplit_once('.').map_or(String::new(), |x| x.1.to_lowercase()) }
fn language(p: &str) -> &'static str {
    match base(p).to_lowercase().as_str() { "dockerfile" => return "bash", "makefile" => return "make", "cmakelists.txt" => return "cmake", _ => {} }
    match ext(p).as_str() {
        "ts" | "mts" | "cts" => "typescript", "tsx" => "tsx", "js" | "mjs" | "cjs" | "jsx" => "javascript", "json" | "jsonc" | "json5" => "json", "md" | "mdx" => "markdown", "css" | "scss" | "sass" => "css",
        "html" | "htm" | "xml" | "vue" => "html", "py" | "pyi" | "pyw" => "python", "go" => "go", "rs" => "rust", "java" => "java", "kt" | "kts" => "kotlin", "c" | "h" => "c", "cpp" | "cc" | "cxx" | "hpp" => "cpp", "cs" => "csharp",
        "php" => "php", "rb" => "ruby", "swift" => "swift", "sh" | "bash" | "zsh" => "bash", "yml" | "yaml" => "yaml", "toml" => "toml", "sql" => "sql", "lua" => "lua", "zig" => "zig", "scala" => "scala", "ex" | "exs" => "elixir", "proto" => "proto", "diff" | "patch" => "diff", "graphql" | "gql" => "graphql", _ => "text",
    }
}
fn picture(p: &str) -> Option<ImageFormat> { Some(match ext(p).as_str() { "png" => ImageFormat::Png, "jpg" | "jpeg" => ImageFormat::Jpeg, "gif" => ImageFormat::Gif, "webp" => ImageFormat::Webp, "bmp" => ImageFormat::Bmp, "ico" => ImageFormat::Ico, "svg" => ImageFormat::Svg, _ => return None }) }
fn sound_or_film(p: &str) -> bool { matches!(ext(p).as_str(), "mp4" | "webm" | "mov" | "mkv" | "avi" | "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac") }

/// The picture for a file or a folder, by its name.
pub fn file_icon(name: &str, dir: bool, open: bool) -> Pic {
    static TABLE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| crate::assets::text("files/icons.json").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default());
    let n = base(name).to_lowercase(); let find = |k: &str, n: &str| t[k][n].as_str().map(String::from);
    let special = || if n.starts_with("tsconfig.") && n.ends_with(".json") { Some("tsconfig".to_string()) } else if n.starts_with("vite.config.") || n.starts_with("vitest.config.") { Some("vite".into()) }
        else if n.starts_with("dockerfile.") || (n.starts_with("docker-compose") && (n.ends_with(".yml") || n.ends_with(".yaml"))) { Some("docker".into()) } else if n.starts_with(".env.") { Some("tune".into()) } else { None };
    let id = if dir { let b = find("dirs", &n).unwrap_or("folder".into()); if open { format!("{b}-open") } else { b } }
        else { find("names", &n).or_else(special).or_else(|| n.rsplit_once('.').filter(|x| !x.0.is_empty()).and_then(|x| find("ext", x.1))).unwrap_or("file".into()) };
    img(SharedString::from(format!("files/{id}.svg"))).size(px(16.)).flex_none()
}

/// How well a file fits what was typed in quick open; lower is better.
fn fit(file: &str, q: &str) -> Option<usize> { let l = file.to_lowercase(); let n = base(&l); let s = if n == q { 0 } else if n.starts_with(q) { 1 } else if n.contains(q) { 2 } else if l.contains(q) { 3 } else { return None }; Some(s * 1000 + file.len()) }
fn matches(files: &[String], q: &str) -> Vec<String> {
    let q = q.to_lowercase().replace('\\', "/"); if q.is_empty() { return files.iter().take(60).cloned().collect() }
    let mut l: Vec<_> = files.iter().filter_map(|f| fit(f, &q).map(|s| (s, f))).collect(); l.sort(); l.into_iter().take(60).map(|x| x.1.clone()).collect()
}
/// Copies what was dropped into a folder; a name that is taken gets " copy".
fn copy_into(dir: &Path, from: &[PathBuf]) -> std::io::Result<()> {
    fn put(a: &Path, b: &Path) -> std::io::Result<()> { if a.is_dir() { std::fs::create_dir_all(b)?; for e in std::fs::read_dir(a)? { let e = e?; put(&e.path(), &b.join(e.file_name()))?; } Ok(()) } else { std::fs::copy(a, b).map(|_| ()) } }
    for f in from {
        let Some(name) = f.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue }; if dir.starts_with(f) { return Err(std::io::Error::other("a folder cannot be copied into itself")) }
        let (stem, end) = match name.rsplit_once('.') { Some((s, e)) if !s.is_empty() && !f.is_dir() => (s.to_string(), format!(".{e}")), _ => (name.clone(), String::new()) };
        let mut to = dir.join(&name); let mut n = 1; while to.exists() { to = dir.join(format!("{stem} copy{}{end}", if n > 1 { format!(" {n}") } else { String::new() })); n += 1; } put(f, &to)?;
    }
    Ok(())
}
/// The change between two texts as one patch.
fn patch(old: &str, new: &str, path: &str) -> anyhow::Result<String> {
    static TURN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("dispatch-diff-{}-{}", std::process::id(), TURN.fetch_add(1, std::sync::atomic::Ordering::Relaxed))); std::fs::create_dir_all(&dir)?; std::fs::write(dir.join("a"), old)?; std::fs::write(dir.join("b"), new)?;
    let mut c = std::process::Command::new("git"); c.current_dir(&dir).args(["-c", "core.autocrlf=false", "diff", "--no-index", "--no-color", "--no-ext-diff", "-U3", "a", "b"]);
    #[cfg(windows)] { use std::os::windows::process::CommandExt as _; c.creation_flags(0x0800_0000); }
    let out = c.output(); let _ = std::fs::remove_dir_all(&dir); let s = String::from_utf8_lossy(&out?.stdout).into_owned(); let Some(i) = s.find("\n@@") else { return Ok(String::new()) };
    Ok(format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}{}", &s[i..]))
}

/// A file or folder on its way from the tree to the message box.
#[derive(Clone)] pub struct Held(pub String);
impl Render for Held { fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let th = t(cx); let p = self.0.trim_end_matches('/');
    row().gap(px(7.)).h(px(28.)).px(px(10.)).rounded(px(9.)).bg(th.overlay).border_1().border_color(th.line_strong).shadow_lg().text_size(px(13.)).text_color(th.text).child(file_icon(p, self.0.ends_with('/'), false)).child(base(p).to_string())
} }

#[derive(Clone)] struct Entry { name: String, path: String, dir: bool, ignored: bool }
/// `diff`: none, being made, or there.
struct Open { path: String, edit: Option<Entity<EditorState>>, saved: String, dirty: bool, note: String, diff: Option<Option<Entity<DiffState>>>, image: Option<(Arc<Image>, String)>, outside: bool, _sub: Option<Subscription> }
pub enum FilesEvent { Close, Focus, Play(String, std::path::PathBuf, bool) }
struct TermGrip;
impl Render for TermGrip { fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() } }

pub struct Files {
    store: Entity<Store>, root: PathBuf, loaded: bool, pub open: bool, dirs: HashMap<String, Vec<Entry>>, wide: HashSet<String>, picked: Vec<String>, anchor: String, tabs: Vec<Open>, active: Option<String>, searching: bool, actual: bool,
    query: Entity<InputState>, found: Vec<Value>, busy: bool, done: bool, quick: Option<(Vec<String>, usize, bool)>, quick_text: Entity<InputState>, quick_scroll: ScrollHandle, scroll: UniformListScrollHandle, tabs_scroll: ScrollHandle,
    pub width: f32, pub tree_width: f32, pub room: (f32, f32), compact_on: bool, toggle: bool, hidden: bool, focus: FocusHandle, _subs: Vec<Subscription>,
    pub term_open: bool, term_seen: bool, term_h: f32, shell: Option<String>, terms: HashMap<String, Entity<TerminalView>>, naming: Option<(String, Entity<InputState>, Subscription)>,
}
impl EventEmitter<Ask> for Files {}
impl EventEmitter<FilesEvent> for Files {}
impl Files {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(crate::lang::literal("Search in files…"))); let quick_text = cx.new(|cx| InputState::new(window, cx).placeholder(crate::lang::literal("Go to file…")));
        let subs = vec![
            cx.observe_in(&store, window, |s: &mut Self, _, w, cx| { s.follow(w, cx); cx.notify(); }),
            cx.subscribe_in(&store, window, |s: &mut Self, _, e: &Feed, w, cx| if let Feed::Note(c, v) = e && c == "files-changed" { s.changed(v.clone(), w, cx); }),
            cx.subscribe_in(&query, window, |s: &mut Self, _, e: &InputEvent, w, cx| match e { InputEvent::PressEnter { .. } => s.search(w, cx), InputEvent::Change => { s.done = false; cx.notify(); } _ => {} }),
            cx.subscribe_in(&quick_text, window, |s: &mut Self, _, e: &InputEvent, w, cx| match e { InputEvent::PressEnter { .. } => s.take_quick(w, cx), InputEvent::Change => { if let Some(q) = &mut s.quick { q.1 = 0; } cx.notify(); } _ => {} }),
        ];
        Self { room: (300., 700.), store, root: PathBuf::new(), loaded: false, open: false, dirs: HashMap::new(), wide: HashSet::new(), picked: vec![], anchor: String::new(), tabs: vec![], active: None, searching: false, actual: false, query, found: vec![], busy: false, done: false, quick: None, quick_text, quick_scroll: ScrollHandle::new(), scroll: UniformListScrollHandle::new(), tabs_scroll: ScrollHandle::new(), width: 640., tree_width: 260., compact_on: false, toggle: false, hidden: false, focus: cx.focus_handle(), _subs: subs, term_open: false, term_seen: false, term_h: 260., shell: None, terms: HashMap::new(), naming: None }
    }
    /// Only the tree: no file is open yet and the setting asks for the editor with the first file.
    pub fn compact(&self) -> bool { self.compact_on && self.tabs.is_empty() && !self.term_open }
    /// Another project starts over; the first level is read once the engine is there and the panel is open.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (root, ready) = { let s = self.store.read(cx); (s.project.clone(), s.link == Link::Ready) };
        if root != self.root { self.root = root; self.dirs.clear(); self.wide.clear(); self.picked.clear(); self.tabs.clear(); self.active = None; self.found.clear(); self.done = false; self.quick = None; self.loaded = false; self.terms.clear(); self.shell = None; self.term_open = false; self.term_seen = false; self.naming = None; }
        { let p = &self.store.read(cx).prefs; if !p.is_null() { self.compact_on = p["ideEditorOnFile"] != json!(false); self.toggle = p["ideTreeToggle"] == json!(true); } }
        if ready && !self.loaded { self.loaded = true; self.settings(window, cx); if self.open { self.begin(window, cx); } }
    }
    pub fn settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ask(&self.store.clone(), "ui:get", json!([]), window, cx, |s: &mut Self, r, w, cx| if let Ok(u) = r {
            if let Some(n) = u["ideWidth"].as_f64() { s.width = n as f32; } if let Some(n) = u["ideTreeWidth"].as_f64() { s.tree_width = n as f32; }
            s.compact_on = u["ideEditorOnFile"] != json!(false); s.toggle = u["ideTreeToggle"] == json!(true); if u["ideOpen"] == json!(true) && !s.open { s.open = true; s.begin(w, cx); }
        });
    }
    fn begin(&mut self, window: &mut Window, cx: &mut Context<Self>) { ask(&self.store.clone(), "files:watch", json!([true]), window, cx, |_: &mut Self, _, _, _| {}); self.read_dir("", window, cx); }
    pub fn show(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on == self.open { return } self.open = on; self.quick = None; let s = self.store.clone(); ask(&s, "ui:set", json!([{ "ideOpen": on }]), window, cx, |_: &mut Self, _, _, _| {});
        if on { self.begin(window, cx); } else { ask(&s, "files:watch", json!([false]), window, cx, |_: &mut Self, _, _, _| {}); } cx.notify();
    }
    /// A new width; it is kept for the next start when the mouse lets go.
    pub fn resize(&mut self, w: f32, cx: &mut Context<Self>) { if self.compact() { self.tree_width = w.clamp(240., 520.); } else { self.width = w.max(320.); } cx.notify(); }
    pub fn keep_width(&mut self, window: &mut Window, cx: &mut Context<Self>) { let v = if self.compact() { json!([{ "ideTreeWidth": self.tree_width }]) } else { json!([{ "ideWidth": self.width }]) }; ask(&self.store.clone(), "ui:set", v, window, cx, |_: &mut Self, _, _, _| {}); }

    fn read_dir(&mut self, rel: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (rel, root) = (rel.to_string(), self.root.clone());
        ask(&self.store.clone(), "files:list", json!([rel]), window, cx, move |s: &mut Self, r, _, _| if s.root == root && let Ok(v) = r { let l = v.as_array().into_iter().flatten().map(|e| Entry { name: g(e, "name"), path: g(e, "path"), dir: e["dir"] == json!(true), ignored: e["ignored"] == json!(true) }).collect(); s.dirs.insert(rel, l); });
    }
    fn toggle_dir(&mut self, p: &str, window: &mut Window, cx: &mut Context<Self>) { if !self.wide.remove(p) { self.wide.insert(p.into()); if !self.dirs.contains_key(p) { self.read_dir(p, window, cx); } } cx.notify(); }
    /// The lines of the tree from the top: every entry with how deep it is.
    fn lines(&self) -> Vec<(Entry, usize)> {
        fn go(s: &Files, rel: &str, deep: usize, out: &mut Vec<(Entry, usize)>) { for e in s.dirs.get(rel).into_iter().flatten() { out.push((e.clone(), deep)); if e.dir && s.wide.contains(&e.path) { go(s, &e.path, deep + 1, out); } } }
        let mut out = vec![]; go(self, "", 0, &mut out); out
    }
    fn is_dir(&self, p: &str) -> bool { self.dirs.get(parent(p)).is_some_and(|l| l.iter().any(|e| e.path == p && e.dir)) }
    fn tab(&mut self, p: &str) -> Option<&mut Open> { self.tabs.iter_mut().find(|x| x.path == p) }

    /// Opens a file in its tab, with the comparison or at a line when asked.
    pub fn open_file(&mut self, path: String, diff: Option<bool>, line: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.actual = false; let mut p = parent(&path).to_string();
        while !p.is_empty() { self.wide.insert(p.clone()); if !self.dirs.contains_key(&p) { self.read_dir(&p, window, cx); } p = parent(&p).to_string(); }
        if self.tabs.iter().any(|x| x.path == path) { self.active = Some(path.clone()); if let Some(d) = diff { self.compare(&path, d, window, cx); } self.land(&path, line, window, cx); return }
        let mut tab = Open { path: path.clone(), edit: None, saved: String::new(), dirty: false, note: String::new(), diff: None, image: None, outside: false, _sub: None };
        if picture(&path).is_some() { self.tabs.push(tab); self.active = Some(path.clone()); self.read_picture(path, window, cx); cx.notify(); return }
        if sound_or_film(&path) { tab.note = path.rsplit('/').next().unwrap_or(&path).to_string(); tab.outside = true; self.tabs.push(tab); self.active = Some(path); cx.notify(); return }
        let root = self.root.clone();
        ask(&self.store.clone(), "files:read", json!([path]), window, cx, move |s: &mut Self, r, w, cx| {
            if s.root != root || s.tabs.iter().any(|x| x.path == path) { return }
            match r {
                Ok(v) if v["text"].is_string() => {
                    let text = g(&v, "text"); let lang = language(&path); let e = cx.new(|cx| EditorState::new(w, cx).language(lang).line_number(true).folding(true).searchable(true).soft_wrap(false).default_value(text)); let p = path.clone();
                    tab._sub = Some(cx.subscribe(&e, move |s: &mut Self, e, ev: &InputEvent, cx| if matches!(ev, InputEvent::Change) { let now = e.read(cx).value(); if let Some(x) = s.tab(&p) { let d = now.as_ref() != x.saved; if d != x.dirty { x.dirty = d; cx.notify(); } } }));
                    tab.saved = e.read(cx).value().to_string(); tab.edit = Some(e);
                }
                Ok(v) => { tab.outside = true; tab.note = if v["binary"] == json!(true) { "Binary file, not shown.".into() } else if v["tooLarge"] == json!(true) { format!("File is too large to open here ({} MB).", v["size"].as_u64().unwrap_or(0) / 1048576) } else { "Could not open this file.".into() }; }
                Err(_) => tab.note = "Could not open this file.".into(),
            }
            s.tabs.push(tab); s.active = Some(path.clone()); if diff == Some(true) { s.compare(&path, true, w, cx); } s.land(&path, line, w, cx);
        });
    }
    fn land(&mut self, path: &str, line: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|x| x.path == path) {
            self.tabs_scroll.scroll_to_item(i);
            if let Some(e) = self.tabs[i].edit.clone().filter(|_| self.tabs[i].diff.is_none()) { window.defer(cx, move |w, cx| e.update(cx, |e, cx| { if let Some(n) = line { e.set_cursor_position(Position::new(n.saturating_sub(1) as u32, 0), w, cx); } e.focus(w, cx); })); }
        }
        cx.notify();
    }
    fn read_picture(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let full = if crate::core::away() { PathBuf::from(&path) } else { self.root.join(&path) };
        let job = cx.background_spawn(async move {
            let full = crate::core::fetch("project", &full)?; let b = std::fs::read(&full)?; let wide = image::ImageReader::new(std::io::Cursor::new(&b)).with_guessed_format().ok().and_then(|r| r.into_dimensions().ok());
            let about = [wide.map(|(w, h)| format!("{w} × {h}")), Some(size_text(b.len() as u64))].into_iter().flatten().collect::<Vec<_>>().join(" · "); anyhow::Ok((b, about))
        });
        cx.spawn_in(window, async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| { let f = picture(&path).unwrap_or(ImageFormat::Png); if let Some(x) = s.tab(&path) { match r { Ok((b, about)) => { x.note.clear(); x.image = Some((Arc::new(Image::from_bytes(f, b)), about)); } Err(_) => x.note = "Could not open this file.".into() } } cx.notify(); }); }).detach();
    }
    /// What changed since the last commit, against what is in the editor now.
    fn compare(&mut self, path: &str, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(x) = self.tab(path) else { return }; let Some(e) = x.edit.clone() else { return }; if !on { x.diff = None; cx.notify(); return }
        if x.diff.is_none() { x.diff = Some(None); } x.note.clear(); let now = e.read(cx).value().to_string(); let p = path.to_string();
        ask(&self.store.clone(), "files:head", json!([path]), window, cx, move |_: &mut Self, r, w, cx| {
            let old = r.ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default(); let p2 = p.clone();
            let job = cx.background_spawn(async move { let text = patch(&old.replace("\r\n", "\n"), &now.replace("\r\n", "\n"), &p2)?; if text.is_empty() { return anyhow::Ok(vec![]) } DiffFile::parse(&text).map_err(|e| anyhow::anyhow!("{e:?}")) });
            cx.spawn_in(w, async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| {
                let (diff, note) = match r { Ok(f) if !f.is_empty() => (Some(Some(cx.new(|cx| DiffState::new(f, cx)))), ""), Ok(_) => (None, "No changes since the last commit."), Err(_) => (None, "Could not compare this file.") };
                if let Some(x) = s.tab(&p).filter(|x| x.diff.is_some()) { x.diff = diff; x.note = note.into(); } cx.notify();
            }); }).detach();
        });
        cx.notify();
    }
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.active.clone() else { return }; let Some(e) = self.tab(&p).and_then(|x| x.edit.clone()) else { return }; let text = e.read(cx).value().to_string();
        ask(&self.store.clone(), "files:write", json!([p, text]), window, cx, move |s: &mut Self, r, w, cx| {
            let now = e.read(cx).value(); let Some(x) = s.tab(&p) else { return };
            match r { Ok(_) => { x.dirty = now.as_ref() != text; x.saved = text; x.note.clear(); if x.diff.is_some() { s.compare(&p, true, w, cx); } } Err(e) => x.note = format!("Could not save: {e}") }
        });
    }
    /// Closes tabs; unsaved text is asked about first.
    fn close_tabs(&mut self, paths: Vec<String>, force: bool, cx: &mut Context<Self>) {
        let dirty: Vec<&Open> = self.tabs.iter().filter(|x| x.dirty && paths.contains(&x.path)).collect();
        if !force && !dirty.is_empty() {
            let title = if dirty.len() == 1 { format!("Discard unsaved changes in {}?", base(&dirty[0].path)) } else { format!("Discard unsaved changes in {} files?", dirty.len()) }; let me = cx.entity().downgrade();
            cx.emit(Ask::Confirm(Confirm { title, text: "Your edits will be lost.".into(), button: "Discard", danger: true, act: Rc::new(move |_, _, cx| { let _ = me.update(cx, |s, cx| s.close_tabs(paths.clone(), true, cx)); }) })); return
        }
        if let Some(a) = self.active.clone().filter(|a| paths.contains(a)) { let i = self.tabs.iter().position(|x| x.path == a).unwrap_or(0); self.active = self.tabs[i..].iter().find(|x| !paths.contains(&x.path)).or_else(|| self.tabs.iter().rev().find(|x| !paths.contains(&x.path))).map(|x| x.path.clone()); }
        self.tabs.retain(|x| !paths.contains(&x.path)); self.actual = false; cx.notify();
    }
    pub fn close_active(&mut self, cx: &mut Context<Self>) { if let Some(a) = self.active.clone() { self.close_tabs(vec![a], false, cx); } }
    /// Something changed on the disk: the tree follows, clean files are read again, unsaved text stays.
    fn changed(&mut self, batch: Value, window: &mut Window, cx: &mut Context<Self>) {
        let list = batch.as_array().cloned().unwrap_or_default(); let dirs: HashSet<String> = list.iter().filter(|c| c["kind"] != "change").map(|c| parent(&g(c, "path")).to_string()).filter(|d| self.dirs.contains_key(d)).collect(); for d in dirs { self.read_dir(&d, window, cx); }
        for c in &list {
            let (p, gone) = (g(c, "path"), c["kind"] == "unlink"); let Some(x) = self.tab(&p) else { continue }; if x.dirty { continue } if gone { x.note = "Deleted on disk.".into(); cx.notify(); continue } if x.image.is_some() { self.read_picture(p, window, cx); continue } let Some(e) = x.edit.clone() else { continue };
            ask(&self.store.clone(), "files:read", json!([p]), window, cx, move |s: &mut Self, r, w, cx| {
                let Some(text) = r.ok().and_then(|v| v["text"].as_str().map(String::from)) else { return }; let Some(x) = s.tab(&p).filter(|x| !x.dirty) else { return }; x.note.clear(); if x.saved == text { return }
                x.saved = text.clone(); let diff = x.diff.is_some(); e.update(cx, |e, cx| { let at = e.cursor_position(); e.set_value(text, w, cx); e.set_cursor_position(at, w, cx); }); let now = e.read(cx).value().to_string(); if let Some(x) = s.tab(&p) { x.saved = now; x.dirty = false; } if diff { s.compare(&p, true, w, cx); }
            });
        }
    }
    fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) { let q = self.query.read(cx).value().trim().to_string(); if q.is_empty() || self.busy { return } self.busy = true; cx.notify(); ask(&self.store.clone(), "files:search", json!([q]), window, cx, |s: &mut Self, r, _, _| { s.busy = false; s.done = true; s.found = r.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default(); }); }
    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.searching = true; self.hidden = false; self.query.update(cx, |q, cx| q.focus(window, cx)); cx.notify(); }
    pub fn open_quick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.quick = Some((vec![], 0, false)); self.quick_text.update(cx, |q, cx| { q.set_value("", window, cx); q.set_placeholder("Loading files…", window, cx); q.focus(window, cx); });
        ask(&self.store.clone(), "files:all", json!([]), window, cx, |s: &mut Self, r, w, cx| { if let Some(q) = &mut s.quick { q.0 = r.map(|v| super::picker::strings(&v)).unwrap_or_default(); q.2 = true; } s.quick_text.update(cx, |q, cx| q.set_placeholder("Go to file…", w, cx)); }); cx.notify();
    }
    fn take_quick(&mut self, window: &mut Window, cx: &mut Context<Self>) { let Some((files, i, _)) = &self.quick else { return }; let Some(f) = matches(files, &self.quick_text.read(cx).value()).get(*i).cloned() else { return }; self.quick = None; self.open_file(f, None, None, window, cx); }
    /// Keys for quick open, the editor and the tree.
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = e.keystroke.key.as_str(); let m = super::kit::app_keys(e.keystroke.modifiers);
        if let Some((files, i, _)) = &self.quick {
            let n = matches(files, &self.quick_text.read(cx).value()).len();
            let at = match k { "down" => (i + 1).min(n.saturating_sub(1)), "up" => i.saturating_sub(1), "escape" => { self.quick = None; self.focus.focus(window, cx); cx.stop_propagation(); cx.notify(); return } _ => return };
            if let Some(q) = &mut self.quick { q.1 = at; } self.quick_scroll.scroll_to_item(at); cx.stop_propagation(); cx.notify(); return
        }
        if self.terms.values().any(|t| t.read(cx).focused(window)) { return }
        if m.control && !m.shift && !m.alt { match k { "s" => self.save(window, cx), "w" => self.close_active(cx), _ => return } cx.stop_propagation(); return }
        if !self.focus.is_focused(window) || self.picked.is_empty() { return }
        match k { "delete" => self.trash(self.picked.clone(), cx), "escape" => self.picked.clear(), "r" if m.alt && m.shift => self.act("reveal", self.picked[..1].to_vec(), window, cx), "c" if m.alt && m.shift => self.act("copy-path", self.picked.clone(), window, cx), _ => return } cx.stop_propagation(); cx.notify();
    }
    fn act(&mut self, what: &'static str, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) { ask(&self.store.clone(), "files:act", json!([what, paths]), window, cx, |_: &mut Self, _, _, _| {}); }
    fn trash(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let mut text = "They move to the Recycle Bin. Folders include everything inside.\n".to_string(); for p in paths.iter().take(8) { text += &format!("\n{p}"); } if paths.len() > 8 { text += &format!("\nand {} more", paths.len() - 8); }
        let title = if paths.len() == 1 { "Delete this item?".into() } else { format!("Delete these {} items?", paths.len()) }; let me = cx.entity().downgrade();
        cx.emit(Ask::Confirm(Confirm { title, text, button: "Delete", danger: true, act: Rc::new(move |_, w, cx| { let paths = paths.clone(); let _ = me.update(cx, |s, cx| ask(&s.store.clone(), "files:act", json!(["trash", paths]), w, cx, move |s: &mut Self, r, w, cx| {
            let failed = match r { Ok(v) => super::picker::strings(&v), Err(_) => paths.clone() }; let done: Vec<String> = paths.into_iter().filter(|p| !failed.contains(p)).collect();
            let shut = s.tabs.iter().map(|x| x.path.clone()).filter(|x| done.iter().any(|p| x == p || x.starts_with(&format!("{p}/")))).collect(); s.close_tabs(shut, true, cx);
            for d in done.iter().map(|p| parent(p).to_string()).collect::<HashSet<_>>() { s.read_dir(&d, w, cx); } s.picked.clear(); if !failed.is_empty() { s.fail(format!("Could not delete {}", failed.join(", ")), cx); }
        })); }) }));
    }
    fn fail(&self, text: String, cx: &mut Context<Self>) { self.store.update(cx, |s, cx| { s.error = Some(text); cx.notify(); }); }
    fn tree_menu(&mut self, at: Point<Pixels>, paths: Vec<String>, cx: &mut Context<Self>) {
        let one = paths.len() == 1; let first = paths[0].clone(); let dir = self.is_dir(&first); let me = cx.entity().downgrade(); let mut l = vec![];
        let item = |label: String, f: Rc<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>| { let me = me.clone(); Item::new(label, move |_, w, cx| { let _ = me.update(cx, |s, cx| f(s, w, cx)); }) };
        let act = |label: &str, what: &'static str| { let p = paths.clone(); item(label.into(), Rc::new(move |s, w, cx| s.act(what, p.clone(), w, cx))) };
        if one && !dir { let p = first.clone(); l.push(item("Open".into(), Rc::new(move |s, w, cx| s.open_file(p.clone(), None, None, w, cx)))); }
        if one { l.push(act("Reveal in File Explorer", "reveal").hint("Shift+Alt+R").line(!dir)); } l.push(act("Open with default app", "open"));
        if one { let to = if dir { first.clone() } else { parent(&first).to_string() }; l.push(item("Open terminal here".into(), Rc::new(move |s, w, cx| s.new_shell(Some(to.clone()), w, cx)))); }
        l.push(act(if one { "Copy path" } else { "Copy paths" }, "copy-path").hint("Shift+Alt+C").line(true)); l.push(act(if one { "Copy relative path" } else { "Copy relative paths" }, "copy-rel")); l.push(act(if one { "Copy name" } else { "Copy names" }, "copy-name"));
        let n = paths.len(); let p = paths.clone(); l.push(item(if one { "Delete".into() } else { format!("Delete {n} items") }, Rc::new(move |s, _, cx| s.trash(p.clone(), cx))).hint(crate::lang::literal("Del")).line(true)); cx.emit(Ask::Menu(at, l));
    }
    fn tab_menu(&mut self, at: Point<Pixels>, path: &str, cx: &mut Context<Self>) {
        let i = self.tabs.iter().position(|x| x.path == path).unwrap_or(0); let all: Vec<String> = self.tabs.iter().map(|x| x.path.clone()).collect(); let me = cx.entity().downgrade();
        let item = |label: &str, paths: Vec<String>, force: bool| { let me = me.clone(); Item::new(label, move |_, _, cx| { let _ = me.update(cx, |s, cx| s.close_tabs(paths.clone(), force, cx)); }) };
        let saved = self.tabs.iter().filter(|x| !x.dirty).map(|x| x.path.clone()).collect();
        let l = vec![item("Close", vec![path.into()], false), item("Close Others", all.iter().filter(|p| *p != path).cloned().collect(), false), item("Close to the Right", all[i + 1..].to_vec(), false), item("Close Saved", saved, true).line(true), item("Close All", all.clone(), false)]; cx.emit(Ask::Menu(at, l));
    }
    /// Files from the desktop land in the folder under the mouse.
    fn dropped(&mut self, dir: String, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.root.join(&dir); let d2 = dir.clone(); let job = cx.background_spawn(async move { if crate::core::away() { crate::core::ask("core:drop", json!([d2, paths])).map(|_| ()) } else { Ok(copy_into(&to, &paths)?) } });
        cx.spawn_in(window, async move |this, cx| { let r = job.await; let _ = this.update_in(cx, |s, w, cx| { if let Err(e) = r { s.fail(format!("Could not copy: {e}"), cx); } if !dir.is_empty() { s.wide.insert(dir.clone()); } s.read_dir(&dir, w, cx); cx.notify(); }); }).detach();
    }

    fn tool(&self, id: &'static str, ic: &str, label: &'static str, on: bool, cx: &App) -> Press { let th = t(cx); let h = th.hover; row().id(id).control(label).size(px(28.)).flex_none().justify_center().rounded(px(9.)).cursor_pointer().when(on, |d| d.bg(th.selected)).when(!on, |d| d.soft(h)).child(icon(ic, 15., if on { th.text } else { th.text_2 })).tooltip(move |_, cx| hint(label, cx)) }
    fn rows(&mut self, lines: &[(Entry, usize)], git: &HashMap<String, &'static str>, range: std::ops::Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let th = t(cx); let hover = th.hover;
        lines[range.start.min(lines.len())..range.end.min(lines.len())].iter().map(|(e, deep)| {
            let dir = e.dir; let st = git.get(&if dir { format!("{}/", e.path) } else { e.path.clone() }).copied(); let open = dir && self.wide.contains(&e.path); let on = self.picked.contains(&e.path) || (self.picked.is_empty() && self.active.as_ref() == Some(&e.path));
            let (p, p2, into) = (e.path.clone(), e.path.clone(), if dir { e.path.clone() } else { parent(&e.path).to_string() });
            let ink = match st { Some("new") => th.diff_add, Some("deleted") => th.diff_del, Some(_) => th.waiting, None if e.ignored => th.text_3, None if on => th.text, None => th.text_2 };
            let chev = if dir { icon("chevron-right", 12., th.text_3).with_spring(SharedString::from(format!("chev-{}", e.path)), SpringAnimation::new(motion::spring(cx)).to(if open { 90f32 } else { 0f32 }), |e, v| e.with_transformation(Transformation::rotate(radians(v.to_radians())))).into_any_element() } else { div().w(px(12.)).flex_none().into_any_element() };
            row().id(SharedString::from(format!("file-{}", e.path))).control(e.name.clone()).h(px(24.)).w_full().pl(px(8. + *deep as f32 * 12.)).pr(px(6.)).gap(px(4.)).rounded(px(7.)).cursor_pointer().text_size(px(13.)).when(on, |d| d.bg(th.selected)).when(!on, |d| d.soft(hover)).child(chev).child(file_icon(&e.name, dir, open))
                .child(div().flex_1().min_w_0().truncate().text_color(ink).when(st == Some("deleted"), |d| d.line_through()).child(e.name.clone())).when_some(st.filter(|_| !dir), |d, s| d.child(mono(match s { "new" => "U", "deleted" => "D", _ => "M" }, 11., cx).text_color(ink)))
                .on_drag(Held(if dir { format!("{}/", e.path) } else { e.path.clone() }), |d, _, _, cx| { let d = d.clone(); cx.new(|_| d) }).drag_over::<ExternalPaths>({ let c = th.selected; move |s, _, _, _| s.bg(c) }).on_drop(cx.listener(move |s, x: &ExternalPaths, w, cx| { cx.stop_propagation(); s.dropped(into.clone(), x.paths().to_vec(), w, cx); }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |s, ev: &MouseDownEvent, w, cx| { cx.stop_propagation(); s.focus.focus(w, cx); if !s.picked.contains(&p2) { s.picked = vec![p2.clone()]; s.anchor = p2.clone(); } s.tree_menu(ev.position, s.picked.clone(), cx); cx.notify(); }))
                .on_click(cx.listener(move |s, ev: &ClickEvent, w, cx| s.press(&p, dir, ev.modifiers(), w, cx))).into_any_element()
        }).collect()
    }
    /// A click on a line: Shift takes everything in between, Ctrl adds or takes away, else it opens.
    fn press(&mut self, p: &str, dir: bool, m: Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        let m = super::kit::app_keys(m);
        self.focus.focus(window, cx); cx.notify();
        if m.shift && !self.anchor.is_empty() { let l = self.lines(); let at = |x: &str| l.iter().position(|y| y.0.path == x); if let (Some(a), Some(b)) = (at(&self.anchor), at(p)) { self.picked = l[a.min(b)..=a.max(b)].iter().map(|x| x.0.path.clone()).collect(); return } }
        self.anchor = p.into(); if m.control { if self.picked.is_empty() { self.picked.extend(self.active.clone()); } if self.picked.iter().any(|x| x == p) { self.picked.retain(|x| x != p); } else { self.picked.push(p.into()); } return }
        self.picked = vec![p.into()]; if dir { self.toggle_dir(p, window, cx); } else { self.open_file(p.into(), None, None, window, cx); }
    }
    fn side(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let hover = th.hover; let compact = self.compact(); let narrow = self.room.0; let at = self.searching; let me = cx.entity().downgrade();
        let seg = segment("ide-seg", &[("Files", None), ("Search", None)], at as usize, false, move |i, w, cx| { let _ = me.update(cx, |s, cx| { if i == 1 { s.open_search(w, cx) } else { s.searching = false; } cx.notify(); }); }, cx);
        let head = row().h(px(44.)).flex_none().pl(px(6.)).pr(px(6.)).gap(px(1.)).border_b_1().border_color(th.line).child(seg.flex_none()).child(div().flex_1()).child(self.tool("ide-quick", "search", "Quick open (Ctrl P)", false, cx).on_click(cx.listener(|s, _, w, cx| s.open_quick(w, cx)))).child(self.tool("ide-refresh", "refresh-cw", "Refresh files", false, cx).on_click(cx.listener(|s, _, w, cx| for d in s.dirs.keys().cloned().collect::<Vec<_>>() { s.read_dir(&d, w, cx); })))
            .when(self.toggle && !compact, |d| d.child(self.tool("ide-hide", "fold-left", "Hide the file tree", false, cx).on_click(cx.listener(|s, _, _, cx| { s.hidden = true; cx.notify(); })))).when(compact, |d| d.child(self.tool("ide-close", "code", "Hide files (Ctrl E)", true, cx).on_click(cx.listener(|_, _, _, cx| cx.emit(FilesEvent::Close)))));
        let body = if !at {
            let lines = self.lines(); let n = lines.len(); let empty = self.dirs.get("").is_some_and(|l| l.is_empty()); let name = self.root.file_name().map(|n| n.to_string_lossy().to_uppercase()).unwrap_or_default(); let mut git: HashMap<String, &'static str> = HashMap::new();
            for f in self.store.read(cx).changes.as_array().into_iter().flatten() { let p = g(f, "path"); let st = match f["status"].as_str() { Some("new") => "new", Some("deleted") => "deleted", _ => "modified" }; let mut d = parent(&p).to_string(); while !d.is_empty() { git.entry(format!("{d}/")).or_insert("modified"); d = parent(&d).to_string(); } git.insert(p, st); }
            let edge = th.focus;
            col().id("ide-tree").flex_1().min_h_0().px(px(4.)).pt(px(6.)).border_1().border_color(transparent_black()).drag_over::<ExternalPaths>(move |s, _, _, _| s.border_color(edge)).on_drop(cx.listener(|s, x: &ExternalPaths, w, cx| s.dropped(String::new(), x.paths().to_vec(), w, cx)))
                .child(div().px(px(8.)).pb(px(6.)).text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(th.text_3).truncate().child(name)).when(empty, |d| d.child(div().px(px(10.)).py(px(6.)).text_size(px(13.)).text_color(th.text_3).child(crate::lang::literal("This folder is empty."))))
                .child(uniform_list("ide-rows", n, cx.processor(move |s: &mut Self, r, _, cx| s.rows(&lines, &git, r, cx))).track_scroll(&self.scroll).flex_1().min_h_0()).into_any_element()
        } else {
            let q = self.found.len();
            let list = self.found.iter().enumerate().map(|(i, r)| { let (p, n) = (g(r, "path"), r["line"].as_u64().unwrap_or(1)); let p2 = p.clone();
                col().id(("ide-hit", i)).control(format!("{p}:{n}")).px(px(8.)).py(px(5.)).gap(px(1.)).rounded(px(7.)).cursor_pointer().soft(hover).child(row().items_baseline().gap(px(6.)).text_size(px(12.)).font_weight(FontWeight::MEDIUM).child(div().min_w_0().truncate().child(base(&p).to_string())).child(div().text_size(px(11.)).text_color(th.text_3).child(n.to_string()))).child(mono(g(r, "text").trim().to_string(), 11., cx).text_color(th.text_2).truncate())
                    .on_click(cx.listener(move |s, _, w, cx| s.open_file(p2.clone(), Some(false), Some(n as usize), w, cx))) }).collect::<Vec<_>>();
            let say = if self.busy { Some("Searching…") } else if self.done && q == 0 { Some("No results.") } else if q >= 300 { Some("Showing the first 300 matches.") } else { None };
            col().flex_1().min_h_0().child(div().p(px(8.)).flex().flex_none().child(input_box(&self.query, cx))).child(div().id("ide-hits").flex_1().min_h_0().overflow_y_scroll().px(px(4.)).pb(px(12.)).when(!self.busy, |d| d.children(list)).children(say.map(|s| div().px(px(8.)).py(px(6.)).text_size(px(13.)).text_color(th.text_3).child(s)))).into_any_element()
        };
        col().h_full().map(|d| if compact { d } else { d.border_r_1().border_color(th.line) }).flex_none().child(head).child(body).with_spring("tree-w", SpringAnimation::new(SpringConfig::new(300., 34., 1.)).to(if compact { 1f32 } else { 0f32 }), move |e, v| e.w(px(220. + (narrow - 220.) * v))).into_any_element()
    }
    fn main(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let hover = th.hover; let now = self.active.clone();
        let tabs = self.tabs.iter().enumerate().map(|(i, x)| {
            let on = now.as_ref() == Some(&x.path); let (p, p2, p3, p4) = (x.path.clone(), x.path.clone(), x.path.clone(), x.path.clone()); let name = base(&x.path).to_string();
            row().id(("ide-tab", i)).control(x.path.clone()).group("ide-tab").h(px(28.)).flex_none().pl(px(10.)).pr(px(4.)).gap(px(6.)).rounded(px(9.)).cursor_pointer().text_size(px(12.)).text_color(if on { th.text } else { th.text_3 }).when(on, |d| d.bg(th.selected)).when(!on, |d| d.soft(hover)).child(name.clone()).when(x.dirty, |d| d.child(div().size(px(7.)).flex_none().rounded_full().bg(th.text_2)))
                .child(row().id(("ide-tab-x", i)).control(format!("Close {name}")).size(px(18.)).flex_none().justify_center().rounded(px(6.)).soft(hover).when(!on, |d| d.opacity(0.).group_hover("ide-tab", |s| s.opacity(1.))).child(icon("x", 12., th.text_3)).on_click(cx.listener(move |s, _, _, cx| { cx.stop_propagation(); s.close_tabs(vec![p2.clone()], false, cx); })))
                .on_mouse_down(MouseButton::Middle, cx.listener(move |s, _, _, cx| s.close_tabs(vec![p3.clone()], false, cx))).on_mouse_down(MouseButton::Right, cx.listener(move |s, e: &MouseDownEvent, _, cx| s.tab_menu(e.position, &p4, cx))).on_click(cx.listener(move |s, _, w, cx| { s.active = Some(p.clone()); s.picked.clear(); s.actual = false; s.land(&p, None, w, cx); }))
        }).collect::<Vec<_>>();
        let x = now.as_ref().and_then(|a| self.tabs.iter().find(|x| x.path == *a)); let diff = x.is_some_and(|x| x.diff.is_some());
        let close = row().id("ide-files").control("Hide files").h(px(28.)).px(px(10.)).gap(px(6.)).flex_none().rounded_full().bg(th.selected).cursor_pointer().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(icon("code", 15., th.text)).child(tr("Files")).tooltip(|_, cx| hint("Hide files (Ctrl E)", cx)).on_click(cx.listener(|_, _, _, cx| cx.emit(FilesEvent::Close)));
        let bar = row().h(px(44.)).flex_none().px(px(6.)).gap(px(2.)).border_b_1().border_color(th.line).when(self.toggle && self.hidden, |d| d.child(self.tool("ide-show", "fold-right", "Show the file tree", false, cx).on_click(cx.listener(|s, _, _, cx| { s.hidden = false; cx.notify(); }))))
            .child(row().id("ide-tabs").flex_1().min_w_0().gap(px(2.)).overflow_x_scroll().track_scroll(&self.tabs_scroll).children(tabs)).child(close).child(self.tool("ide-term", "square-terminal", "Terminal (Ctrl `)", self.term_open, cx).on_click(cx.listener(|s, _, w, cx| s.toggle_terms(w, cx))))
            .when(x.is_some_and(|x| x.edit.is_some()), |d| d.child(self.tool("ide-diff", "arrows-swap", if diff { "Back to editor" } else { "Compare with last commit" }, diff, cx).on_click(cx.listener(move |s, _, w, cx| if let Some(p) = s.active.clone() { s.compare(&p, !diff, w, cx); }))));
        let path = x.map(|x| row().h(px(26.)).flex_none().px(px(14.)).gap(px(8.)).border_b_1().border_color(th.line).overflow_hidden().text_color(th.text_3).child(mono(x.path.split('/').collect::<Vec<_>>().join(" / "), 11., cx).min_w_0().truncate()).children(x.image.as_ref().map(|i| mono(i.1.clone(), 11., cx).flex_none()))
            .when(diff, |d| d.child(div().flex_none().px(px(7.)).rounded_full().bg(th.selected).text_size(px(10.5)).text_color(th.text_2).child(crate::lang::literal("HEAD ↔ working tree")))).when(!x.note.is_empty() && x.edit.is_some(), |d| d.child(div().flex_none().text_size(px(11.)).text_color(th.text_2).child(x.note.clone()))));
        let middle = || col().size_full().items_center().justify_center().gap(px(8.)).px(px(16.)).text_color(th.text_3).text_size(px(12.));
        let body = match x {
            None => { let keys = [("Ctrl P", "quick open"), ("Ctrl Shift F", "search"), ("Ctrl S", "save"), ("Ctrl `", "terminal")]; middle().child(div().text_size(px(13.)).text_color(th.text_2).child(crate::lang::literal("Open a file from the tree"))).child(row().flex_wrap().justify_center().gap_x(px(14.)).gap_y(px(6.)).children(keys.map(|(k, l)| row().gap(px(5.)).child(mono(super::kit::keys(k), 11., cx).px(px(5.)).rounded(px(5.)).border_1().border_color(th.line_strong)).child(l)))).into_any_element() }
            Some(Open { diff: Some(Some(d)), .. }) => Diff::new(d).header_visible(false).bg(th.bg).border_0().rounded_none().into_any_element(),
            Some(Open { diff: Some(None), .. }) => middle().child(crate::lang::literal("Comparing…")).into_any_element(),
            Some(Open { edit: Some(e), .. }) => div().size_full().font_family(th.fonts.mono.clone()).text_size(px(13.)).child(Editor::new(e).h(relative(1.)).appearance(false).bordered(false)).into_any_element(),
            Some(Open { image: Some((i, _)), .. }) => { let big = self.actual; div().id("ide-picture").control(if big { "Fit the picture" } else { "Actual size" }).size_full().p(px(16.)).cursor_pointer().map(|d| if big { d.overflow_scroll().child(img(i.clone()).flex_none()) } else { d.flex().items_center().justify_center().child(img(i.clone()).max_w_full().max_h_full().object_fit(ObjectFit::ScaleDown)) }).on_click(cx.listener(|s, _, _, cx| { s.actual = !s.actual; cx.notify(); })).into_any_element() }
            Some(x) => { let p = x.path.clone(); middle().child(div().text_size(px(13.)).text_color(th.text_2).child(x.note.clone())).when(sound_or_film(&p), |d| { let p = p.clone(); d.child(button("ide-play", "Play", true, false, cx).on_click(cx.listener(move |s, _, _, cx| { let film = matches!(ext(&p).as_str(), "mp4" | "webm" | "mov" | "mkv" | "avi"); let name = p.rsplit('/').next().unwrap_or(&p).to_string(); if !crate::core::away() { cx.emit(FilesEvent::Play(name, std::path::PathBuf::from(&s.root).join(&p), film)); return }
                let p = p.clone(); let job = cx.background_spawn(async move { crate::core::fetch("project", Path::new(&p)) }); cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |s: &mut Self, cx| match r { Ok(f) => cx.emit(FilesEvent::Play(name, f, film)), Err(e) => s.fail(e.to_string(), cx) }); }).detach(); }))) }).when(x.outside, |d| d.child(button("ide-outside", "Open with default app", false, false, cx).bg(th.raised).on_click(cx.listener(move |s, _, w, cx| s.act("open", vec![p.clone()], w, cx))))).into_any_element() }
        };
        col().flex_1().min_w_0().h_full().child(bar).children(path).child(div().flex_1().min_h_0().min_w_0().overflow_hidden().bg(th.bg).child(motion::rise(div().size_full().child(body), SharedString::from(format!("ide-in-{}-{diff}", now.unwrap_or_default())), 4., 0, cx))).children(self.term_pane(cx)).into_any_element()
    }
    fn shells(&self, cx: &App) -> Vec<(String, String, bool)> { self.store.read(cx).shells.as_array().into_iter().flatten().filter(|x| x["server"].is_null()).map(|x| (g(x, "name"), g(x, "title"), x["exited"] == json!(true))).collect() }
    pub fn toggle_terms(&mut self, window: &mut Window, cx: &mut Context<Self>) { if self.term_open { self.hide_terms(cx); return } match self.shells(cx).last() { Some(l) => { let n = self.shell.clone().filter(|n| self.shells(cx).iter().any(|x| x.0 == *n)).unwrap_or_else(|| l.0.clone()); self.show_shell(n, window, cx) } None => self.new_shell(None, window, cx) } }
    pub fn hide_terms(&mut self, cx: &mut Context<Self>) { self.term_open = false; self.naming = None; cx.emit(FilesEvent::Focus); cx.notify(); }
    pub fn show_shell(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) { self.shell = Some(name); self.term_open = true; self.term_seen = true; self.focus_term(window, cx); cx.notify(); }
    pub fn focus_term(&mut self, window: &mut Window, cx: &mut Context<Self>) { if let Some(n) = self.shell.clone() { let v = self.term(&n, cx); v.update(cx, |v, cx| { v.claim(cx); v.focus(window, cx); }); } }
    fn term(&mut self, name: &str, cx: &mut Context<Self>) -> Entity<TerminalView> { let store = self.store.clone(); self.terms.entry(name.into()).or_insert_with(|| cx.new(|cx| TerminalView::pane(name.into(), store, cx))).clone() }
    /// A new terminal in a folder of the project, or where Settings says.
    pub fn new_shell(&mut self, dir: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let dir = dir.map(|d| self.root.join(d).to_string_lossy().into_owned()); let args = match dir { Some(d) => json!([d]), None => json!([]) };
        ask(&self.store.clone(), "shell:open", args, window, cx, |s: &mut Self, r, w, cx| match r { Ok(v) => if let Some(n) = v.as_str().or(v["name"].as_str()) { s.show_shell(n.into(), w, cx); }, Err(e) => s.store.update(cx, |s, cx| { s.error = Some(e.to_string()); cx.notify(); }) });
    }
    fn close_shell(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let rest: Vec<String> = self.shells(cx).into_iter().map(|x| x.0).filter(|n| *n != name).collect(); ask(&self.store.clone(), "shell:close", json!([name]), window, cx, |_: &mut Self, _, _, _| {}); self.terms.remove(&name);
        self.store.update(cx, |s, cx| { if let Some(l) = s.shells.as_array_mut() { l.retain(|x| x["name"] != json!(name)); } cx.notify(); });
        if self.shell.as_ref() == Some(&name) { match rest.last() { Some(n) => self.show_shell(n.clone(), window, cx), None => { self.shell = None; self.hide_terms(cx); } } } cx.notify();
    }
    fn name_shell(&mut self, name: String, title: String, window: &mut Window, cx: &mut Context<Self>) {
        let i = cx.new(|cx| InputState::new(window, cx).default_value(title)); i.update(cx, |i, cx| i.focus(window, cx));
        let sub = cx.subscribe_in(&i, window, |s: &mut Self, i, e: &InputEvent, w, cx| if matches!(e, InputEvent::Blur | InputEvent::PressEnter { .. }) && let Some((n, _, _)) = s.naming.take() { let t = i.read(cx).value().trim().to_string(); if !t.is_empty() { ask(&s.store.clone(), "shell:rename", json!([n, t]), w, cx, |_: &mut Self, _, _, _| {}); } cx.notify(); });
        self.naming = Some((name, i, sub)); cx.notify();
    }
    /// The terminals under the editor: one row of tabs, the chosen one below. They slide up and down.
    fn term_pane(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.term_seen { return None } let th = t(cx); let hover = th.hover; let list = self.shells(cx); let now = self.shell.clone().or_else(|| list.last().map(|x| x.0.clone())); let h = self.term_h; let open = self.term_open;
        let tabs = list.into_iter().enumerate().map(|(i, (name, title, gone))| {
            let on = now.as_ref() == Some(&name); let (a, b, c) = (name.clone(), name.clone(), name.clone()); let t2 = title.clone(); let field = self.naming.as_ref().filter(|n| n.0 == name).map(|n| n.1.clone());
            row().id(("term-tab", i)).control(title.clone()).group("term-tab").h(px(24.)).flex_none().pl(px(8.)).pr(px(4.)).gap(px(6.)).rounded(px(9.)).cursor_pointer().text_size(px(12.)).text_color(if on && !gone { th.text } else { th.text_3 }).when(on, |d| d.bg(th.selected)).when(!on, |d| d.soft(hover)).child(icon("square-terminal", 14., if on { th.text } else { th.text_3 }))
                .map(|d| match field { Some(f) => d.child(div().w(px(110.)).child(Input::new(&f).appearance(false).bordered(false).h(px(20.)))), None => d.child(if gone { format!("{title} (exited)") } else { title.clone() }) })
                .child(row().id(("term-x", i)).control(format!("Close {title}")).size(px(18.)).flex_none().justify_center().rounded(px(6.)).soft(hover).when(!on, |d| d.opacity(0.).group_hover("term-tab", |s| s.opacity(1.))).child(icon("x", 12., th.text_3)).on_click(cx.listener(move |s, _, w, cx| { cx.stop_propagation(); s.close_shell(b.clone(), w, cx); })))
                .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| if e.click_count() == 2 { s.name_shell(c.clone(), t2.clone(), w, cx); } else if s.naming.as_ref().is_none_or(|n| n.0 != a) { s.show_shell(a.clone(), w, cx); }))
        }).collect::<Vec<_>>();
        let body: AnyElement = match now { Some(n) => self.term(&n, cx).into_any_element(), None => col().size_full().items_center().justify_center().text_size(px(13.)).text_color(th.text_2).child(crate::lang::literal("No terminal open")).into_any_element() };
        let bar = row().h(px(34.)).flex_none().px(px(6.)).gap(px(2.)).border_b_1().border_color(th.line).bg(th.surface).child(row().id("term-tabs").min_w_0().gap(px(2.)).overflow_x_scroll().children(tabs)).child(self.tool("term-new", "plus", "New terminal", false, cx).on_click(cx.listener(|s, _, w, cx| s.new_shell(None, w, cx)))).child(div().flex_1()).child(self.tool("term-hide", "x", "Hide terminal (Ctrl `)", false, cx).on_click(cx.listener(|s, _, _, cx| s.hide_terms(cx))));
        let grip = div().id("term-grip").absolute().top(px(0.)).left_0().right_0().h(px(6.)).cursor(CursorStyle::ResizeUpDown).hover(|s| s.border_t_2().border_color(th.focus)).on_drag(TermGrip, |_, _, _, cx| cx.new(|_| TermGrip));
        let pane = col().relative().w_full().h(px(h)).flex_none().border_t_1().border_color(th.line).bg(th.term_bg).child(bar).child(div().flex_1().min_h_0().child(body)).child(grip);
        Some(div().w_full().flex_none().overflow_hidden().with_spring("term-h", SpringAnimation::new(SpringConfig::new(300., 34., 1.)).to(if open { 1f32 } else { 0f32 }), move |e, v| e.h(px(h * v.clamp(0., 1.)))).map_element(move |e| e.child(pane)).into_any_element())
    }
    fn quick_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (files, at, ready) = self.quick.as_ref()?; let th = t(cx); let l = matches(files, &self.quick_text.read(cx).value()); let none = *ready && l.is_empty();
        let rows = l.into_iter().enumerate().map(|(i, f)| { let f2 = f.clone();
            row().id(("quick", i)).control(f.clone()).px(px(8.)).py(px(5.)).gap(px(8.)).rounded(px(8.)).cursor_pointer().overflow_hidden().text_size(px(13.)).when(i == *at, |d| d.bg(th.selected)).child(file_icon(&f, false, false)).child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(base(&f).to_string())).child(div().min_w_0().truncate().text_size(px(11.5)).text_color(th.text_3).child(parent(&f).to_string()))
                .on_mouse_move(cx.listener(move |s, _, _, cx| if let Some(q) = &mut s.quick && q.1 != i { q.1 = i; cx.notify(); })).on_click(cx.listener(move |s, _, w, cx| { s.quick = None; s.open_file(f2.clone(), None, None, w, cx); })) }).collect::<Vec<_>>();
        let card = col().w(px(520.)).max_w_full().rounded(px(18.)).bg(th.overlay).border_1().border_color(th.line_strong).shadow_lg().overflow_hidden().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(div().px(px(6.)).py(px(4.)).border_b_1().border_color(th.line).text_size(px(13.)).child(Input::new(&self.quick_text).appearance(false).bordered(false)))
            .child(div().id("quick-list").track_scroll(&self.quick_scroll).max_h(px(360.)).overflow_y_scroll().p(px(4.)).children(rows).when(none, |d| d.child(div().px(px(8.)).py(px(6.)).text_size(px(13.)).text_color(th.text_3).child(crate::lang::literal("No file has this name.")))));
        Some(div().absolute().inset_0().occlude().px(px(16.)).pt(px(56.)).flex().justify_center().items_start().on_mouse_down(MouseButton::Left, cx.listener(|s, _, _, cx| { s.quick = None; cx.notify(); })).child(motion::rise(card, "quick-in", -8., 0, cx)).into_any_element())
    }
}
impl Render for Files {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = self.compact(); let tree = compact || !(self.hidden && self.toggle);
        panel(cx).id("ide").track_focus(&self.focus).relative().size_full().capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| s.key(e, w, cx))).on_drag_move(cx.listener(|s, e: &DragMoveEvent<TermGrip>, _, cx| { let all = f32::from(e.bounds.size.height); s.term_h = f32::from(e.bounds.bottom() - e.event.position.y).clamp(120., (all - 120.).max(120.)); cx.notify(); })).child(div().flex().size_full().when(tree, |d| d.child(self.side(cx))).child({ let w = self.room.1 - if tree { 220. } else { 0. }; div().flex_1().min_w_0().h_full().overflow_hidden().bg(t(cx).bg).when(!compact, |d| d.child(div().flex().w(px(w)).h_full().child(self.main(cx)))) })).children(self.quick_view(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn quick_open_prefers_names() { let f: Vec<String> = ["src/app/main.rs", "main.rs", "docs/main-notes.md", "lib/domain.rs", "x/readme.md"].map(String::from).to_vec(); assert_eq!(matches(&f, "main.rs")[0], "main.rs"); assert_eq!(matches(&f, "main"), ["main.rs", "src/app/main.rs", "docs/main-notes.md", "lib/domain.rs"]); assert!(matches(&f, "zzz").is_empty()); assert_eq!(matches(&f, "").len(), 5); }
    #[::core::prelude::v1::test] fn a_patch_has_the_changed_lines() { let p = patch("a\nb\nc\n", "a\nB\nc\n", "x/y.txt").unwrap(); assert!(p.contains("\n-b\n+B\n"), "{p}"); let f = DiffFile::parse(&p).unwrap(); assert_eq!((f.len(), f[0].additions(), f[0].deletions()), (1, 1, 1)); assert!(patch("a\n", "a\n", "x").unwrap().is_empty()); assert_eq!(DiffFile::parse(&patch("", "n\n", "x").unwrap()).unwrap()[0].additions(), 1); }
    #[::core::prelude::v1::test] fn dropped_files_never_replace() { let d = std::env::temp_dir().join(format!("dispatch-drop-{}", std::process::id())); let to = d.join("to"); std::fs::create_dir_all(&to).unwrap(); let f = d.join("a.txt"); std::fs::write(&f, "1").unwrap(); for _ in 0..3 { copy_into(&to, &[f.clone()]).unwrap(); } for n in ["a.txt", "a copy.txt", "a copy 2.txt"] { assert!(to.join(n).exists(), "{n}"); } assert!(copy_into(&to, &[d.clone()]).is_err()); std::fs::remove_dir_all(&d).unwrap(); }
}
