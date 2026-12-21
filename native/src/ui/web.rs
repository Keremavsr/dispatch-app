//! Two things a browser does better: the office above the chat (the same scenes as always) and playing a sound or a video.
//! Nothing here is loaded ahead of time. A 3D or pixel scene starts only when it is picked or clicked, and its whole page
//! is thrown away when another scene is picked, the office is closed, another page is opened or the window is left alone.
use super::{kit::*, overlay};
use crate::{model::Store, motion::Soft as _, theme::t};
use futures::{StreamExt as _, channel::mpsc::{UnboundedSender, unbounded}};
use gpui_kit::{prelude::FluentBuilder as _, *};
use gpui_webview::WebView;
use serde_json::{Value, json};
use std::{io::{Read as _, Seek as _}, path::{Path, PathBuf}, rc::Rc, sync::Arc, time::Duration};
use wry::http::{Request, Response};
#[cfg(windows)] use wry::WebViewBuilderExtWindows as _;

const SCENES: [(&str, &str); 4] = [("office", "Office"), ("studio", "Studio"), ("pixel", "Pixel"), ("music", "Music")];
/// A scene that costs memory and work: it waits for a click.
fn heavy(kind: &str) -> bool { kind != "music" }
type Reply = Response<std::borrow::Cow<'static, [u8]>>;
fn reply(code: u16, kind: &str, body: Vec<u8>) -> Reply { Response::builder().status(code).header("content-type", kind).body(body.into()).unwrap_or_default() }

