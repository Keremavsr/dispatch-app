//! The user's own tools in the rail (with folders) and their pages: a web page inside the window, as in the old app.
//! The browser is a window of the system and lies over everything we draw, so while a menu or a dialog is open its last
//! picture stands in for it.
use crate::pic::img;
use super::{extensions::picture, kit::*, overlay::{Ask, Item}};
use crate::{model::{Feed, Store}, motion::{self, Soft as _}, theme::t};
use futures::{StreamExt as _, channel::mpsc::{UnboundedSender, unbounded}};
use gpui_kit::{component::input::{Input, InputEvent, InputState}, prelude::FluentBuilder as _, *};
use gpui_webview::WebView;
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, sync::Arc, time::Duration};

fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn stays(tool: Option<&Value>, status: Option<&Value>) -> bool { tool.is_some_and(|x| x["keepAlive"] == json!(true) || status.is_some_and(|s| s["keep"] == json!(true))) }
fn short(x: &str) -> String { if x.chars().count() > 9 { x.chars().take(8).chain(['…']).collect() } else { x.into() } }

#[derive(Clone, Debug, PartialEq, Default)] pub struct Folder { id: String, name: String, items: Vec<String>, open: bool }
#[derive(Clone, Debug, PartialEq, Default)] pub struct Layout { order: Vec<String>, folders: Vec<Folder> }
impl Layout {
    fn read(v: &Value) -> Option<Self> {
        let words = |v: &Value| v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect::<Vec<_>>());
        Some(Self { order: words(&v["order"])?, folders: v["folders"].as_array()?.iter().map(|f| Folder { id: g(f, "id"), name: g(f, "name"), items: words(&f["items"]).unwrap_or_default(), open: f["open"] == json!(true) }).collect() })
    }
    fn value(&self) -> Value { json!({ "order": self.order, "folders": self.folders.iter().map(|f| json!({ "id": f.id, "name": f.name, "items": f.items, "open": f.open })).collect::<Vec<_>>() }) }
    /// Drops tools that are gone, adds new ones at the end, dissolves folders with fewer than two tools.
    fn tidy(&self, ids: &[String]) -> Self {
        let mut folders = self.folders.clone(); for f in &mut folders { f.items.retain(|i| ids.contains(i)); } let mut order: Vec<String> = vec![];
        for id in &self.order { if let Some(f) = folders.iter().find(|f| id.strip_prefix("f:") == Some(&f.id)) { if f.items.len() >= 2 { order.push(id.clone()); } else if let Some(i) = f.items.first() { order.push(i.clone()); } } else if ids.contains(id) && !folders.iter().any(|f| f.items.contains(id)) { order.push(id.clone()); } }
        folders.retain(|f| f.items.len() >= 2 && order.contains(&format!("f:{}", f.id)));
        for id in ids { if !order.contains(id) && !folders.iter().any(|f| f.items.contains(id)) { order.push(id.clone()); } } let mut seen = HashSet::new(); order.retain(|x| seen.insert(x.clone())); Self { order, folders }
    }
    fn detach(&mut self, id: &str) { self.order.retain(|x| x != id); for f in &mut self.folders { f.items.retain(|x| x != id); } }
    /// One tool dropped on another: into its folder, or into a new one together.
    fn join(&mut self, target: &str, moved: &str, fresh: String) {
        if target == moved { return } self.detach(moved);
        if let Some(f) = self.folders.iter_mut().find(|f| f.items.iter().any(|i| i == target)) { let at = f.items.iter().position(|i| i == target).unwrap_or(0); f.items.insert(at + 1, moved.into()); return }
        for x in &mut self.order { if x == target { *x = format!("f:{fresh}"); } } self.folders.push(Folder { id: fresh, name: "Folder".into(), items: vec![target.into(), moved.into()], open: true });
    }
    fn into_folder(&mut self, folder: &str, moved: &str) { self.detach(moved); if let Some(f) = self.folders.iter_mut().find(|f| f.id == folder) { f.items.push(moved.into()); f.open = true; } }
    fn loose(&mut self, moved: &str) { self.detach(moved); self.order.push(moved.into()); }
    fn ungroup(&mut self, folder: &str) { let items = self.folders.iter().find(|f| f.id == folder).map(|f| f.items.clone()).unwrap_or_default(); self.folders.retain(|f| f.id != folder); self.order = std::mem::take(&mut self.order).into_iter().flat_map(|x| if x.strip_prefix("f:") == Some(folder) { items.clone() } else { vec![x] }).collect(); }
}

