//! Extensions: local tools (cards, the market, the user's own tools) and plugins (apps connected once for every agent).
use crate::pic::img;
use super::{kit::*, overlay::{Ask, Confirm, drawer_in, modal}};
use crate::{model::{Feed, Store}, motion::{self, Soft as _}, term::TerminalView, theme::t};
use base64::Engine as _;
use gpui_kit::{component::input::{Input, InputEvent, InputState, Textarea, TextareaState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}, rc::Rc, sync::Arc, time::{Duration, Instant}};

/// How tall a tool's card is while the pointer is elsewhere.
const LOW: f32 = 272.;

struct Job { name: String, label: String, view: Entity<TerminalView>, kind: Kind, done: Option<i64> }
#[derive(Clone, Copy, PartialEq)] enum Kind { Install, Remove, Terminal }
/// The small window of the Plugins page.
enum Sheet { Key { item: Value, another: bool, id: String }, Address }
pub struct Extensions {
    store: Entity<Store>, part: usize, market: bool, data: HashMap<String, Value>, error: String, busy: HashSet<String>, over: Option<String>, /// The card under the pointer now, those that are still shutting, and how tall each would be with all of its text.
    under: Option<String>, turn: u64, closing: HashMap<String, Instant>, tall: RefCell<HashMap<String, Rc<Cell<f32>>>>, /// The cards that lie over the others in this picture, and the columns of the grid.
    above: RefCell<Vec<(bool, usize)>>, cols: usize, /// Where the form grows from and folds back to, whether it is open or on its way out, and how tall its fields are.
    form_from: SharedString, form_open: bool, form_tall: Rc<Cell<f32>>, task_shut: bool, on: bool, shown: u64, task: Option<Job>,
    form: Option<Value>, name: Entity<InputState>, command: Entity<InputState>, cwd: Entity<InputState>, page: Entity<InputState>, note: Entity<TextareaState>, form_error: String,
    schedules: bool, token: Entity<InputState>, tg_note: String, tg_wait: bool, tg_clip: bool,
    connected: bool, query: Entity<InputState>, logos: HashMap<String, Option<SharedString>>, images: HashMap<String, Arc<Image>>, labels: HashMap<String, Entity<InputState>>, open: HashSet<String>, plug_error: (String, String), sheet: Option<Sheet>, first: Entity<InputState>, second: Entity<InputState>, secret: Entity<InputState>, sheet_error: String, sheet_busy: bool, _subs: Vec<Subscription>, _label_subs: Vec<Subscription>,
}
impl EventEmitter<Ask> for Extensions {}
const POLL: [&str; 5] = ["tools:status", "tools:voice-status", "voice:status", "tools:unreal-status", "tools:blender-status"];
fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn yes(v: &Value, k: &str) -> bool { v[k] == json!(true) }
fn join(parts: &[String]) -> String { parts.iter().filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>().join(" · ") }
/// "in 5 min", "in 3 h", then the day.
pub fn until(ms: i64, now: i64) -> String {
    let s = (ms - now) / 1000; if s <= 60 { return "in a minute".into() } if s < 3600 { return format!("in {} min", (s + 30) / 60) } if s < 86400 { return format!("in {} h", (s + 1800) / 3600) }
    jiff::Timestamp::from_millisecond(ms).map(|x| x.to_zoned(jiff::tz::TimeZone::system()).strftime("%a %-d %b %H:%M").to_string()).unwrap_or_default()
}
fn day(ms: &Value) -> String { jiff::Timestamp::from_millisecond(ms.as_i64().unwrap_or(0)).map(|x| x.to_zoned(jiff::tz::TimeZone::system()).strftime("%d.%m.%Y").to_string()).unwrap_or_default() }
/// Extra accounts of an app are kept as `app__2`, `app__3`…
fn app_of(c: &Value) -> String { if g(c, "catalog").is_empty() { g(c, "id") } else { g(c, "catalog") } }
fn needs_key(x: &Value) -> bool { x["auth"] == json!("token") || !g(x, "keyEnv").is_empty() }
/// The command that runs a chosen file.
pub fn runs(file: &std::path::Path) -> Value {
    let f = file.to_string_lossy(); let q = if f.contains(' ') { format!("\"{f}\"") } else { f.to_string() }; let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let command = match ext.as_str() { "js" | "mjs" => format!("node {q}"), "py" => format!("python {q}"), "ps1" => format!("powershell -NoProfile -ExecutionPolicy Bypass -File {q}"), _ => q };
    json!({ "command": command, "cwd": file.parent().map(|p| p.to_string_lossy()).unwrap_or_default(), "name": file.file_stem().map(|s| s.to_string_lossy().replace(['-', '_'], " ")).unwrap_or_default() })
}
/// A picture that came as a data address.
pub fn picture(src: &str) -> Option<Arc<Image>> {
    let (head, body) = src.strip_prefix("data:")?.split_once(',')?; let format = ImageFormat::from_mime_type(head.split(';').next()?)?;
    let bytes = if head.contains("base64") { base64::engine::general_purpose::STANDARD.decode(body).ok()? } else { body.as_bytes().to_vec() }; Some(Arc::new(Image::from_bytes(format, bytes)))
}