/// The picture of a page, for the moments something of ours lies over it.
#[cfg(windows)]
pub fn snap(web: &wry::WebView, done: impl Fn(Vec<u8>) + 'static) {
    use webview2_com::{CapturePreviewCompletedHandler, Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG}; use windows::Win32::{System::Com::{STATFLAG_NONAME, STREAM_SEEK_SET}, UI::Shell::SHCreateMemStream}; use wry::WebViewExtWindows as _;
    unsafe {
        let Some(stream) = SHCreateMemStream(None) else { return }; let s2 = stream.clone();
        let end = CapturePreviewCompletedHandler::create(Box::new(move |r| { if r.is_ok() { let mut st = Default::default(); if s2.Stat(&mut st, STATFLAG_NONAME).is_ok() { let mut bytes = vec![0u8; st.cbSize as usize]; let mut n = 0; let _ = s2.Seek(0, STREAM_SEEK_SET, None); let _ = s2.Read(bytes.as_mut_ptr().cast(), bytes.len() as u32, Some(&mut n)); bytes.truncate(n as usize); done(bytes); } } Ok(()) }));
        let _ = web.webview().CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &end);
    }
}
pub fn drawn(png: &[u8]) -> Option<Arc<RenderImage>> { let mut p = image::load_from_memory(png).ok()?.into_rgba8(); for x in p.chunks_exact_mut(4) { x.swap(0, 2); } Some(Arc::new(RenderImage::new(vec![image::Frame::new(p)]))) }
/// Where a page lies. The browser part of Windows counts in the screen's own size, so with another zoom the ready-made
/// element put it in the wrong place and size; here it gets real pixels, and its content grows with the zoom.
pub fn seat(view: Entity<WebView>) -> impl IntoElement {
    let v2 = view.clone();
    canvas(move |b, window, cx| {
        let v = view.read(cx); if !v.visible() { return None } if b.size.width <= px(0.) || b.size.height <= px(0.) { return None }
        let k = window.scale_factor(); let at = |x: Pixels| (f32::from(x) * k).round() as i32; let (x, y, r, l) = (at(b.origin.x), at(b.origin.y), at(b.origin.x + b.size.width), at(b.origin.y + b.size.height));
        let _ = v.set_bounds(wry::Rect { position: wry::dpi::PhysicalPosition::new(x, y).into(), size: wry::dpi::PhysicalSize::new((r - x).max(1) as u32, (l - y).max(1) as u32).into() });
        let zoom = crate::zoom::now() as f64 / 100.; if (v.zoom() - zoom).abs() > 0.001 { let _ = v.set_zoom(zoom); } let _ = v.raw().set_visible(true); Some(window.insert_hitbox(b, HitboxBehavior::BlockMouse))
    }, move |b, hit, window, _| if hit.is_some() { window.on_mouse_event(move |e: &MouseDownEvent, _, _, cx| if !b.contains(&e.position) { let _ = v2.read(cx).raw().focus_parent(); }); }).absolute().inset_0()
}
/// Round corners for the browser; `flat` leaves the lower ones square.
#[cfg(windows)]
pub fn round_off(web: &wry::WebView, b: Bounds<Pixels>, scale: f32, radius: f32, flat: bool, shown: f32) {
    use windows::Win32::{Foundation::HWND, Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn}}; use wry::WebViewExtWindows as _;
    let (w, h, r) = ((f32::from(b.size.width) * scale).round() as i32, (f32::from(b.size.height).min(shown) * scale).round() as i32, (radius * 2. * scale) as i32);
    unsafe { let mut box_: HWND = HWND::default(); if web.controller().ParentWindow(&mut box_).is_ok() { let _ = SetWindowRgn(box_, Some(CreateRoundRectRgn(0, 0, w + 1, h + 1 + if flat { r } else { 0 }, r, r)), true); } }
}
/// The picture of a page (WKWebView's snapshot, as PNG).
#[cfg(target_os = "macos")]
pub fn snap(web: &wry::WebView, done: impl Fn(Vec<u8>) + 'static) {
    use objc2::{msg_send, runtime::AnyObject, class}; use wry::WebViewExtMacOS as _;
    let wk = web.webview(); let done = std::cell::RefCell::new(Some(done));
    let end = block2::RcBlock::new(move |img: *mut AnyObject, _err: *mut AnyObject| unsafe {
        if img.is_null() { return } let tiff: *mut AnyObject = msg_send![img, TIFFRepresentation]; if tiff.is_null() { return }
        let rep: *mut AnyObject = msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff]; if rep.is_null() { return }
        let props: *mut AnyObject = msg_send![class!(NSDictionary), dictionary]; let png: *mut AnyObject = msg_send![rep, representationUsingType: 4usize, properties: props]; if png.is_null() { return }
        let n: usize = msg_send![png, length]; let b: *const u8 = msg_send![png, bytes]; let bytes = std::slice::from_raw_parts(b, n).to_vec();
        if let Some(f) = done.borrow_mut().take() { f(bytes); }
    });
    unsafe { let _: () = msg_send![&*wk, takeSnapshotWithConfiguration: std::ptr::null_mut::<AnyObject>(), completionHandler: &*end]; }
}
/// Round corners for the browser; `flat` leaves the lower ones square.
#[cfg(target_os = "macos")]
pub fn round_off(web: &wry::WebView, _b: Bounds<Pixels>, _scale: f32, radius: f32, flat: bool, _shown: f32) {
    use objc2::{msg_send, runtime::AnyObject}; use wry::WebViewExtMacOS as _;
    let wk = web.webview(); unsafe {
        let _: () = msg_send![&*wk, setWantsLayer: true]; let layer: *mut AnyObject = msg_send![&*wk, layer]; if layer.is_null() { return }
        let _: () = msg_send![layer, setCornerRadius: radius as f64]; let _: () = msg_send![layer, setMasksToBounds: true];
        // The web view counts from the top: MinY are the upper corners.
        let _: () = msg_send![layer, setMaskedCorners: if flat { 1usize | 2 } else { 15usize }];
    }
}
/// Pages follow the dark look of the app.
pub fn dark<'a>(b: wry::WebViewBuilder<'a>) -> wry::WebViewBuilder<'a> { #[cfg(windows)] { b.with_theme(wry::Theme::Dark) } #[cfg(not(windows))] { b } }
/// The window a page is put into, held by its number so nothing of the app is in use meanwhile.
struct Into(std::num::NonZeroIsize);
impl raw_window_handle::HasWindowHandle for Into { fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
    #[cfg(windows)] let h = raw_window_handle::Win32WindowHandle::new(self.0).into();
    #[cfg(target_os = "macos")] let h = raw_window_handle::AppKitWindowHandle::new(std::ptr::NonNull::new(self.0.get() as *mut std::ffi::c_void).unwrap()).into();
    Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(h) }) } }
