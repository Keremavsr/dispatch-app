//! The user's own AI servers on the Providers page: the form that adds one (where it is, then which of its models to
//! use) and the list of saved ones. Every chosen model becomes a provider of its own.
use super::{kit::*, overlay::{Ask, Confirm}, picker::{small_window, window_mark}};
use crate::{assets::custom_icon, model::{Feed, Store}, motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::input::{Input, InputEvent, InputState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc, time::{Duration, Instant}};

fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn words(v: &Value) -> Vec<String> { super::picker::strings(v) }
const PAGE: usize = 24;
/// A server on this computer or this network: there you pick the one model you run.
fn near(url: &str) -> bool { let u = url.trim().to_lowercase(); let Some(rest) = u.strip_prefix("http://").or(u.strip_prefix("https://")) else { return false }; ["localhost", "127.", "0.0.0.0", "[::1]", "192.168.", "10."].iter().any(|h| rest.starts_with(h)) }
/// A picture of the user's, as the small square the saved list keeps.
fn square(file: &std::path::Path) -> anyhow::Result<String> {
    use base64::Engine as _; if std::fs::metadata(file)?.len() > 5 << 20 { anyhow::bail!("Choose an image smaller than 5 MB.") }
    let p = image::ImageReader::open(file)?.with_guessed_format()?.decode().map_err(|_| anyhow::anyhow!("Could not open this image."))?.resize_exact(256, 256, image::imageops::FilterType::Lanczos3); let mut out = std::io::Cursor::new(vec![]); p.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(out.into_inner())))
}