/// The tool under the pointer while it is dragged.
#[derive(Clone)] struct Held(String, Option<Arc<Image>>);
impl Render for Held { fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { let th = t(cx); div().p(px(8.)).rounded(px(12.)).bg(th.overlay).border_1().border_color(th.line_strong).shadow_lg().opacity(0.9).child(match &self.1 { _ if self.0 == "bellyflop" => img("tools/bellyflop.png").size(px(22.)).rounded(px(6.)).into_any_element(), Some(i) => img(i.clone()).size(px(22.)).into_any_element(), None => icon("globe", 20., th.text_2).into_any_element() }) } }

enum News { Status(String, Value), Link(String), Still(String, Vec<u8>) }
pub enum ToolEvent { Open(String) }
pub struct Tools { voice: Value, opening: HashSet<String>,
    store: Entity<Store>, items: Vec<Value>, layout: Layout, pub current: String, up: HashMap<String, bool>, views: HashMap<String, Entity<WebView>>, status: HashMap<String, Value>, marks: HashMap<String, Arc<Image>>, asked: HashSet<String>,
    own: Entity<super::bellyflop::Bellyflop>, shown: bool, covered: bool, still: Option<Arc<RenderImage>>, ready: bool, turn: u64, shape: Option<(Bounds<Pixels>, f32)>, send: UnboundedSender<News>, name: Entity<InputState>, renaming: Option<(String, Point<Pixels>)>, _subs: Vec<Subscription>,
}
impl EventEmitter<Ask> for Tools {}
impl EventEmitter<ToolEvent> for Tools {}

const HOST: &str = r##"<!doctype html><html><head><meta charset="utf-8"><style>html,body,iframe{margin:0;width:100%;height:100%;border:0;display:block;overflow:hidden;background:#101011}</style></head><body>
<iframe id="f" allow="clipboard-read; clipboard-write; fullscreen; autoplay; microphone; camera; display-capture; picture-in-picture" allowfullscreen src="PAGE"></iframe>
<script>const f=document.getElementById('f');addEventListener('message',e=>{if(e.source===f.contentWindow&&e.data&&e.data.type==='dispatch:tool-status'&&typeof e.data.status==='object')window.ipc.postMessage(JSON.stringify(e.data.status))});
window.toolCommand=c=>f.contentWindow.postMessage({type:'dispatch:tool-command',command:c},'*');</script></body></html>"##;
/// The address with Dispatch's language in it, safe inside the page that holds it.
fn address(url: &str) -> String { let (head, hash) = url.split_once('#').map_or((url, String::new()), |(a, b)| (a, format!("#{b}"))); format!("{head}{}lang={}{hash}", if head.contains('?') { "&" } else { "?" }, crate::lang::code()).replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;") }
fn origin(url: &str) -> Option<String> { let (scheme, rest) = url.split_once("://")?; Some(format!("{scheme}://{}", rest.split(['/', '?', '#']).next()?)) }
fn answers(url: &str) -> bool { ureq::Agent::new_with_config(ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(3))).http_status_as_error(false).tls_config(crate::back::net::tls()).build()).get(url).call().is_ok() }
/// The page's own icon, the way a browser looks for it.
fn favicon(page: &str, own: &str) -> Option<(String, Image)> {
    let o = origin(page)?; let mut urls: Vec<String> = if own.starts_with("http") { vec![own.into()] } else { vec![] }; urls.extend(["/favicon.svg", "/favicon.png", "/favicon.ico"].map(|p| format!("{o}{p}")));
    let net = ureq::Agent::new_with_config(ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(4))).tls_config(crate::back::net::tls()).build());
    urls.into_iter().find_map(|u| { let mut r = net.get(&u).call().ok()?; let kind = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").to_string(); let bytes = r.body_mut().with_config().limit(2 << 20).read_to_vec().ok()?; let f = icon_format(&u, &kind, &bytes)?; Some((u, Image::from_bytes(f, bytes))) })
}
/// What an answer to an icon address really holds. A one-page app (Wolf) answers every address with its page: an HTML page at
/// /favicon.svg was taken for an SVG by its name and drawn over the good icon the tool had, so the rail showed nothing.
fn icon_format(url: &str, kind: &str, bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.is_empty() || kind.starts_with("text/html") { return None }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).trim_start_matches('\u{feff}').trim_start().to_lowercase();
    let svg = head.starts_with("<svg") || (head.starts_with("<?xml") && head.contains("<svg"));
    match ImageFormat::from_mime_type(kind) { Some(ImageFormat::Svg) | None if svg => Some(ImageFormat::Svg), Some(ImageFormat::Svg) => None, Some(f) => Some(f), None if url.ends_with(".png") && bytes.starts_with(b"\x89PNG") => Some(ImageFormat::Png), None if url.ends_with(".ico") && bytes.starts_with(&[0, 0, 1, 0]) => Some(ImageFormat::Ico), None => None }
}
#[cfg(test)] mod left_pages {
    use super::stays; use serde_json::json;
    #[test] fn a_page_is_kept_when_it_asks_for_it() {
        let (tool, wolf) = (json!({ "id": "yard" }), json!({ "id": "wolf", "keepAlive": true }));
        assert!(stays(Some(&tool), Some(&json!({ "keep": true })))); assert!(stays(Some(&wolf), None));
        assert!(!stays(Some(&tool), None)); assert!(!stays(Some(&tool), Some(&json!({ "live": true })))); assert!(!stays(None, Some(&json!({ "keep": true }))), "the tool was removed");
    }
}
#[cfg(test)] mod icon_answers {
    use super::icon_format; use gpui_kit::ImageFormat;
    #[test] fn a_page_at_an_icon_address_is_no_icon() {
        assert!(icon_format("http://h/favicon.svg", "text/html", b"<!doctype html><html>").is_none());
        assert!(icon_format("http://h/favicon.svg", "", b"<!doctype html><html>").is_none());
        assert!(matches!(icon_format("http://h/favicon.svg", "image/svg+xml", b"<svg xmlns='x'/>"), Some(ImageFormat::Svg)));
        assert!(matches!(icon_format("http://h/favicon.svg", "", b"<?xml version='1.0'?><svg/>"), Some(ImageFormat::Svg)));
        assert!(matches!(icon_format("http://h/favicon.png", "image/png", b"\x89PNG...."), Some(ImageFormat::Png)));
        assert!(matches!(icon_format("http://h/favicon.png", "", b"\x89PNG...."), Some(ImageFormat::Png)));
    }
}
fn word_icon(x: &str) -> Option<&'static str> { Some(match x.to_lowercase().as_str() { "tool" | "wrench" => "wrench", "cube" => "cube", "code" => "code", "beaker" => "lesson", "phone" => "phone", "link" => "link", "folder" => "folder", "search" => "search", "globe" => "globe", "grid" => "box", _ => return None }) }