/// Makes a browser. While Windows starts one, it lets this program handle other messages and tasks; when those wanted the
/// app while it was already in use, the whole program ended. So this must run in a task of its own, outside every update.
pub async fn make(window: isize, builder: impl for<'a> FnOnce(wry::WebViewBuilder<'a>) -> wry::WebViewBuilder<'a>) -> anyhow::Result<wry::WebView> {
    let into = Into(std::num::NonZeroIsize::new(window).ok_or_else(|| anyhow::anyhow!("no window"))?); let mut web = wry::WebContext::new(Some(crate::core::own_files().join("web")));
    builder(wry::WebViewBuilder::new_with_web_context(&mut web)).build_as_child(&into).map_err(|e| anyhow::anyhow!("{e}"))
}
pub fn number(window: &Window) -> isize { use raw_window_handle::{HasWindowHandle, RawWindowHandle}; match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) { Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(), Ok(RawWindowHandle::AppKit(h)) => h.ns_view.as_ptr() as isize, _ => 0 } }
async fn build(scheme: &'static str, start: String, serve: impl Fn(Request<Vec<u8>>) -> Reply + Send + Sync + 'static, heard: impl Fn(Value) + 'static, window: isize) -> anyhow::Result<wry::WebView> {
    make(window, move |b| dark(b).with_custom_protocol(scheme.into(), move |_, r| serve(r)).with_url(format!("{scheme}://localhost/{start}"))
        .with_background_color((16, 16, 17, 255)).with_focused(false).with_permission_handler(|_| wry::PermissionResponse::Deny)
        .with_ipc_handler(move |r| if let Ok(v) = serde_json::from_str(r.body()) { heard(v) }).with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)).await
}

/// The files of the office page: next to the program, or where the build leaves them.
fn office_files() -> PathBuf { let own = crate::back::js::resources().map(|r| r.join("office")); own.filter(|p| p.is_dir()).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../desktop/dist-office")) }
fn mime(p: &Path) -> &'static str { match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() { "html" => "text/html; charset=utf-8", "js" => "text/javascript", "css" => "text/css", "json" => "application/json", "woff2" => "font/woff2", "woff" => "font/woff", "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "webp" => "image/webp", "svg" => "image/svg+xml", "glb" => "model/gltf-binary",
    "mp4" | "m4v" => "video/mp4", "mov" => "video/mp4", "webm" => "video/webm", "mkv" => "video/x-matroska", "ogv" => "video/ogg", "mp3" => "audio/mpeg", "wav" => "audio/wav", "ogg" | "oga" => "audio/ogg", "opus" => "audio/ogg", "flac" => "audio/flac", "m4a" => "audio/mp4", "aac" => "audio/aac", _ => "application/octet-stream" } }
fn office_file(root: &Path, path: &str) -> Reply {
    let rel = super::parts::plain_percent(path.trim_start_matches('/')); if rel.split(['/', '\\']).any(|p| p == ".." || p.contains(':')) { return reply(404, "text/plain", vec![]) } let p = root.join(&rel);
    match std::fs::read(&p) { Ok(b) => reply(200, mime(&p), b), Err(_) => reply(404, "text/plain", vec![]) }
}

enum News { Said(u64, Value), Still(u64, Vec<u8>) }
#[derive(Clone)] pub struct StageGrip;
impl Render for StageGrip { fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() } }