impl Extensions {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut line = |hint: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let (name, command, cwd, page) = (line("Image API"), line("start-api.bat · npm start · python server.py"), line("The command's own folder"), line("http://127.0.0.1:3220")); let query = line("Search apps"); let (first, second) = (line("Work, Personal…"), line("https://example.com/mcp"));
        let token = cx.new(|cx| InputState::new(window, cx).placeholder(crate::lang::literal("Bot token, 123456789:AA…")).masked(true)); let secret = cx.new(|cx| InputState::new(window, cx).masked(true));
        let note = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 10));
        let mut subs = vec![cx.observe(&store, |_, _, cx| cx.notify()), cx.subscribe_in(&store, window, |s: &mut Self, _, e: &Feed, w, cx| if let Feed::Note(c, v) = e { s.heard(c, v, w, cx) })];
        for e in [&name, &command, &query, &first, &second, &token, &secret] { subs.push(cx.observe(e, |_, _, cx| cx.notify())); }
        subs.push(cx.subscribe_in(&token, window, |s: &mut Self, _, e: &InputEvent, w, cx| match e { InputEvent::PressEnter { .. } => s.telegram_connect(w, cx), InputEvent::Change => { s.tg_clip = false; } _ => {} }));
        subs.push(cx.subscribe_in(&secret, window, |s: &mut Self, _, e: &InputEvent, w, cx| if matches!(e, InputEvent::PressEnter { .. }) { s.sheet_save(w, cx) }));
        Self { store, part: 0, market: false, data: HashMap::new(), error: String::new(), busy: HashSet::new(), over: None, under: None, turn: 0, closing: HashMap::new(), tall: Default::default(), above: Default::default(), cols: 1, form_from: "tool-add".into(), form_open: false, form_tall: Rc::new(Cell::new(560.)), task_shut: false, on: false, shown: 0, task: None, form: None, name, command, cwd, page, note, form_error: String::new(), schedules: false, token, tg_note: String::new(), tg_wait: false, tg_clip: false,
            connected: false, query, logos: HashMap::new(), images: HashMap::new(), labels: HashMap::new(), open: HashSet::new(), plug_error: Default::default(), sheet: None, first, second, secret, sheet_error: String::new(), sheet_busy: false, _subs: subs, _label_subs: vec![] }
    }
    fn v(&self, k: &str) -> Value { self.data.get(k).cloned().unwrap_or_default() }
    fn list(&self, k: &str) -> Vec<Value> { self.v(k).as_array().cloned().unwrap_or_default() }
    /// Watches the tools while the page is on screen, and stops when it is not.
    pub fn show(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on == self.on { return } self.on = on; if !on { return } self.shown += 1; self.load(window, cx); let turn = self.shown;
        cx.spawn_in(window, async move |this, cx| loop { cx.background_executor().timer(Duration::from_secs(3)).await; if !this.update_in(cx, |s, w, cx| { if s.on && s.shown == turn { s.poll(w, cx); } s.on && s.shown == turn }).unwrap_or(false) { break } }).detach();
    }
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.poll(window, cx); for c in ["mcp:status", "tools:can-uninstall", "custom-tools:list", "schedules:list", "telegram:status", "connectors:catalog", "connectors:list", "market:list", "ui:get"] { self.read(c, window, cx); } self.files(window, cx); self.peek(window, cx);
    }
    fn files(&mut self, window: &mut Window, cx: &mut Context<Self>) { for id in ["comfyui", "voicestudio", "rustxng", "ddgs", "blender", "unreal", "whisper", "whisper-fp", "qwen-asr"] { ask(&self.store, "tools:file", json!([id]), window, cx, move |s: &mut Self, r, _, _| { s.data.insert(format!("file:{id}"), r.unwrap_or_default()); }); } }
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) { if self.part == 0 { for c in POLL { self.read(c, window, cx); } } }
    fn read(&mut self, c: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        ask(&self.store, c, json!([]), window, cx, move |s: &mut Self, r, w, cx| match r {
            Ok(v) => { s.data.insert(c.into(), v); if c == "connectors:list" { s.name_boxes(w, cx); } if c == "connectors:catalog" { s.find_logos(cx); } if c == "custom-tools:list" || c == "market:list" { for x in s.list(c) { let k = if c == "market:list" { g(&x, "icon") } else { g(&x, "iconData") }; if !k.is_empty() && !s.images.contains_key(&g(&x, "id")) && let Some(p) = picture(&k) { s.images.insert(g(&x, "id"), p); } } } }
            Err(e) => if !POLL.contains(&c) { s.error = e.to_string() },
        });
    }
    fn heard(&mut self, c: &str, v: &Value, window: &mut Window, cx: &mut Context<Self>) {
        match c {
            "tool:done" => { if let Some(j) = &mut self.task && j.name == g(v, "name") { j.done = v["exitCode"].as_i64().or(Some(-1)); } for c in ["mcp:status", "tools:can-uninstall", "market:list", "custom-tools:list"] { self.read(c, window, cx); } self.files(window, cx); self.poll(window, cx); }
            "custom-tools-changed" => { self.read("custom-tools:list", window, cx); self.read("market:list", window, cx); }
            "connectors-changed" => self.read("connectors:list", window, cx),
            "schedules" => { self.data.insert("schedules:list".into(), v.clone()); }
            "telegram" => { if yes(v, "linked") { self.tg_wait = false; } self.data.insert("telegram:status".into(), v.clone()); }
            _ => return,
        }
        cx.notify();
    }
    /// Does one thing; what went wrong is written under the cards.
    fn run(&mut self, who: &str, channel: &'static str, args: Value, then: impl FnOnce(&mut Self, Value, &mut Window, &mut Context<Self>) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        self.error.clear(); self.busy.insert(who.into()); let who = who.to_string(); cx.notify();
        ask(&self.store, channel, args, window, cx, move |s: &mut Self, r, w, cx| { s.busy.remove(&who); match r { Ok(v) => then(s, v, w, cx), Err(e) => s.error = e.to_string() } s.poll(w, cx); });
    }
    fn confirm(&self, title: String, text: String, button: &'static str, danger: bool, yes: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) { let me = cx.entity().downgrade(); cx.emit(Ask::Confirm(Confirm { title, text, button, danger, act: Rc::new(move |_, w, cx| { let _ = me.update(cx, |s, cx| yes(s, w, cx)); }) })); }
    fn follow(&mut self, name: String, label: String, kind: Kind, cx: &mut Context<Self>) { let store = self.store.clone(); let view = cx.new(|cx| TerminalView::new(name.clone(), store, cx)); self.task = Some(Job { name, label, view, kind, done: None }); self.task_shut = false; cx.notify(); }
    fn close_task(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.task_shut = true; cx.notify(); cx.spawn_in(window, async move |this, cx| { cx.background_executor().timer(Duration::from_millis(420)).await; let _ = this.update(cx, |s, cx| if s.task_shut { s.task = None; s.task_shut = false; cx.notify(); }); }).detach(); }
    fn install(&mut self, id: &'static str, label: &'static str, window: &mut Window, cx: &mut Context<Self>) { self.run(id, "tools:install", json!([id]), move |s, v, _, cx| s.follow(v.as_str().unwrap_or("").into(), label.into(), Kind::Install, cx), window, cx); }
    fn uninstall(&mut self, id: &'static str, label: &'static str, cx: &mut Context<Self>) {
        let text = match id { "comfyui" => "Deletes the ComfyUI folder Dispatch installed, including every downloaded model.", "voicestudio" => "Opens VoiceStudio's own uninstaller.", "rustxng" => "Deletes rustxng.exe from Dispatch's tools folder.", "ddgs" => "Deletes DDGS and its Python environment.", "whisper" => "Deletes the speech model, and the whisper.cpp engine when WhisperTurbo-FP does not need it.", "whisper-fp" => "Deletes the WhisperTurbo-FP model, and the whisper.cpp engine when Whisper does not need it.", "qwen-asr" => "Deletes the llama.cpp engine and the Qwen3-ASR model.", _ => "Turns the MCP add-on off and deletes it. Blender itself stays installed. Close Blender first." };
        self.confirm(format!("Uninstall {label}?"), text.into(), "Uninstall", true, move |s, w, cx| s.run(id, "tools:install", json!([id, "uninstall"]), move |s, v, _, cx| s.follow(v.as_str().unwrap_or("").into(), label.into(), Kind::Remove, cx), w, cx), cx);
    }

    // ── Cards ──────────────────────────────────────────────────────────────────────────────────────────────────
    #[allow(clippy::too_many_arguments)]
    fn press(&self, id: &'static str, label: &'static str, main: bool, who: &str, act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> AnyElement { let off = self.busy.contains(who); let b = button(id, label, main, off, cx).h(px(32.)).when(!main && !off, |b| b.bg(t(cx).selected)); if off { b.into_any_element() } else { b.on_click(cx.listener(move |s, _, w, cx| act(s, w, cx))).into_any_element() } }
    fn art(&self, name: &'static str, act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, label: &'static str, cx: &mut Context<Self>) -> AnyElement { round(label, name, label, cx).on_click(cx.listener(move |s, _, w, cx| act(s, w, cx))).into_any_element() }
    fn reveal(&self, id: &'static str, cx: &mut Context<Self>) -> Option<AnyElement> { self.v(&format!("file:{id}")).is_string().then(|| self.art("folder-down", move |s, w, cx| s.run(id, "tools:reveal", json!([id]), |_, _, _, _| {}, w, cx), "Show in folder", cx)) }
    fn taken_off(&self, id: &'static str, label: &'static str, cx: &mut Context<Self>) -> Option<AnyElement> { yes(&self.v("tools:can-uninstall"), id).then(|| self.press("uninstall", "Uninstall", false, id, move |s, _, cx| s.uninstall(id, label, cx), cx)) }
    /// The pointer came to a card or left it. A short wait on both sides: passing over the page opens nothing, and a hand that slips
    /// off the edge for a moment does not shut the card it was using.
    fn point(&mut self, id: String, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on { self.under = Some(id); } else if self.under.as_deref() == Some(&id) { self.under = None; } else { return }
        self.turn += 1; let turn = self.turn; let wait = if on && self.over.is_none() { 90 } else { 160 };
        cx.spawn_in(window, async move |this, cx| { cx.background_executor().timer(Duration::from_millis(wait)).await; let _ = this.update_in(cx, |s, w, cx| {
            // The card where a token is being typed stays open.
            if s.turn != turn || s.over == s.under || (s.over.as_deref() == Some("telegram") && s.token.read(cx).focus_handle(cx).is_focused(w)) { return }
            if let Some(old) = s.over.take() { s.closing.insert(old, Instant::now()); } s.over = s.under.clone(); if let Some(o) = &s.over { s.closing.remove(o); } cx.notify();
        }); }).detach();
    }
    /// One tool. Everything on it has a fixed place and the buttons sit above the text; under the pointer only the lower edge of the
    /// card glides down, over its neighbours, until all of the text shows. Nothing on it or around it moves.
    #[allow(clippy::too_many_arguments)]
    fn card(&self, n: usize, id: &str, art: AnyElement, name: &str, state: (String, u8), body: Vec<AnyElement>, acts: Vec<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let over = self.over.as_deref() == Some(id); let key = id.to_string(); let tilt = match (over, n % 6) { (true, _) => 0f32, (_, 1 | 3) => 6., (_, 2 | 5) => -4., _ => 0. }; let tone = [th.idle, th.working, th.danger][state.1 as usize];
        let full = self.tall.borrow_mut().entry(key.clone()).or_insert_with(|| Rc::new(Cell::new(LOW))).clone(); let seen = full.clone();
        let meter = canvas(move |b, w, _| { let h = f32::from(b.size.height); if (h - seen.get()).abs() > 0.5 { seen.set(h); let v = w.current_view(); w.on_next_frame(move |_, cx| cx.notify(v)); } }, |_, _, _, _| {}).absolute().inset_0();
        let pin = row().absolute().top(px(18.)).right(px(16.)).h(px(24.)).px(px(10.)).gap(px(6.)).rounded_full().bg(th.bg).text_size(px(11.5)).text_color(th.text_2).child(div().size(px(6.)).rounded_full().bg(tone)).child(state.0);
        let mark = div().size(px(48.)).flex_none().child(art).with_spring(SharedString::from(format!("tilt-{id}")), SpringAnimation::new(motion::spring(cx)).to(tilt), |e, _| e);
        let inside = col().absolute().top_0().left_0().right_0().px(px(18.)).pt(px(18.)).pb(px(18.)).gap(px(10.)).child(meter).child(pin).child(mark).child(display(name.to_string(), 22., cx))
            .when(!acts.is_empty(), |d| d.child(row().flex_none().flex_wrap().gap(px(6.)).children(acts))).child(col().flex_none().gap(px(6.)).text_size(px(12.5)).line_height(relative(1.5)).text_color(th.text_2).children(body));
        let (low, high) = (th.raised, th.hover);
        let c = div().id(SharedString::from(format!("tool-{id}"))).absolute().top_0().left_0().right_0().overflow_hidden().rounded(px(22.)).child(inside).child(place(format!("tool-{id}"))).block_mouse_except_scroll().on_hover(cx.listener(move |s, h: &bool, w, cx| s.point(key.clone(), *h, w, cx)))
            .with_spring(SharedString::from(format!("open-{id}")), SpringAnimation::new(SpringConfig::new(320., 36., 1.)).to(if over { 1f32 } else { 0f32 }), move |e, v| {
                let v = v.clamp(0., 1.); let bg: Hsla = motion::mix(low, high, v).into(); let more = (full.get() - LOW).max(0.);
                // The last line fades out where the card ends, as long as there is more of it.
                e.h(px(LOW + more * v)).bg(bg).when(v > 0.02, |e| e.shadow_lg()).when(more > 0. && v < 0.99, |e| e.child(div().absolute().left_0().right_0().bottom_0().h(px(54.)).rounded_b(px(22.)).opacity(1. - v).bg(linear_gradient(180., linear_color_stop(bg.opacity(0.), 0.), linear_color_stop(bg, 0.85)))))
            });
        // It lies over the others until it has shut, not only while it is open. Drawn last in the grid and not over the window: the page cuts it off at its edge.
        let above = over || self.closing.get(id).is_some_and(|t| t.elapsed() < Duration::from_millis(700)); if above { self.above.borrow_mut().push((over, n)); } let cols = self.cols.max(1);
        motion::rise(div().relative().col_start((n % cols + 1) as i16).row_start((n / cols + 1) as i16).h(px(LOW)).min_w_0().child(c), SharedString::from(format!("tool-in-{}-{id}", self.shown)), 14., 40 + 60 * (n as u64 % 3) + 30 * (n as u64 / 3).min(4), cx).into_any_element()
    }
    /// Room under the last row, so the cards there can open all the way.
    fn foot(&self, ids: &[String], cols: usize) -> f32 { let tall = self.tall.borrow(); let last = ids.len().saturating_sub(1) / cols.max(1) * cols.max(1); ids.iter().skip(last).filter_map(|i| tall.get(i)).map(|h| h.get() - LOW).fold(0f32, f32::max) }
    fn words(&self, lines: &[String]) -> Vec<AnyElement> { lines.iter().filter(|l| !l.is_empty()).map(|l| div().flex_none().child(l.clone()).into_any_element()).collect() }
    /// Whisper, WhisperTurbo-FP or Qwen3-ASR. Only one listens: switching one on lets the other's knob glide off.
    #[allow(clippy::too_many_arguments)]
    fn voice_card(&self, n: usize, id: &'static str, name: &'static str, art: AnyElement, lines: [String; 2], cx: &mut Context<Self>) -> AnyElement {
        let all = self.v("voice:status"); let w = &all["engines"][id]; let there = yes(w, "installed"); let other = ["whisper-fp", "whisper", "qwen-asr"].into_iter().find(|o| *o != id && yes(&all["engines"][*o], "installed")); let both = there && other.is_some(); let other = other.unwrap_or(id); let on = there && all["engine"] == json!(id); let mut acts = vec![];
        if !all.is_null() && !there { acts.push(self.press("go", "Install", true, id, move |s, w, cx| s.install(id, name, w, cx), cx)); }
        if both { acts.push(row().h(px(32.)).pr(px(6.)).gap(px(8.)).text_size(px(13.)).text_color(if on { t(cx).text } else { t(cx).text_2 }).child(switch(SharedString::from(format!("use-{id}")), format!("Use {name}"), on, cx).on_click(cx.listener(move |s, _, w, cx| s.listen_with(if on { other } else { id }, w, cx)))).child(if on { "In use" } else { "Use this one" }).into_any_element()); }
        if there { acts.extend(self.taken_off(id, name, cx)); acts.push(self.art("folder-down", move |s, w, cx| s.run(id, "tools:reveal", json!([id]), |_, _, _, _| {}, w, cx), "Show in folder", cx)); }
        let state = if all.is_null() { "Checking…" } else if !there { "Not installed" } else if !on { "Off" } else if yes(w, "running") { "Loaded" } else { "In use" };
        self.card(n, id, art, name, (state.into(), on as u8), self.words(&lines), acts, cx)
    }
    fn listen_with(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        // Shown at once; the settings follow.
        if let Some(v) = self.data.get_mut("voice:status") { v["engine"] = json!(id); } cx.notify(); self.run("voice-engine", "ui:set", json!([{ "voiceEngine": id }]), |s, _, w, cx| s.read("voice:status", w, cx), window, cx);
    }
    fn mark(&self, f: &str, color: u32, cx: &App) -> AnyElement { let _ = cx; svg().path(SharedString::from(format!("tools/{f}.svg"))).size(px(46.)).text_color(rgb(color)).into_any_element() }
    fn glyph(&self, n: &str, cx: &App) -> AnyElement { icon(n, 44., t(cx).text_2).into_any_element() }
    fn photo(&self, f: &str) -> AnyElement { img(SharedString::from(format!("tools/{f}"))).size(px(48.)).rounded(px(8.)).into_any_element() }
    /// The built-ins that live in the market until they are set up: name of the card, and whether it is.
    fn optional(&self) -> [(&'static str, bool); 4] { let (c, u, b, v) = (self.v("tools:status"), self.v("tools:unreal-status"), self.v("tools:blender-status"), self.v("tools:voice-status")); [("comfy", yes(&c, "installed")), ("unreal", yes(&u, "installed") && !g(&u, "project").is_empty() && yes(&u, "pluginsEnabled")), ("blender", yes(&b, "addon")), ("voice", yes(&v, "installed"))] }
    fn builtin(&self, n: usize, id: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let mut acts = vec![]; let wait = "Checking…".to_string();
        match id {
            "comfy" => {
                let c = self.v("tools:status"); let (there, up) = (yes(&c, "installed"), yes(&c, "running")); let url = g(&c, "url");
                if !c.is_null() && !there { acts.push(self.press("go", "Install", true, "comfyui", |s, w, cx| s.install("comfyui", "ComfyUI", w, cx), cx)); } if there && !up { acts.push(self.press("go", "Start", true, "comfyui", |s, w, cx| s.run("comfyui", "tools:start", json!([]), |_, _, _, _| {}, w, cx), cx)); }
                if up { acts.push(self.press("open", "Open", false, "", move |_, _, cx| cx.open_url(&url), cx)); acts.push(self.press("stop", "Stop", false, "comfyui", |s, w, cx| s.run("comfyui", "tools:stop", json!([]), |_, _, _, _| {}, w, cx), cx)); } if there { acts.extend(self.taken_off("comfyui", "ComfyUI", cx)); } acts.extend(self.reveal("comfyui", cx));
                acts.push(self.art("folder", |s, w, cx| s.run("comfyui", "tools:choose-path", json!([]), |_, _, _, _| {}, w, cx), "Choose ComfyUI folder", cx));
                let first = if there { join(&[if g(&c, "version").is_empty() { String::new() } else { format!("v{}", g(&c, "version")) }, g(&c, "path"), format!("{} models", c["models"]), g(&c, "gpu")]) } else { "Image, video, audio, music and 3D workflows, with the official template library.".into() };
                self.card(n, id, self.photo("comfyui.svg"), "ComfyUI", (if c.is_null() { wait } else if up { "Running".into() } else if there { "Stopped".into() } else { "Not installed".into() }, up as u8), self.words(&[first, "Agents can search templates, download the models a template needs, run workflows and read the results.".into()]), acts, cx)
            }
            "unreal" => {
                let u = self.v("tools:unreal-status"); let (there, up, plug) = (yes(&u, "installed"), yes(&u, "running"), yes(&u, "pluginsEnabled")); let project = !g(&u, "project").is_empty(); let pname = g(&u, "projectName");
                if there && project && !plug { acts.push(self.press("go", "Enable MCP plugins", true, "unreal", |s, w, cx| s.run("unreal", "tools:unreal-enable", json!([]), |_, _, _, _| {}, w, cx), cx)); } if there && project && plug && !up { acts.push(self.press("go", "Open editor", true, "unreal", |s, w, cx| s.run("unreal", "tools:unreal-open", json!([]), |_, _, _, _| {}, w, cx), cx)); }
                if there && project && plug { let p = pname.clone(); acts.push(self.press("uninstall", "Uninstall", false, "unreal", move |s, _, cx| s.confirm("Turn off Unreal MCP?".into(), format!("Removes the MCP plugins from {p}.uproject and stops the server from starting with the editor. The engine and your project stay; the old file is kept as .uproject.bak. Close the editor first."), "Turn off", true, |s, w, cx| s.run("unreal", "tools:unreal-disable", json!([]), |_, _, _, _| {}, w, cx), cx), cx)); }
                acts.extend(self.reveal("unreal", cx)); if there { acts.push(self.art("folder", |s, w, cx| s.run("unreal", "tools:unreal-choose", json!([]), |s, _, w, cx| s.files(w, cx), w, cx), "Choose Unreal project", cx)); }
                let first = if there { join(&[format!("UE {}", g(&u, "version")), if pname.is_empty() { "No project chosen".into() } else { pname }, if !project { String::new() } else if plug { "MCP plugins on".into() } else { "MCP plugins off".into() }, g(&u, "url")]) } else { "Needs Unreal Engine 5.8 or newer, installed from the Epic Games Launcher.".into() };
                self.card(n, id, self.mark("unreal", 0xF5F5F7, cx), "Unreal Engine", (if u.is_null() { wait } else if !there { "Not found".into() } else if up { "Connected".into() } else { "Editor closed".into() }, up as u8), self.words(&[first, "Uses Epic's Unreal MCP plugin: agents edit Blueprints, actors and levels, compile C++ with Live Coding and run automation tests while the editor is open.".into()]), acts, cx)
            }
            "blender" => {
                let b = self.v("tools:blender-status"); let (there, addon, up) = (yes(&b, "installed"), yes(&b, "addon"), yes(&b, "running"));
                if there && !addon { acts.push(self.press("go", "Install add-on", true, "blender", |s, w, cx| s.install("blender", "Blender MCP add-on", w, cx), cx)); } if there && addon && !up { acts.push(self.press("go", "Open Blender", true, "blender", |s, w, cx| s.run("blender", "tools:blender-start", json!([]), |_, _, _, _| {}, w, cx), cx)); } if addon { acts.extend(self.taken_off("blender", "Blender MCP add-on", cx)); }
                acts.extend(self.reveal("blender", cx)); acts.push(self.art("folder", |s, w, cx| s.run("blender", "tools:blender-choose", json!([]), |s, _, w, cx| s.files(w, cx), w, cx), if cfg!(windows) { "Choose blender.exe" } else { "Choose Blender.app" }, cx));
                let first = if there { join(&[format!("Blender {}", g(&b, "version")), g(&b, "path"), if addon { format!("MCP add-on on port {}", b["port"]) } else { "MCP add-on not installed".into() }]) } else { "Install Blender from blender.org or Steam, or choose blender.exe.".into() };
                self.card(n, id, self.mark("blender", 0xEA7600, cx), "Blender", (if b.is_null() { wait } else if !there { "Not found".into() } else if !addon { "Add-on missing".into() } else if up { "Connected".into() } else { "Closed".into() }, up as u8), self.words(&[first, "Agents clean up and fix 3D models: remesh, UVs, baking, materials and textures, scale and pivot, export to FBX or glTF, and check the viewport. Blender opens automatically when an agent needs it.".into()]), acts, cx)
            }
            _ => {
                let v = self.v("tools:voice-status"); let (there, up) = (yes(&v, "installed"), yes(&v, "running"));
                if !v.is_null() && !there { acts.push(self.press("go", "Install", true, "voicestudio", |s, w, cx| s.install("voicestudio", "VoiceStudio", w, cx), cx)); } if there && !up { acts.push(self.press("go", "Start", true, "voicestudio", |s, w, cx| s.run("voicestudio", "tools:voice-start", json!([]), |_, _, _, _| {}, w, cx), cx)); } if there { acts.extend(self.taken_off("voicestudio", "VoiceStudio", cx)); }
                acts.extend(self.reveal("voicestudio", cx)); acts.push(self.art("folder", |s, w, cx| s.run("voicestudio", "tools:voice-choose", json!([]), |s, _, w, cx| s.files(w, cx), w, cx), if cfg!(windows) { "Choose VoiceStudio.exe" } else { "Choose VoiceStudio.app" }, cx));
                let first = if there { join(&[g(&v, "path"), g(&v, "url")]) } else { "Voice cloning, speech, voice design and transcription, fully local.".into() };
                self.card(n, id, self.photo("voicestudio.png"), "VoiceStudio", (if v.is_null() { wait } else if up { "Running".into() } else if there { "Stopped".into() } else { "Not installed".into() }, up as u8), self.words(&[first, "Agents can clone a voice, generate speech and transcribe audio. VoiceStudio starts automatically when an agent needs it.".into()]), acts, cx)
            }
        }
    }
    fn own(&self, n: usize, x: &Value, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let id = g(x, "id"); let name = g(x, "name"); let command = g(x, "command"); let up = yes(x, "running"); let code = x["exitCode"].as_i64(); let term = g(x, "terminal"); let mut acts = vec![];
        let state = if command.is_empty() { ("Note only".into(), 0) } else if up { ("Running".into(), 1) } else if code.is_some_and(|c| c != 0) { (format!("Stopped (code {})", code.unwrap_or(0)), 2) } else { ("Stopped".into(), 0) };
        if !command.is_empty() && !up { let (i, tn, nm) = (id.clone(), term.clone(), name.clone()); acts.push(self.press("go", "Start", true, &id, move |s, w, cx| { let (tn, nm) = (tn.clone(), nm.clone()); s.run(&i, "custom-tools:start", json!([i]), move |s, _, _, cx| s.follow(tn, nm, Kind::Terminal, cx), w, cx) }, cx)); }
        if !command.is_empty() && up { let i = id.clone(); acts.push(self.press("stop", "Stop", false, &id, move |s, w, cx| s.run(&i, "custom-tools:stop", json!([i]), |_, _, _, _| {}, w, cx), cx)); } if !command.is_empty() && (up || code.is_some()) { let (tn, nm) = (term.clone(), name.clone()); acts.push(self.press("term", "Terminal", false, "", move |s, _, cx| s.follow(tn.clone(), nm.clone(), Kind::Terminal, cx), cx)); }
        let x2 = x.clone(); acts.push(self.art("pencil", move |s, w, cx| s.edit(x2.clone(), w, cx), "Edit", cx)); let (i, nm) = (id.clone(), name.clone()); acts.push(self.art("trash", move |s, _, cx| { let i = i.clone(); s.confirm(format!("Remove {nm}?"), if up { "It is running; Dispatch stops it first. Its files stay where they are." } else { "Agents stop hearing about it. Its files stay where they are." }.into(), "Remove", true, move |s, w, cx| s.run(&i, "custom-tools:remove", json!([i]), |_, _, _, _| {}, w, cx), cx) }, "Remove", cx));
        let art = match self.images.get(&id) { Some(p) => img(p.clone()).size(px(48.)).rounded(px(8.)).into_any_element(), None => self.glyph("wrench", cx) };
        let mut body = vec![]; if !command.is_empty() { body.push(col().flex_none().text_color(th.text_3).child(mono(command, 11.5, cx)).when(!g(x, "cwd").is_empty(), |d| d.child(mono(g(x, "cwd"), 11.5, cx))).into_any_element()); }
        let mut note = if g(x, "note").is_empty() { "No note: agents only see its name.".into() } else { g(x, "note") }; if !yes(x, "agents") { note += " · Agents are not told about it."; } if yes(x, "autostart") { note += if yes(x, "stopped") { " · You stopped it, so it stays off when Dispatch starts. Start it to turn that back on." } else { " · Starts with Dispatch." }; } body.extend(self.words(&[note]));
        self.card(n, &id, art, &name, state, body, acts, cx)
    }
    fn schedule_card(&self, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let live: Vec<Value> = self.list("schedules:list").into_iter().filter(|s| g(s, "status") != "done").collect(); let pending = live.iter().filter(|s| g(s, "status") == "pending").count(); let now = jiff::Timestamp::now().as_millisecond();
        let next = live.iter().filter(|s| g(s, "status") == "active" && s["next"].as_i64().unwrap_or(0) > 0).min_by_key(|s| s["next"].as_i64()); let first = next.map(|s| format!("Next: {} {}, to {}", g(s, "title"), until(s["next"].as_i64().unwrap_or(0), now), g(s, "to"))).unwrap_or_else(|| "Recurring and timed work. Ask the boss, e.g. \"every morning at 9 make a summary and send it to Telegram\".".into());
        let label = if live.is_empty() { "None yet".into() } else { format!("{} active{}", live.len(), if pending > 0 { format!(", {pending} waiting") } else { String::new() }) }; let open = self.schedules;
        let acts = if live.is_empty() { vec![] } else { vec![self.press("manage", if open { "Hide" } else { "Manage" }, false, "", |s, _, cx| { s.schedules = !s.schedules; cx.notify(); }, cx)] };
        self.card(n, "schedules", self.glyph("clock", cx), "Schedules", (label, !live.is_empty() as u8), self.words(&[first, "The boss creates schedules by itself; team leads' schedules wait for approval. Missed runs (Dispatch closed) run once when it opens.".into()]), acts, cx)
    }
    fn schedule_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.schedules { return None } let th = t(cx); let now = jiff::Timestamp::now().as_millisecond(); let live: Vec<Value> = self.list("schedules:list").into_iter().filter(|s| g(s, "status") != "done").collect(); if live.is_empty() { return None }
        let put = |channel: &'static str, args: Value| move |s: &mut Self, w: &mut Window, cx: &mut Context<Self>| s.run("schedules", channel, args.clone(), |s, v, _, _| { s.data.insert("schedules:list".into(), v); }, w, cx);
        let cards = live.iter().enumerate().map(|(i, x)| { let id = g(x, "id"); let st = g(x, "status"); let mut acts = vec![]; let small = |t: String| div().text_size(px(12.)).text_color(th.text_3).child(t);
            if st == "pending" { acts.push(self.art("check", put("schedules:status", json!([id, "active"])), "Approve", cx)); } else { acts.push(self.art("sparkles", put("schedules:run-now", json!([id])), "Run now", cx)); } if st == "active" { acts.push(self.art("pause", put("schedules:status", json!([id, "paused"])), "Pause", cx)); } if st == "paused" { acts.push(self.art("play", put("schedules:status", json!([id, "active"])), "Resume", cx)); }
            let (i2, title) = (id.clone(), g(x, "title")); acts.push(self.art("trash", move |s, _, cx| { let go = put("schedules:remove", json!([i2])); s.confirm(format!("Delete \"{title}\"?"), "It will not run again.".into(), "Delete", true, go, cx) }, "Delete", cx));
            let when = format!("{}{} · to {}{} · ran {}×", g(x, "when"), if st == "active" && x["next"].as_i64().unwrap_or(0) > 0 { format!(" · next {}", until(x["next"].as_i64().unwrap_or(0), now)) } else { String::new() }, g(x, "to"), if g(x, "by") != g(x, "to") { format!(", set by {}", g(x, "by")) } else { String::new() }, x["runs"]);
            motion::rise(row().id(("sched", i)).gap(px(12.)).px(px(16.)).py(px(12.)).rounded(px(18.)).bg(th.raised).child(col().flex_1().min_w_0().gap(px(3.)).child(row().gap(px(8.)).child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(g(x, "title"))).when(st != "active", |d| d.child(div().px(px(8.)).rounded_full().bg(if st == "pending" { th.waiting } else { th.selected }).text_color(if st == "pending" { rgb(0x1a1205).into() } else { th.text_2 }).text_size(px(11.)).font_weight(FontWeight::MEDIUM).child(if st == "pending" { "Waits for approval" } else { "Paused" })))).child(div().text_size(px(12.5)).text_color(th.text_2).child(g(x, "why"))).child(small(when)).child(small(format!("Task: {}", g(x, "task"))).line_clamp(2)).when(!g(x, "lastNote").is_empty(), |d| d.child(small(format!("Last: {}", g(x, "lastNote")))))).child(row().flex_none().children(acts)), ("sched-in", i), 8., 30 * i as u64, cx) }).collect::<Vec<_>>();
        Some(col().gap(px(8.)).children(cards).into_any_element())
    }
    /// Coming back from Telegram with the token copied: it is filled in.
    pub fn peek(&mut self, window: &mut Window, cx: &mut Context<Self>) { if yes(&self.v("telegram:status"), "configured") || !self.token.read(cx).value().is_empty() { return } ask(&self.store, "telegram:clipboard-token", json!([]), window, cx, |s: &mut Self, r, w, cx| if let Ok(Value::String(x)) = r && !x.is_empty() { s.token.update(cx, |i, cx| i.set_value(x, w, cx)); s.tg_clip = true; }); }
    fn telegram_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) { let x = self.token.read(cx).value().trim().to_string(); if !x.is_empty() { self.tg("telegram:set-token", json!([x]), window, cx); } }
    fn tg(&mut self, channel: &'static str, args: Value, window: &mut Window, cx: &mut Context<Self>) { self.tg_note.clear(); self.run("telegram", channel, args, move |s, v, _, _| { if v["configured"].is_boolean() { s.data.insert("telegram:status".into(), v); } if channel == "telegram:link" { s.tg_wait = true; } if channel == "telegram:test" { s.tg_note = "Test sent. Check Telegram.".into(); } }, window, cx); }
    fn telegram_card(&self, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let s = self.v("telegram:status"); let (set, linked) = (yes(&s, "configured"), yes(&s, "linked")); let bad = !g(&s, "error").is_empty(); let bot = g(&s["bot"], "username"); let mut acts = vec![]; let mut body; let step = |a: &str, b: &str| div().flex().gap(px(8.)).flex_none().child(div().flex_none().text_color(th.text_3).child(a.to_string())).child(div().flex_1().min_w_0().child(b.to_string())).into_any_element();
        if !set {
            body = self.words(&["Talk to the boss from your phone, and get schedule results and \"needs you\" notices there. Works while Dispatch runs; no server.".into()]); body.push(step("1.", "Open BotFather, send /newbot, pick a name. It replies with a token.")); body.push(step("2.", "Copy the token and come back. Dispatch fills it in."));
            let off = self.token.read(cx).value().is_empty(); body.push(row().flex_none().gap(px(6.)).child(div().flex_1().min_w_0().rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).child(Input::new(&self.token).appearance(false).bordered(false))).child(button("tg-connect", "Connect", true, off, cx).h(px(32.)).on_click(cx.listener(|s, _, w, cx| s.telegram_connect(w, cx)))).into_any_element());
            if self.tg_clip && !off { body.push(div().child(crate::lang::literal("Token found on the clipboard.")).into_any_element()); } acts.push(self.press("botfather", "Open BotFather", true, "telegram", |s, w, cx| s.tg("telegram:botfather", json!([]), w, cx), cx));
        } else if !linked { body = self.words(&[format!("Bot @{bot} is ready. Press Link chat, then Start in Telegram. Only that chat can talk to your boss."), if self.tg_wait { "Waiting for Start in Telegram…".into() } else { String::new() }]); acts.push(self.press("tg-link", "Link chat", true, "telegram", |s, w, cx| s.tg("telegram:link", json!([]), w, cx), cx)); }
        else {
            let chat = g(&s, "chatName"); body = self.words(&[format!("@{bot} · chat with {}. One bot serves every open project tab.", if chat.is_empty() { "you".into() } else { chat })]);
            for x in ["@project message sends to that tab, e.g. @shop fix the login. It also becomes the default.", "Reply to an answer and yours goes back to the project it came from. Answers start with [project · agent].", "Without @ or a reply, the default project answers (blue plane on its tab; at first the tab in front).", "In each project the boss answers, or the agent it was handed to (Answer Telegram here in the Team menu, or the boss can do it itself).", "/projects lists the open tabs, /use 2 changes the default. Only projects open in a tab can answer."] { body.push(step("•", x)); } body.push(div().flex_none().child(crate::lang::literal("The boss can also send files and schedule results with dispatch telegram send.")).into_any_element());
            acts.push(self.press("tg-test", "Send test", false, "telegram", |s, w, cx| s.tg("telegram:test", json!([]), w, cx), cx)); acts.push(self.press("tg-unlink", "Unlink chat", false, "telegram", |s, w, cx| s.tg("telegram:unlink", json!([]), w, cx), cx));
        }
        if bad { body.push(div().flex_none().text_color(th.danger).child(g(&s, "error")).into_any_element()); } if !self.tg_note.is_empty() { body.insert(1.min(body.len()), div().flex_none().text_color(th.text).child(self.tg_note.clone()).into_any_element()); }
        if set { acts.push(self.press("tg-remove", "Remove", false, "telegram", |s, _, cx| s.confirm("Remove the Telegram bot?".into(), "Dispatch forgets the token. The bot itself stays in Telegram; delete it in BotFather if you want.".into(), "Remove", true, |s, w, cx| s.tg("telegram:disconnect", json!([]), w, cx), cx), cx)); }
        let label = if s.is_null() { "Checking…" } else if linked { if yes(&s, "standby") { "Another Dispatch window is answering" } else if bad { "Offline" } else { "Connected" } } else if set { "Waiting for your chat" } else { "Not connected" };
        let art = div().relative().size(px(46.)).child(div().absolute().inset(px(11.)).rounded_full().bg(white())).child(svg().absolute().inset_0().path("tools/telegram.svg").size(px(46.)).text_color(rgb(0x26A5E4))).into_any_element(); self.card(n, "telegram", art, "Telegram", (label.into(), (linked && !bad) as u8), body, acts, cx)
    }
    fn tool_cards(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![]; for x in self.list("custom-tools:list") { out.push(self.own(out.len(), &x, cx)); } out.push(self.schedule_card(out.len(), cx)); out.push(self.telegram_card(out.len(), cx)); for (id, on) in self.optional() { if on { out.push(self.builtin(out.len(), id, cx)); } }
        let v = self.v("voice:status"); let key = format!("Shortcut {} · language and shortcut in Settings, Voice.", g(&v, "shortcut").replace('+', " ")); let has = |id: &str| yes(&v["engines"][id], "installed");
        let w = if has("whisper") { let w = &v["engines"]["whisper"]; [format!("Voice typing with whisper.cpp · {} · {}. Writes about 100 languages.", g(w, "modelName"), match g(w, "flavor").as_str() { "cuda" => "on your NVIDIA GPU", "vulkan" => "on your GPU (Vulkan)", _ => "on the CPU" }), key.clone()] }
            else { ["Speak instead of typing: the mic in the chat box and a shortcut that works from any app. Runs fully on this computer and writes about 100 languages.".into(), if cfg!(windows) { "Installs the whisper.cpp engine (NVIDIA: CUDA build, about 650 MB; AMD/Intel: Vulkan build included with Dispatch; else CPU, 21 MB) and the model (large-v3-turbo 547 MB on NVIDIA; small 181 MB on other machines), checksums verified." } else { "Uses the whisper.cpp engine that comes with Dispatch (Metal, on Apple graphics) and downloads the model (large-v3-turbo, 547 MB), checksum verified." }.into()] };
        out.push(self.voice_card(out.len(), "whisper", "Whisper", self.mark("whisper", 0xF5F5F7, cx), w, cx));
        let f = if has("whisper-fp") { ["Whisper tuned for Turkish: as fast and as large as the standard model, with fewer mistakes in everyday Turkish speech.".into(), key.clone()] }
            else { ["Whisper tuned for Turkish: as fast and as large as the standard model, with fewer mistakes in everyday Turkish speech. Runs fully on this computer.".into(), if cfg!(windows) { "Uses the whisper.cpp engine, installed with it when missing. Downloads the model (1.6 GB, kept as 574 MB on NVIDIA), checksum verified. Needs a graphics card." } else { "Uses the whisper.cpp engine that comes with Dispatch (Metal). Downloads the model (1.6 GB, kept as 574 MB), checksum verified." }.into()] };
        out.push(self.voice_card(out.len(), "whisper-fp", "WhisperTurbo-FP", self.mark("whisper", 0xF5F5F7, cx), f, cx));
        let q = if has("qwen-asr") { ["Voice typing with Qwen3-ASR 0.6B · 30 languages, Turkish included · on your graphics card, or the processor without one.".into(), key] }
            else { ["Voice typing with Qwen3-ASR 0.6B: a small model by Qwen that knows 30 languages, Turkish included, and notices the language by itself. Runs fully on this computer.".into(), if cfg!(windows) { "Installs the llama.cpp engine (31 MB, any graphics card or the processor) and the model (about 1 GB), checksums verified. In Turkish it makes a few more mistakes than Whisper large-v3-turbo." } else { "Installs the llama.cpp engine (18 MB, Metal on Apple graphics) and the model (about 1 GB), checksums verified. In Turkish it makes a few more mistakes than Whisper large-v3-turbo." }.into()] };
        out.push(self.voice_card(out.len(), "qwen-asr", "Qwen3-ASR", self.photo("qwen.svg"), q, cx));
        let open = self.press("open", "Open", false, "", |_, _, cx| cx.emit(Ask::Go("brain")), cx); out.push(self.card(out.len(), "memory", self.mark("memory", 0xF5F5F7, cx), "Memory", ("Built in".into(), 1), self.words(&["Long-term memory for the boss only: project and global knowledge graphs it searches instead of rereading everything.".into(), "Based on the official MCP Memory server (open source). Settings are under Settings, Memory.".into()]), vec![open], cx));
        let m = self.v("mcp:status"); let bf = yes(&m, "bellyflop"); out.push(self.card(out.len(), "bellyflop", self.photo("bellyflop.png"), "Bellyflop", (if m.is_null() { "Checking…" } else if bf { "Built in" } else { "Not in this build" }.into(), bf as u8), self.words(&["Lets an agent use this computer: open apps, click, type and read any window. It reads the screen as a short list instead of screenshots, so even cheap models can do it.".into(), "Its own pointer glides to each target while yours stays put. Move your mouse or press Esc to take over. Turn it on for an agent in Agent templates, under Tools, or use the pilot template.".into()]), vec![], cx));
        for (id, name, color, desc, how) in [("rustxng", "RustXNG", 0xE0642F, "Web search and page reading", "official Windows release, checksum verified"), ("ddgs", "DDGS", 0xDE5833, "Image, video and news search", "installed with Python in its own environment")] {
            let on = yes(&m, id); let mut acts = vec![]; if on { acts.extend(self.taken_off(id, name, cx)); } acts.extend(self.reveal(id, cx)); if !m.is_null() && !on { acts.push(self.press("go", "Install", true, id, move |s, w, cx| s.install(id, name, w, cx), cx)); }
            out.push(self.card(out.len(), id, self.mark(id, color, cx), name, (if m.is_null() { "Checking…" } else if on { "Ready" } else { "Not installed" }.into(), on as u8), self.words(&[format!("{desc} · Built in, {}", if on { "ready for agents" } else { how })]), acts, cx));
        }
        out
    }
    fn market_cards(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![]; for x in self.list("market:list") {
            let id = g(&x, "id"); let name = g(&x, "name"); let (there, ours) = (yes(&x, "installed"), yes(&x, "managed")); let repo = g(&x, "repo"); let perms: Vec<String> = super::picker::strings(&x["permissions"]); let mut acts = vec![];
            let go = { let (i, n) = (id.clone(), name.clone()); move |s: &mut Self, w: &mut Window, cx: &mut Context<Self>| { let n = n.clone(); s.run(&i, "market:install", json!([i]), move |s, v, _, cx| s.follow(v.as_str().unwrap_or("").into(), n, Kind::Install, cx), w, cx) } };
            if !there { let small = perms.iter().map(|p| { let mut c = p.chars(); c.next().map(|f| f.to_lowercase().collect::<String>() + c.as_str()).unwrap_or_default() }).collect::<Vec<_>>().join("; "); let text = format!("Downloads {} from GitHub, runs npm install and starts it with Dispatch.{}", repo.replace("https://github.com/", ""), if small.is_empty() { String::new() } else { format!(" It {small}.") }); let (n, go) = (name.clone(), go.clone()); acts.push(self.press("go", "Install", true, &id, move |s, _, cx| s.confirm(format!("Install {n}?"), text.clone(), "Install", false, go.clone(), cx), cx)); }
            if there && ours { acts.push(self.press("update", "Update", false, &id, go, cx)); let (i, n) = (id.clone(), name.clone()); acts.push(self.press("remove", "Remove", false, &id, move |s, _, cx| { let i = i.clone(); s.confirm(format!("Remove {n}?"), "Stops it and deletes the folder Dispatch downloaded it to, including its data.".into(), "Remove", true, move |s, w, cx| s.run(&i, "market:remove", json!([i]), |s, _, w, cx| s.read("market:list", w, cx), w, cx), cx) }, cx)); }
            let r = repo.clone(); acts.push(self.art("link", move |_, _, cx| cx.open_url(&r), "Open on GitHub", cx)); let art = match self.images.get(&id) { Some(p) => img(p.clone()).size(px(48.)).rounded(px(8.)).into_any_element(), None => self.glyph("wrench", cx) };
            out.push(self.card(out.len(), &format!("market-{id}"), art, &name, (if there { "Installed" } else { "Not installed" }.into(), there as u8), self.words(&[g(&x, "description"), format!("{}{}", perms.join(" · "), if there && !ours { " · Set up from your own folder" } else { "" })]), acts, cx));
        }
        for (id, on) in self.optional() { if !on { out.push(self.builtin(out.len(), id, cx)); } } out
    }

    // ── The user's own tool ────────────────────────────────────────────────────────────────────────────────────
    fn edit(&mut self, x: Value, window: &mut Window, cx: &mut Context<Self>) {
        for (e, k) in [(&self.name, "name"), (&self.command, "command"), (&self.cwd, "cwd"), (&self.page, "page")] { let v = g(&x, k); e.update(cx, |i, cx| i.set_value(v, window, cx)); } let n = g(&x, "note"); self.note.update(cx, |i, cx| i.set_value(n, window, cx));
        self.form = Some(json!({ "id": x["id"], "hidden": yes(&x, "hidden"), "autostart": yes(&x, "autostart"), "agents": x["agents"] != json!(false) })); self.form_error.clear(); self.market = false; self.form_open = true;
        self.form_from = if x["id"].is_string() { format!("tool-{}", g(&x, "id")).into() } else { "tool-add".into() }; self.name.update(cx, |i, cx| i.focus(window, cx)); cx.notify();
    }
    fn save_tool(&mut self, start: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.form.clone() else { return }; let val = |e: &Entity<InputState>| e.read(cx).value().to_string(); let command = val(&self.command); let mut v = json!({ "name": val(&self.name), "command": command, "cwd": val(&self.cwd), "page": val(&self.page), "note": self.note.read(cx).value().to_string(), "hidden": f["hidden"], "autostart": f["autostart"], "agents": f["agents"] }); if f["id"].is_string() { v["id"] = f["id"].clone(); } if g(&v, "name").trim().is_empty() { return }
        self.form_error.clear(); ask(&self.store, "custom-tools:save", json!([v]), window, cx, move |s: &mut Self, r, w, cx| match r { Err(e) => s.form_error = e.to_string(), Ok(x) => { s.close_form(w, cx); s.read("custom-tools:list", w, cx); let (id, name) = (g(&x, "id"), g(&x, "name")); if start && !command.trim().is_empty() { s.run(&id, "custom-tools:start", json!([id]), { let id = id.clone(); move |s, _, _, cx| s.follow(format!("ctool-{id}"), name, Kind::Terminal, cx) }, w, cx); } } });
    }
    fn choose(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let pick = (!crate::core::away()).then(|| cx.prompt_for_paths(PathPromptOptions { files: !folder, directories: folder, multiple: false, prompt: None }));
        cx.spawn_in(window, async move |this, cx| { if let Some(p) = super::kit::choose(async move { pick?.await.ok()?.ok()??.into_iter().next() }, json!({ "folder": folder }), cx).await { let _ = this.update_in(cx, |s, w, cx| { let mut put = |e: &Entity<InputState>, v: String| e.update(cx, |i, cx| i.set_value(v, w, cx)); if folder { put(&s.cwd, p.to_string_lossy().into_owned()); } else { let r = runs(&p); put(&s.command, g(&r, "command")); put(&s.cwd, g(&r, "cwd")); if s.name.read(cx).value().is_empty() { s.name.update(cx, |i, cx| i.set_value(g(&r, "name"), w, cx)); } } }); } }).detach();
    }
    /// Folds the form back into the card it came from, then lets it go.
    fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.form_open { return } self.form_open = false; cx.notify();
        cx.spawn_in(window, async move |this, cx| { cx.background_executor().timer(Duration::from_millis(420)).await; let _ = this.update(cx, |s, cx| if !s.form_open { s.form = None; cx.notify(); }); }).detach();
    }
    /// The form for a tool of the user: the card (or the Add button) grows into it. The page behind stays where it is.
    fn form_view(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.form.as_ref()?; let th = t(cx); let open = self.form_open; let full = window.viewport_size(); let (vw, vh) = (f32::from(full.width), f32::from(full.height));
        let editing = f["id"].is_string(); let has = !self.command.read(cx).value().trim().is_empty(); let off = self.name.read(cx).value().trim().is_empty() || !open; let name = self.list("custom-tools:list").iter().find(|x| x["id"] == f["id"]).map(|x| g(x, "name")).unwrap_or_default();
        let w = (vw - 48.).min(660.); let h = (self.form_tall.get() + 64. + 66.).min(vh - 48.); let to = ((vw - w) / 2., (vh - h) / 2., w, h); let p = placed(&self.form_from); let mut from = (f32::from(p.origin.x), f32::from(p.origin.y), f32::from(p.size.width), f32::from(p.size.height)); if from.2 < 1. { from = (to.0 + 20., to.1 + 20., w - 40., h - 40.); }
        let field = |title: &'static str, hint: &'static str, c: AnyElement| col().gap(px(6.)).child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(tr(title))).child(c).when(!hint.is_empty(), |d| d.child(div().text_size(px(12.)).line_height(relative(1.45)).text_color(th.text_3).child(tr(hint))));
        let check = |k: &'static str, title: &'static str, hint: &'static str, flip: bool, can: bool, cx: &mut Context<Self>| { let on = yes(f, k) != flip; let s = switch(k, title, on && can, cx);
            row().gap(px(16.)).child(col().flex_1().min_w_0().gap(px(2.)).child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(if can { th.text } else { th.text_3 }).child(tr(title))).child(div().text_size(px(12.)).line_height(relative(1.45)).text_color(th.text_3).child(tr(hint))))
                .child(if can { s.on_click(cx.listener(move |s, _, _, cx| { if let Some(f) = &mut s.form { let v = yes(f, k); f[k] = json!(!v); } cx.notify(); })) } else { s.opacity(0.45) }) };
        let head = [tr("How it runs"), tr("What your agents know"), tr("Its own page")].map(|x| display(x, 17., cx)); let [h1, h2, h3] = head;
        let group = |title: Div, rows: Vec<AnyElement>| col().gap(px(14.)).child(title.text_color(th.text_2)).children(rows);
        let hint = "Image and video API at http://127.0.0.1:3210. Read GET /help first. Send Authorization: Bearer <token>; the token is in C:\\tools\\image-api\\data\\settings.json.";
        let note = div().flex().child(area_box(&self.note, cx).relative().when(self.note.read(cx).value().is_empty(), |d| d.child(div().absolute().top(px(10.)).left(px(17.)).right(px(16.)).text_size(px(13.)).line_height(px(20.)).text_color(th.text_3).child(hint)))).into_any_element();
        let command = row().gap(px(8.)).child(input_box(&self.command, cx)).child(button("ct-file", "Choose file", false, false, cx).bg(th.selected).on_click(cx.listener(|s, _, w, cx| s.choose(false, w, cx)))).into_any_element();
        let folder = row().gap(px(8.)).child(input_box(&self.cwd, cx)).child(button("ct-folder", "Choose folder", false, false, cx).bg(th.selected).on_click(cx.listener(|s, _, w, cx| s.choose(true, w, cx)))).into_any_element();
        let seen = self.form_tall.clone(); let meter = canvas(move |b, w, _| { let h = f32::from(b.size.height); if (h - seen.get()).abs() > 0.5 { seen.set(h); let v = w.current_view(); w.on_next_frame(move |_, cx| cx.notify(v)); } }, |_, _, _, _| {}).absolute().inset_0();
        let fields = col().relative().child(meter).gap(px(26.)).px(px(24.)).pt(px(6.)).pb(px(22.))
            .child(field("Name", "", div().flex().child(input_box(&self.name, cx)).into_any_element()))
            .child(group(h1, vec![field("Command", "Dispatch runs it in a terminal of its own. Leave it empty when the tool runs without Dispatch.", command).into_any_element(), field("Folder", "Where the command runs.", folder).into_any_element(),
                check("autostart", "Start with Dispatch", if has { "Runs the command each time Dispatch opens." } else { "Needs a command." }, false, has, cx).into_any_element()]))
            .child(group(h2, vec![field("Note", "What it does and how to use it, in your own words. Agents read exactly this.", note).into_any_element(), check("agents", "Tell agents about it", "Off: the tool is only for you.", false, true, cx).into_any_element()]))
            .child(group(h3, vec![field("Address", "A web page of the tool on this computer. Left empty, Dispatch looks for one itself.", div().flex().child(input_box(&self.page, cx)).into_any_element()), check("hidden", "Show in the rail", "Opens the page from the menu on the left.", true, true, cx)].into_iter().map(IntoElement::into_any_element).collect()));
        let art = f["id"].as_str().and_then(|id| self.images.get(id)).map(|p| img(p.clone()).size(px(30.)).rounded(px(7.)));
        let shut = cx.listener(|s: &mut Self, _: &MouseDownEvent, w, cx| s.close_form(w, cx));
        let inside = col().absolute().top_0().left_0().w(px(w)).h(px(h))
            .child(row().flex_none().h(px(64.)).pl(px(24.)).pr(px(16.)).gap(px(12.)).children(art).child(display(if editing { format!("Edit {name}") } else { tr("Add a tool").to_string() }, 24., cx).flex_1().min_w_0().truncate()).child(round("ct-x", "x", "Close", cx).on_click(cx.listener(|s, _, w, cx| s.close_form(w, cx)))))
            .child(div().id("ct-fields").flex_1().min_h_0().overflow_y_scroll().child(fields))
            .child(row().flex_none().h(px(66.)).px(px(24.)).gap(px(8.)).border_t_1().border_color(th.line).child(div().flex_1().min_w_0().text_size(px(12.5)).line_height(relative(1.35)).text_color(th.danger).line_clamp(2).child(self.form_error.clone()))
                .child(button("ct-no", "Cancel", false, false, cx).on_click(cx.listener(|s, _, w, cx| s.close_form(w, cx)))).when(has, |d| d.child(button("ct-only", "Save", false, off, cx).bg(th.selected).when(!off, |b| b.on_click(cx.listener(|s, _, w, cx| s.save_tool(false, w, cx))))))
                .child(button("ct-save", if has { "Save and start" } else { "Save tool" }, true, off, cx).when(!off, |b| b.on_click(cx.listener(move |s, _, w, cx| s.save_tool(has, w, cx))))));
        let go = || SpringAnimation::new(SpringConfig::new(330., 36., 1.)).to(if open { 1f32 } else { 0f32 }).from(0f32); let (low, high) = (th.hover, th.surface);
        // The fields keep their final size all the way, so no text moves inside; they come in once there is room and go first.
        let inside = inside.with_spring("ct-in", go(), |e, v| e.opacity(((v - 0.35) / 0.5).clamp(0., 1.)));
        let panel = div().id("ct-panel").absolute().overflow_hidden().rounded(px(24.)).shadow_lg().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(inside)
            .with_spring("ct-grow", go(), move |e, v| { let v = v.clamp(0., 1.); let m = |a: f32, b: f32| px(a + (b - a) * v); e.left(m(from.0, to.0)).top(m(from.1, to.1)).w(m(from.2, to.2)).h(m(from.3, to.3)).bg(motion::mix(low, high, v)).opacity((v / 0.12).min(1.)) });
        Some(deferred(anchored().position(point(px(0.), px(0.))).child(div().id("tool-form").w(full.width).h(full.height).when(open, |d| d.occlude()).on_mouse_down(MouseButton::Left, shut)
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| if e.keystroke.key == "escape" { s.close_form(w, cx); cx.stop_propagation(); })).child(panel)
            .with_spring("ct-dark", go(), |e, v| e.bg(black().opacity(0.62 * v.clamp(0., 1.)))))).with_priority(1).into_any_element())
    }

    // ── Plugins ────────────────────────────────────────────────────────────────────────────────────────────────
    fn conns(&self) -> Vec<Value> { self.v("connectors:list")["connections"].as_array().cloned().unwrap_or_default() }
    fn pending(&self, app: &str) -> Vec<String> { super::picker::strings(&self.v("connectors:list")["pending"]).into_iter().filter(|x| x == app || x.starts_with(&format!("{app}__"))).collect() }
    fn find_logos(&mut self, cx: &App) { let mut want: Vec<String> = self.v("connectors:catalog")["items"].as_array().into_iter().flatten().map(|x| if g(x, "icon").is_empty() { g(x, "id") } else { g(x, "icon") }).collect(); want.sort(); for k in want { let f = ["svg", "png"].iter().map(|e| format!("connectors/{k}.{e}")).find(|p| matches!(cx.asset_source().load(p), Ok(Some(_)))); self.logos.insert(k, f.map(SharedString::from)); } }
    fn name_boxes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conns = self.conns(); self.labels.retain(|k, _| conns.iter().any(|c| g(c, "id") == *k)); let mut n: HashMap<String, usize> = HashMap::new();
        for c in conns { let i = n.entry(app_of(&c)).or_default(); *i += 1; let id = g(&c, "id"); if self.labels.contains_key(&id) { continue } let (hint, label) = (format!("Account {i}"), g(&c, "label")); let e = cx.new(|cx| { let mut s = InputState::new(window, cx).placeholder(hint); s.set_value(label.clone(), window, cx); s }); let id2 = id.clone();
            self._label_subs.push(cx.subscribe_in(&e, window, move |s: &mut Self, i, e: &InputEvent, w, cx| if matches!(e, InputEvent::Blur | InputEvent::PressEnter { .. }) { let v = i.read(cx).value().trim().to_string(); let old = s.conns().iter().find(|c| g(c, "id") == id2).map(|c| g(c, "label")).unwrap_or_default(); if v != old { ask(&s.store, "connectors:rename", json!([id2, v]), w, cx, |s: &mut Self, _, w, cx| s.read("connectors:list", w, cx)); } })); self.labels.insert(id, e); }
    }
    fn connect(&mut self, id: String, args: Value, window: &mut Window, cx: &mut Context<Self>) { self.plug_error = Default::default(); cx.notify(); ask(&self.store, "connectors:connect", args, window, cx, move |s: &mut Self, r, w, cx| { if let Err(e) = r { let e = e.to_string(); if !e.ends_with("cancelled") { s.plug_error = (id, e); } } s.read("connectors:list", w, cx); }); }
    fn add(&mut self, x: Value, another: bool, window: &mut Window, cx: &mut Context<Self>) {
        let id = g(&x, "id"); if another { self.open.insert(id.clone()); } if needs_key(&x) { return self.sheet(Sheet::Key { item: x, another, id: String::new() }, window, cx) } let args = if another { json!([{ "catalog": id, "another": true }]) } else { json!([id]) }; self.connect(id, args, window, cx);
    }
    fn reconnect(&mut self, c: Value, window: &mut Window, cx: &mut Context<Self>) {
        let app = app_of(&c); let item = self.v("connectors:catalog")["items"].as_array().and_then(|l| l.iter().find(|x| g(x, "id") == app).cloned()); let id = g(&c, "id");
        match item { Some(x) if needs_key(&x) => self.sheet(Sheet::Key { item: x, another: false, id }, window, cx), Some(_) => self.connect(id.clone(), json!([{ "catalog": app, "id": id }]), window, cx), None => self.connect(id, json!([{ "name": c["name"], "url": c["url"] }]), window, cx) }
    }
    fn sheet(&mut self, s: Sheet, window: &mut Window, cx: &mut Context<Self>) {
        for e in [&self.first, &self.second, &self.secret] { e.update(cx, |i, cx| i.set_value("", window, cx)); } let hint = if matches!(s, Sheet::Address) { "My company tools" } else { "Work, Personal…" }; self.first.update(cx, |i, cx| i.set_placeholder(hint, window, cx));
        let to = match &s { Sheet::Key { another: false, .. } => self.secret.clone(), _ => self.first.clone() }; to.update(cx, |i, cx| i.focus(window, cx)); self.sheet = Some(s); self.sheet_error.clear(); self.sheet_busy = false; cx.notify();
    }
    fn sheet_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let val = |e: &Entity<InputState>| e.read(cx).value().trim().to_string(); let args = match &self.sheet { None => return, Some(Sheet::Key { item, another, id }) => { if val(&self.secret).is_empty() { return } let mut v = json!({ "name": item["name"], "url": item["url"], "token": val(&self.secret), "catalog": item["id"], "label": val(&self.first) }); if *another { v["another"] = json!(true); } if !id.is_empty() { v["id"] = json!(id); } v } Some(Sheet::Address) => { if val(&self.first).is_empty() || val(&self.second).is_empty() { return } json!({ "name": val(&self.first), "url": val(&self.second) }) } };
        self.sheet_busy = true; self.sheet_error.clear(); cx.notify(); ask(&self.store, "connectors:connect", json!([args]), window, cx, |s: &mut Self, r, w, cx| { s.sheet_busy = false; match r { Ok(_) => s.sheet = None, Err(e) => s.sheet_error = e.to_string() } s.read("connectors:list", w, cx); });
    }
    fn sheet_view(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sheet = self.sheet.as_ref()?; let th = t(cx); let val = |e: &Entity<InputState>| !e.read(cx).value().trim().is_empty(); let field = |l: String, e: &Entity<InputState>| col().gap(px(6.)).child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(th.text_2).child(l)).child(div().px(px(4.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).text_size(px(13.)).child(Input::new(e).appearance(false).bordered(false))); let soft = |x: String| div().text_size(px(12.5)).line_height(relative(1.5)).text_color(th.text_3).child(x);
        let (title, body, ready, wait) = match sheet {
            Sheet::Key { item, another, .. } => { let n = g(item, "name"); let env = !g(item, "keyEnv").is_empty(); let what = if !env { "Token".into() } else if g(item, "keyLabel").is_empty() { "API key".into() } else { g(item, "keyLabel") }; let url = g(item, "tokenUrl");
                (if *another { format!("Add another {n} account") } else { format!("Connect {n}") }, col().gap(px(12.)).when(*another, |d| d.child(field("Account name".into(), &self.first))).child(field(what, &self.secret)).child(soft(format!("{}. {}", g(item, "tokenHelp"), if env { format!("Dispatch checks it with {n}, stores it encrypted on this computer and gives it only to the {n} server it starts for an agent.") } else { "It is stored encrypted on this computer and never shown to agents.".into() })))
                    .when(!url.is_empty(), |d| d.child(row().id("mcp-link").control("Create a token").gap(px(6.)).cursor_pointer().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(if env { format!("Open your {n} keys") } else { "Create a token".into() }).child(icon("link", 13., th.text_2)).on_click(move |_, _, cx| cx.open_url(&url)))), val(&self.secret), "Checking…") }
            Sheet::Address => ("Add an MCP server".into(), col().gap(px(12.)).child(field("Name".into(), &self.first)).child(field("Address".into(), &self.second)).child(soft("A remote MCP server (Streamable HTTP). If it needs a sign-in, your browser opens.".into())), val(&self.first) && val(&self.second), "Waiting for the browser…"),
        };
        let body = body.when(!self.sheet_error.is_empty(), |d| d.child(div().text_size(px(12.5)).text_color(th.danger).child(self.sheet_error.clone()))); let me = cx.entity().downgrade(); let shut = Rc::new(move |w: &mut Window, cx: &mut App| { let _ = me.update(cx, |s, cx| { if s.sheet_busy && matches!(s.sheet, Some(Sheet::Address)) { ask(&s.store, "connectors:cancel", json!(["custom"]), w, cx, |_: &mut Self, _, _, _| {}); } s.sheet = None; cx.notify(); }); }); let s2 = shut.clone();
        let foot = row().justify_end().gap(px(8.)).child(button("sheet-no", "Cancel", false, false, cx).on_click(move |_, w, cx| s2(w, cx))).child(button("sheet-yes", if self.sheet_busy { wait } else { "Connect" }, true, self.sheet_busy || !ready, cx).on_click(cx.listener(|s, _, w, cx| s.sheet_save(w, cx))));
        Some(modal("sheet", title, 460., body.into_any_element(), foot.into_any_element(), shut, window, cx))
    }
    fn logo(&self, key: &str, name: &str, cx: &App) -> AnyElement { row().size(px(38.)).flex_none().justify_center().child(match self.logos.get(key) { Some(Some(p)) => img(p.clone()).size(px(20.)).into_any_element(), _ => div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t(cx).text).child(name.chars().next().unwrap_or('?').to_uppercase().to_string()).into_any_element() }).into_any_element() }
    fn stop_wait(&self, app: &str, cx: &mut Context<Self>) -> AnyElement { let th = t(cx); let ids = self.pending(app); row().flex_none().gap(px(6.)).text_size(px(12.5)).text_color(th.text_2).child(crate::lang::literal("Finish in your browser")).child(button("mcp-cancel", "Cancel", false, false, cx).h(px(28.)).px(px(10.)).on_click(cx.listener(move |s, _, w, cx| for id in &ids { ask(&s.store, "connectors:cancel", json!([id]), w, cx, |s: &mut Self, _, w, cx| s.read("connectors:list", w, cx)); }))).into_any_element() }
    fn item(&self, n: usize, x: &Value, half: bool, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let hover = th.hover; let id = g(x, "id"); let name = g(x, "name"); let conns = self.conns(); let c = conns.iter().find(|c| g(c, "id") == id).cloned(); let count = conns.iter().filter(|c| app_of(c) == id).count(); let bad = (self.plug_error.0 == id).then(|| self.plug_error.1.clone());
        let state = |label: &'static str| row().h(px(28.)).px(px(8.)).gap(px(4.)).rounded(px(8.)).cursor_pointer().text_size(px(12.5)).text_color(th.text_2).soft(hover).child(tr(label));
        let act = if !self.pending(&id).is_empty() { self.stop_wait(&id, cx) } else { match c { Some(c) if c["status"] == json!("connected") => { let (i, x2) = (id.clone(), x.clone()); row().flex_none().child(state("Connected").id("mcp-on").control(format!("{name} is connected")).when(count > 1, |d| d.child(mono(count.to_string(), 11., cx))).on_click(cx.listener(move |s, _, _, cx| { s.open.insert(i.clone()); s.connected = true; s.shown += 1; cx.notify(); }))).when(!g(x, "url").starts_with("http://127.0.0.1"), |d| d.child(round("mcp-more", "plus", "Add another account", cx).on_click(cx.listener(move |s, _, w, cx| s.add(x2.clone(), true, w, cx))))).into_any_element() } Some(c) => state("Reconnect").id("mcp-again").control(format!("Reconnect {name}")).on_click(cx.listener(move |s, _, w, cx| s.reconnect(c.clone(), w, cx))).into_any_element(), None => { let x2 = x.clone(); round("mcp-add", "plus", "Connect", cx).on_click(cx.listener(move |s, _, w, cx| s.add(x2.clone(), false, w, cx))).into_any_element() } } };
        let key = if g(x, "icon").is_empty() { id.clone() } else { g(x, "icon") };
        row().id(("mcp", n)).when(half, |d| d.w(relative(0.5))).when(!half, |d| d.w_full()).min_w_0().child(row().w_full().min_w_0().gap(px(14.)).px(px(8.)).py(px(9.)).rounded(px(12.)).soft(hover).child(self.logo(&key, &name, cx)).child(col().flex_1().min_w_0().child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(name)).child(div().truncate().text_size(px(12.5)).text_color(if bad.is_some() { th.danger } else { th.text_3 }).child(bad.unwrap_or_else(|| g(x, "desc"))))).child(act)).into_any_element()
    }
    fn browse(&self, half: bool, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let cat = self.v("connectors:catalog"); let q = self.query.read(cx).value().trim().to_lowercase(); let items = cat["items"].as_array().cloned().unwrap_or_default(); let shown: Vec<&Value> = items.iter().filter(|x| q.is_empty() || format!("{} {}", g(x, "name"), g(x, "desc")).to_lowercase().contains(&q)).collect(); let mut n = 0;
        let groups = cat["groups"].as_array().into_iter().flatten().enumerate().filter_map(|(i, gr)| { let list: Vec<&&Value> = shown.iter().filter(|x| x["group"] == gr["id"]).collect(); if list.is_empty() { return None } let rows = list.iter().map(|x| { n += 1; self.item(n, x, half, cx) }).collect::<Vec<_>>(); Some(motion::rise(col().pt(px(26.)).child(display(g(gr, "name"), 20., cx)).child(div().mt(px(2.)).mb(px(8.)).text_size(px(12.5)).text_color(th.text_3).child(g(gr, "desc"))).child(div().flex().flex_wrap().mx(px(-8.)).children(rows)), ("mcp-group", self.shown * 100 + i as u64), 12., 50 * i.min(5) as u64, cx)) }).collect::<Vec<_>>();
        col().child(div().flex().items_end().gap(px(24.)).child(div().flex_1().min_w_0().text_size(px(13.5)).line_height(relative(1.5)).text_color(th.text_2).child(crate::lang::literal("Connect an app once and every agent can use it. Click +, sign in in the browser that opens, done. Claude, Codex, OpenCode and GitHub Copilot agents get the tools when they start.")))
            .child(row().w(px(260.)).h(px(34.)).flex_none().pl(px(10.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).text_size(px(13.)).child(icon("search", 14., th.text_3)).child(div().flex_1().child(Input::new(&self.query).appearance(false).bordered(false)))))
            .when(shown.is_empty() && !items.is_empty(), |d| d.child(div().py(px(24.)).text_size(px(13.)).text_color(th.text_3).child(format!("Nothing matches \"{q}\". Add it by address if it has a remote MCP server.")))).children(groups).child(div().pt(px(22.)).text_size(px(12.5)).text_color(th.text_3).child(crate::lang::literal("Gmail, Google Calendar and Google Drive only allow Google's own apps, so they are not listed."))).into_any_element()
    }
    fn accounts(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let hover = th.hover; let mut conns = self.conns(); conns.sort_by_key(|c| c["addedAt"].as_i64()); let items = self.v("connectors:catalog")["items"].as_array().cloned().unwrap_or_default();
        if conns.is_empty() { return col().items_center().gap(px(10.)).py(px(80.)).child(display("Nothing connected yet", 26., cx)).child(div().text_size(px(13.)).text_color(th.text_2).child(crate::lang::literal("Pick an app under Browse. After you sign in it shows up here, where you can reconnect or log out."))).child(button("mcp-browse", "Browse apps", true, false, cx).on_click(cx.listener(|s, _, _, cx| { s.connected = false; s.shown += 1; cx.notify(); }))).into_any_element() }
        let mut apps: Vec<(String, Vec<Value>)> = vec![]; for c in conns { let a = app_of(&c); match apps.iter_mut().find(|x| x.0 == a) { Some(x) => x.1.push(c), None => apps.push((a, vec![c])) } }
        let trouble = |c: &Value, long: bool| if c["status"] == json!("expired") { if long { "Sign-in expired. Agents do not get it until you reconnect." } else { "Sign-in expired" }.to_string() } else if g(c, "error").is_empty() { "Could not reach it".into() } else { g(c, "error") };
        let rows = apps.into_iter().enumerate().map(|(n, (app, accts))| { let first = accts[0].clone(); let item = items.iter().find(|x| g(x, "id") == app).cloned(); let open = self.open.contains(&app); let bad = accts.iter().filter(|c| c["status"] != json!("connected")).count(); let wait = !self.pending(&app).is_empty(); let tools = first["tools"].as_i64().map(|n| format!("{n} tools")).unwrap_or_default(); let name = g(&first, "name");
            let (line, red) = if wait { ("Waiting for the browser…".to_string(), false) } else if self.plug_error.0 == app { (self.plug_error.1.clone(), true) } else if accts.len() > 1 { (join(&[format!("{} accounts", accts.len()), tools, if bad > 0 { format!("{bad} need{} a reconnect", if bad == 1 { "s" } else { "" }) } else { String::new() }]), false) } else if bad == 0 { (join(&[if tools.is_empty() { "Connected".into() } else { tools }, if yes(&first, "custom") { g(&first, "url") } else { String::new() }, format!("added {}", day(&first["addedAt"]))]), false) } else { (trouble(&first, true), true) };
            let a2 = app.clone(); let key = item.as_ref().map(|x| if g(x, "icon").is_empty() { app.clone() } else { g(x, "icon") }).unwrap_or_else(|| g(&first, "icon"));
            let chev = icon("chevron-down", 14., th.text_3).with_spring(("mcp-chev", n), SpringAnimation::new(motion::spring(cx)).to(if open { 180f32 } else { 0f32 }), |e, v| e.with_transformation(Transformation::rotate(radians(v.to_radians()))));
            let head = row().id(("mcp-app", n)).control(name.clone()).w_full().gap(px(14.)).px(px(8.)).py(px(11.)).rounded(px(12.)).cursor_pointer().soft(hover).child(self.logo(&key, &name, cx)).child(col().flex_1().min_w_0().child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(name.clone())).child(div().truncate().text_size(px(12.5)).text_color(if red { th.danger } else { th.text_3 }).child(line))).when(bad > 0 && !open, |d| d.child(div().text_size(px(12.)).text_color(th.waiting).child(crate::lang::literal("Reconnect")))).child(chev).on_click(cx.listener(move |s, _, _, cx| { if !s.open.remove(&a2) { s.open.insert(a2.clone()); } cx.notify(); }));
            let fold = open.then(|| { let lines = accts.iter().enumerate().map(|(i, c)| { let id = g(c, "id"); let on = c["status"] == json!("connected"); let wait = self.pending(&id).contains(&id); let (c2, c3, i2) = (c.clone(), c.clone(), id.clone()); let text = if wait { "Waiting for the browser…".into() } else if on { join(&[c["tools"].as_i64().map(|n| format!("{n} tools")).unwrap_or_else(|| "Connected".into()), format!("added {}", day(&c["addedAt"]))]) } else { trouble(c, false) };
                    row().id(("mcp-acc", i)).min_h(px(40.)).gap(px(10.)).child(div().w(px(170.)).flex_none().rounded(px(8.)).soft(hover).text_size(px(13.)).children(self.labels.get(&id).map(|e| Input::new(e).appearance(false).bordered(false)))).child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).text_color(if on || wait { th.text_3 } else { th.danger }).child(text))
                        .child(if on { round("mcp-check", "refresh-cw", "Check the connection", cx).on_click(cx.listener(move |s, _, w, cx| ask(&s.store, "connectors:check", json!([i2]), w, cx, |s: &mut Self, _, w, cx| s.read("connectors:list", w, cx)))).into_any_element() } else { button("mcp-re", "Reconnect", false, wait, cx).h(px(30.)).bg(th.raised).on_click(cx.listener(move |s, _, w, cx| s.reconnect(c2.clone(), w, cx))).into_any_element() })
                        .child(button("mcp-out", "Log out", false, false, cx).h(px(30.)).on_click(cx.listener(move |s, _, _, cx| { let c = c3.clone(); let who = if g(&c, "label").is_empty() { g(&c, "name") } else { format!("{} ({})", g(&c, "name"), g(&c, "label")) }; s.confirm(format!("Log out of {who}?"), "Dispatch forgets the sign-in. Agents lose these tools the next time they start.".into(), "Log out", true, move |s, w, cx| s.run("mcp", "connectors:remove", json!([g(&c, "id")]), |s, _, w, cx| s.read("connectors:list", w, cx), w, cx), cx) }))) }).collect::<Vec<_>>();
                let more = item.filter(|_| !yes(&first, "custom")).map(|x| { let oauth = x["auth"] == json!("oauth"); let nm = g(&x, "name"); col().gap(px(4.)).pb(px(10.)).child(if wait { self.stop_wait(&app, cx) } else { row().child(row().id("mcp-another").control("Add another account").h(px(30.)).px(px(10.)).ml(px(-10.)).gap(px(6.)).rounded_full().cursor_pointer().soft(hover).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(icon("plus", 13., th.text_2)).child(tr("Add another account")).on_click(cx.listener(move |s, _, w, cx| s.add(x.clone(), true, w, cx)))).into_any_element() }).when(oauth && !wait, |d| d.child(div().text_size(px(12.)).line_height(relative(1.5)).text_color(th.text_3).child(format!("Your browser opens. Sign in there with the other account; if it picks the current one, sign out of {nm} in the browser first.")))) });
                motion::rise(col().pl(px(60.)).pr(px(8.)).children(lines).children(more), ("mcp-fold", n), -8., 0, cx) });
            div().w_full().border_b_1().border_color(th.line).child(head).children(fold) }).collect::<Vec<_>>();
        col().children(rows).child(div().pt(px(22.)).text_size(px(12.5)).text_color(th.text_3).child(crate::lang::literal("Agents that are already running get changes the next time they start. Antigravity, Gemini and Qoder agents do not get Plugins yet."))).into_any_element()
    }
}
impl Render for Extensions {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let hover = th.hover; let wide = f32::from(window.viewport_size().width) - 116. - 64.; let w = wide.min(1040.); let cols = (((w + 14.) / 334.) as u16).max(1); let me = cx.entity().downgrade(); let part = self.part;
        let tabs = section_tabs("ext-tabs", &["Tools", "Plugins"], part, move |i, _, cx| { let _ = me.update(cx, |s, cx| { s.part = i; s.shown += 0; s.over = None; s.under = None; cx.notify(); }); }, cx);
        let lead = |x: &'static str| div().max_w(px(900.)).mb(px(18.)).text_size(px(13.5)).line_height(relative(1.5)).text_color(th.text_2).child(x); self.cols = cols as usize; self.above.borrow_mut().clear(); 
        let grid = move |cards: Vec<AnyElement>, above: Vec<(bool, usize)>| { let mut cards: Vec<(u8, AnyElement)> = cards.into_iter().enumerate().map(|(i, c)| (above.iter().find(|a| a.1 == i).map_or(0, |a| 1 + a.0 as u8), c)).collect(); cards.sort_by_key(|c| c.0); div().grid().grid_cols(cols).gap(px(14.)).children(cards.into_iter().map(|c| c.1)) }; let error = (!self.error.is_empty()).then(|| div().py(px(14.)).text_size(px(13.)).text_color(th.danger).child(self.error.clone()));
        let body = if part == 1 {
            let n = { let mut a: Vec<String> = self.conns().iter().map(app_of).collect(); a.sort(); a.dedup(); a.len() }; let on = self.connected;
            let seg = row().relative().p(px(3.)).rounded_full().bg(th.bg).child(motion::glide_x(div().top(px(3.)).h(px(28.)).rounded_full().bg(th.selected), "mcp-seg", if on { 93. } else { 3. }, if on { 112. } else { 90. }, cx)).children([("Browse", 90., false), ("Connected", 112., true)].into_iter().map(|(x, w, v)| row().id(x).control(x).relative().w(px(w)).h(px(28.)).gap(px(6.)).justify_center().rounded_full().cursor_pointer().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(if on == v { th.text } else { th.text_3 }).child(x).when(v && n > 0, |d| d.child(mono(n.to_string(), 11., cx).text_color(th.text_3))).on_click(cx.listener(move |s, _, _, cx| { if s.connected != v { s.connected = v; s.shown += 1; cx.notify(); } }))));
            col().child(row().gap(px(20.)).mb(px(14.)).child(display("Plugins", 46., cx)).child(seg).child(div().flex_1()).child(button("mcp-address", "Add by address", false, false, cx).bg(th.raised).on_click(cx.listener(|s, _, w, cx| s.sheet(Sheet::Address, w, cx))))).child(if on { self.accounts(cx) } else { self.browse(w > 760., cx) }).children(error).into_any_element()
        } else if self.market {
            let on = self.v("ui:get")["toolUpdates"] != json!(false); let auto = row().flex_none().gap(px(10.)).text_size(px(13.)).text_color(th.text_2).child(tr("Update tools when Dispatch opens")).child(switch("tool-updates", "Update tools when Dispatch opens", on, cx).on_click(cx.listener(move |s, _, w, cx| {
                s.data.entry("ui:get".into()).or_insert_with(|| json!({}))["toolUpdates"] = json!(!on); s.run("tool-updates", "ui:set", json!([{ "toolUpdates": !on }]), |s, _, w, cx| s.read("ui:get", w, cx), w, cx); })));
            let cards = self.market_cards(cx); let above = self.above.borrow().clone(); let mut ids: Vec<String> = self.list("market:list").iter().map(|x| format!("market-{}", g(x, "id"))).collect(); ids.extend(self.optional().iter().filter(|o| !o.1).map(|o| o.0.to_string())); let foot = self.foot(&ids, cols as usize); let wait = !self.data.contains_key("market:list");
            col().child(row().gap(px(16.)).mb(px(8.)).child(row().id("market-back").control("Tools").h(px(34.)).px(px(12.)).gap(px(4.)).rounded_full().cursor_pointer().soft(hover).text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(icon("chevron-right", 14., th.text_2).with_transformation(Transformation::rotate(radians(std::f32::consts::PI)))).child(tr("Tools")).on_click(cx.listener(|s, _, _, cx| { s.market = false; s.shown += 0; cx.notify(); }))).child(display("Market", 46., cx)).child(div().flex_1()).child(auto)).child(lead(if wait { "Loading the market…" } else { "Tools picked for Dispatch. Each one runs on this computer, shows its own tab in the rail and tells your agents how to use it." })).child(grid(cards, above)).child(div().h(px(foot))).children(error).into_any_element()
        } else {
            let cards = self.tool_cards(cx); let above = self.above.borrow().clone(); let last: Vec<String> = { let mut l: Vec<String> = vec!["-".into(); cards.len().saturating_sub(5)]; l.extend(["whisper", "qwen-asr", "memory", "bellyflop", "rustxng", "ddgs"].map(String::from).into_iter().skip(6usize.saturating_sub(cards.len() - l.len()))); l }; let foot = self.foot(&last, cols as usize); let list = self.schedule_list(cx);
            col().child(row().gap(px(8.)).mb(px(8.)).child(display("Tools", 46., cx)).child(div().flex_1()).child(button("market", "Market", false, false, cx).bg(th.raised).on_click(cx.listener(|s, _, w, cx| { s.market = true; s.read("market:list", w, cx); cx.notify(); }))).child(button("tool-add", "Add tool", false, false, cx).bg(th.raised).child(place("tool-add")).relative().on_click(cx.listener(|s, _, w, cx| s.edit(json!({}), w, cx)))))
                .child(lead("Local tools your agents can use. Turn a tool on for an agent in Agent templates, under Tools. More tools are in the Market. Everything a tool generates or downloads shows up under Outputs in the side panel.")).child(grid(cards, above)).child(div().h(px(if list.is_some() { 0. } else { foot }))).when_some(list, |d, l| d.child(div().pt(px(14.)).child(l))).children(error).into_any_element()
        };
        let task = self.task.as_ref().map(|j| { let words = match (j.kind, j.done) { (Kind::Terminal, _) => format!("{} · terminal", j.label), (_, Some(0)) => "Finished".into(), (_, Some(c)) => format!("Exited with code {c}"), (Kind::Remove, _) => format!("Uninstalling {}…", j.label), _ => format!("Installing {}…", j.label) }; let hint = if j.label == "ComfyUI" && j.kind == Kind::Install { "Downloads the official Windows portable build (several GB)." } else { "" };
            drawer_in(true, words, hint, button("tool-task", if j.done.is_some() || j.kind == Kind::Terminal { "Close" } else { "Hide" }, false, false, cx).on_click(cx.listener(|s, _, w, cx| s.close_task(w, cx))).into_any_element(), j.view.clone(), cx) })
            .map(|d| { let h = (f32::from(window.viewport_size().height) * 0.38).max(220.); let low = self.task_shut; div().w_full().flex_none().overflow_hidden().child(div().w_full().h(px(h)).child(d)).with_spring("task-fold", SpringAnimation::new(SpringConfig::new(300., 35., 1.)).to(if low { 0f32 } else { 1f32 }).from(0f32), move |e, v| e.h(px(h * v.clamp(0., 1.)))) });
        col().size_full().child(tabs).child(div().id(("ext", part * 2 + self.market as usize)).flex_1().min_h_0().overflow_y_scroll().child(div().w_full().max_w(px(1104.)).mx_auto().px(px(32.)).pt(px(14.)).pb(px(32.)).child(body))).children(task).children(self.sheet_view(window, cx)).children(self.form_view(window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn times_ahead_read_well() { assert_eq!(until(30_000, 0), "in a minute"); assert_eq!(until(300_000, 0), "in 5 min"); assert_eq!(until(3 * 3_600_000, 0), "in 3 h"); }
    #[::core::prelude::v1::test]
    fn a_chosen_file_becomes_a_command() { let r = runs(std::path::Path::new("C:/my tools/image-api.py")); assert_eq!(r["command"], "python \"C:/my tools/image-api.py\""); assert_eq!(r["name"], "image api"); assert_eq!(r["cwd"], "C:/my tools"); }
    #[::core::prelude::v1::test]
    fn pictures_come_from_data_addresses() { assert!(picture("data:image/png;base64,iVBORw0KGgo=").is_some()); assert!(picture("https://x/y.png").is_none()); }
    #[::core::prelude::v1::test]
    fn accounts_belong_to_their_app() { assert_eq!(app_of(&json!({ "id": "github__2", "catalog": "github" })), "github"); assert_eq!(app_of(&json!({ "id": "custom-1" })), "custom-1"); }
}