impl Tools {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let own = { let s = store.clone(); cx.new(|cx| super::bellyflop::Bellyflop::new(s, window, cx)) }; let (send, mut inbox) = unbounded(); let name = cx.new(|cx| InputState::new(window, cx));
        cx.spawn_in(window, async move |this, cx| while let Some(n) = inbox.next().await { if this.update_in(cx, |s, w, cx| s.hear(n, w, cx)).is_err() { break } }).detach();
        let subs = vec![
            cx.subscribe(&own, |_, _, e: &Ask, cx| cx.emit(e.clone())),
            cx.observe_in(&store, window, |s: &mut Self, st, w, cx| { let on = st.read(cx).core.is_some(); if on != s.ready { s.ready = on; if on { s.load(w, cx); } } }),
            cx.subscribe_in(&store, window, |s: &mut Self, _, e: &Feed, w, cx| if let Feed::Note(c, _) = e && c == "custom-tools-changed" { s.load(w, cx); }),
            cx.subscribe_in(&name, window, |s: &mut Self, n, e: &InputEvent, _, cx| if let InputEvent::PressEnter { .. } = e { let v: String = n.read(cx).value().trim().chars().take(24).collect(); if let Some((id, _)) = s.renaming.take() && !v.is_empty() { s.change(|l| if let Some(f) = l.folders.iter_mut().find(|f| f.id == id) { f.name = v; }, cx); } cx.notify(); }),
        ];
        // A page that does not answer is asked again every three seconds, like the old one.
        cx.spawn_in(window, async move |this, cx| loop { cx.background_executor().timer(Duration::from_secs(3)).await; if this.update_in(cx, |s, w, cx| s.probe(w, cx)).is_err() { break } }).detach();
        Self { voice: Value::Null, opening: HashSet::new(), store, items: vec![], layout: Layout::default(), current: String::new(), up: HashMap::new(), views: HashMap::new(), status: HashMap::new(), marks: HashMap::new(), asked: HashSet::new(), own, shown: false, covered: false, still: None, ready: false, turn: 0, shape: None, send, name, renaming: None, _subs: subs }
    }
    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ask(&self.store.clone(), "ui:get", json!([]), window, cx, |s: &mut Self, r, _, _| if let Some(l) = r.ok().and_then(|v| Layout::read(&v["railFolders"])) { s.layout = l; });
        ask(&self.store.clone(), "custom-tools:list", json!([]), window, cx, |s: &mut Self, r, w, cx| if let Ok(v) = r {
            let built = s.tool("bellyflop").cloned(); s.items = v.as_array().into_iter().flatten().filter(|x| !g(x, "pageUrl").is_empty()).cloned().collect(); s.items.extend(built); let have: HashSet<String> = s.items.iter().map(|x| g(x, "id")).collect(); s.views.retain(|k, _| have.contains(k)); s.status.retain(|k, _| have.contains(k));
            for x in s.items.clone() { let id = g(&x, "id"); if !s.marks.contains_key(&id) && let Some(i) = picture(&g(&x, "iconData")) { s.marks.insert(id.clone(), i); } if word_icon(&g(&x, "pageIcon")).is_none() && id != "bellyflop" && s.asked.insert(format!("{id} {}", g(&x, "pageUrl"))) { s.find_mark(id, g(&x, "pageUrl"), g(&x, "pageIcon"), cx); } } s.probe(w, cx);
        });
        // Bellyflop is part of Dispatch, and sits with the tools where this build has it.
        ask(&self.store.clone(), "mcp:status", json!([]), window, cx, |s: &mut Self, r, _, _| if r.is_ok_and(|v| v["bellyflop"] == json!(true)) && s.tool("bellyflop").is_none() { s.items.push(json!({ "id": "bellyflop", "name": "Bellyflop", "pageUrl": "builtin:bellyflop" })); });
    }
    pub fn rows(&self) -> usize { self.items.len() }
    fn tool(&self, id: &str) -> Option<&Value> { self.items.iter().find(|x| g(x, "id") == id) }
    fn find_mark(&self, id: String, page: String, own: String, cx: &mut Context<Self>) {
        let Some(core) = self.store.read(cx).core.clone() else { return }; let key = id.clone(); let job = cx.background_spawn(async move { let r = favicon(&page, &own); if let Some((u, _)) = &r { let _ = core.invoke("custom-tools:icon-loaded", json!([key, u])); } r });
        cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| { match r { Some((_, i)) => { s.marks.insert(id, Arc::new(i)); } None => { let k = format!("{id} "); s.asked.retain(|x| !x.starts_with(&k)); } } cx.notify(); }); }).detach();
    }
    /// Pages that must live: the open one, and those that stay loaded behind other pages (Wolf's calls).
    fn probe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for x in self.items.clone() {
            let (id, url) = (g(&x, "id"), g(&x, "pageUrl")); if id == "bellyflop" { continue } let open = self.shown && id == self.current; if !(open || x["keepAlive"] == json!(true)) || self.up.get(&id) == Some(&true) { continue } let job = cx.background_spawn(async move { answers(&url) });
            cx.spawn_in(window, async move |this, cx| { let r = job.await; let _ = this.update_in(cx, |s, w, cx| { if s.up.insert(id.clone(), r) != Some(r) { cx.notify(); } if r { s.open_view(&id, w, cx); } }); }).detach();
        }
    }
    fn open_view(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.views.contains_key(id) { return } let Some(x) = self.tool(id).cloned() else { return }; if !(x["keepAlive"] == json!(true) || (self.shown && self.current == id)) { return }
        if !self.opening.insert(id.to_string()) { return }
        let html = HOST.replace("PAGE", &address(&g(&x, "pageUrl"))); let (a, b, name) = (self.send.clone(), self.send.clone(), id.to_string()); let at = super::web::number(window); let id = id.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let made = super::web::make(at, move |w| { super::web::dark(w).with_custom_protocol("dispatch-tool".into(), move |_, _| wry::http::Response::builder().header("content-type", "text/html; charset=utf-8").body(html.clone().into_bytes().into()).unwrap_or_default())
                .with_url("dispatch-tool://localhost/").with_background_color((16, 16, 17, 255)).with_focused(false).with_permission_handler(|_| wry::PermissionResponse::Allow)
                .with_ipc_handler(move |r| if let Ok(v) = serde_json::from_str(r.body()) { let _ = a.unbounded_send(News::Status(name.clone(), v)); })
                .with_new_window_req_handler(move |url, _| if url.starts_with("http") { let _ = b.unbounded_send(News::Link(url)); wry::NewWindowResponse::Deny } else { wry::NewWindowResponse::Allow }) }).await;
            let _ = this.update_in(cx, |s, window, cx| { s.opening.remove(&id); match made {
                // The user may have left the page while it was being made.
                Ok(v) => { if !(s.tool(&id).is_some_and(|x| x["keepAlive"] == json!(true)) || (s.shown && s.current == id)) { return } let v = WebView::new(v, window, cx); let v = cx.new(|_| v); let show = s.shown && s.current == id && !s.covered; v.update(cx, |v, _| if show { v.show() } else { v.hide() }); s.views.insert(id, v); s.shape = None; cx.notify(); }
                Err(e) => s.store.update(cx, |s, cx| { s.error = Some(format!("The page could not be shown: {e}")); cx.notify(); }),
            } });
        }).detach();
    }
    fn hear(&mut self, n: News, window: &mut Window, cx: &mut Context<Self>) {
        match n {
            News::Status(id, v) => { if self.status.get(&id) != Some(&v) { self.status.insert(id, v); cx.notify();
                // My own voice in a call (Wolf) shows on the tray and taskbar icon: talking, muted or deafened.
                let me = self.status.values().find(|s| s["live"] == json!(true) && s["me"].is_object()).map(|s| json!({ "speaking": s["me"]["speaking"] == json!(true), "muted": s["me"]["muted"] == json!(true), "deafened": s["me"]["deafened"] == json!(true) })).unwrap_or_default();
                if me != self.voice { self.voice = me.clone(); if let Some(c) = self.store.read(cx).core.clone() { cx.background_spawn(async move { let _ = c.send("tray:voice", json!([me])); }).detach(); } } } }
            News::Link(u) => cx.open_url(&u),
            News::Still(id, png) => if self.covered && self.shown && id == self.current {
                let turn = self.turn; let job = cx.background_spawn(async move { super::web::drawn(&png) });
                cx.spawn_in(window, async move |this, cx| { let r = job.await; let _ = this.update_in(cx, |s, w, cx| { if s.turn != turn || !s.covered { return } s.still = r; cx.notify();
                    // The picture is on the screen before the browser leaves.
                    cx.on_next_frame(w, |_, w, cx| { cx.notify(); cx.on_next_frame(w, |s, _, cx| if s.covered && let Some(v) = s.views.get(&s.current) { v.update(cx, |v, _| v.hide()); }); }); }); }).detach();
            },
        }
    }
    /// Pages that stay as they were left: those loaded from the start (Wolf), and those that ask for it themselves with the status
    /// `{ keep: true }`, which any tool may send (see desktop/README.md). The latter live from the first visit until Dispatch closes.
    fn kept(&self, id: &str) -> bool { stays(self.tool(id), self.status.get(id)) }
    /// Which tool page is on the screen, if any.
    pub fn show(&mut self, id: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let next = id.unwrap_or("").to_string(); let on = id.is_some(); if on == self.shown && (next == self.current || !on) { return }
        if self.shown { let old = self.current.clone(); if let Some(v) = self.views.get(&old) { v.update(cx, |v, _| v.hide()); } if !self.kept(&old) { self.views.remove(&old); self.up.remove(&old); self.status.remove(&old); } }
        self.shown = on; self.still = None; self.shape = None; self.turn += 1; if on { self.current = next; } if on && self.current == "bellyflop" { self.own.update(cx, |b, cx| b.load(window, cx)); } if on && !self.covered && let Some(v) = self.views.get(&self.current) { v.update(cx, |v, _| v.show()); } self.probe(window, cx); cx.notify();
    }
    /// Something of ours lies over the page now, or no longer does.
    pub fn cover(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        // The field for a folder's name is drawn here and not by the window, but it lies over the page just the same.
        let on = on || self.renaming.is_some();
        if on == self.covered { return } self.covered = on; self.turn += 1; if !self.shown { return } let Some(v) = self.views.get(&self.current).cloned() else { return };
        if on { self.snap(&v, cx); } else { v.update(cx, |v, _| v.show()); self.shape = None; cx.on_next_frame(window, |s, w, cx| { cx.notify(); cx.on_next_frame(w, |s, _, cx| if !s.covered { s.still = None; cx.notify(); }); let _ = s; }); } cx.notify();
    }
    fn snap(&self, v: &Entity<WebView>, cx: &App) {
        let (send, id) = (self.send.clone(), self.current.clone()); super::web::snap(v.read(cx).raw(), move |b| { let _ = send.unbounded_send(News::Still(id.clone(), b)); });
    }
    /// The browser gets the round corners of the panel it lies in.
    fn round_off(&mut self, b: Bounds<Pixels>, scale: f32, radius: f32, cx: &mut Context<Self>) {
        if self.shape == Some((b, scale)) || self.covered { return } let Some(v) = self.views.get(&self.current) else { return }; self.shape = Some((b, scale)); super::web::round_off(v.read(cx).raw(), b, scale, radius, false, f32::MAX);
    }
    pub fn command(&self, id: &str, command: &str, cx: &App) { if let Some(v) = self.views.get(id) { let _ = v.read(cx).raw().evaluate_script(&format!("window.toolCommand({})", json!(command))); } }
    /// A call runs or rings in it.
    pub fn calls(&self, id: &str) -> bool { self.status.get(id).is_some_and(|s| s["live"] == json!(true) || s["ringing"].is_string()) }

    /// The page itself, or why there is none.
    pub fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let id = self.current.clone(); let Some(x) = self.tool(&id).cloned() else { return div().into_any_element() }; if id == "bellyflop" { return self.own.clone().into_any_element() }
        match self.up.get(&id) {
            None => div().size_full().into_any_element(),
            Some(false) => {
                let (name, running, command) = (g(&x, "name"), x["running"] == json!(true), !g(&x, "command").is_empty()); let text = format!("Its page at {} does not answer.{}", g(&x, "pageUrl"), if command { " Start the tool and the page opens here." } else { "" }); let i2 = id.clone();
                col().size_full().items_center().justify_center().gap(px(10.)).child(display(format!("{name} is not running"), 26., cx)).child(div().max_w(px(460.)).text_center().text_size(px(14.)).text_color(th.text_2).child(text))
                    .when(command, |d| d.child(div().pt(px(8.)).child(button("tool-start", if running { "Starting…".to_string() } else { format!("Start {name}") }, true, running, cx).when(!running, |b| b.on_click(cx.listener(move |s, _, w, cx| ask(&s.store.clone(), "custom-tools:start", json!([i2]), w, cx, |s: &mut Self, r, w, cx| { if let Err(e) = r { s.store.update(cx, |s, cx| { s.error = Some(e.to_string()); cx.notify(); }); } s.load(w, cx); }))))))).into_any_element()
            }
            Some(true) => {
                let me = cx.entity().downgrade(); let scale = window.scale_factor(); let radius = th.shape.lg; let still = self.still.clone(); let view = self.views.get(&id).cloned();
                let meter = canvas(move |b, window, cx| { let me = me.clone(); window.defer(cx, move |_, cx| { let _ = me.update(cx, |s, cx| s.round_off(b, scale, radius, cx)); }); }, |_, _, _, _| {}).absolute().inset_0();
                div().relative().size_full().children(view.map(super::web::seat)).child(meter).children(still.map(|s| img(s).absolute().inset_0().size_full().rounded(px(radius)))).into_any_element()
            }
        }
    }

    fn change(&mut self, act: impl FnOnce(&mut Layout), cx: &mut Context<Self>) {
        let ids: Vec<String> = self.items.iter().map(|x| g(x, "id")).collect(); let mut l = self.layout.tidy(&ids); act(&mut l); self.layout = l.tidy(&ids); let v = self.layout.value(); self.store.update(cx, |s, cx| s.act("ui:set", json!([{ "railFolders": v }]), cx)); cx.notify();
    }
    fn mark(&self, x: &Value, size: f32, cx: &App) -> AnyElement {
        let th = t(cx); let id = g(x, "id"); let st = self.status.get(&id);
        if size > 12. && self.calls(&id) && let Some(st) = st {
            let people: Vec<Value> = st["people"].as_array().cloned().unwrap_or_default(); let yes = |p: &Value, k: &str| p[k] == json!(true); let talking: Vec<_> = people.iter().filter(|p| yes(p, "speaking")).collect(); let awake: Vec<_> = people.iter().filter(|p| !yes(p, "muted")).collect();
            let shown: Vec<&Value> = if !talking.is_empty() { talking } else if !awake.is_empty() { awake } else { people.iter().collect() }.into_iter().take(2).collect(); let two = shown.len() > 1; let ringing = st["live"] != json!(true);
            let faces = shown.into_iter().enumerate().map(|(i, p)| { let s = if i == 1 { 18. } else { 22. }; let ring = if yes(p, "speaking") { Some(rgb(0xf2763a).into()) } else if ringing { Some(th.working) } else { None }; let name = g(p, "name"); let f = div().absolute().top(px(if i == 1 { 5. } else { 0. })).left(px(if i == 1 { 15. } else if two { 0. } else { 6. })).size(px(s)).rounded_full().overflow_hidden().bg(th.raised).border_2().border_color(ring.unwrap_or(th.surface)).flex().items_center().justify_center();
                match picture(&g(p, "avatar")) { Some(a) => f.child(img(a).size_full().rounded_full()).into_any_element(), None => f.text_size(px(10.)).font_weight(FontWeight::BOLD).text_color(th.text).child(name.chars().next().unwrap_or('?').to_uppercase().to_string()).into_any_element() } });
            let box_ = div().relative().w(px(34.)).h(px(24.)).children(faces).when(people.len() > 2, |d| d.child(div().absolute().right(px(-6.)).bottom(px(-5.)).min_w(px(14.)).h(px(14.)).px(px(3.)).rounded_full().bg(th.text).text_color(th.bg).text_size(px(9.)).font_weight(FontWeight::BOLD).text_center().child(people.len().to_string())));
            return if ringing { motion::pulse(box_, SharedString::from(format!("ring-{id}")), 0.4, 1100).into_any_element() } else { box_.into_any_element() };
        }
        let art: AnyElement = if id == "bellyflop" { img("tools/bellyflop.png").size(px(size)).rounded(px(size * 0.27)).into_any_element() } else if let Some(w) = word_icon(&g(x, "pageIcon")) { icon(w, size, th.text_2).into_any_element() } else if let Some(i) = self.marks.get(&id) { img(i.clone()).size(px(size)).rounded(px(size * 0.27)).object_fit(ObjectFit::Contain).into_any_element() } else { icon("globe", size, th.text_2).into_any_element() };
        let new = st.map_or(0, |s| s["unread"].as_u64().unwrap_or(0) + s["pending"].as_u64().unwrap_or(0)).min(99);
        div().relative().child(art).when(new > 0 && size > 12., |d| d.child(div().absolute().top(px(-5.)).right(px(-10.)).min_w(px(15.)).h(px(15.)).px(px(4.)).rounded_full().bg(th.danger).text_color(th.text).text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_center().child(new.to_string()))).into_any_element()
    }
    fn press(&self, i: usize, x: &Value, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let id = g(x, "id"); let name = g(x, "name"); let on = self.shown && self.current == id; let (a, b) = (id.clone(), id.clone()); let held = Held(id.clone(), self.marks.get(&id).cloned()); let (text, line) = (th.text, th.line_strong);
        let key = SharedString::from(format!("rail-{id}")); let inside = col().size_full().items_center().justify_center().gap(px(4.)).child(self.mark(x, 22., cx)).child(div().text_size(px(10.5)).when(on, |d| d.font_weight(FontWeight::MEDIUM)).text_color(if on { th.text } else { th.text_3 }).group_hover("rail-tool", move |s| s.text_color(text)).child(short(&name)));
        let pill = on.then(|| motion::rise(div().size_full().rounded(px(16.)).bg(th.selected).border(px(1.5)).border_color(th.text), (key.clone(), 1usize), 0., 0, cx));
        let d = div().id(key).control(name.clone()).relative().w(px(60.)).h(px(52.)).flex_none().rounded(px(16.)).cursor_pointer().group("rail-tool").when(!on, |d| d.soft(th.hover)).drag_over::<Held>(move |s, _, _, _| s.border_1().border_color(line)).children(pill.map(|p| div().absolute().inset_0().child(p))).child(div().relative().size_full().child(inside))
            .on_drag(held, |d, _, _, cx| { let d = d.clone(); cx.new(|_| d) }).on_drop(cx.listener(move |s, h: &Held, _, cx| { let fresh = format!("{:x}", jiff::Timestamp::now().as_millisecond() & 0xff_ffff); let (t, m) = (b.clone(), h.0.clone()); cx.stop_propagation(); s.change(|l| l.join(&t, &m, fresh), cx); }))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(ToolEvent::Open(a.clone())))); let full = name.chars().count() > 9;
        motion::rise(div().child(d.when(full, |d| { let n = SharedString::from(name.clone()); d.tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(n.clone()).build(w, cx)) })), ("rail-tool-in", i), 6., if i < 100 { 30 * i.min(8) as u64 } else { 0 }, cx).into_any_element()
    }
}
impl Render for Tools {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let ids: Vec<String> = self.items.iter().map(|x| g(x, "id")).collect(); let l = self.layout.tidy(&ids); let mut rows: Vec<AnyElement> = vec![]; let line = th.line_strong;
        for (i, key) in l.order.iter().enumerate() {
            let Some(f) = l.folders.iter().find(|f| key.strip_prefix("f:") == Some(&f.id)).cloned() else { if let Some(x) = self.tool(key).cloned() { rows.push(self.press(i, &x, cx)); } continue };
            let items: Vec<Value> = f.items.iter().filter_map(|i| self.tool(i).cloned()).collect(); let has = self.shown && f.items.contains(&self.current); let (a, b, c) = (f.id.clone(), f.id.clone(), f.id.clone()); let open = f.open; let name = f.name.clone();
            let mut grid = div().absolute().inset_0().flex().flex_wrap().gap(px(2.)).p(px(2.)).rounded(px(6.)).bg(th.raised); for x in items.iter().take(4) { grid = grid.child(div().size(px(9.)).overflow_hidden().child(self.mark(x, 9., cx))); }
            let face = div().relative().size(px(24.)).child(motion::fold(div().absolute().inset_0(), SharedString::from(format!("grid-{}", f.id)), !open, |e, v| e.opacity(v)).map_element(move |e| e.child(grid))).child(motion::fold(div().absolute().inset_0().flex().items_center().justify_center(), SharedString::from(format!("open-{}", f.id)), open, |e, v| e.opacity(v)).map_element({ let c = th.text_2; move |e| e.child(icon("folder", 19., c)) }));
            let head = col().id(SharedString::from(format!("folder-{}", f.id))).control(format!("{} folder", f.name)).w(px(60.)).h(px(52.)).flex_none().items_center().justify_center().gap(px(4.)).rounded(px(16.)).cursor_pointer().soft(th.hover).when(has && !open, |d| d.border(px(1.5)).border_color(th.line_strong)).drag_over::<Held>(move |s, _, _, _| s.border_1().border_color(line)).child(face).child(div().text_size(px(10.5)).text_color(th.text_3).child(short(&f.name)))
                .on_click(cx.listener(move |s, _, _, cx| { let a = a.clone(); s.change(|l| if let Some(f) = l.folders.iter_mut().find(|f| f.id == a) { f.open = !f.open; }, cx) })).on_drop(cx.listener(move |s, h: &Held, _, cx| { let (f, m) = (b.clone(), h.0.clone()); cx.stop_propagation(); s.change(|l| l.into_folder(&f, &m), cx); }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |_, e: &MouseDownEvent, _, cx| { let me = cx.entity().downgrade(); let (m1, m2, i1, i2, n, at) = (me.clone(), me, c.clone(), c.clone(), name.clone(), e.position);
                    cx.emit(Ask::Menu(at, vec![Item::new("Rename", move |_, w, cx| { let (i, n) = (i1.clone(), n.clone()); let _ = m1.update(cx, |s, cx| { s.renaming = Some((i, at)); s.name.update(cx, |x, cx| { x.set_value(n, w, cx); x.focus(w, cx); }); w.on_next_frame(|w, cx| w.dispatch_action(Box::new(gpui_kit::component::input::SelectAll), cx)); cx.notify(); }); }), Item::new("Ungroup", move |_, _, cx| { let i = i2.clone(); let _ = m2.update(cx, |s, cx| s.change(|l| l.ungroup(&i), cx)); })])); }));
            let inner: Vec<AnyElement> = items.iter().enumerate().map(|(j, x)| self.press(100 + i * 20 + j, x, cx)).collect(); let tall = items.len() as f32 * 54.;
            let body = motion::fold(div().overflow_hidden(), SharedString::from(format!("body-{}", f.id)), open, move |e, v| e.h(px(tall * v)).opacity(v)).map_element(move |e| e.child(col().pt(px(2.)).gap(px(2.)).children(inner)));
            rows.push(col().flex_none().rounded(px(18.)).when(open, |d| d.bg(th.raised)).child(head).child(body).into_any_element());
        }
        let field = self.renaming.as_ref().map(|(_, at)| { let x = at.x.min(window.viewport_size().width - px(220.)); deferred(anchored().position(point(x, at.y)).child(motion::rise(div().occlude().w(px(200.)).p(px(6.)).rounded(px(th.shape.sm)).bg(th.overlay).border_1().border_color(th.line_strong).shadow_lg().on_mouse_down_out(cx.listener(|s, _, _, cx| { s.renaming = None; cx.notify(); })).on_key_down(cx.listener(|s, e: &KeyDownEvent, _, cx| if e.keystroke.key == "escape" { s.renaming = None; cx.stop_propagation(); cx.notify(); })).child(Input::new(&self.name)), "folder-name", -6., 0, cx))).with_priority(5) });
        let hover = th.hover; div().id("rail-tools").size_full().overflow_y_scroll().rounded(px(16.)).drag_over::<Held>(move |s, _, _, _| s.bg(hover)).on_drop(cx.listener(|s, h: &Held, _, cx| { let m = h.0.clone(); s.change(|l| l.loose(&m), cx); })).child(col().items_center().gap(px(2.)).children(rows)).children(field)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ids(l: &[&str]) -> Vec<String> { l.iter().map(|x| x.to_string()).collect() }
    #[::core::prelude::v1::test] fn folders_form_and_dissolve() {
        let all = ids(&["a", "b", "c"]); let mut l = Layout::default().tidy(&all); assert_eq!(l.order, ids(&["a", "b", "c"])); l.join("a", "c", "x".into()); let l2 = l.tidy(&all); assert_eq!(l2.order, ids(&["f:x", "b"])); assert_eq!(l2.folders[0].items, ids(&["a", "c"]));
        assert_eq!(Layout::read(&l2.value()), Some(l2.clone())); assert_eq!(l2.tidy(&ids(&["a", "b"])).order, ids(&["a", "b"])); let mut l3 = l2.clone(); l3.ungroup("x"); assert_eq!(l3.tidy(&all).order, ids(&["a", "c", "b"])); let mut l4 = l2; l4.into_folder("x", "b"); assert_eq!(l4.tidy(&all).folders[0].items, ids(&["a", "c", "b"]));
    }
    #[::core::prelude::v1::test] fn the_page_gets_the_language() { assert_eq!(address("http://127.0.0.1:3220"), "http://127.0.0.1:3220?lang=en"); assert_eq!(address("http://x/?a=1#b"), "http://x/?a=1&amp;lang=en#b"); assert_eq!(origin("http://127.0.0.1:3220/a?b").as_deref(), Some("http://127.0.0.1:3220")); }
}