/// The office above the chat.
pub struct Office {
    store: Entity<Store>, pub open: bool, known: bool, kind: String, hint: bool, height: f32, view: Option<Entity<WebView>>, making: bool, clicked: bool, here: bool, covered: bool, still: Option<Arc<RenderImage>>, live: bool, sent: Value, front: bool, music: Option<Entity<super::music::Music>>, heard: super::music::Now, over: bool,
    /// Which page is meant: what an older one still says is not heard.
    turn: u64, shot: u64, shape: Option<(Bounds<Pixels>, f32, f32)>, send: UnboundedSender<News>, _subs: Vec<Subscription>,
}
impl Office {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (send, mut inbox) = unbounded(); cx.spawn_in(window, async move |this, cx| while let Some(n) = inbox.next().await { if this.update_in(cx, |s, w, cx| s.hear(n, w, cx)).is_err() { break } }).detach();
        let subs = vec![
            cx.observe_in(&store, window, |s: &mut Self, st, w, cx| { if !s.known && !st.read(cx).prefs.is_null() { let p = &st.read(cx).prefs; s.known = true; s.open = p["officeOpen"] == json!(true); s.hint = p["hintSeen"] != json!(true); if let Some(k) = p["scene"].as_str().filter(|k| SCENES.iter().any(|x| x.0 == *k)) { s.kind = k.into(); } s.start(w, cx); cx.notify(); } s.tell(cx); }),
            cx.observe_window_activation(window, |s: &mut Self, w, cx| { s.front = w.is_window_active(); s.script(format!("office.front({})", s.front), cx);
                // Left alone for half a minute: a heavy scene goes.
                if !s.front && s.view.is_some() && heavy(&s.kind) { let turn = s.turn; cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_secs(30)).await; let _ = this.update(cx, |s, cx| if !s.front && s.turn == turn { s.unload(cx); }); }).detach(); } }),
        ];
        Self { store, open: false, known: false, kind: "office".into(), hint: false, height: 380., view: None, making: false, clicked: false, here: false, covered: false, still: None, live: false, sent: Value::Null, front: true, music: None, heard: Default::default(), over: false, turn: 0, shot: 0, shape: None, send, _subs: subs }
    }
    fn keep(&self, v: Value, cx: &mut Context<Self>) { self.store.update(cx, |s, cx| s.act("ui:set", json!([v]), cx)); }
    fn script(&self, code: String, cx: &App) { if self.live && let Some(v) = &self.view { let _ = v.read(cx).raw().evaluate_script(&code); } }
    /// The page goes, with everything it held.
    fn unload(&mut self, cx: &mut Context<Self>) {
        self.turn += 1; if let Some(m) = self.music.take() { self.heard = m.read(cx).now.clone(); } self.clicked = false; self.live = false; self.making = false; self.still = None; self.shape = None; self.sent = Value::Null;
        if let Some(v) = self.view.take() { v.update(cx, |v, _| v.hide()); } cx.notify();
    }
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.known = true; self.open = !self.open; if !self.open { cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_millis(420)).await; let _ = this.update(cx, |s, cx| if !s.open { s.unload(cx); }); }).detach(); } self.keep(json!({ "officeOpen": self.open }), cx); self.start(window, cx); cx.notify(); }
    fn pick(&mut self, kind: &str, window: &mut Window, cx: &mut Context<Self>) { if kind != self.kind || (self.view.is_none() && self.music.is_none()) { self.unload(cx); if kind != self.kind { self.kind = kind.into(); self.keep(json!({ "scene": kind }), cx); } self.clicked = true; self.start(window, cx); } }
    /// Is the chat on the screen, and does something lie over it?
    pub fn place(&mut self, here: bool, covered: bool, window: &mut Window, cx: &mut Context<Self>) {
        if here != self.here { self.here = here; if here { self.start(window, cx); } else if self.view.is_some() || self.music.is_some() || self.making { self.unload(cx); } }
        if covered == self.covered { return } self.covered = covered; self.shot += 1; let Some(v) = self.view.clone() else { return };
        if covered { let (send, shot) = (self.send.clone(), self.shot); snap(v.read(cx).raw(), move |b| { let _ = send.unbounded_send(News::Still(shot, b)); }); }
        else { v.update(cx, |v, _| v.show()); self.shape = None; cx.on_next_frame(window, |_, w, cx| { cx.notify(); cx.on_next_frame(w, |s, _, cx| if !s.covered { s.still = None; cx.notify(); }); }); }
    }
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || !self.here || self.view.is_some() || self.music.is_some() || self.making || !(self.clicked || !heavy(&self.kind)) { return }
        if !heavy(&self.kind) { let now = self.heard.clone(); self.music = Some(cx.new(|cx| super::music::Music::new(now, window, cx))); cx.notify(); return }
        self.making = true; self.turn += 1; let turn = self.turn; let (send, me, root) = (self.send.clone(), cx.entity().downgrade(), office_files()); let bg = Rgba::from(t(cx).bg); let hex = |x: f32| (x * 255.).round() as u8;
        let start = format!("office.html?scene={}&bg={:02x}{:02x}{:02x}{}", self.kind, hex(bg.r), hex(bg.g), hex(bg.b), if self.hint { "&hint=1" } else { "" });
        let at = number(window); cx.spawn_in(window, async move |_, cx| {
            let made = build("dispatch-office", start, move |r| office_file(&root, r.uri().path()), move |v| { let _ = send.unbounded_send(News::Said(turn, v)); }, at).await;
            let _ = me.update_in(cx, |s, window, cx| { if s.turn != turn { return } s.making = false; match made { Ok(v) => { let v = WebView::new(v, window, cx); let v = cx.new(|_| v); if s.covered { v.update(cx, |v, _| v.hide()); } s.view = Some(v); s.shape = None; if s.live { s.greet(cx); } } Err(e) => s.store.update(cx, |s, cx| { s.error = Some(format!("The office could not be shown: {e}")); cx.notify(); }) } cx.notify(); });
        }).detach();
    }
    /// The page is ready. It can say so before the window holds it, so this is done again when it does.
    fn greet(&mut self, cx: &mut Context<Self>) { if self.view.is_none() { return } self.sent = Value::Null; self.script(format!("office.front({})", self.front), cx); self.tell(cx); }
    /// Who is there, who works and what was said last, when any of it changed.
    fn tell(&mut self, cx: &mut Context<Self>) {
        if !self.live || self.view.is_none() { return } let s = self.store.read(cx); let last = s.messages.len().saturating_sub(40);
        let v = json!({ "agents": s.agents.iter().filter(|a| a.name != "boss").map(|a| json!({ "name": a.name, "role": a.model })).collect::<Vec<_>>(), "working": s.agents.iter().map(|a| (a.name.clone(), json!(s.working(&a.name)))).collect::<serde_json::Map<_, _>>(),
            "messages": s.messages.iter().skip(last).map(|m| json!({ "id": m.id, "from": m.from, "to": m.to, "text": m.text.chars().take(400).collect::<String>() })).collect::<Vec<_>>() });
        if v != self.sent { self.script(format!("office.data({v})"), cx); self.sent = v; }
    }
    fn hear(&mut self, n: News, window: &mut Window, cx: &mut Context<Self>) {
        match n {
            News::Said(turn, v) if turn == self.turn => {
                if v["ready"] == json!(true) { self.live = true; self.greet(cx); cx.notify(); }
                else if let Some(k) = v["scene"].as_str().filter(|k| SCENES.iter().any(|x| x.0 == *k)) { let k = k.to_string(); self.pick(&k, window, cx); }
                else if v["hintSeen"] == json!(true) { self.hint = false; self.keep(v, cx); } else if v["close"] == json!(true) { self.toggle(window, cx); }
            }
            News::Still(shot, png) if shot == self.shot && self.covered => {
                let job = cx.background_spawn(async move { drawn(&png) });
                cx.spawn_in(window, async move |this, cx| { let r = job.await; let _ = this.update_in(cx, |s, w, cx| { if s.shot != shot || !s.covered || s.view.is_none() { return } s.still = r; cx.notify(); cx.on_next_frame(w, |_, w, cx| { cx.notify(); cx.on_next_frame(w, |s, _, cx| if s.covered && let Some(v) = &s.view { v.update(cx, |v, _| v.hide()); }); }); }); }).detach();
            }
            _ => {}
        }
    }
    pub fn resize(&mut self, y: f32, room: f32, cx: &mut Context<Self>) { self.height = y.clamp(160., (room - 260.).max(160.)); cx.notify(); }
}
impl Render for Office {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let (me, scale, radius, height, open) = (cx.entity().downgrade(), window.scale_factor(), th.shape.lg, self.height, self.open); let kind = self.kind.clone(); let name = SCENES.iter().find(|x| x.0 == kind).map_or("", |x| x.1);
        let meter = canvas(move |b, window, cx| { let shown = f32::from(b.intersect(&window.content_mask().bounds).size.height).max(0.); let me = me.clone(); window.defer(cx, move |_, cx| { let _ = me.update(cx, |s, cx| { if s.shape == Some((b, scale, shown)) || s.covered { return } if let Some(v) = &s.view { s.shape = Some((b, scale, shown)); round_off(v.read(cx).raw(), b, scale, radius, true, shown); } }); }); }, |_, _, _, _| {}).absolute().inset_0();
        let empty = open && self.view.is_none() && !self.making && heavy(&kind);
        // One quiet pill with the scene that is shown; pointing at it slides the others out.
        let over = self.over || empty; let bar = row().id("office-bar").absolute().top(px(14.)).right(px(14.)).p(px(3.)).rounded_full().bg(black().opacity(0.66)).on_hover(cx.listener(|s, h: &bool, _, cx| { s.over = *h; cx.notify(); }))
            // A small arrow says that more is folded away at the left; it goes when they are out.
            .child(row().flex_none().h(px(24.)).justify_center().overflow_hidden().child(icon("chevron-left", 14., th.text)).with_spring("seg-more", SpringAnimation::new(SpringConfig::new(300., 34., 1.)).to(if over { 0f32 } else { 1. }), |e, v| { let v = v.clamp(0., 1.); e.w(px(20. * v)).opacity(v) }))
            .children(SCENES.iter().map(|(id, label)| {
            let on = *id == kind; let font = TextRun { len: label.len(), font: Font { weight: FontWeight::MEDIUM, ..font(th.fonts.ui.clone()) }, color: th.text, background_color: None, underline: None, strikethrough: None }; let wide = f32::from(window.text_system().shape_line(SharedString::from(*label), px(13.), &[font], None).width()).ceil() + 25.;
            row().id(*id).control(label.to_string()).h(px(24.)).justify_center().flex_none().overflow_hidden().whitespace_nowrap().rounded_full().cursor_pointer().text_size(px(13.)).font_weight(FontWeight::MEDIUM).bg(if on { th.text } else { transparent_black() }).text_color(if on { th.bg } else { th.text_2 }).when(!on, |d| d.soft(th.hover)).child(*label).on_click(cx.listener(move |s, _, w, cx| { cx.stop_propagation(); s.pick(id, w, cx) }))
                .with_spring(("seg", on as usize * 10 + SCENES.iter().position(|x| x.0 == *id).unwrap_or(0)), SpringAnimation::new(SpringConfig::new(300., 34., 1.)).to(if on || over { 1f32 } else { 0. }), move |e, v| { let v = v.clamp(0., 1.); e.w(px(wide * v)).opacity(v) })
        }));
        let hint = (self.hint && self.music.is_some()).then(|| row().absolute().left(px(8.)).bottom(px(8.)).gap(px(10.)).pl(px(10.)).pr(px(6.)).py(px(5.)).rounded(px(th.shape.sm)).bg(th.raised).border_1().border_color(th.line_strong).text_size(px(13.)).text_color(th.text_2).child(crate::lang::literal("Plays what Windows is playing: Spotify, YouTube, YouTube Music. The bars follow your system sound.")).child(button("music-hint", "Got it", false, false, cx).on_click(cx.listener(|s, _, _, cx| { s.hint = false; s.keep(json!({ "hintSeen": true }), cx); cx.notify(); }))));
        let wait = empty.then(|| { let k = kind.clone(); col().id("office-load").control("Click to load the scene").size_full().items_center().justify_center().gap(px(4.)).cursor_pointer().soft(th.surface).on_click(cx.listener(move |s, _, w, cx| s.pick(&k, w, cx))).child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(tr(name))).child(div().text_size(px(13.)).text_color(th.text_3).child(tr("Click to load the scene"))) });
        let still = self.still.clone().map(|s| img(s).absolute().inset_0().size_full());
        let body = div().relative().size_full().overflow_hidden().rounded_t(px(radius)).bg(th.bg).children(self.view.clone().map(seat)).children(self.music.clone()).child(meter).children(still).children(wait).children(hint).when(empty || self.music.is_some(), |d| d.child(bar));
        let grip = div().id("stage-grip").h(px(8.)).flex_none().w_full().cursor(CursorStyle::ResizeUpDown).hover(|s| s.bg(th.hover)).on_drag(StageGrip, |_, _, _, cx| cx.new(|_| StageGrip));
        div().id("stage").w_full().flex_none().overflow_hidden().child(col().w_full().h(px(height + 8.)).child(div().flex_1().min_h_0().child(body)).child(grip)).with_spring("stage-h", SpringAnimation::new(SpringConfig::new(300., 34., 1.)).to(if open { 1f32 } else { 0f32 }), move |e, v| e.h(px((height + 8.) * v.max(0.))))
    }
}

