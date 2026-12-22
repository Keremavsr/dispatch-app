//! Settings: one group per subject, its name on the left, its rows on the right.
use super::{kit::*, overlay::{Ask, Confirm, select}}; use gpui_kit::base::TestSupportExt as _;
use crate::{model::Store, motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::input::{Input, InputEvent, InputState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::rc::Rc;

pub struct Settings { pub remote: Entity<super::remote::Remote>, store: Entity<Store>, skip: Entity<InputState>, cwd: Entity<InputState>, program: Entity<InputState>, args: Entity<InputState>, budget: Entity<InputState>, vault: [Entity<InputState>; 4], plan: Option<String>, vault_note: String, mics: Vec<String>, test: Option<crate::mic::Mic>, levels: Vec<f32>, keys: FocusHandle, waits: bool, odd: bool, moving: Entity<super::moving::Moving>, filled: bool, scroll: ScrollHandle, _subs: Vec<Subscription> }
macro_rules! localized {
    ($en:literal, $tr:literal $(, $value:expr)* $(,)?) => {
        if crate::lang::turkish() { format!($tr $(, $value)*) } else { format!($en $(, $value)*) }
    }
}
impl EventEmitter<Ask> for Settings {}
fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
const DELEGATION: [(&str, &str); 3] = [("balanced", "Balanced: small jobs itself"), ("solo", "Boss works alone"), ("team", "Delegate freely")];
const LANGS: [(&str, &str); 3] = [("tr", "Turkish"), ("en", "English"), ("auto", "Detect automatically")];
const MEMORY: [(&str, &str, &str); 8] = [
    ("projectEnabled", "Project memory", "Facts about this workspace, stored in .dispatch/memory/project.jsonl"),
    ("globalEnabled", "Global memory", "Facts true in every workspace, such as your preferences"),
    ("includeGlobal", "Use global memory in this workspace", "Turn off to keep this workspace separate"),
    ("autoInject", "Give the boss the index at start", "Names and one-line summaries; the boss searches for the rest"),
    ("bossCanWrite", "Boss can write", "Off makes memory read-only for the boss"),
    ("askBeforeSave", "Ask before saving", "The boss suggests each change in a popup; nothing is saved until you press Save"),
    ("askOnlyImportant", "Ask only about important changes", "With the vault on, routine notes are saved at once and can be undone on the Memory page. Main rules, removals and readings of you still wait for you"),
    ("disableProviderMemory", "Turn off Claude's own memory for the boss", "So facts are kept in one place you can see"),
];
const KEYS: [(&str, &str); 13] = [("Search agents and views", "Ctrl K"), ("Switch chat and terminal", "Ctrl T"), ("Overview", "Ctrl O"), ("Toggle side panel", "Ctrl B"), ("Files and editor", "Ctrl E"), ("Quick open file (editor open)", "Ctrl P"), ("Search in files (editor open)", "Ctrl Shift F"), ("Zoom in, out, back to 100%", "Ctrl + / Ctrl - / Ctrl 0"), ("New chat", "Ctrl N"), ("Terminal in this folder", "Ctrl `"), ("Jump to agent 1-9", "Ctrl 1-9"), ("New line in a message", "Shift Enter"), ("Close Dispatch", "Ctrl Q")];

/// A pressed key as the recorder names it; None for a key that cannot be a shortcut.
pub fn accelerator(k: &Keystroke) -> Option<String> {
    let key = match k.key.as_str() { "space" => "Space", "tab" => "Tab", "backspace" => "Backspace", "delete" => "Delete", "insert" => "Insert", "enter" => "Return", "up" => "Up", "down" => "Down", "left" => "Left", "right" => "Right", "home" => "Home", "end" => "End", "pageup" => "PageUp", "pagedown" => "PageDown",
        x if x.len() == 1 && (x.as_bytes()[0].is_ascii_alphanumeric() || "-=[];',./\\`".contains(x)) => return Some(with(k, &x.to_uppercase())),
        x if x.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| (1..=24).contains(&n)) => return Some(with(k, &x.to_uppercase())), _ => return None };
    Some(with(k, key))
}
fn with(k: &Keystroke, key: &str) -> String { let m = k.modifiers; [(m.control, "Control+"), (m.alt, "Alt+"), (m.shift, "Shift+"), (m.platform, "Super+")].iter().filter(|x| x.0).map(|x| x.1).collect::<String>() + key }
fn pretty(k: &str) -> String { k.replace("Control", "Ctrl").replace("Super", if cfg!(target_os = "macos") { "Cmd" } else { "Win" }).replace("Alt", if cfg!(target_os = "macos") { "Option" } else { "Alt" }).replace("Return", "Enter").split('+').collect::<Vec<_>>().join(" + ") }

/// Why a folder is skipped, in words.
pub fn reason(r: &str) -> String {
    match r { "always" => "always skipped".into(), "gitignore" => "in .gitignore".into(), "user" => "your rule".into(), r => r.strip_prefix("marker:").map(|f| localized!("build output ({f})", "derleme çıktısı ({f})")).unwrap_or_else(|| r.into()) }
}
fn fixed(path: &str) -> bool { matches!(path.rsplit('/').next().unwrap_or("").to_lowercase().as_str(), ".git" | ".dispatch") }

impl Settings {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut field = |hint: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(crate::lang::literal(hint)));
        let (skip, cwd, program, args, budget) = (field("Folder name or path (e.g. build, apps/web/dist)"), field("Project folder"), field("Path to the program"), field("Arguments, e.g. --login -i"), field("1500"));
        let vault = [field("C:\\Users\\you\\Beyin"), field("not mapped"), field("3000"), field("800")];
        let mut subs = vec![cx.observe_in(&store, window, |s: &mut Self, _, w, cx| { s.fill(w, cx); cx.notify(); }), cx.observe(&skip, |_, _, cx| cx.notify())];
        subs.push(cx.subscribe_in(&skip, window, |s: &mut Self, _, e: &InputEvent, w, cx| if matches!(e, InputEvent::PressEnter { .. }) { s.add_skip(w, cx) }));
        for (e, key) in [(&cwd, "terminalCwd"), (&program, "terminalPath"), (&args, "terminalArgs")] {
            subs.push(cx.subscribe(e, move |s: &mut Self, i, e: &InputEvent, cx| if matches!(e, InputEvent::Blur | InputEvent::PressEnter { .. }) { let v = i.read(cx).value().to_string(); s.set(json!({ key: v }), cx) }));
        }
        subs.push(cx.subscribe(&budget, |s: &mut Self, i, e: &InputEvent, cx| if matches!(e, InputEvent::Blur | InputEvent::PressEnter { .. }) && let Ok(n) = i.read(cx).value().trim().parse::<u32>() { s.memory(json!({ "budgetTokens": n.min(20_000) }), cx) }));
        let remote = { let s = store.clone(); cx.new(|cx| super::remote::Remote::new(s, window, cx)) }; subs.push(cx.subscribe(&remote, |_, _, e: &Ask, cx| cx.emit(e.clone()))); subs.push(cx.observe(&remote, |_, _, cx| cx.notify()));
        let moving = { let s = store.clone(); cx.new(|cx| super::moving::Moving::new(s, window, cx)) }; subs.push(cx.subscribe(&moving, |_, _, e: &Ask, cx| cx.emit(e.clone())));
        for (n, key) in ["vaultPath", "vaultProject", "vaultBudgetTokens", "sharedBudgetTokens"].into_iter().enumerate() {
            subs.push(cx.subscribe(&vault[n], move |s: &mut Self, i, e: &InputEvent, cx| match e { InputEvent::Blur | InputEvent::PressEnter { .. } => { let v = i.read(cx).value().trim().to_string(); if n < 2 { s.memory(json!({ key: v }), cx) } else if let Ok(v) = v.parse::<u32>() { s.memory(json!({ key: v.min(20_000) }), cx) } } _ => cx.notify() }));
        }
        Self {  remote,vault, plan: None, vault_note: String::new(), mics: vec![], test: None, levels: vec![], keys: cx.focus_handle(), waits: false, odd: false, store, skip, cwd, program, args, budget, moving, filled: false, scroll: ScrollHandle::new(), _subs: subs }
    }
    /// The settings of another computer, opened from a file.
    pub fn take_file(&mut self, file: String, window: &mut Window, cx: &mut Context<Self>) { self.moving.update(cx, |m, cx| m.open(file, window, cx)); }
    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remote.update(cx, |r, cx| r.show(true, window, cx));
        self.moving.update(cx, |m, cx| m.load(window, cx)); self.test = None;
        let find = cx.background_spawn(async { crate::mic::names() }); cx.spawn(async move |this, cx| { let l = find.await; let _ = this.update(cx, |s, cx| { s.mics = l; cx.notify(); }); }).detach();
        self.filled = false;
        self.store.update(cx, |s, cx| for c in ["ui:get", "indexing:get", "terminal:shells", "voice:status", "memory:get"] { s.load_page(c, cx) });
    }
    fn page(&self, c: &str, cx: &App) -> Value { self.store.read(cx).pages.get(c).and_then(|r| r.as_ref().ok()).cloned().unwrap_or(Value::Null) }
    fn fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filled { return }
        let (ui, mem) = (self.page("ui:get", cx), self.page("memory:get", cx));
        if ui.is_null() || mem.is_null() { return }
        self.filled = true;
        let m = &mem["settings"]; let n = |k: &str| m[k].as_u64().map(|n| n.to_string()).unwrap_or_default();
        for (e, v) in self.vault.iter().zip([g(m, "vaultPath"), g(m, "vaultProject"), n("vaultBudgetTokens"), n("sharedBudgetTokens")]) { e.update(cx, |i, cx| i.set_value(v, window, cx)); }
        for (e, v) in [(&self.cwd, g(&ui, "terminalCwd")), (&self.program, g(&ui, "terminalPath")), (&self.args, g(&ui, "terminalArgs")), (&self.budget, mem["settings"]["budgetTokens"].to_string())] { e.update(cx, |i, cx| i.set_value(v, window, cx)); }
    }
    /// Shown at once, then saved; what the core answers is what counts.
    /// While it waits for a key the old shortcut is off, so pressing that one is not taken as "record".
    fn hear(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.waits == on { return } self.waits = on; self.store.update(cx, |s, cx| s.call("voice:capture", json!([on]), cx, |s, _, cx| s.load_page("voice:status", cx))); cx.notify();
    }
    fn heard_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        if !self.waits { return } cx.stop_propagation(); if e.keystroke.key == "escape" { return self.hear(false, cx) }
        match accelerator(&e.keystroke) { Some(k) => { self.odd = false; self.set(json!({ "voiceShortcut": k }), cx); self.hear(false, cx); } None => { self.odd = true; cx.notify(); } }
    }
    fn shortcut(&self, v: &Value, cx: &mut Context<Self>) -> AnyElement {
        const USUAL: &str = "Control+Alt+Space"; let th = t(cx); let now = if g(v, "shortcut").is_empty() { USUAL.to_string() } else { g(v, "shortcut") }; let waits = self.waits; let single = !now.contains('+') && (now.chars().count() == 1 || ["Space", "Tab", "Backspace", "Delete", "Return", "Up", "Down", "Left", "Right"].contains(&now.as_str()));
        let words = if self.odd { "That key cannot be a shortcut. Try another one.".to_string() } else if waits { "Press the key or combination you want. Esc cancels.".into() } else if v["shortcutOk"] == json!(false) { localized!("Another app already uses {}. Pick a different key.", "{} başka bir uygulamada kullanılıyor. Başka bir tuş seç.", pretty(&now)) } else if single { "Works everywhere, also when Dispatch is not in front. In other apps this key no longer types its own character.".into() } else { "Works everywhere, also when Dispatch is not in front: press to start, press again to insert the text.".into() };
        let key = button("voice-key", if waits { "Press a key".into() } else { pretty(&now) }, waits, false, cx).when(!waits, |b| b.bg(th.raised)).on_click(cx.listener(|s, _, w, cx| { s.odd = false; let on = !s.waits; if on { w.focus(&s.keys.clone(), cx); } s.hear(on, cx); }));
        let c = row().gap(px(8.)).track_focus(&self.keys).on_key_down(cx.listener(|s, e: &KeyDownEvent, _, cx| s.heard_key(e, cx))).child(key).when(now != USUAL && !waits, |d| d.child(button("voice-reset", "Reset", false, false, cx).on_click(cx.listener(|s, _, _, cx| s.set(json!({ "voiceShortcut": USUAL }), cx))))).into_any_element();
        self.line("Shortcut", &words, c, cx)
    }
    fn set(&mut self, patch: Value, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            if let (Some(Ok(v)), Some(p)) = (s.pages.get_mut("ui:get"), patch.as_object()) { for (k, x) in p { v[k] = x.clone(); } }
            s.prefer(patch.clone(), cx);
            let refresh=patch["usageTracking"]==true;
            s.call("ui:set", json!([patch]), cx, move |s, _, cx| { if refresh{s.act("usage:refresh",json!([]),cx);} s.load_page("ui:get", cx); s.load_page("voice:status", cx); });
            cx.notify();
        });
    }
    fn route(&mut self, patch: Value, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| s.call("routing:set", json!([patch]), cx, |s, v, cx| {
            s.pages.insert("routing:get".into(), Ok(v));
            cx.notify();
        }));
    }
    fn memory(&mut self, patch: Value, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            if let (Some(Ok(v)), Some(p)) = (s.pages.get_mut("memory:get"), patch.as_object()) { for (k, x) in p { v["settings"][k] = x.clone(); } }
            s.call("memory:settings", json!([patch]), cx, |s, _, cx| s.load_page("memory:get", cx));
            cx.notify();
        });
    }
    /// The microphone is open while the level shows, and closes with Stop or when another page opens.
    fn listen(&mut self, name: String, cx: &mut Context<Self>) {
        self.test = None; self.levels.clear(); let open = cx.background_spawn(async move { crate::mic::Mic::open(&name) });
        cx.spawn(async move |this, cx| { match open.await {
            Ok(m) => { let _ = this.update(cx, |s, cx| { s.test = Some(m); cx.notify(); }); loop { cx.background_executor().timer(std::time::Duration::from_millis(50)).await; let on = this.update(cx, |s, cx| { let Some(m) = &s.test else { return false }; let v = m.level(); s.levels.push(v); if s.levels.len() > 48 { s.levels.remove(0); } cx.notify(); true }); if !matches!(on, Ok(true)) { break } } }
            Err(e) => { let _ = this.update(cx, |s, cx| s.store.update(cx, |s, cx| { s.error = Some(localized!("Microphone: {e}", "Mikrofon hatası: {e}")); cx.notify(); })); }
        } }).detach();
    }
    pub fn quiet(&mut self) { self.test = None; }
    fn vault_call(&mut self, channel: &'static str, args: Value, cx: &mut Context<Self>, done: impl FnOnce(&mut Self, Value) + 'static) {
        let Some(core) = self.store.read(cx).core.clone() else { return }; let job = cx.background_spawn(async move { core.invoke(channel, args) });
        cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| { match r { Ok(v) => done(s, v), Err(e) => s.store.update(cx, |s, cx| { s.error = Some(e.to_string()); cx.notify(); }) } s.store.update(cx, |s, cx| s.load_page("memory:get", cx)); cx.notify(); }); }).detach();
    }
    pub fn vault_apply(&mut self, cx: &mut Context<Self>) { let p = self.vault[0].read(cx).value().to_string(); self.vault_call("memory:vault-apply", json!([p]), cx, |s, v| { s.plan = None; s.vault_note = localized!("Done. Backup and undo list: {}", "Tamamlandı. Yedek ve geri alma listesi: {}", g(&v, "manifest")); }); }
    pub fn vault_undo(&mut self, cx: &mut Context<Self>) { self.vault_call("memory:vault-rollback", json!([]), cx, |s, _| s.vault_note = "Undone.".into()); }
    fn vault_rows(&self, m: &Value, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let th = t(cx); let data = self.page("memory:get", cx); let v = data["vault"].clone(); let path = self.vault[0].read(cx).value().trim().to_string(); let tokens = |e: &Entity<InputState>, s: &Self, cx: &App| row().gap(px(8.)).child(s.text(e, 96., cx)).child(div().text_size(px(13.)).text_color(th.text_2).child(tr("tokens"))).into_any_element();
        let one = if v.is_null() { "The boss reads and writes the vault instead of this workspace's memory file.".to_string() } else { localized!("{} notes, {} projects. {}", "{} not, {} proje. {}", v["notes"].as_u64().unwrap_or(0), v["projects"].as_array().map_or(0, |a| a.len()), if g(&v, "project").is_empty() { "This workspace is not mapped to a vault project yet.".into() } else { localized!("This workspace is \"{}\".", "Bu çalışma alanı “{}”.", g(&v, "project")) }) };
        let flip = |id: &'static str, name: &'static str, key: &'static str, on: bool, off: bool, cx: &mut Context<Self>| switch(id, name, on, cx).when(off, |d| d.opacity(0.4)).when(!off, |d| d.on_click(cx.listener(move |s, _, _, cx| s.memory(json!({ key: !on }), cx)))).into_any_element();
        let use_c = flip("vault-use", "Use one vault for every project", "vaultEnabled", m["vaultEnabled"] == json!(true), g(m, "vaultPath").is_empty(), cx); let safe_c = flip("vault-safe", "Refuse secrets", "secretFilter", m["secretFilter"] != json!(false), false, cx); let point_c = flip("vault-point", "Point CLAUDE.md and AGENTS.md at the vault", "instructionBlock", m["instructionBlock"] == json!(true), v.is_null(), cx);
        let undo = (!g(m, "vaultLastManifest").is_empty()).then(|| button("vault-undo", "Undo move", false, false, cx).on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::Confirm(Confirm { title: "Undo the move into the vault?".into(), text: "Folders go back where they were, with every change made since. Notes the move created and you edited later are kept in the vault's Arsiv folder.".into(), button: "Undo", danger: true, act: Rc::new(|s, _, cx| s.settings.update(cx, |p, cx| p.vault_undo(cx))) })))));
        let show = button("vault-plan", "Show plan", false, path.is_empty(), cx).bg(th.raised).when(!path.is_empty(), |b| b.on_click(cx.listener(move |s, _, _, cx| { s.vault_note.clear(); s.vault_call("memory:vault-plan", json!([path]), cx, |s, v| s.plan = Some(g(&v, "text"))); })));
        let move_c = row().gap(px(8.)).children(undo).child(show).into_any_element(); let (a, b) = (self.text(&self.vault[0], 300., cx), self.text(&self.vault[1], 300., cx)); let (c, d) = (tokens(&self.vault[2], self, cx), tokens(&self.vault[3], self, cx));
        let mut out = vec![div().pt(px(16.)).text_size(px(12.5)).line_height(relative(1.5)).text_color(th.text_3).child(crate::lang::literal("One folder of Markdown notes holds the memory of every project, and you can open it in Obsidian. Off keeps memory as it is.")).into_any_element(),
            self.line("Use one vault for every project", one, use_c, cx), self.line("Vault folder", "A folder outside your projects, for example Beyin in your home folder.", a, cx), self.line("This workspace in the vault", "Folder name under projeler/. Empty leaves the workspace unmapped: the boss sees only the main notes and other projects.", b, cx),
            self.line("Opening budget", "Most tokens of main and project notes the boss starts with. A cut part names its file.", c, cx), self.line("Lessons from other projects", "Most tokens for lessons and patterns other projects saved. 0 leaves them out.", d, cx),
            self.line("Refuse secrets", "A note, outcome or task that looks like a password, token or key is not written.", safe_c, cx), self.line("Point CLAUDE.md and AGENTS.md at the vault", "Adds a marked block with the vault paths to this workspace's files, for sessions outside Dispatch. Your own lines stay as they are.", point_c, cx),
            self.line("Move existing memory in", "Brain folders, Claude's global brain and Dispatch memory of your recent workspaces. See the plan first; nothing changes until you press Move.", move_c, cx)];
        if let Some(p) = &self.plan { out.push(col().py(px(14.)).gap(px(10.)).child(div().id("vault-text").max_h(px(320.)).overflow_y_scroll().p(px(14.)).rounded(px(12.)).bg(th.bg).child(mono(p.clone(), 12., cx).text_color(th.text_2))).child(row().gap(px(8.)).justify_end().child(button("vault-close", "Close", false, false, cx).on_click(cx.listener(|s, _, _, cx| { s.plan = None; cx.notify(); }))).child(button("vault-move", "Move", true, false, cx).on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::Confirm(Confirm { title: "Move your memory into the vault?".into(), text: "Everything is copied to a backup folder first. Old folders keep working through links, and Undo puts everything back.".into(), button: "Move", danger: false, act: Rc::new(|s, _, cx| s.settings.update(cx, |p, cx| p.vault_apply(cx))) })))))).into_any_element()); }
        if !self.vault_note.is_empty() { out.push(div().py(px(10.)).text_size(px(12.5)).text_color(th.text_2).child(self.vault_note.clone()).into_any_element()); } out
    }
    fn index(&mut self, change: impl FnOnce(&mut Vec<Value>, &mut Vec<Value>), cx: &mut Context<Self>) {
        let v = self.page("indexing:get", cx); let l = |k: &str| v[k].as_array().cloned().unwrap_or_default();
        let (mut skip, mut keep) = (l("skip"), l("keep")); change(&mut skip, &mut keep);
        self.store.update(cx, |s, cx| s.call("indexing:set", json!([{ "skip": skip, "keep": keep }]), cx, |s, v, _| { s.pages.insert("indexing:get".into(), Ok(v)); }));
    }
    fn add_skip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let v = self.skip.read(cx).value().trim().to_string(); if v.is_empty() { return }
        self.skip.update(cx, |i, cx| i.set_value("", window, cx)); self.index(|skip, _| skip.push(json!(v)), cx);
    }
    fn line(&self, title: impl Into<SharedString>, note: impl Into<SharedString>, control: AnyElement, cx: &App) -> AnyElement {
        let th = t(cx);
        row().gap(px(16.)).py(px(16.)).border_b_1().border_color(th.line)
            .child(col().flex_1().min_w_0().gap(px(2.)).child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(tr(title))).child(div().text_size(px(12.5)).line_height(relative(1.5)).text_color(th.text_3).child(tr(note))))
            .child(control).into_any_element()
    }
    fn text(&self, e: &Entity<InputState>, w: f32, cx: &App) -> AnyElement { let th = t(cx); div().w(px(w)).flex_none().px(px(4.)).rounded(px(12.)).bg(th.raised).text_size(px(13.)).child(Input::new(e).appearance(false).bordered(false)).into_any_element() }
    fn small(&self, id: usize, name: String, note: Option<String>, action: Option<&'static str>, act: impl Fn(&mut Self, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let (h, hi) = (th.hover, th.text);
        row().min_h(px(38.)).gap(px(12.)).border_b_1().border_color(th.line).child(mono(name, 12.5, cx).text_color(th.text))
            .when_some(note, |d, n| d.child(div().text_size(px(12.)).text_color(th.text_3).child(n))).child(div().flex_1())
            .when_some(action, |d, a| d.child(row().id(("idx", id)).control(a).h(px(28.)).px(px(12.)).rounded_full().cursor_pointer().text_size(px(12.5)).text_color(th.text_2).soft(h).hover(move |s| s.text_color(hi)).child(a).on_click(cx.listener(move |s, _, _, cx| act(s, cx))))).into_any_element()
    }
    fn indexing(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let th = t(cx); let v = self.page("indexing:get", cx); let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
        let title = |x: &'static str| div().pt(px(16.)).pb(px(4.)).text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(x).into_any_element();
        let mut out = vec![
            div().py(px(16.)).text_size(px(12.5)).line_height(relative(1.5)).text_color(th.text_3).child(tr("Dispatch watches and indexes your project's code so agents find things fast. Generated folders are skipped to keep the app smooth; the Files panel still shows them.")).into_any_element(),
            title("Skipped in this project"),
        ];
        let skipped = list("skipped");
        if skipped.is_empty() { out.push(div().text_size(px(12.5)).text_color(th.text_3).child(tr("No folders are skipped in this project.")).into_any_element()); }
        for (i, x) in skipped.iter().enumerate() {
            let p = g(x, "path"); let p2 = p.clone();
            out.push(self.small(i, p.clone(), Some(reason(&g(x, "reason"))), (!fixed(&p)).then_some("Watch it"), move |s, cx| { let p = p2.clone(); s.index(move |_, keep| keep.push(json!(p)), cx) }, cx));
        }
        let keep = list("keep");
        if !keep.is_empty() {
            out.push(title("Always watched"));
            for (i, x) in keep.into_iter().enumerate() { let x2 = x.clone(); out.push(self.small(1000 + i, x.as_str().unwrap_or("").into(), None, Some("Remove"), move |s, cx| { let x = x2.clone(); s.index(move |_, k| k.retain(|y| *y != x), cx) }, cx)); }
        }
        out.push(title("Also skip"));
        let off = self.skip.read(cx).value().trim().is_empty();
        out.push(row().gap(px(8.)).pb(px(8.)).child(div().flex_1().px(px(4.)).rounded(px(12.)).bg(th.raised).text_size(px(13.)).child(Input::new(&self.skip).appearance(false).bordered(false)))
            .child(button("idx-add", "Add", false, off, cx).bg(th.raised).on_click(cx.listener(|s, _, w, cx| s.add_skip(w, cx)))).into_any_element());
        for (i, x) in list("skip").into_iter().enumerate() { let x2 = x.clone(); out.push(self.small(2000 + i, x.as_str().unwrap_or("").into(), None, Some("Remove"), move |s, cx| { let x = x2.clone(); s.index(move |k, _| k.retain(|y| *y != x), cx) }, cx)); }
        out
    }
}
impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let ui = self.page("ui:get", cx); let project = self.store.read(cx).project.to_string_lossy().into_owned();
        let pairs = |l: &[(&str, &str)]| l.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let mut groups: Vec<(&'static str, Vec<AnyElement>)> = vec![];

        let change = button("set-workspace", "Change", false, false, cx).bg(th.raised).on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::Confirm(Confirm { title: "Switch workspace?".into(), text: "Current agents will stop.".into(), button: "Switch", danger: true, act: Rc::new(|s, _, cx| s.change_workspace(cx)) })))).into_any_element();
        let tongue = select("set-tongue", "Language", crate::lang::code().into(), pairs(&[("en", "English"), ("tr", "Türkçe")]), Some(300.), |_: &mut Self, v, _, cx| { crate::lang::set(&v); cx.refresh_windows(); }, cx);
        let notify = ui["notifyBossDone"] != json!(false);
        let notify_c = switch("set-notify", "Notify when the boss finishes", notify, cx).on_click(cx.listener(move |s, _, _, cx| s.set(json!({ "notifyBossDone": !notify }), cx))).into_any_element();
        groups.push(("General", vec![
            self.line("Workspace", project.clone(), change, cx),
            self.line("Language", "Interface language. Chats and agent replies are not translated.", tongue, cx),
            self.line("Notify when the boss finishes", "A system notification when the boss ends a turn while you are in another app or another tab. Click it to open that chat.", notify_c, cx),
        ]));

        let cfg = self.page("routing:get", cx);
        if !cfg.is_null() {
            let active = if cfg["auto"] == true { "auto" } else if cfg["hints"] == true { "hints" } else { "manual" };
            let choice = select("set-routing", "Model selection", active.into(),
                pairs(&[("manual","Manual"),("hints","Suggest only"),("auto","Automatic")]), Some(240.),
                |s: &mut Self, v, _, cx| s.route(json!({"auto":v=="auto","hints":v=="hints"}),cx), cx);
            let policy = select("set-policy", "Priority", g(&cfg,"mode"),
                pairs(&[("balanced","Balanced"),("economy","Save quota"),("maximum","Prioritize quality")]), Some(240.),
                |s: &mut Self, v, _, cx| s.route(json!({"mode":v}),cx), cx);
            let tracking = self.store.read(cx).prefs["usageTracking"] == true;
            let track = switch("set-tracking","Track my live usage",tracking,cx)
                .on_click(cx.listener(move |s,_,_,cx| s.set(json!({"usageTracking":!tracking}),cx))).into_any_element();
            let mut rows = vec![
                self.line("Model selection","Manual by default, and then nothing changes. Suggest only shows which model fits a new agent's task; Automatic picks it from how hard the task is and what is left of your Claude, Codex and Antigravity limits. The boss keeps its model. A model or provider you name, and custom providers, are never changed.",choice,cx),
                self.line("Priority","Balanced: the cheapest model that fits the task. Save quota: one step cheaper. Prioritize quality: the strongest model.",policy,cx),
            ];
            let mut coord = vec![];
            for (key,title,note) in [
                ("coordination","Task coordination","Off by default. For several agents coding at once: each claims the files it changes, can work in its own copy of the project, and the lead accepts or sends back the work. While it is off, agents get no extra instructions and none of it runs."),
                ("claude","Claude","Model selection may pick it."),
                ("codex","Codex","Model selection may pick it."),
                ("antigravity","Antigravity","Model selection may pick it. Its limits are read only when you refresh them, and stay valid until they reset."),
            ] {
                let on = if key == "coordination" { cfg[key] == true } else { cfg[key] != false };
                let control = switch(format!("set-route-{key}"),title,on,cx)
                    .on_click(cx.listener(move |s,_,_,cx| s.route(json!({(key):!on}),cx))).into_any_element();
                if key == "coordination" { coord.push(self.line(title,note,control,cx)); } else { rows.push(self.line(title,note,control,cx)); }
            }
            if let Some(g) = groups.last_mut() { g.1.push(self.line("Track my live usage","Shows how much of each plan is left, in the top bar. Off, the limits read 0%. Model selection needs it too.",track,cx)); }
            groups.push(("Model routing",rows));
            groups.push(("Task coordination",coord));
        }

        let d = if g(&ui, "bossDelegation").is_empty() { "balanced".into() } else { g(&ui, "bossDelegation") };
        let theme = select("set-theme", "Theme", "courier".into(), pairs(&[("courier", "Courier (default)")]), Some(300.), |_: &mut Self, _, _, _| {}, cx);
        let who = select("set-delegation", "Boss and sub-agents", d, pairs(&DELEGATION), Some(300.), |s: &mut Self, v, _, cx| s.set(json!({ "bossDelegation": v }), cx), cx);
        let z = crate::zoom::now(); let step = |id: &'static str, sign: &'static str, name: &'static str, dir: i32, off: bool, cx: &mut Context<Self>| named(id, name, sign.into(), false, off, cx).bg(th.raised).when(!off, |b| b.on_click(cx.listener(move |s, _, _, cx| s.store.update(cx, |s, cx| s.zoom(dir, cx)))));
        let zoom_c = row().gap(px(8.)).child(step("zoom-out", "-", "Zoom out", -1, z == 70, cx)).child(div().id("zoom-now").role(Role::Label).aria_label(format!("{z}%")).test_support().w(px(48.)).text_center().text_size(px(13.)).child(format!("{z}%"))).child(step("zoom-in", "+", "Zoom in", 1, z == 200, cx)).child(step("zoom-reset", "Reset", "Reset zoom", 0, z == 100, cx)).into_any_element();
        let menu = if g(&ui, "navIcons").is_empty() { "mono".to_string() } else { g(&ui, "navIcons") };
        let menu_c = select("set-menu-icons", "Menu icons", menu.clone(), pairs(&[("mono", "Monochrome"), ("color", "Colored (Fluent)"), ("art", "Woodblock (Courier)")]), Some(300.), |s: &mut Self, v, _, cx| s.set(json!({ "navIcons": v }), cx), cx);
        let mut flip = |id: &'static str, name: &'static str, key: &'static str, cx: &mut Context<Self>| { let on = if key == "ideEditorOnFile" { ui[key] != json!(false) } else { ui[key] == json!(true) }; switch(id, name, on, cx).on_click(cx.listener(move |s, _, _, cx| s.set(json!({ key: !on }), cx))).into_any_element() };
        let rpc_c = flip("set-codex-rpc", "Codex App Server", "codexAppServer", cx);
        let first_c = flip("set-first-file", "Open the editor with the first file", "ideEditorOnFile", cx); let tree_c = flip("set-tree-button", "Button to hide the file tree", "ideTreeToggle", cx);
        groups.push(("Agents", vec![
            self.line("Codex App Server", "Experimental. Receive updates during a turn in ChatGPT chat mode. Applies on restart to auto-approved Codex bosses. Use terminal mode for interactive commands.", rpc_c, cx),
        ]));
        groups.push(("Appearance", vec![
            self.line("Theme", "Colors, fonts and icons of the whole app.", theme, cx),
            self.line("Zoom", "Size of everything in the window: chat, menus, editor and terminals. Ctrl + and Ctrl - anywhere, Ctrl 0 for 100%.", zoom_c, cx),
            self.line("Boss and sub-agents", "How readily the boss hands work to other agents. Applies when the boss starts, so open a new chat after changing it.", who, cx),
            self.line("Menu icons", if menu == "color" { "Colored icons from Fluent UI System Icons by Microsoft (MIT license, github.com/microsoft/fluentui-system-icons)." } else { "Icons in the left menu. Colored icons are an open-source set by Microsoft, credited here once you pick them." }, menu_c, cx),
            self.line("Open the editor with the first file", "With no file open, Files shows only the tree in a narrow panel. Off: the editor area is always there.", first_c, cx),
            self.line("Button to hide the file tree", "Adds a button in Files that folds the tree away, so an open file gets the whole panel.", tree_c, cx),
        ]));

        let r = self.remote.update(cx, |r, cx| r.computers(cx)); groups.push(("Other computers", r)); let r = self.remote.update(cx, |r, cx| r.mobile(cx)); groups.push(("Mobile", r));
        let idx = self.indexing(cx); groups.push(("Indexing", idx));
        groups.push(("Move to another computer", vec![self.moving.clone().into_any_element()]));

        let v = self.page("voice:status", cx); let mut voice = vec![];
        if !v.is_null() && v["installed"] != json!(true) {
            let go = button("set-tools", "Open Tools", false, false, cx).bg(th.raised).on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::Go("extensions")))).into_any_element();
            voice.push(self.line("Voice typing is not installed", "It runs on this computer. Install Whisper, WhisperTurbo-FP or Qwen3-ASR once under Extensions.", go, cx));
        }
        let lang = if g(&v, "lang").is_empty() { "tr".into() } else { g(&v, "lang") };
        let lang = select("set-lang", "Spoken language", lang, pairs(&LANGS), Some(300.), |s: &mut Self, v, _, cx| s.set(json!({ "voiceLang": v }), cx), cx);
        let saved = crate::native::pref("mic").unwrap_or_default(); let there = self.mics.contains(&saved); let now = if there { saved.clone() } else { String::new() }; let testing = self.test.is_some(); let n2 = now.clone();
        let choose = select("set-mic", "Microphone", now, std::iter::once((String::new(), "System default".to_string())).chain(self.mics.iter().map(|m| (m.clone(), m.clone()))).collect(), Some(300.), |s: &mut Self, v, _, cx| { crate::native::set_pref("mic", &v); let n = v.clone(); s.store.update(cx, |s, cx| s.act("voice:mic-name", json!([n]), cx)); cx.notify(); if s.test.is_some() { s.listen(v, cx); } }, cx);
        let mic_c = row().gap(px(8.)).child(choose).child(button("mic-test", if testing { "Stop test" } else { "Test" }, false, false, cx).bg(th.raised).on_click(cx.listener(move |s, _, _, cx| if s.test.take().is_none() { s.listen(n2.clone(), cx) } else { cx.notify() }))).into_any_element();
        voice.push(self.line("Microphone", if !saved.is_empty() && !there && !self.mics.is_empty() { "The microphone you chose is not connected; the system default is used." } else { "Used by the chat mic and the shortcut recorder. Test shows the live level." }, mic_c, cx));
        if testing { let n = self.levels.len(); voice.push(row().h(px(56.)).gap(px(4.)).justify_center().border_b_1().border_color(th.line).children((0..48usize).map(|i| { let v = (i + n).checked_sub(48).and_then(|k| self.levels.get(k)).copied().unwrap_or(0.); div().w(px(5.)).h(px(4. + 38. * v)).rounded_full().bg(if v > 0.05 { th.text } else { th.line_strong }) })).into_any_element()); }
        voice.push(self.line("Spoken language", "Fixing the language is faster and more accurate than detecting it.", lang, cx));
        voice.push(self.shortcut(&v, cx)); groups.push(("Voice", voice));

        let m = self.page("memory:get", cx)["settings"].clone();
        if !m.is_null() {
            let mut rows = vec![div().pt(px(16.)).text_size(px(12.5)).text_color(th.text_3).child(crate::lang::literal("Only the boss uses memory. Other agents get the facts they need inside their task.")).into_any_element()];
            for (k, name, note) in MEMORY { let on = m[k] == json!(true); let c = switch(k, name, on, cx).on_click(cx.listener(move |s, _, _, cx| s.memory(json!({ k: !on }), cx))).into_any_element(); rows.push(self.line(name, note, c, cx)); }
            let b = row().gap(px(8.)).child(self.text(&self.budget, 96., cx)).child(div().text_size(px(13.)).text_color(th.text_2).child(tr("tokens"))).into_any_element();
            rows.push(self.line("Index budget", "Most tokens the start index may use. Pinned entries come first.", b, cx));
            let d = self.page("memory:get", cx); let o = &d["overview"]; let many = |k: &str| d["scopes"][k]["entities"].as_array().map_or(0, |a| a.len()); let num = |k: &str| o[k].as_u64().unwrap_or(0);
            let text = if num("total") > 0 { localized!("{} project and {} global entries. The boss starts with {} of {} entries, about {} tokens.", "{} proje kaydı ve {} ortak kayıt. Yönetici başlangıçta {3} kaydın {2} tanesini okur (yaklaşık {4} belirteç).", many("project"), many("global"), num("shown"), num("total"), num("tokens")) } else { "Memory is empty. The boss fills it while it works, or add entries yourself.".into() };
            let go = button("mem-open", "Open memory", false, false, cx).bg(th.raised).on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::Go("memory")))).into_any_element(); rows.push(self.line("Now", text, go, cx));
            groups.push(("Memory", rows)); let rows = self.vault_rows(&m, cx); groups.push(("Vault", rows));
        }

        let shells: Vec<Value> = self.page("terminal:shells", cx).as_array().cloned().unwrap_or_default(); let now = g(&ui, "terminalShell");
        let now = if shells.iter().any(|s| g(s, "id") == now) { now } else { shells.first().map(|s| g(s, "id")).unwrap_or_default() };
        let path = shells.iter().find(|s| g(s, "id") == now).map(|s| g(s, "path")).unwrap_or_default();
        let note = if now == "custom" { "Any program, with its arguments.".into() } else if path.is_empty() { "The shell new terminals in the side panel open with.".into() } else { localized!("New terminals run {path}. Open terminals keep their shell.", "Yeni terminaller {path} ile açılır. Açık terminallerin kabuğu değişmez.") };
        let pick = select("set-shell", "Shell", now.clone(), shells.iter().map(|s| (g(s, "id"), g(s, "label"))).collect(), Some(300.), |s: &mut Self, v, _, cx| s.set(json!({ "terminalShell": v }), cx), cx);
        let mut term = vec![self.line("Shell", note, pick, cx)];
        if now == "custom" { let c = col().gap(px(6.)).child(self.text(&self.program, 300., cx)).child(self.text(&self.args, 300., cx)).into_any_element(); term.push(self.line("Program", "Full path, for example C:\\Program Files\\Git\\bin\\bash.exe", c, cx)); }
        let cwd = self.text(&self.cwd, 300., cx); term.push(self.line("Start in", localized!("Empty starts in the project folder ({project}).", "Boş bırakırsan proje klasöründe başlar ({project})."), cwd, cx));
        groups.push(("Terminal", term));

        groups.push(("Keyboard shortcuts", KEYS.iter().map(|(a, k)| row().py(px(8.)).border_b_1().border_color(th.line).text_size(px(13.5)).text_color(th.text_2).child(div().flex_1().child(*a)).child(mono(super::kit::keys(k), 11.5, cx).px(px(8.)).py(px(3.)).rounded(px(7.)).bg(th.raised).text_color(th.text_2)).into_any_element()).collect()));

        let groups = groups.into_iter().enumerate().map(|(i, (name, rows))| motion::rise(
            section(SharedString::from(format!("set-{name}")), name, rows, &self.scroll, cx),
            ("set-in", i), 12., 50 * i.min(6) as u64, cx)).collect::<Vec<_>>();
        div().id("settings").track_scroll(&self.scroll).size_full().overflow_y_scroll().child(col().w_full().max_w(px(1064.)).mx_auto().px(px(32.)).py(px(32.)).child(display("Settings", 46., cx).mb(px(24.))).children(groups))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn shortcuts_are_named_like_before() { fn k(x: &'static str) -> Option<String> { accelerator(&Keystroke::parse(x).unwrap()) } assert_eq!(k("ctrl-alt-space").unwrap(), "Control+Alt+Space"); assert_eq!(k("f9").unwrap(), "F9"); assert_eq!(k("ctrl-shift-k").unwrap(), "Control+Shift+K"); assert_eq!(pretty("Control+Return"), "Ctrl + Enter"); assert!(k("ctrl-browserback").is_none()); }
    #[::core::prelude::v1::test]
    fn reasons_are_words() { assert_eq!(reason("marker:next.config.js"), "build output (next.config.js)"); assert_eq!(reason("user"), "your rule"); assert!(fixed("a/.Git")); assert!(!fixed("a/dist")); }
}