pub struct Custom {
    store: Entity<Store>, items: Vec<Value>, open: bool, shut: Option<Instant>, edit: Option<Value>, icon: String, has_key: bool, turn: u64, pub scroll: ScrollHandle,
    url: Entity<InputState>, name: Entity<InputState>, key: Entity<InputState>, manual: Entity<InputState>, context: Entity<InputState>, query: Entity<InputState>, icon_query: Entity<InputState>,
    models: Option<Vec<String>>, other: Vec<String>, contexts: Value, picked: Vec<String>, shown: usize, typing: bool, busy: &'static str, status: Option<(String, bool)>, icons: bool, saved: String, tall: [Rc<Cell<f32>>; 3], _subs: Vec<Subscription>,
}
impl EventEmitter<Ask> for Custom {}
impl Custom {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut field = |hint: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let (url, name, manual, context, query, icon_query) = (field("https://…/v1  or  http://127.0.0.1:8080/v1"), field("EVREN"), field("deepseek-v4.1-flash"), field("Auto · what the server lists for each model, else 1000000"), field("Search models…"), field("Search icons…"));
        let key = cx.new(|cx| InputState::new(window, cx).placeholder(crate::lang::literal("Paste the key from the provider's site")).masked(true));
        let mut subs: Vec<Subscription> = [&url, &name, &manual, &icon_query].into_iter().map(|e| cx.observe(e, |_, _, cx| cx.notify())).collect();
        for e in [&url, &name, &key] { subs.push(cx.subscribe(e, |s: &mut Self, _, e: &InputEvent, cx| if matches!(e, InputEvent::Change) && s.busy.is_empty() { s.status = None; cx.notify(); })); }
        subs.push(cx.subscribe(&query, |s: &mut Self, _, e: &InputEvent, cx| if matches!(e, InputEvent::Change) { s.shown = PAGE; cx.notify(); }));
        subs.push(cx.subscribe_in(&context, window, |_, c, e: &InputEvent, w, cx| if matches!(e, InputEvent::Change) { let v = c.read(cx).value().to_string(); let d: String = v.chars().filter(|c| c.is_ascii_digit()).collect(); if d != v { c.update(cx, |c, cx| c.set_value(d, w, cx)); } }));
        subs.push(cx.subscribe_in(&url, window, |s: &mut Self, _, e: &InputEvent, w, cx| if matches!(e, InputEvent::PressEnter { .. }) { s.connect(w, cx); })); subs.push(cx.subscribe_in(&key, window, |s: &mut Self, _, e: &InputEvent, w, cx| if matches!(e, InputEvent::PressEnter { .. }) { s.connect(w, cx); }));
        subs.push(cx.subscribe_in(&store, window, |s: &mut Self, _, e: &Feed, w, cx| if matches!(e, Feed::Files(c) if c == "templates-changed") { s.load(w, cx); }));
        Self { store, items: vec![], open: false, shut: None, edit: None, icon: "default".into(), has_key: false, turn: 0, scroll: ScrollHandle::new(), url, name, key, manual, context, query, icon_query, models: None, other: vec![], contexts: Value::Null, picked: vec![], shown: PAGE, typing: false, busy: "", status: None, icons: false, saved: String::new(), tall: Default::default(), _subs: subs }
    }
    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) { ask(&self.store.clone(), "local-ai:list", json!([]), window, cx, |s: &mut Self, r, _, _| if let Ok(v) = r { s.items = v.as_array().cloned().unwrap_or_default(); }); }
    pub fn is_open(&self) -> bool { self.open }
    pub fn close(&mut self, cx: &mut Context<Self>) { if self.open { self.open = false; self.icons = false; self.shut = Some(Instant::now()); } cx.notify(); }
    /// Opens the form: empty, or filled with a saved one (without a model: another model for the same server).
    pub fn start(&mut self, item: Option<Value>, window: &mut Window, cx: &mut Context<Self>) {
        let v = item.clone().unwrap_or(Value::Null); self.turn += 1; self.open = true; self.shut = None; self.icon = Some(g(&v, "icon")).filter(|i| !i.is_empty()).unwrap_or("default".into()); self.has_key = v["hasKey"] == json!(true); self.models = None; self.other.clear(); self.contexts = Value::Null; self.shown = PAGE; self.typing = false; self.busy = ""; self.status = None; self.icons = false; self.saved.clear(); self.edit = item;
        self.picked = Some(g(&v, "model")).filter(|m| !m.is_empty()).into_iter().collect(); let size = v["context"].as_u64().map(|n| n.to_string()).unwrap_or_default();
        for (e, x) in [(&self.url, g(&v, "baseURL")), (&self.name, g(&v, "name")), (&self.key, String::new()), (&self.manual, g(&v, "model")), (&self.context, size), (&self.query, String::new()), (&self.icon_query, String::new())] { e.update(cx, |e, cx| e.set_value(x, window, cx)); }
        let hint = if self.has_key { "Saved, encrypted on this computer · leave empty to keep" } else { "Paste the key from the provider's site" }; self.key.update(cx, |k, cx| k.set_placeholder(hint, window, cx)); self.scroll.set_offset(point(px(0.), px(0.)));
        // A saved one: its list is fetched right away, with its model already ticked.
        if self.edit.is_some() { self.connect(window, cx); } else { self.url.update(cx, |u, cx| u.focus(window, cx)); } cx.notify();
    }
    fn word(&self, e: &Entity<InputState>, cx: &App) -> String { e.read(cx).value().trim().to_string() }
    fn draft(&self, cx: &App) -> Value { let key = self.word(&self.key, cx); json!({ "baseURL": self.word(&self.url, cx), "name": self.word(&self.name, cx), "icon": self.icon, "api": self.edit.as_ref().map(|e| g(e, "api")).filter(|a| !a.is_empty()).unwrap_or("chat".into()), "apiKey": key, "hasKey": self.has_key }) }
    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy.is_empty() || self.word(&self.url, cx).is_empty() { return } self.busy = "connect"; self.status = None; cx.notify(); let turn = self.turn;
        let mut d = self.draft(cx); d["model"] = json!(self.picked.first().cloned().unwrap_or(self.word(&self.manual, cx)));
        ask(&self.store.clone(), "local-ai:check", json!([d]), window, cx, move |s: &mut Self, r, w, cx| {
            if s.turn != turn { return } s.busy = ""; let v = match r { Ok(v) => v, Err(e) => { s.status = Some((e.to_string(), false)); return } };
            if v["ok"] != json!(true) { s.models = None; s.status = Some((Some(g(&v, "error")).filter(|e| !e.is_empty()).unwrap_or("Could not connect.".into()), false)); return }
            let all = words(&v["models"]); s.other = words(&v["other"]); s.contexts = v["contexts"].clone(); let chat = all.iter().filter(|m| !s.other.contains(m)).count();
            // A hosted key with many models: every chat model comes in ticked; take away what you do not want.
            if s.edit.is_none() && !near(&s.word(&s.url, cx)) { s.picked = all.iter().filter(|m| !s.other.contains(m)).cloned().collect(); }
            s.shown = PAGE; s.typing = all.is_empty(); s.status = Some((if all.is_empty() { "Connected, but the server lists no models. Type the model ID.".into() } else { format!("Connected · {chat} chat models") }, true)); let hint = format!("Search {} models…", all.len()); s.query.update(cx, |q, cx| q.set_placeholder(hint, w, cx)); s.models = Some(all);
        });
    }
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list: Vec<String> = if self.typing { Some(self.word(&self.manual, cx)).filter(|m| !m.is_empty()).into_iter().collect() } else { self.picked.clone() }; if !self.busy.is_empty() { return }
        let Some(first) = list.first().cloned() else { self.status = Some(("Choose at least one model.".into(), false)); cx.notify(); return }; self.busy = "save"; cx.notify();
        let mut d = self.draft(cx); if g(&d, "name").is_empty() { d["name"] = json!(first); } d["model"] = json!(first); d["models"] = json!(list); if let Ok(n) = self.word(&self.context, cx).parse::<u64>() && n > 0 { d["context"] = json!(n); } let many = list.len();
        ask(&self.store.clone(), "local-ai:save", json!([d]), window, cx, move |s: &mut Self, r, w, cx| { s.busy = ""; match r {
            Err(e) => s.status = Some((e.to_string(), false)),
            Ok(v) => { let n = v["count"].as_u64().unwrap_or(many as u64); s.load(w, cx); s.close(cx); s.edit = None; s.saved = if n > 1 { format!("{n} models saved. Each one is now a provider you can give to the boss or any agent.") } else { "Saved. Pick it as the provider for the boss or any agent.".into() }; }
        } });
    }
    fn own_icon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        pick_from(false, true, window, cx, |_: &mut Self, file, w, cx| { let job = cx.background_spawn(async move { square(&file) }); cx.spawn_in(w, async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| { match r { Ok(i) => { s.icon = i; s.icons = false; } Err(e) => s.status = Some((e.to_string(), false)) } cx.notify(); }); }).detach(); });
    }
    fn field(&self, name: &'static str, e: &Entity<InputState>, cx: &App) -> Div { let th = t(cx); col().min_w_0().gap(px(6.)).child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(th.text_3).child(name.to_uppercase())).child(input_box(e, cx).flex_none().h(px(40.)).flex().items_center()) }
    fn step(&self, n: usize, last: bool, body: Div, cx: &App) -> Div { let th = t(cx); div().flex().gap(px(14.)).child(col().w(px(44.)).flex_none().items_center().child(display(n.to_string(), 40., cx)).when(!last, |d| d.child(div().mt(px(6.)).flex_1().w(px(1.)).bg(th.line)))).child(body.flex_1().min_w_0().gap(px(14.)).pt(px(8.)).when(!last, |d| d.pb(px(22.)))) }
    fn link(&self, id: &'static str, label: &'static str, cx: &App) -> Press { let th = t(cx); let hi = th.text; div().id(id).control(label).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(th.text_2).underline().text_decoration_color(th.line_strong).cursor_pointer().hover(move |s| s.text_color(hi)).child(tr(label)) }

    fn icon_button(&self, cx: &mut Context<Self>) -> Div {
        let th = t(cx); let line = th.text_3; let hover = th.hover; let open = self.icons; let trigger = row().id("cai-icon").control("Provider icon").h(px(40.)).pl(px(10.)).pr(px(8.)).gap(px(6.)).rounded(px(12.)).bg(th.bg).border_1().border_color(if open { th.text_3 } else { th.line_strong }).cursor_pointer().hover(move |s| s.border_color(line)).child(custom_icon(&self.icon).size(px(22.))).child(icon("chevron-down", 12., th.text_3)).on_click(cx.listener(|s, _, w, cx| { s.icons = !s.icons; if s.icons { s.icon_query.update(cx, |q, cx| { q.set_value("", w, cx); q.focus(w, cx); }); } cx.notify(); }));
        div().relative().flex_none().child(trigger).when(open, |d| {
            let q = self.icon_query.read(cx).value().trim().to_lowercase(); let found: Vec<_> = crate::assets::icons().iter().filter(|i| i.1.to_lowercase().contains(&q)).collect();
            let grid = div().id("cai-icons").flex().flex_wrap().gap(px(2.)).max_h(px(220.)).overflow_y_scroll().children(found.iter().enumerate().map(|(k, i)| { let id = i.0.clone(); let on = self.icon == i.0; row().id(("cai-i", k)).control(i.1.clone()).size(px(41.)).justify_center().rounded(px(10.)).cursor_pointer().when(on, |d| d.bg(th.selected)).when(!on, |d| d.soft(hover)).child(custom_icon(&i.0).size(px(22.))).on_click(cx.listener(move |s, _, _, cx| { s.icon = id.clone(); s.icons = false; s.status = None; cx.notify(); })) })).when(found.is_empty(), |d| d.child(div().p(px(8.)).text_size(px(12.5)).text_color(th.text_3).child(tr("No icons found."))));
            let panel = col().w(px(319.)).p(px(8.)).gap(px(8.)).rounded(px(18.)).bg(th.overlay).border_1().border_color(th.line_strong).shadow_lg().occlude().on_mouse_down_out(cx.listener(|s, _, _, cx| { s.icons = false; cx.notify(); })).on_key_down(cx.listener(|s, e: &KeyDownEvent, _, cx| if e.keystroke.key == "escape" { s.icons = false; cx.stop_propagation(); cx.notify(); }))
                .child(div().px(px(4.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).text_size(px(13.)).child(Input::new(&self.icon_query).appearance(false).bordered(false))).child(grid)
                .child(row().id("cai-own").control("Choose").h(px(30.)).justify_center().gap(px(6.)).rounded(px(12.)).bg(th.raised).soft(hover).cursor_pointer().text_size(px(13.)).child(icon("folder", 14., th.text_2)).child(tr("Choose")).on_click(cx.listener(|s, _, w, cx| s.own_icon(w, cx))));
            d.child(div().absolute().top(px(44.)).left_0().child(deferred(anchored().snap_to_window_with_margin(px(12.)).child(motion::rise(panel, "cai-icons-in", -6., 0, cx))).with_priority(2)))
        })
    }
    /// The form, folding open above the list of providers.
    pub fn form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.open && self.shut.is_none_or(|t| t.elapsed() > Duration::from_millis(600)) { return None }
        let th = t(cx); let hover = th.hover; let url = self.word(&self.url, cx); let keyed = self.has_key || url.to_lowercase().starts_with("https:"); let busy = !self.busy.is_empty(); let second = self.models.is_some(); let off = url.is_empty() || busy;
        let label = if self.busy == "connect" { "Connecting…" } else if second { "Reload models" } else { "Connect" };
        let status = self.status.clone().map(|(x, good)| motion::rise(row().min_w_0().gap(px(8.)).text_size(px(13.)).text_color(if good { th.text } else { th.text_2 }).when(!good, |d| d.child(div().size(px(6.)).flex_none().rounded_full().bg(th.danger))).child(div().min_w_0().child(x.clone())), SharedString::from(format!("cai-status-{x}")), 4., 0, cx));
        let one = col().child(display("Connect a server", 22., cx)).child(div().mt(px(-8.)).max_w(px(560.)).text_size(px(13.)).line_height(relative(1.5)).text_color(th.text_3).child(crate::lang::literal("Any OpenAI-compatible server through OpenCode: one on this computer, or a hosted one with an API key. Saved for every workspace.")))
            .child(row().items_end().gap(px(10.)).child(self.icon_button(cx)).child(self.field("Name", &self.name, cx).flex_1())).child(self.field("Server URL", &self.url, cx)).child(div().text_size(px(13.)).text_color(th.text_3).child(crate::lang::literal("Dispatch checks what the server speaks and runs it with the right engine for you.")))
            .child(motion::unfold("cai-key", keyed, 0., self.tall[1].clone(), self.field("API key", &self.key, cx).into_any_element()))
            .child(row().flex_wrap().gap(px(12.)).child(button("cai-connect", label, !second, off, cx).when(second, |b| b.bg(th.raised)).when(!off, |b| b.on_click(cx.listener(|s, _, w, cx| s.connect(w, cx))))).children(status));
        let two = self.models.clone().map(|all| {
            let q = self.query.read(cx).value().trim().to_lowercase(); let seen: Vec<String> = all.iter().filter(|m| q.is_empty() || m.to_lowercase().contains(&q)).cloned().collect(); let every = !seen.is_empty() && seen.iter().all(|m| self.picked.contains(m)); let n = self.picked.len();
            let mut head = row().gap(px(12.)).child(display("Pick models", 22., cx)); if !self.typing { head = head.child(div().text_size(px(13.)).text_color(th.text_3).child(if n > 0 { format!("{n} chosen") } else { "Each one becomes its own provider".into() })); } head = head.child(div().flex_1());
            if !self.typing && seen.len() > 1 { let l = seen.clone(); head = head.child(self.link("cai-all", if every { "Clear all" } else { "Select all" }, cx).on_click(cx.listener(move |s, _, _, cx| { if every { s.picked.retain(|m| !l.contains(m)); } else { for m in &l { if !s.picked.contains(m) { s.picked.push(m.clone()); } } } cx.notify(); }))); }
            head = head.child(self.link("cai-type", if self.typing { "Choose from the list" } else { "Type a model ID" }, cx).on_click(cx.listener(|s, _, _, cx| { s.typing = !s.typing; cx.notify(); })));
            let mut body = col().child(head);
            if self.typing { body = body.child(self.field("Model ID", &self.manual, cx)); } else {
                if all.len() > 8 { body = body.child(row().h(px(38.)).px(px(12.)).gap(px(6.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).child(icon("search", 14., th.text_3)).child(div().flex_1().text_size(px(13.)).child(Input::new(&self.query).appearance(false).bordered(false)))); }
                let cols = ((f32::from(window.viewport_size().width) - 330.) / 232.).floor().clamp(1., 4.) as u16;
                let cells = seen.iter().take(self.shown).enumerate().map(|(i, m)| {
                    let on = self.picked.contains(m); let side = self.other.contains(m); let m2 = m.clone(); let (line, hi) = (th.line_strong, th.text); let size = self.contexts[m].as_u64().unwrap_or(0);
                    let tick = div().size(px(16.)).flex_none().rounded(px(4.)).border_1().border_color(if on { th.text } else { th.line_strong }).flex().items_center().justify_center().child(motion::fold(div().size(px(16.)).flex().items_center().justify_center().rounded(px(4.)).bg(th.text), SharedString::from(format!("tick-{m}")), on, |e, v| e.opacity(v)).map_element({ let c = th.bg; move |e| e.child(icon("check", 12., c)) }));
                    let d = row().id(SharedString::from(format!("cai-{m}"))).control(m.clone()).w_full().h(px(40.)).px(px(12.)).gap(px(10.)).rounded(px(12.)).border_1().border_color(if on { th.text_3 } else { th.line }).bg(if on { th.raised } else { th.bg }).text_color(if on { th.text } else { th.text_2 }).when(side, |d| d.opacity(0.55)).cursor_pointer().when(!on, |d| d.hover(move |s| s.border_color(line).text_color(hi))).child(tick).child(row().flex_1().min_w_0().child(mono(m.clone(), 12.5, cx).min_w_0().truncate()).when(!side && size > 0, |d| d.children(window_mark(size, false, SharedString::from(format!("cai-ctx-{m}")))))).when(side, |d| d.child(div().flex_none().text_size(px(11.)).text_color(th.text_3).child(crate::lang::literal("not for chat"))))
                        .on_click(cx.listener(move |s, _, _, cx| { if s.picked.contains(&m2) { s.picked.retain(|x| *x != m2); } else { s.picked.push(m2.clone()); } cx.notify(); }));
                    motion::rise(div().min_w_0().child(d), SharedString::from(format!("cai-in-{}-{m}", self.turn)), 8., 18 * i.min(12) as u64, cx)
                }).collect::<Vec<_>>();
                body = body.child(div().id("cai-models").max_h(px(340.)).overflow_y_scroll().child(div().grid().grid_cols(cols).gap(px(6.)).children(cells)).when(seen.is_empty(), |d| d.child(div().py(px(8.)).text_size(px(13.)).text_color(th.text_3).child(format!("No model matches “{}”.", self.query.read(cx).value())))));
                if seen.len() > self.shown { let more = PAGE.min(seen.len() - self.shown); body = body.child(div().flex().child(row().id("cai-more").control("Show more models").h(px(32.)).px(px(14.)).gap(px(8.)).rounded_full().border_1().border_color(th.line_strong).soft(hover).cursor_pointer().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(format!("Show {more} more")).child(div().text_size(px(11.5)).text_color(th.text_3).child(format!("{} of {}", self.shown, seen.len()))).on_click(cx.listener(|s, _, _, cx| { s.shown += PAGE; cx.notify(); })))); }
            }
            let none = if self.typing { self.word(&self.manual, cx).is_empty() } else { n == 0 }; let off = busy || none; let label = if self.busy == "save" { "Saving…".to_string() } else if self.typing || n <= 1 { "Save provider".into() } else { format!("Save {n} models") };
            let about = self.edit.as_ref().map(|e| { let m = g(e, "model"); format!("{} The address, API and key apply to every model you save here.", if m.is_empty() { format!("Adding to {}.", g(e, "name")) } else { format!("Editing {m}.") }) });
            body.child(self.field("Context window (tokens)", &self.context, cx)).child(row().flex_wrap().gap(px(12.)).pt(px(4.)).child(button("cai-save", label, true, off, cx).when(!off, |b| b.on_click(cx.listener(|s, _, w, cx| s.save(w, cx))))).children(about.map(|a| div().text_size(px(13.)).text_color(th.text_3).child(a))))
        });
        let last = two.is_none(); let card = col().px(px(24.)).pt(px(22.)).pb(px(20.)).rounded(px(th.shape.lg)).border_1().border_color(th.line).bg(th.surface).child(self.step(1, last, one, cx)).child(motion::unfold("cai-two", second, 0., self.tall[2].clone(), div().children(two.map(|b| self.step(2, true, b, cx))).into_any_element()));
        Some(motion::unfold("cai-form", self.open, 0., self.tall[0].clone(), div().pb(px(6.)).child(card).into_any_element()).into_any_element())
    }
    /// The saved ones: one row per server, its models as chips.
    pub fn list(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let th = t(cx); let hover = th.hover; let hi = th.text; let mut out: Vec<AnyElement> = vec![]; let tpl = self.store.read(cx).templates.clone();
        if !self.saved.is_empty() { out.push(motion::rise(row().pl(px(16.)).pr(px(8.)).py(px(10.)).gap(px(10.)).rounded(px(18.)).border_1().border_color(th.line_strong).child(col().flex_1().child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(crate::lang::literal("Saved for every workspace"))).child(div().text_size(px(12.)).text_color(th.text_3).child(self.saved.clone()))).child(round("cai-saved-x", "x", "Dismiss notification", cx).on_click(cx.listener(|s, _, _, cx| { s.saved.clear(); cx.notify(); }))), "cai-saved", 8., 0, cx).into_any_element()); }
        let mut groups: Vec<Vec<Value>> = vec![]; for i in &self.items { match groups.iter_mut().find(|l| g(&l[0], "name") == g(i, "name") && g(&l[0], "baseURL") == g(i, "baseURL")) { Some(l) => l.push(i.clone()), None => groups.push(vec![i.clone()]) } }
        for (k, l) in groups.into_iter().enumerate() {
            let a = l[0].clone(); let url = g(&a, "baseURL"); let name = Some(g(&a, "name")).filter(|n| !n.is_empty()).unwrap_or(g(&a, "model")); let tag = |x: &'static str| div().px(px(8.)).py(px(2.)).rounded_full().bg(th.selected).text_size(px(11.)).text_color(th.text_2).child(x);
            let chips = l.iter().enumerate().map(|(i, x)| { let m = g(x, "model"); let (x2, m2) = (x.clone(), m.clone()); let me = cx.entity().downgrade();
                row().h(px(28.)).flex_none().rounded_full().border_1().border_color(th.line_strong).overflow_hidden()
                    .child(row().id(("cai-edit", k * 1000 + i)).control(format!("Edit {m}")).h_full().pl(px(11.)).pr(px(6.)).soft(hover).hover(move |s| s.text_color(hi)).text_color(th.text_2).cursor_pointer().child(mono(m.clone(), 12., cx)).children(small_window(&tpl, &format!("local:{m}"), &m, ("cai-chip-ctx", k * 1000 + i))).on_click(cx.listener(move |s, _, w, cx| s.start(Some(x2.clone()), w, cx))))
                    .child(row().id(("cai-del", k * 1000 + i)).control(format!("Remove {m}")).h_full().pl(px(4.)).pr(px(8.)).soft(hover).cursor_pointer().child(icon("x", 11., th.text_3)).on_click(cx.listener(move |_, _, _, cx| { let (me, m) = (me.clone(), m2.clone()); cx.emit(Ask::Confirm(Confirm { title: "Remove this provider?".into(), text: format!("{m2} will be removed from Dispatch.").into(), button: "Remove", danger: true, act: Rc::new(move |_, w, cx| { let m = m.clone(); let _ = me.update(cx, |s, cx| ask(&s.store.clone(), "local-ai:remove", json!([m]), w, cx, |s: &mut Self, r, _, _| if let Ok(v) = r { s.items = v.as_array().cloned().unwrap_or_default(); })); }) })); }))) }).collect::<Vec<_>>();
            let mut more = a.clone(); more["model"] = json!(""); let add = row().id(("cai-add", k)).control(format!("Add a model to {name}")).h(px(28.)).px(px(10.)).gap(px(5.)).rounded_full().border_1().border_color(th.line_strong).soft(hover).hover(move |s| s.text_color(hi)).text_color(th.text_3).cursor_pointer().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child(icon("plus", 11., th.text_3)).child(tr("Model")).on_click(cx.listener(move |s, _, w, cx| s.start(Some(more.clone()), w, cx)));
            let d = div().flex().items_start().gap(px(14.)).px(px(18.)).py(px(16.)).rounded(px(22.)).bg(th.raised).child(custom_icon(&g(&a, "icon")).size(px(28.)).flex_none()).child(col().flex_1().min_w_0().gap(px(4.))
                .child(row().gap(px(8.)).child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(name.clone())).child(tag(if url.starts_with("http:") { "Local" } else { "Remote" })).when(a["hasKey"] == json!(true), |d| d.child(tag("Key"))).when(g(&a, "api") == "responses", |d| d.child(tag("Responses")))).child(mono(url, 12., cx).text_color(th.text_3).truncate()).child(div().flex().flex_wrap().gap(px(6.)).mt(px(6.)).children(chips).child(add)));
            out.push(motion::rise(d, ("cai-row", k), 10., 45 * k as u64, cx).into_any_element());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn servers_at_home_are_known() { assert!(near("http://127.0.0.1:8080/v1")); assert!(near("https://LOCALHOST/v1")); assert!(near("http://192.168.1.4:1234")); assert!(!near("https://example.com/v1")); assert!(!near("")); }
}