/// Part of a file for the player: at most four megabytes at a time, so a long video is never read whole.
fn part(path: &Path, range: Option<&str>) -> Reply {
    let Ok(mut f) = std::fs::File::open(path) else { return reply(404, "text/plain", vec![]) }; let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    let Some((from, to)) = span(range, size) else { return Response::builder().status(416).header("content-range", format!("bytes */{size}")).body(vec![].into()).unwrap_or_default() };
    let mut body = vec![0; (to - from + 1) as usize]; if f.seek(std::io::SeekFrom::Start(from)).and_then(|_| f.read_exact(&mut body)).is_err() { return reply(500, "text/plain", vec![]) }
    Response::builder().status(206).header("content-type", mime(path)).header("accept-ranges", "bytes").header("content-length", body.len()).header("content-range", format!("bytes {from}-{to}/{size}")).body(body.into()).unwrap_or_default()
}
fn span(range: Option<&str>, size: u64) -> Option<(u64, u64)> {
    if size == 0 { return None } let r = range.and_then(|r| r.strip_prefix("bytes=")).unwrap_or("0-"); let (a, b) = r.split(',').next()?.trim().split_once('-')?;
    let (from, to) = if a.is_empty() { (size.saturating_sub(b.parse().ok()?), size - 1) } else { (a.parse().ok()?, if b.is_empty() { size - 1 } else { b.parse::<u64>().ok()?.min(size - 1) }) };
    (from <= to && from < size).then(|| (from, to.min(from + (4 << 20) - 1)))
}

