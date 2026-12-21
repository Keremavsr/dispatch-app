//! Move to another computer: every setting in one locked file, and on the other side the list of what is left to do.
use super::{kit::*, overlay::{Ask, modal}, share::plural};
use crate::{model::{Feed, Store}, motion::Soft as _, native, theme::t};
use gpui_kit::{component::input::{InputEvent, InputState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, rc::Rc};

/// What the interface itself remembers and takes along; the rest lives in ~/.dispatch.
const OWN: [&str; 5] = ["dispatch.lang", "dispatch-theme", "dispatch-theme-courier", "dispatch.sidePanes", "skills-view"];
/// Tools Dispatch can put in place only on Windows and macOS today.
const DESKTOP_ONLY: [&str; 9] = ["bellyflop", "comfyui", "blender", "voicestudio", "whisper", "whisper-fp", "qwen-asr", "rustxng", "ddgs"];
fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn yes(v: &Value, k: &str) -> bool { v[k] == json!(true) || v[k].as_f64().is_some_and(|n| n > 0.) }
fn list(v: &Value, k: &str) -> Vec<Value> { v[k].as_array().cloned().unwrap_or_default() }
fn words(v: &Value, k: &str) -> Vec<String> { list(v, k).iter().filter_map(|x| x.as_str().map(String::from)).collect() }
fn count(v: &Value, k: &str) -> usize { v[k].as_u64().map(|n| n as usize).or_else(|| v[k].as_array().map(Vec::len)).unwrap_or(0) }
fn os(o: &str) -> &str { match o { "win32" => "Windows", "darwin" => "macOS", "linux" => "Linux", x => x } }
fn can_have(os: &str, tool: &str) -> bool { os == "win32" || (os == "darwin" && tool != "rustxng") || !DESKTOP_ONLY.contains(&tool) }
/// What a settings file holds, in one sentence.
fn holds(c: &Value) -> String {
    let mut out: Vec<String> = [("agents", "agent", ""), ("teams", "team", ""), ("workflows", "workflow", ""), ("skills", "skill", ""), ("servers", "server", ""), ("vpns", "VPN", ""), ("connectors", "connector", ""), ("customAI", "custom AI provider", "")].iter().filter(|(k, ..)| count(c, k) > 0).map(|(k, a, b)| plural(count(c, k), a, b)).collect();
    if yes(c, "telegram") { out.push("Telegram".into()); } if yes(c, "memory") { out.push("boss memory".into()); }
    let mut s = if out.is_empty() { "General settings.".to_string() } else { format!("{}.", out.join(", ")) }; let n = count(c, "projects"); if n > 0 { s += &format!(" Settings for {}.", plural(n, "project", "")); } s
}
/// Work that is not on GitHub yet, in words.
fn behind(r: &Value) -> Option<String> { let mut w = vec![]; if yes(r, "dirty") { w.push("uncommitted changes"); } if yes(r, "local") { if yes(r, "unpushed") { w.push("no remote"); } } else if yes(r, "unpushed") { w.push("not pushed"); } (!w.is_empty()).then(|| w.join(", ")) }

enum Sheet { Out { done: Option<Value> }, In { file: Value }, Left }
pub struct Moving {
    store: Entity<Store>, sheet: Option<Sheet>, left: Value, error: String, note: String, busy: bool, pw: Entity<InputState>, again: Entity<InputState>,
    root: String, repos: Option<Vec<Value>>, folder: String, clone: bool, to: String, rows: HashMap<String, Value>, picked: HashSet<String>, cloning: bool, clone_error: String, _subs: Vec<Subscription>,
}
impl EventEmitter<Ask> for Moving {}

impl Moving {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (pw, again) = (cx.new(|cx| InputState::new(window, cx).masked(true)), cx.new(|cx| InputState::new(window, cx).masked(true))); let mut subs = vec![];
        for e in [&pw, &again] { subs.push(cx.subscribe_in(e, window, |s: &mut Self, _, e: &InputEvent, w, cx| match e { InputEvent::PressEnter { .. } => match s.sheet { Some(Sheet::Out { done: None }) => s.export(w, cx), Some(Sheet::In { .. }) => s.import(w, cx), _ => {} }, InputEvent::Change => { s.note.clear(); cx.notify(); } _ => {} })); }
        subs.push(cx.subscribe_in(&store, window, |s: &mut Self, _, e: &Feed, w, cx| if let Feed::Note(c, v) = e && c == "move-clone" { let p = g(v, "path"); let done = matches!(g(v, "status").as_str(), "done" | "here"); s.rows.insert(p.clone(), v.clone()); if done { s.picked.remove(&p); s.load(w, cx); } cx.notify(); }));
        Self { store, sheet: None, left: Value::Null, error: String::new(), note: String::new(), busy: false, pw, again, root: String::new(), repos: None, folder: String::new(), clone: false, to: String::new(), rows: HashMap::new(), picked: HashSet::new(), cloning: false, clone_error: String::new(), _subs: subs }
    }
    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ask(&self.store, "move:checklist", json!([]), window, cx, |s: &mut Self, r, _, _| if let Ok(v) = r { let fresh = s.left.is_null(); if fresh { s.to = g(&v["repos"], "root"); s.rows = v["clones"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default(); s.picked = list(&v["repos"], "list").iter().filter(|r| !yes(r, "local") && !s.settled(&g(r, "path"))).map(|r| g(r, "path")).collect(); } s.left = v; });
    }
    fn settled(&self, p: &str) -> bool { self.rows.get(p).is_some_and(|r| matches!(g(r, "status").as_str(), "done" | "here")) }
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) { for e in [&self.pw, &self.again] { e.update(cx, |i, cx| i.set_value("", window, cx)); } self.error.clear(); self.note.clear(); self.busy = false; }
    fn focus(&self, window: &mut Window, cx: &mut Context<Self>) { let e = self.pw.clone(); window.defer(cx, move |w, cx| e.update(cx, |i, cx| i.focus(w, cx))); }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Sheet::In { file }) = &self.sheet { ask(&self.store, "move:discard", json!([file["id"]]), window, cx, |_: &mut Self, _, _, _| {}); } self.sheet = None; self.clear(window, cx); cx.notify();
    }
    /// A settings file that was opened here, from Share or from the system.
    pub fn open(&mut self, file: String, window: &mut Window, cx: &mut Context<Self>) {
        self.error.clear(); ask(&self.store, "move:open", json!([file]), window, cx, |s: &mut Self, r, w, cx| match r { Ok(v) if v.is_object() => { s.clear(w, cx); s.clone = yes(&v["contents"], "repos"); s.folder.clear(); s.sheet = Some(Sheet::In { file: v }); s.focus(w, cx); } Ok(_) => {} Err(e) => s.error = e.to_string() });
    }
    fn start_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear(window, cx); self.repos = None; self.sheet = Some(Sheet::Out { done: None }); self.focus(window, cx); cx.notify();
        ask(&self.store, "move:export-info", json!([]), window, cx, |s: &mut Self, r, _, _| if let Ok(v) = r && s.root.is_empty() { s.root = g(&v, "root"); });
    }
    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (a, b) = (self.pw.read(cx).value().to_string(), self.again.read(cx).value().to_string()); if self.busy || a.is_empty() { return }
        if a.chars().count() < 4 { self.note = "At least 4 characters.".into(); cx.notify(); return } if a != b { self.note = "The passwords do not match.".into(); cx.notify(); return }
        self.note.clear();
        if !self.root.is_empty() && self.repos.is_none() {
            // Changes that are not on GitHub yet are shown first; the next press exports anyway.
            self.busy = true; cx.notify(); return ask(&self.store, "move:scan", json!([self.root]), window, cx, |s: &mut Self, r, w, cx| { s.busy = false; match r { Err(e) => s.note = e.to_string(), Ok(v) => { let l = v.as_array().cloned().unwrap_or_default(); let wait = l.iter().any(|r| behind(r).is_some()); s.repos = Some(l); if !wait { s.write(w, cx); } } } });
        }
        self.write(window, cx);
    }
    fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let local: serde_json::Map<String, Value> = OWN.iter().filter_map(|k| native::pref(k).map(|v| (k.to_string(), json!(v)))).collect(); let pw = self.pw.read(cx).value().to_string();
        let repos = match &self.repos { Some(l) if !self.root.is_empty() => json!({ "root": self.root, "list": l }), _ => Value::Null };
        save_path(&format!("dispatch-settings-{}", jiff::Zoned::now().strftime("%Y-%m-%d")), window, cx, move |s, file, w, cx| { s.busy = true; ask(&s.store, "move:export", json!([pw, local, file, repos]), w, cx, |s: &mut Self, r, _, _| { s.busy = false; match r { Ok(v) if v.is_object() => s.sheet = Some(Sheet::Out { done: Some(v) }), Ok(_) => {} Err(e) => s.note = e.to_string() } }); });
    }
    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Sheet::In { file }) = &self.sheet else { return }; let pw = self.pw.read(cx).value().to_string(); if self.busy || pw.is_empty() { return }
        let args = json!([file["id"], pw, if self.folder.is_empty() { Value::Null } else { json!(self.folder) }, self.clone]); self.busy = true; self.note.clear(); cx.notify();
        ask(&self.store, "move:import", args, window, cx, |s: &mut Self, r, w, cx| { s.busy = false; match r {
            Err(e) => s.note = e.to_string(),
            Ok(v) => { for (k, x) in v["local"].as_object().cloned().unwrap_or_default() { if let Some(x) = x.as_str() { native::set_pref(&k, x); } } s.sheet = Some(Sheet::Left); s.left = Value::Null; s.clear(w, cx); s.load(w, cx); s.store.update(cx, |s, cx| s.reopen(cx)); cx.emit(Ask::Go("settings")); }
        } });
    }
    fn clone_some(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() || self.cloning { return } self.cloning = true; self.clone_error.clear(); cx.notify(); let to = if self.to.is_empty() { Value::Null } else { json!(self.to) };
        ask(&self.store, "move:clone", json!([paths, to]), window, cx, |s: &mut Self, r, w, cx| { s.cloning = false; if let Err(e) = r { s.clone_error = e.to_string(); } s.load(w, cx); });
    }

    // ── What is on screen ──────────────────────────────────────────────────────────────────────────────────────
    fn line(&self, title: AnyElement, note: AnyElement, act: Option<AnyElement>, pad: f32, cx: &App) -> AnyElement {
        let th = t(cx); row().gap(px(16.)).py(px(pad)).border_b_1().border_color(th.line).child(col().flex_1().min_w_0().gap(px(2.)).child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(title)).child(div().text_size(px(12.5)).line_height(relative(1.5)).text_color(th.text_3).child(note))).children(act).into_any_element()
    }
    fn say(&self, words: impl Into<SharedString>, bad: bool, cx: &App) -> AnyElement { let th = t(cx); div().text_size(px(12.5)).line_height(relative(1.5)).text_color(if bad { th.danger } else { th.text_3 }).child(words.into()).into_any_element() }
    /// The rows on the Settings page.
    pub fn rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let th = t(cx); let quiet = |id: &'static str, word: &'static str| button(id, word, false, false, cx).bg(th.raised); let mut out = vec![];
        let a = quiet("move-export", "Export settings").on_click(cx.listener(|s, _, w, cx| s.start_export(w, cx))).into_any_element(); let b = quiet("move-import", "Import settings").on_click(cx.listener(|s, _, w, cx| { s.error.clear(); pick_path(true, w, cx, |s: &mut Self, p, w, cx| s.open(p.to_string_lossy().into_owned(), w, cx)); })).into_any_element();
        out.push(self.line("Export settings".into_any_element(), "Agents, teams, skills, memory, servers, connectors and project settings in one file. Passwords and keys are locked with a password you choose.".into_any_element(), Some(a), 16., cx));
        out.push(self.line("Import settings".into_any_element(), "Open a settings file from your other computer, on Windows, macOS or Linux.".into_any_element(), Some(b), 16., cx));
        if self.left.is_object() {
            let from = if g(&self.left, "fromHost").is_empty() { "another computer".into() } else { g(&self.left, "fromHost") };
            let c = row().gap(px(8.)).child(quiet("move-list", "Open list").on_click(cx.listener(|s, _, w, cx| { s.load(w, cx); s.sheet = Some(Sheet::Left); cx.notify(); }))).child(button("move-done", "Done", false, false, cx).on_click(cx.listener(|s, _, w, cx| ask(&s.store, "move:dismiss", json!([]), w, cx, |s: &mut Self, _, _, _| s.left = Value::Null)))).into_any_element();
            out.push(self.line("Setup on this computer".into_any_element(), format!("Imported from {from}. What is left to install and sign in to.").into_any_element(), Some(c), 16., cx));
        }
        if !self.error.is_empty() { out.push(div().pt(px(10.)).child(self.say(self.error.clone(), true, cx)).into_any_element()); } out
    }
    fn folder_field(&self, now: String, hint: &'static str, about: &'static str, put: fn(&mut Self, String), cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let empty = now.is_empty(); let field = div().flex_1().min_w_0().h(px(34.)).px(px(13.)).flex().items_center().rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).text_size(px(13.)).when(empty, |d| d.text_color(th.text_3)).child(div().min_w_0().truncate().child(if empty { hint.to_string() } else { now }));
        col().gap(px(6.)).child(labeled("Projects folder", "(optional)", row().gap(px(8.)).child(field).child(button("mv-folder", "Choose", false, false, cx).bg(th.raised).on_click(cx.listener(move |_, _, w, cx| pick_path(false, w, cx, move |s: &mut Self, p, _, _| put(s, p.to_string_lossy().into_owned()))))).when(!empty, |d| d.child(button("mv-none", "Clear", false, false, cx).on_click(cx.listener(move |s, _, _, cx| { put(s, String::new()); cx.notify(); })))), cx)).child(div().text_size(px(12.)).line_height(relative(1.5)).text_color(th.text_3).child(about)).into_any_element()
    }
    /// The small window that is open, if any.
    pub fn sheet(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let th = t(cx); let me = cx.entity().downgrade(); let shut: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |w, cx| { let _ = me.update(cx, |s, cx| s.close(w, cx)); }); let lead = |x: String| div().text_size(px(13.)).line_height(relative(1.5)).text_color(th.text_2).child(x);
        let no = |word: &'static str, main: bool, cx: &mut Context<Self>| button("mv-close", word, main, false, cx).on_click(cx.listener(|s, _, w, cx| s.close(w, cx))); let foot = || row().justify_end().gap(px(8.)); let field = |name: &'static str, e: &Entity<InputState>, cx: &App| labeled(name, "", input_box(e, cx), cx);
        Some(match self.sheet.as_ref()? {
            Sheet::Out { done: Some(d) } => {
                let f = g(d, "file"); let f2 = f.clone(); let body = col().gap(px(12.)).child(lead("Copy the file to the other computer and open Settings > Import settings there.".into())).child(mono(f, 12., cx).px(px(12.)).py(px(9.)).rounded(px(12.)).bg(th.bg).text_color(th.text_2)).child(self.say("You need the password to import it. Without it, saved passwords and keys cannot be opened.", false, cx));
                let foot = foot().child(button("mv-show", "Show in folder", false, false, cx).on_click(move |_, _, cx| cx.reveal_path(std::path::Path::new(&f2)))).child(no("Close", true, cx)); modal("move-out-done", "Settings exported".into(), 460., body.into_any_element(), foot.into_any_element(), shut, window, cx)
            }
            Sheet::Out { .. } => {
                let mut body = col().gap(px(14.)).child(lead("Choose a password. It locks the saved passwords, tokens and keys in the file.".into())).child(field("Password", &self.pw, cx)).child(field("Password again", &self.again, cx))
                    .child(self.folder_field(self.root.clone(), "No folder", "Git projects in it are listed in the file, so the other computer can clone them. Project files are not copied.", |s, p| { s.root = p; s.repos = None; }, cx)); let mut late = vec![];
                if let Some(l) = &self.repos {
                    let local = l.iter().filter(|r| yes(r, "local")).count(); body = body.child(self.say(if l.is_empty() { "No git projects found in this folder.".to_string() } else { format!("{} to clone{}.", plural(l.len() - local, "project", ""), if local > 0 { format!(", {local} local only") } else { String::new() }) }, false, cx));
                    late = l.iter().filter_map(|r| behind(r).map(|w| (g(r, "path"), w))).collect();
                    if !late.is_empty() { body = body.child(col().gap(px(6.)).px(px(14.)).py(px(12.)).rounded(px(14.)).border_1().border_color(th.line_strong).text_size(px(12.5)).child(div().font_weight(FontWeight::SEMIBOLD).child(crate::lang::literal("These have changes that are not on GitHub yet"))).children(late.iter().map(|(p, w)| row().gap(px(8.)).child(mono(p.clone(), 12., cx)).child(div().text_color(th.text_2).child(w.clone())))).child(div().text_color(th.text_3).child(crate::lang::literal("Commit and push them first, or export anyway.")))); }
                }
                body = body.child(self.say("Not in the file: provider sign-ins, custom tools, ComfyUI and Blender paths, open tabs. The setup list on the new computer shows them.", false, cx)); if !self.note.is_empty() { body = body.child(self.say(self.note.clone(), true, cx)); }
                let off = self.busy || self.pw.read(cx).value().is_empty(); let word = if self.busy { if !self.root.is_empty() && self.repos.is_none() { "Checking projects…" } else { "Exporting…" } } else if late.is_empty() { "Export" } else { "Export anyway" };
                let foot = foot().child(no("Cancel", false, cx)).child(button("mv-go", word, true, off, cx).when(!off, |d| d.on_click(cx.listener(|s, _, w, cx| s.export(w, cx))))); modal("move-out", "Export settings".into(), 460., body.into_any_element(), foot.into_any_element(), shut, window, cx)
            }
            Sheet::In { file } => {
                let c = &file["contents"]; let from = if g(file, "fromHost").is_empty() { "another computer".into() } else { g(file, "fromHost") }; let repos = count(c, "repos"); let on = self.clone;
                let mut body = col().gap(px(14.)).child(lead(format!("From {from} ({}), {}.", os(&g(file, "fromOs")), g(file, "created").get(..10).unwrap_or("")))).child(div().text_size(px(13.)).line_height(relative(1.5)).child(holds(c))).child(field("Password", &self.pw, cx));
                if repos > 0 { body = body.child(self.line(format!("Clone projects ({repos})").into_any_element(), "From GitHub into the projects folder, after the import. You choose which ones in the setup list.".into_any_element(), Some(switch("mv-clone", "Clone projects", on, cx).on_click(cx.listener(move |s, _, _, cx| { s.clone = !on; cx.notify(); })).into_any_element()), 8., cx)); }
                if repos > 0 || count(c, "projects") > 0 { body = body.child(self.folder_field(self.folder.clone(), "For example ~/Kodlar", "Projects with a folder of the same name there get their settings now. The rest wait until you open their folder in Dispatch.", |s, p| s.folder = p, cx)); }
                if file["sameOs"] == json!(false) { body = body.child(self.say(format!("Made on {}: terminal, microphone and voice shortcut stay as they are on this computer.", os(&g(file, "fromOs"))), false, cx)); }
                body = body.child(self.say("Items with the same name are replaced. The old file is kept next to it as .bak.", false, cx)); if !self.note.is_empty() { body = body.child(self.say(self.note.clone(), true, cx)); }
                let off = self.busy || self.pw.read(cx).value().is_empty(); let foot = foot().child(no("Cancel", false, cx)).child(button("mv-take", if self.busy { "Importing…" } else { "Import" }, true, off, cx).when(!off, |d| d.on_click(cx.listener(|s, _, w, cx| s.import(w, cx)))));
                modal("move-in", "Import settings".into(), 560., body.into_any_element(), foot.into_any_element(), shut, window, cx)
            }
            Sheet::Left => { let body = if self.left.is_object() { self.left_list(cx) } else { self.say("Checking this computer…", false, cx) }; let foot = foot().child(no("Close", true, cx)); modal("move-left", "Setup on this computer".into(), 720., body, foot.into_any_element(), shut, window, cx) }
        })
    }
    fn leave(&self, n: usize, page: &'static str, word: &'static str, main: bool, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); row().id(("mv-leave", n)).control(word).h(px(32.)).px(px(14.)).flex_none().rounded_full().cursor_pointer().text_size(px(13.)).font_weight(FontWeight::MEDIUM).map(|d| if main { d.bg(th.primary).text_color(th.on_primary).hover(|s| s.opacity(0.88)) } else { d.bg(th.raised).text_color(th.text_2).soft(th.hover) }).child(div().relative().child(word)).on_click(cx.listener(move |s, _, w, cx| { s.close(w, cx); cx.emit(Ask::Go(page)); })).into_any_element()
    }
    fn left_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let l = &self.left; let here = g(l, "os"); let from = if g(l, "fromHost").is_empty() { "another computer".into() } else { g(l, "fromHost") }; let font = th.fonts.display.clone(); let head = |x: &'static str| div().font_family(font.clone()).font_weight(FontWeight::BOLD).text_size(px(17.)).mt(px(16.)).mb(px(4.)).child(x.to_uppercase()).into_any_element(); let plain = |x: String| x.into_any_element();
        let mut out = vec![div().text_size(px(13.)).line_height(relative(1.5)).text_color(th.text_2).child(format!("Settings from {from} are in. These need you on this computer.")).into_any_element(), head("Agent CLIs")]; let providers = list(l, "providers"); let mut n = 0; let mut id = || { n += 1; n };
        let gone: Vec<&Value> = providers.iter().filter(|p| !yes(p, "installed")).collect(); if gone.is_empty() { out.push(self.say("Every agent CLI is installed.", false, cx)); }
        for p in gone { let cmd = g(p, "install"); let k = id(); let c = cmd.clone(); let act = row().gap(px(6.)).child(round(("mv-copy", k), "copy", "Copy the command", cx).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(c.clone())))).child(self.leave(k, "providers", "Install", true, cx)).into_any_element(); out.push(self.line(plain(g(p, "name")), col().child(crate::lang::literal("Not installed.")).child(mono(cmd, 12., cx)).into_any_element(), Some(act), 10., cx)); }
        out.push(head("Sign in")); out.push(self.say("Provider sign-ins are not moved. Sign in once on this computer.", false, cx));
        for p in providers.iter().filter(|p| yes(p, "installed") && g(p, "auth") != "signed-in") { let b = self.leave(id(), "providers", "Sign in", false, cx); out.push(self.line(plain(g(p, "name")), "Not signed in.".into_any_element(), Some(b), 10., cx)); }
        let (tools, custom) = (list(&l["notMoved"], "tools"), words(&l["notMoved"], "customTools")); let add: Vec<Value> = list(l, "repoTools").into_iter().filter(|x| g(x, "status") != "added").collect(); if !(tools.is_empty() && custom.is_empty() && add.is_empty()) { out.push(head("Tools to add again")); }
        for x in &tools { let can = can_have(&here, &g(x, "id")); let b = can.then(|| self.leave(id(), "extensions", "Open Tools", false, cx)); out.push(self.line(plain(g(x, "name")), if can { "Set it up again in Tools." } else { "Not available on this computer yet." }.into_any_element(), b, 10., cx)); }
        for x in custom { let b = self.leave(id(), "extensions", "Open Tools", false, cx); out.push(self.line(plain(x), "Custom tool. Add it again in Tools.".into_any_element(), Some(b), 10., cx)); }
        for x in &add { let b = self.leave(id(), "extensions", "Open Tools", false, cx); let w = if g(x, "status") == "manual" { "Runs a program of the old computer. Add it again in Tools.".to_string() } else { format!("Added when {} is cloned. Or add it in Tools.", g(x, "repo")) }; let cmd = g(x, "command"); out.push(self.line(plain(g(x, "name")), col().child(w).when(!cmd.is_empty(), |d| d.child(mono(format!("Old command: {cmd}"), 12., cx))).into_any_element(), Some(b), 10., cx)); }
        let (came, wait) = (list(&l["projects"], "imported"), words(l, "pending")); if !(came.is_empty() && wait.is_empty()) { out.push(head("Projects")); }
        for p in &came { out.push(self.line(plain(g(p, "name")), plain(format!("Imported to {}", g(p, "path"))), None, 10., cx)); } for p in wait { let w = format!("Waiting for its folder. Open a folder named {p} in Dispatch and its settings are applied."); out.push(self.line(plain(p), plain(w), None, 10., cx)); }
        let repos = list(&l["repos"], "list"); if !repos.is_empty() { out.extend(self.clones(&repos, cx)); }
        let lost = count(l, "lostSecrets"); if lost > 0 { out.push(self.say(format!("{} could not be read on the old computer. Enter {} again.", plural(lost, "saved password", ""), if lost == 1 { "it" } else { "them" }), false, cx)); }
        out.push(div().pt(px(12.)).child(self.say("Restart Dispatch once so Telegram and open connections pick up the new settings.", false, cx)).into_any_element()); col().children(out).into_any_element()
    }
    fn clones(&self, repos: &[Value], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let th = t(cx); let git = self.left["git"] != json!(false); let busy = self.cloning; let root = self.to.clone(); let mut out = vec![display("Projects to clone", 17., cx).mt(px(16.)).mb(px(4.)).into_any_element()];
        let b = button("mv-root", "Choose", false, busy, cx).when(!busy, |d| d.bg(th.raised).on_click(cx.listener(|_, _, w, cx| pick_path(false, w, cx, |s: &mut Self, p, _, _| s.to = p.to_string_lossy().into_owned())))).into_any_element(); out.push(self.line("Projects folder".into_any_element(), if root.is_empty() { "Choose where your projects go on this computer.".into_any_element() } else { root.clone().into_any_element() }, Some(b), 10., cx));
        let far: Vec<String> = repos.iter().filter(|r| !yes(r, "local")).map(|r| g(r, "path")).collect();
        if !far.is_empty() { for (i, r) in repos.iter().enumerate() {
            let p = g(r, "path"); let s = self.rows.get(&p); let state = s.map(|s| g(s, "status")).unwrap_or_default(); let bad = state == "failed"; let local = yes(r, "local");
            let text = if local { "Local only: it has no remote. Copy it yourself.".to_string() } else { match state.as_str() { "" => g(r, "url"), "here" => { let at = s.map(|s| g(s, "at")).unwrap_or_default(); if at.is_empty() { "Already here".into() } else { format!("Already at {at}") } } "failed" => { let s = s.unwrap_or(&Value::Null); if yes(s, "auth") { "Sign in to GitHub: run gh auth login, then try again.".into() } else if g(s, "error").is_empty() { "Failed".into() } else { g(s, "error") } } "waiting" => "Waiting".into(), "cloning" => "Cloning…".into(), "done" => "Done".into(), "exists" => "Folder exists, skipped".into(), x => x.into() } };
            let on = self.picked.contains(&p); let fixed = busy || self.settled(&p); let (p1, p2) = (p.clone(), p.clone()); let mut act = row().gap(px(8.));
            if bad && git && !root.is_empty() && !busy { act = act.child(row().id(("mv-again", i)).control("Retry").h(px(30.)).px(px(12.)).rounded_full().cursor_pointer().text_size(px(13.)).text_color(th.text_2).soft(th.hover).child(div().relative().child(tr("Retry"))).on_click(cx.listener(move |s, _, w, cx| s.clone_some(vec![p1.clone()], w, cx)))); }
            if !local { act = act.child(switch(("mv-repo", i), format!("Clone {p}"), on, cx).when(fixed, |d| d.opacity(0.4)).when(!fixed, |d| d.on_click(cx.listener(move |s, _, _, cx| { if on { s.picked.remove(&p2); } else { s.picked.insert(p2.clone()); } cx.notify(); })))); }
            let branch = g(r, "branch"); let title = row().gap(px(6.)).child(p).when(!branch.is_empty(), |d| d.child(div().text_color(th.text_3).font_weight(FontWeight::NORMAL).child(format!("· {branch}")))).into_any_element(); out.push(self.line(title, div().when(bad, |d| d.text_color(th.danger)).child(text).into_any_element(), Some(act.into_any_element()), 10., cx));
        } }
        if !git { out.push(self.line("Install git first".into_any_element(), if g(&self.left, "os") == "darwin" { "Run xcode-select --install in Terminal, then open this list again." } else { "Install git, then open this list again." }.into_any_element(), None, 10., cx)); }
        else if !far.is_empty() { let off = busy || root.is_empty() || self.picked.is_empty(); let word = if busy { "Cloning…".to_string() } else { format!("Clone selected ({})", self.picked.len()) }; out.push(row().gap(px(12.)).py(px(10.)).child(button("mv-clones", word, true, off, cx).when(!off, |d| d.on_click(cx.listener(move |s, _, w, cx| { let l = far.iter().filter(|p| s.picked.contains(*p)).cloned().collect(); s.clone_some(l, w, cx); })))).child(div().flex_1().min_w_0().child(self.say("Uses your git sign-in on this computer (GitHub CLI, SSH key or credential manager).", false, cx))).into_any_element()); }
        if !self.clone_error.is_empty() { out.push(self.say(self.clone_error.clone(), true, cx)); } out
    }
}

/// Its rows sit on the Settings page; the windows come over everything.
impl Render for Moving {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { let rows = self.rows(cx); col().children(rows).children(self.sheet(window, cx)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn a_file_in_words() { assert_eq!(holds(&json!({ "agents": 2, "vpns": 1, "telegram": true, "projects": ["a"] })), "2 agents, 1 VPN, Telegram. Settings for 1 project."); assert_eq!(holds(&json!({})), "General settings."); }
    #[::core::prelude::v1::test]
    fn unfinished_work() { assert_eq!(behind(&json!({ "dirty": true, "unpushed": 2 })).as_deref(), Some("uncommitted changes, not pushed")); assert_eq!(behind(&json!({ "local": true, "unpushed": true })).as_deref(), Some("no remote")); assert!(behind(&json!({ "dirty": false })).is_none()); assert!(!can_have("linux", "comfyui")); }
}