pub struct Shut;
/// A sound or a video, played here.
pub struct Player { title: String, path: PathBuf, video: bool, view: Option<Entity<WebView>>, error: String, shape: Option<(Bounds<Pixels>, f32)>, focus: FocusHandle }
impl EventEmitter<Shut> for Player {}
impl Player {
    pub fn new(title: String, path: PathBuf, video: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (send, mut inbox) = unbounded::<Value>(); cx.spawn(async move |this, cx| while let Some(v) = inbox.next().await { if this.update(cx, |s: &mut Self, cx| if v["close"] == json!(true) { cx.emit(Shut) } else if v["error"] == json!(true) { s.view = None; s.error = "This file cannot be played here.".into(); cx.notify(); }).is_err() { break } }).detach();
        let (me, file) = (cx.entity().downgrade(), path.clone()); let tag = if video { "video" } else { "audio" };
        let page = format!("<!doctype html><meta charset=utf-8><style>:root{{color-scheme:dark}}html,body{{margin:0;height:100%;overflow:hidden;background:#101011}}video,audio{{width:100%;height:100%;display:block;outline:0}}</style><{tag} id=m controls autoplay src=/file></{tag}><script>const p=x=>window.ipc.postMessage(JSON.stringify(x));m.onerror=()=>p({{error:true}});addEventListener('keydown',e=>{{if(e.key==='Escape')p({{close:true}})}})</script>").into_bytes();
        let at = number(window); cx.spawn_in(window, async move |_, cx| {
            let made = build("dispatch-play", String::new(), move |r| if r.uri().path() == "/file" { part(&file, r.headers().get("range").and_then(|v| v.to_str().ok())) } else { reply(200, "text/html; charset=utf-8", page.clone()) }, move |v| { let _ = send.unbounded_send(v); }, at).await;
            let _ = me.update_in(cx, |s, window, cx| { match made { Ok(v) => { let v = WebView::new(v, window, cx); s.view = Some(cx.new(|_| v)); } Err(e) => s.error = e.to_string() } cx.notify(); });
        }).detach();
        let focus = cx.focus_handle(); focus.focus(window, cx); Self { title, path, video, view: None, error: String::new(), shape: None, focus }
    }
}
impl Render for Player {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let size = window.viewport_size(); let (me, scale, radius) = (cx.entity().downgrade(), window.scale_factor(), th.shape.md); let wide = if self.video { (f32::from(size.width) - 120.).min((f32::from(size.height) * 0.88 - 170.) * 16. / 9.).clamp(360., 1180.) } else { 520. };
        let meter = canvas(move |b, window, cx| { let me = me.clone(); window.defer(cx, move |_, cx| { let _ = me.update(cx, |s: &mut Self, cx| { if s.shape == Some((b, scale)) { return } if let Some(v) = &s.view { s.shape = Some((b, scale)); round_off(v.read(cx).raw(), b, scale, radius, false, f32::MAX); } }); }); }, |_, _, _, _| {}).absolute().inset_0();
        let body = div().relative().w_full().h(px(if self.video { (wide - 40.) * 9. / 16. } else { 56. })).children(self.view.clone().map(seat)).child(meter).when(!self.error.is_empty(), |d| d.flex().items_center().justify_center().text_size(px(13.)).text_color(th.text_2).child(tr(&self.error)));
        let path = self.path.clone(); let foot = row().child(div().flex_1()).child(button("play-outside", "Open with default app", false, false, cx).bg(th.raised).on_click(cx.listener(move |_, _, _, cx| { cx.open_with_system(&path); cx.emit(Shut); })));
        let me = cx.entity().downgrade(); let shut: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, cx| { let _ = me.update(cx, |_, cx| cx.emit(Shut)); });
        div().track_focus(&self.focus).child(overlay::modal("player", self.title.clone(), wide, body.into_any_element(), foot.into_any_element(), shut, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn a_player_reads_in_parts() {
        assert_eq!(span(None, 10), Some((0, 9))); assert_eq!(span(Some("bytes=4-"), 10), Some((4, 9))); assert_eq!(span(Some("bytes=2-5"), 10), Some((2, 5))); assert_eq!(span(Some("bytes=-3"), 10), Some((7, 9)));
        assert_eq!(span(Some("bytes=10-"), 10), None); assert_eq!(span(None, 0), None); assert_eq!(span(Some("bytes=0-"), 1 << 30), Some((0, (4 << 20) - 1)));
    }
    #[::core::prelude::v1::test] fn the_office_serves_only_its_own_files() { let root = office_files(); assert_eq!(office_file(&root, "/../package.json").status(), 404); assert_eq!(office_file(&root, "/%2e%2e/package.json").status(), 404); assert_eq!(office_file(&root, "/C:/Windows/win.ini").status(), 404); }
    #[::core::prelude::v1::test] fn only_music_comes_by_itself() { assert!(heavy("office") && heavy("studio") && heavy("pixel") && !heavy("music")); }
}
