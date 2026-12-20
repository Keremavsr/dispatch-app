//! The small windows over other apps: the menu of the tray icon, the black pill that takes dictation, and Bellyflop's live
//! strip at the top of the screen. The core says when they come and go (`desk`, op `panel`); they answer by the names the
//! old pages used.
use super::kit::*;
use crate::{core::Core, lang::tr, mic::{self, Ear, Heard, Mic}, motion, theme::t};
use gpui_kit::{prelude::FluentBuilder as _, *};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc, sync::{Arc, Mutex}, time::{Duration, Instant}};
#[cfg(windows)] use windows::Win32::{Foundation::{HWND, POINT}, Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint}, UI::{HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI}, WindowsAndMessaging::*}};

/// The windows that are open now, by name.
#[derive(Default)] pub struct Panels { open: HashMap<String, AnyWindowHandle>, recorder: Option<WeakEntity<Recorder>>, strip: Option<WeakEntity<Strip>> }
fn say(core: &Core, channel: &'static str, args: Value) { let c = core.clone(); std::thread::spawn(move || { let _ = c.send(channel, args); }); }

/// Where a panel goes: its size and its place in the free part of the screen the mouse is on.
enum At { Bottom, Top, Mouse }
#[cfg(windows)] fn screen() -> (POINT, MONITORINFO, f32) { unsafe { let mut p = POINT::default(); let _ = GetCursorPos(&mut p); let m: HMONITOR = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST); let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() }; let _ = GetMonitorInfoW(m, &mut i); let (mut x, mut y) = (96, 96); let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y); (p, i, x as f32 / 96.) } }
#[cfg(windows)] fn hwnd(w: &Window) -> Option<HWND> { match HasWindowHandle::window_handle(w).ok()?.as_raw() { RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)), _ => None } }
#[cfg(windows)]
fn place(w: &Window, at: &At, size: (f32, f32), focus: bool) {
    let Some(h) = hwnd(w) else { return }; let (p, i, k) = screen(); let a = i.rcWork; let (cw, ch) = ((size.0 * k).round() as i32, (size.1 * k).round() as i32);
    let (x, y) = match at { At::Bottom => (a.left + (a.right - a.left - cw) / 2, a.bottom - ch - (60. * k) as i32), At::Top => (a.left + (a.right - a.left - cw) / 2, a.top + (4. * k) as i32),
        At::Mouse => ((p.x - cw / 2).clamp(a.left, (a.right - cw).max(a.left)), (if p.y < (a.top + a.bottom) / 2 { p.y + (8. * k) as i32 } else { p.y - ch - (8. * k) as i32 }).clamp(a.top, (a.bottom - ch).max(a.top))) };
    let (x, y) = if std::env::var_os("DISPATCH_NATIVE_QUIET").is_some() { (-4000, 100) } else { (x, y) }; let h = h.0 as isize;
    // Not now: Windows answers with messages, and the app is in the middle of one of its own steps.
    std::thread::spawn(move || unsafe { let h = HWND(h as *mut _); let s = GetWindowLongPtrW(h, GWL_EXSTYLE) | (WS_EX_TOOLWINDOW | WS_EX_TOPMOST).0 as isize | if focus { 0 } else { WS_EX_NOACTIVATE.0 as isize }; SetWindowLongPtrW(h, GWL_EXSTYLE, s & !(WS_EX_APPWINDOW.0 as isize));
        // No frame at all: a hidden one would take its width from the drawing.
        let l = GetWindowLongPtrW(h, GWL_STYLE); SetWindowLongPtrW(h, GWL_STYLE, l & !((WS_THICKFRAME | WS_CAPTION | WS_SYSMENU).0 as isize) | WS_POPUP.0 as isize);
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, cw, ch, SWP_FRAMECHANGED | if focus { SWP_SHOWWINDOW } else { SWP_NOACTIVATE | SWP_SHOWWINDOW }); if focus { let _ = SetForegroundWindow(h); } });
}
#[cfg(target_os = "macos")]
fn place(w: &Window, at: &At, size: (f32, f32), focus: bool) {
    use objc2::{msg_send, runtime::AnyObject, class}; use objc2_foundation::{NSPoint, NSRect, NSSize};
    let Ok(h) = HasWindowHandle::window_handle(w) else { return }; let RawWindowHandle::AppKit(h) = h.as_raw() else { return };
    let nw: *mut AnyObject = unsafe { msg_send![h.ns_view.as_ptr() as *mut AnyObject, window] }; if nw.is_null() { return }
    let quiet = std::env::var_os("DISPATCH_NATIVE_QUIET").is_some(); let (at, nw) = (match at { At::Bottom => 0, At::Top => 1, At::Mouse => 2 }, nw as usize);
    // AppKit counts from the bottom left of the main screen, in points.
    crate::shell::main_thread(move || unsafe {
        let nw = nw as *mut AnyObject; let p: NSPoint = msg_send![class!(NSEvent), mouseLocation]; let screens: *mut AnyObject = msg_send![class!(NSScreen), screens]; let n: usize = msg_send![screens, count];
        let mut a: NSRect = { let m: *mut AnyObject = msg_send![class!(NSScreen), mainScreen]; msg_send![m, visibleFrame] };
        for i in 0..n { let s: *mut AnyObject = msg_send![screens, objectAtIndex: i]; let f: NSRect = msg_send![s, frame]; if p.x >= f.origin.x && p.x <= f.origin.x + f.size.width && p.y >= f.origin.y && p.y <= f.origin.y + f.size.height { a = msg_send![s, visibleFrame]; break } }
        let (cw, ch) = (size.0 as f64, size.1 as f64); let (l, b, r, t) = (a.origin.x, a.origin.y, a.origin.x + a.size.width, a.origin.y + a.size.height);
        let (x, y) = match at { 0 => (l + (r - l - cw) / 2., b + 60.), 1 => (l + (r - l - cw) / 2., t - ch - 4.),
            _ => ((p.x - cw / 2.).clamp(l, (r - cw).max(l)), (if p.y > (b + t) / 2. { p.y - ch - 8. } else { p.y + 8. }).clamp(b, (t - ch).max(b))) };
        let (x, y) = if quiet { (-4000., 100.) } else { (x, y) };
        let _: () = msg_send![nw, setFrame: NSRect::new(NSPoint::new(x, y), NSSize::new(cw, ch)), display: true];
        let _: () = msg_send![nw, setLevel: 25isize]; let _: () = msg_send![nw, setCollectionBehavior: (1usize << 0) | (1usize << 8)]; let _: () = msg_send![nw, setHidesOnDeactivate: false];
        if focus { let a: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication]; let _: () = msg_send![a, activateIgnoringOtherApps: true]; let _: () = msg_send![nw, makeKeyAndOrderFront: std::ptr::null_mut::<AnyObject>()]; } else { let _: () = msg_send![nw, orderFrontRegardless]; }
    });
}
fn open<V: Render + 'static>(name: &'static str, at: At, size: (f32, f32), focus: bool, cx: &mut Context<super::Shell>, then: impl FnOnce(&mut super::Shell, &Entity<V>) + 'static, make: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static) {
    let options = WindowOptions { kind: WindowKind::PopUp, titlebar: None, focus, show: false, is_movable: false, is_resizable: false, is_minimizable: false, window_background: WindowBackgroundAppearance::Transparent, window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(-4000.), px(100.)), gpui_kit::size(px(size.0), px(size.1))))), ..Default::default() };
    let made: Rc<RefCell<Option<Entity<V>>>> = Rc::default(); let m = made.clone();
    // Not through the kit: its root paints the window, and these are clear around what they show.
    cx.spawn(async move |this, cx| { if let Ok(h) = cx.update(|cx| cx.open_window(options, move |w, cx| { let v = make(w, cx); *m.borrow_mut() = Some(v.clone()); place(w, &at, size, focus); v })).await { let _ = this.update(cx, |s, _| { s.panels.open.insert(name.into(), h.into()); if let Some(v) = made.borrow().as_ref() { then(s, v); } }); } }).detach();
}
impl super::Shell {
    fn shut(&mut self, name: &str, cx: &mut Context<Self>) { if let Some(h) = self.panels.open.remove(name) { let _ = h.update(cx, |_, w, _| w.remove_window()); } }
    /// What the core tells a small window.
    pub fn panel(&mut self, v: &Value, cx: &mut Context<Self>) {
        let Some(core) = self.store.read(cx).core.clone() else { return }; let value = v["value"].clone();
        match (v["name"].as_str().unwrap_or(""), v["channel"].as_str().unwrap_or("")) {
            ("tray-menu.html", "tray:state") => { self.shut("tray", cx); let h = TrayMenu::height(&value); open("tray", At::Mouse, (280., h), true, cx, |_, _| {}, move |w, cx| cx.new(|cx| TrayMenu::new(value, core, w, cx))); }
            ("tray-menu.html", "hide") => self.shut("tray", cx),
            // The core waits for this before it says start: nothing is recorded by a window that is not there.
            ("overlay", "show") => say(&core, "overlay:ready", json!([])),
            ("overlay", "overlay-start") => { self.shut("overlay", cx); self.panels.recorder = None; open("overlay", At::Bottom, (120., 36.), false, cx, |s, v| s.panels.recorder = Some(v.downgrade()), move |_, cx| cx.new(|cx| Recorder::new(core, cx))); }
            ("overlay", "overlay-stop") => match self.panels.recorder.as_ref().and_then(|r| r.upgrade()) { Some(r) => r.update(cx, |r, cx| r.press(cx)), None => say(&core, "overlay:close", json!([])) },
            ("overlay", "hide") => { self.panels.recorder = None; self.shut("overlay", cx); }
            ("bellyflop-live", "show") => { self.shut("strip", cx); let c = core.clone(); open("strip", At::Top, STRIP, false, cx, move |s, v| { s.panels.strip = Some(v.downgrade()); say(&c, "bellyflop-live:ready", json!([])); }, move |w, cx| cx.new(|cx| Strip::new(core, w, cx))); }
            ("bellyflop-live", "hide") => { self.panels.strip = None; self.shut("strip", cx); }
            ("bellyflop-live", _) => if let Some(s) = self.panels.strip.as_ref().and_then(|s| s.upgrade()) { s.update(cx, |s, cx| s.hear(&value, cx)); },
            _ => {}
        }
    }
}

// ── The menu of the tray icon ──
pub struct TrayMenu { state: Value, core: Core, focus: FocusHandle, _blur: Subscription }
impl TrayMenu {
    fn height(v: &Value) -> f32 { let recent = v["recent"].as_array().map_or(0, Vec::len) as f32; 20. + 14. + 36. + 20. * if v["attention"].as_u64().unwrap_or(0) > 0 { 3. } else { 2. } + 8. + 9. * 2. + 32. * 4. + if recent > 0. { 9. + 26. + 32. * recent } else { 0. } }
    fn new(state: Value, core: Core, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle(); focus.focus(window, cx); let born = Instant::now();
        let _blur = cx.observe_window_activation(window, move |s: &mut Self, w, _| if !w.is_window_active() && born.elapsed() > Duration::from_millis(300) { s.act("hide", Value::Null); });
        Self { state, core, focus, _blur }
    }
    fn act(&self, action: &str, arg: Value) { crate::shell::allow_front(); say(&self.core, "tray:action", json!([action, arg])); }
}
impl Render for TrayMenu { fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let th = t(cx).clone(); let v = &self.state; let running = v["running"].as_u64().unwrap_or(0); let needs = v["attention"].as_u64().unwrap_or(0);
    let item = |id: SharedString, text: SharedString, action: &'static str, arg: Value, red: bool| { let (h, r) = (th.selected, th.danger); row().id(id).control(text.clone()).h(px(32.)).px(px(10.)).rounded(px(7.)).hover(move |s| if red { s.bg(r).text_color(rgb(0xffffff)) } else { s.bg(h) }).child(div().truncate().child(text)).on_click(cx.listener(move |s, _, _, _| s.act(action, arg.clone()))) };
    let line = || div().h(px(1.)).mx(px(6.)).my(px(4.)).bg(th.line_strong); let dot = |c: Hsla, x: String| row().h(px(20.)).gap(px(6.)).child(div().size(px(7.)).flex_none().rounded_full().bg(c)).child(div().truncate().child(x));
    let recent = v["recent"].as_array().cloned().unwrap_or_default();
    let menu = col().p(px(6.)).bg(th.overlay).border_1().border_color(th.line_strong).rounded(px(12.)).shadow_lg()
        .child(row().h(px(36.)).px(px(10.)).gap(px(10.)).child(crate::pic::img("logo-dispatch.png").size(px(22.)).rounded(px(5.))).child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child("Dispatch")))
        .child(col().pl(px(42.)).pr(px(10.)).pb(px(8.)).text_color(th.text_2).child(dot(th.text_3, v["folder"].as_str().unwrap_or("").into())).child(dot(if running > 0 { th.working } else { th.text_3 }, format!("{running} {}", tr(if running == 1 { "agent running" } else { "agents running" })))).when(needs > 0, |d| d.child(dot(rgb(0xff7847).into(), format!("{needs} {}", tr("need attention"))))))
        .child(line()).child(item("tray-show".into(), tr("Show Dispatch"), "show", Value::Null, false)).child(item("tray-home".into(), tr("New operation"), "view", json!("home"), false)).child(item("tray-settings".into(), tr("Settings"), "view", json!("settings"), false))
        .when(!recent.is_empty(), |d| d.child(line()).child(row().h(px(26.)).px(px(10.)).text_size(px(12.)).text_color(th.text_3).child(tr("Recent workspaces"))).children(recent.iter().enumerate().map(|(i, r)| item(format!("tray-recent-{i}").into(), r["name"].as_str().unwrap_or("").to_string().into(), "workspace", r["path"].clone(), false))))
        .child(line()).child(item("tray-quit".into(), tr("Quit"), "quit", Value::Null, true));
    div().track_focus(&self.focus).on_key_down(cx.listener(|s, e: &KeyDownEvent, _, _| if e.keystroke.key == "escape" { s.act("hide", Value::Null); })).size_full().px(px(10.)).pt(px(6.)).pb(px(14.)).font_family(th.fonts.ui.clone()).text_size(px(13.)).text_color(th.text).child(menu)
} }

// ── Listening, for the pill and the strip ──
#[derive(Clone, Copy, PartialEq)] enum Go { On, Finish, Cancel }
enum Said { Ready(Arc<Mutex<Ear>>), Words(String, String), Quiet(bool, Duration), End(String), Bad(String) }
/// Listens until `go` says otherwise. `tell` gets every news; when it returns true what was said so far is taken and starts anew.
fn listen<T: 'static>(core: Core, go: Rc<Cell<Go>>, cx: &mut Context<T>, tell: impl Fn(&mut T, Said, &mut Context<T>) -> bool + 'static) {
    let wanted = crate::native::pref("mic").unwrap_or_default(); let c = core.clone();
    let open = cx.background_spawn(async move { if c.invoke("voice:status", json!([])).map_err(|e| format!("engine: {e}"))?["installed"] != json!(true) { return Err("not installed".to_string()) } let m = Mic::open(&wanted).map_err(|e| format!("microphone: {e}"))?; let c2 = c.clone(); std::thread::spawn(move || { let _ = c2.invoke("voice:warm", json!([])); }); Ok(m) });
    cx.spawn(async move |this, cx| {
        let mut mic = match open.await { Ok(m) => Some(m), Err(e) => { let _ = this.update(cx, |s, cx| tell(s, Said::Bad(e), cx)); return } }; let ear = mic.as_ref().unwrap().ear.clone(); let e = ear.clone(); if this.update(cx, |s, cx| tell(s, Said::Ready(e), cx)).is_err() { return }
        let (mut said, mut tick, mut last, mut heard) = (String::new(), 0u32, Instant::now(), false);
        loop {
            cx.background_executor().timer(Duration::from_millis(50)).await; tick += 1; let state = go.get(); if state == Go::Cancel { return } let end = state == Go::Finish;
            if let Some(t) = ear.lock().ok().and_then(|e| e.spoke()) { heard = true; last = last.max(t); }
            let quiet = last.elapsed(); match this.update(cx, |s, cx| tell(s, Said::Quiet(heard, quiet), cx)) { Ok(true) => { said.clear(); } Ok(false) => {} Err(_) => return }
            if !end && tick % 13 != 0 { continue }
            let now = { let Ok(mut e) = ear.lock() else { return }; if end { e.close() } else { e.check(Instant::now()) } }; if end { mic = None; }
            let (sound, done) = match now { Heard::Nothing => (None, end), Heard::Growing(s) => (Some(s), false), Heard::Finished(s) => (Some(s), true) };
            if let Some(sound) = sound { let c = core.clone();
                let mut job = cx.background_executor().spawn(async move { use base64::Engine as _; c.invoke("voice:transcribe", json!([{ "__bin": base64::engine::general_purpose::STANDARD.encode(mic::wav(&sound)), "t": "ab" }])) });
                // Finish and Cancel are heard while the engine still works; a sentence that is still open is then taken whole.
                let r = loop { match futures::future::select(job, cx.background_executor().timer(Duration::from_millis(50))).await { futures::future::Either::Left((r, _)) => break Some(r), futures::future::Either::Right((_, j)) => { job = j; match go.get() { Go::Cancel => return, Go::Finish if !end && !done => break None, _ => {} } } } }; let Some(r) = r else { continue }; if go.get() == Go::Cancel { return }
                match r { Ok(v) => { let words = v.as_str().unwrap_or("").to_string(); let open = if done { said = mic::put(&said, said.len(), &words).0; String::new() } else { words }; let all = mic::put(&said, said.len(), &open).0; let s2 = said.clone(); if this.update(cx, |s, cx| tell(s, Said::Words(s2, all), cx)).is_err() { return } }
                    Err(e) => { let _ = this.update(cx, |s, cx| tell(s, Said::Bad(format!("engine: {e}")), cx)); return } }
            }
            if end { if let Ok(e) = ear.lock() { mic::log(&format!("{}, outside the app", e.report())); } let _ = this.update(cx, |s, cx| tell(s, Said::End(said.trim().to_string()), cx)); drop(mic); return }
        }
    }).detach();
}
/// Bars that follow the voice, the deep tones in the middle.
fn bars(id: &'static str, ear: Arc<Mutex<Ear>>, w: f32, h: f32) -> impl IntoElement {
    let shown: Rc<RefCell<[f32; crate::sound::TONES]>> = Rc::new(RefCell::new([0.; crate::sound::TONES]));
    div().w(px(w)).h(px(h)).flex_none().with_animation(id, Animation::new(Duration::from_secs(2)).repeat(), move |e, _| { let (ear, shown) = (ear.clone(), shown.clone()); e.child(canvas(|_, _, _| (), move |b, _, win, _| {
        let tones = ear.lock().map(|e| e.tones()).unwrap_or([0.; crate::sound::TONES]); let mut s = shown.borrow_mut(); for (a, t) in s.iter_mut().zip(tones) { *a += (t - *a) * if t > *a { 0.6 } else { 0.17 }; }
        let n = (w / 5.) as usize; let mid = (n as f32 - 1.) / 2.;
        for i in 0..n { let far = (i as f32 - mid).abs() / mid.max(1.); let v = s[((far * (crate::sound::TONES - 1) as f32).round() as usize).min(crate::sound::TONES - 1)]; let tall = (3. + v * (h - 3.)).min(h); win.paint_quad(fill(Bounds::new(point(b.origin.x + px(i as f32 * 5. + 1.), b.origin.y + px((h - tall) / 2.)), gpui_kit::size(px(3.), px(tall))), rgb(0xffffff)).corner_radii(px(1.5))); }
    }).size_full()) })
}

// ── The pill: dictation while another app is in front ──
#[derive(PartialEq)] enum Pill { Hearing, Writing, Done, Bad(&'static str) }
pub struct Recorder { core: Core, state: Pill, ear: Option<Arc<Mutex<Ear>>>, go: Rc<Cell<Go>>, leaving: bool }
impl Recorder {
    fn new(core: Core, cx: &mut Context<Self>) -> Self {
        let go = Rc::new(Cell::new(Go::On));
        listen(core.clone(), go.clone(), cx, |s: &mut Self, said, cx| { match said {
            Said::Ready(e) => s.ear = Some(e), Said::Words(_, all) => say(&s.core, "overlay:live", json!([all])),
            // Stops by itself: 2 s of quiet after speaking, or 8 s with nothing said.
            Said::Quiet(heard, ms) => { if s.state == Pill::Hearing && ms > Duration::from_secs(if heard { 2 } else { 8 }) { s.press(cx); } return false }
            Said::End(text) => { s.ear = None; if text.is_empty() { s.state = Pill::Bad("Nothing heard"); s.close(1500, None, cx) } else { s.state = Pill::Done; s.close(600, Some(text), cx) } }
            Said::Bad(e) => { s.go.set(Go::Cancel); s.ear = None; let l = e.to_lowercase(); s.state = Pill::Bad(if l.contains("not installed") { "Not installed" } else if l.starts_with("engine") { "Engine error" } else if l.contains("denied") || l.contains("permission") { "Mic permission" } else if l.contains("no microphone") || l.contains("not found") { "Mic not found" } else { "Mic error" }); s.close(2500, None, cx) }
        } cx.notify(); false });
        Self { core, state: Pill::Hearing, ear: None, go, leaving: false }
    }
    /// The shortcut again, or a click: finish and write.
    fn press(&mut self, cx: &mut Context<Self>) { if self.state == Pill::Hearing && self.go.get() == Go::On { self.go.set(Go::Finish); self.state = Pill::Writing; cx.notify(); } }
    fn close(&mut self, ms: u64, text: Option<String>, cx: &mut Context<Self>) { cx.spawn(async move |this, cx| {
        cx.background_executor().timer(Duration::from_millis(ms)).await; let _ = this.update(cx, |s, cx| { s.leaving = true; cx.notify(); }); cx.background_executor().timer(Duration::from_millis(300)).await;
        let _ = this.update(cx, |s, _| match text { Some(x) => say(&s.core, "overlay:done", json!([x])), None => say(&s.core, "overlay:close", json!([])) });
    }).detach(); }
}
impl Drop for Recorder { fn drop(&mut self) { self.go.set(Go::Cancel); } }
impl Render for Recorder { fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let th = t(cx).clone(); let dim = rgb(0x737373); let small = |x: SharedString, c: Hsla, s: f32| row().gap(px(6.)).text_size(px(s)).font_weight(FontWeight::SEMIBOLD).text_color(c).whitespace_nowrap().child(x);
    let body = match &self.state {
        Pill::Hearing => match &self.ear { Some(e) => bars("pill-bars", e.clone(), 75., 20.).into_any_element(), None => div().into_any_element() },
        Pill::Writing => row().gap(px(8.)).child(motion::pulse(div().text_size(px(14.)).text_color(dim).child("••••"), "pill-dots", 0.5, 750)).child(motion::ring("pill-ring", 14., rgb(0xdedede).into())).into_any_element(),
        Pill::Done => small(tr("Done"), th.working, 12.).child(icon("check", 14., th.working)).into_any_element(), Pill::Bad(x) => small(tr(*x), rgb(0xf87171).into(), 11.).into_any_element(),
    };
    let leaving = self.leaving; let pill = row().id("pill").size_full().gap(px(8.)).px(px(10.)).rounded_full().bg(rgb(0x000000)).border_1().border_color(rgb(0x262626)).overflow_hidden().cursor_pointer().font_family(th.fonts.ui.clone())
        .child(crate::pic::img("logo-dispatch.png").size(px(18.)).flex_none()).child(row().flex_1().min_w_0().h_full().justify_center().child(body)).on_click(cx.listener(|s, _, _, cx| if s.state == Pill::Hearing { s.press(cx) } else if s.state != Pill::Writing { s.close(0, None, cx) }));
    pill.with_animation(if leaving { "pill-out" } else { "pill-in" }, Animation::new(Duration::from_millis(300)).with_easing(motion::bezier([0.16, 1., 0.3, 1.])), move |e, v| { let k = if leaving { 1. - v } else { v }; e.opacity(k).top(px((1. - k) * 12.)) })
} }

// ── Bellyflop's live strip ──
const STRIP: (f32, f32) = (640., 340.); const SENTENCE: Duration = Duration::from_millis(1300); const WIDEST: f32 = 560.;
#[derive(Clone, Copy, PartialEq)] enum Tone { Done, Error, Info, Think }
pub struct Strip { core: Core, heard: String, line: String, busy: bool, queued: u32, ear: Option<Arc<Mutex<Ear>>>, bubble: Option<(u64, String, Tone)>, seq: u64, leaving: bool, hold: bool, key: String, aloud: bool, go: Rc<Cell<Go>>, _over: Task<()> }
impl Drop for Strip { fn drop(&mut self) { self.go.set(Go::Cancel); } }
impl Strip {
    fn new(core: Core, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Clicks go through to the app below, except on the pill and the bubble.
        #[cfg(windows)] let h = hwnd(window).map(|h| h.0 as isize);
        #[cfg(target_os = "macos")] let h = match HasWindowHandle::window_handle(window).ok().map(|h| h.as_raw()) { Some(RawWindowHandle::AppKit(h)) => Some(h.ns_view.as_ptr() as isize), _ => None };
        let _over = cx.spawn(async move |_, cx| { let Some(h) = h else { return }; let mut was = None; loop { cx.background_executor().timer(Duration::from_millis(50)).await;
#[cfg(windows)]             let on = unsafe { let mut p = POINT::default(); let _ = GetCursorPos(&mut p); let mut r = windows::Win32::Foundation::RECT::default(); let _ = GetWindowRect(HWND(h as *mut _), &mut r); let k = (r.right - r.left) as f32 / STRIP.0; let (x, y) = ((p.x - r.left) as f32 / k.max(0.1), (p.y - r.top) as f32 / k.max(0.1)); ["strip-pill", "strip-bubble"].iter().any(|n| { let b = placed(n); f32::from(b.size.width) > 0. && b.contains(&point(px(x), px(y))) }) };
            #[cfg(target_os = "macos")] let on = { use objc2::{msg_send, runtime::AnyObject, class}; use objc2_foundation::{NSPoint, NSRect}; unsafe {
                let nw: *mut AnyObject = msg_send![h as *mut AnyObject, window]; if nw.is_null() { continue } let p: NSPoint = msg_send![class!(NSEvent), mouseLocation]; let r: NSRect = msg_send![nw, frame];
                let (x, y) = ((p.x - r.origin.x) as f32, (r.origin.y + r.size.height - p.y) as f32); ["strip-pill", "strip-bubble"].iter().any(|n| { let b = placed(n); f32::from(b.size.width) > 0. && b.contains(&point(px(x), px(y))) }) } };
#[cfg(windows)]             if was != Some(on) { was = Some(on); std::thread::spawn(move || unsafe { let w = HWND(h as *mut _); let s = GetWindowLongPtrW(w, GWL_EXSTYLE); let t = (WS_EX_TRANSPARENT | WS_EX_LAYERED).0 as isize; SetWindowLongPtrW(w, GWL_EXSTYLE, if on { s & !(WS_EX_TRANSPARENT.0 as isize) } else { s | t }); }); }
            #[cfg(target_os = "macos")] if was != Some(on) { was = Some(on); crate::shell::main_thread(move || unsafe { use objc2::{msg_send, runtime::AnyObject}; let nw: *mut AnyObject = msg_send![h as *mut AnyObject, window]; if !nw.is_null() { let _: () = msg_send![nw, setIgnoresMouseEvents: !on]; } }); }
        } });
        Self { core, heard: String::new(), line: tr("Listening").to_string(), busy: false, queued: 0, ear: None, bubble: None, seq: 0, leaving: false, hold: false, key: "Right Ctrl".into(), aloud: false, go: Rc::new(Cell::new(Go::Cancel)), _over }
    }
    fn idle(&self) -> String { if self.hold { format!("Hold {} to talk", self.key) } else { tr("Listening").to_string() } }
    /// `ms` 0: stays until the next one replaces it.
    fn bubble(&mut self, text: String, tone: Tone, ms: u64, cx: &mut Context<Self>) {
        self.seq += 1; let id = self.seq; self.leaving = false; self.bubble = Some((id, text, tone)); cx.notify(); if ms == 0 { return }
        cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_millis(ms)).await; let _ = this.update(cx, |s, cx| if s.seq == id { s.leaving = true; cx.notify(); }); cx.background_executor().timer(Duration::from_millis(420)).await; let _ = this.update(cx, |s, cx| if s.seq == id { s.bubble = None; cx.notify(); }); }).detach();
    }
    fn quiet(&mut self) { self.go.set(Go::Cancel); self.ear = None; self.heard.clear(); }
    fn start(&mut self, push: bool, cx: &mut Context<Self>) {
        self.quiet(); let go = Rc::new(Cell::new(Go::On)); self.go = go.clone();
        listen(self.core.clone(), go.clone(), cx, move |s: &mut Self, said, cx| {
            let mut take = false; match said {
                Said::Ready(e) => s.ear = Some(e), Said::Words(_, all) => s.heard = all,
                // A sentence goes out once the user has been quiet a moment, not at every short pause.
                Said::Quiet(_, ms) => { if push || ms < SENTENCE || s.heard.trim().is_empty() { return false } let x = std::mem::take(&mut s.heard); s.send(x.trim()); take = true; }
                Said::End(x) => { s.quiet(); if !x.is_empty() { s.send(&x); } }
                Said::Bad(e) => { s.quiet(); let x = if e.contains("not installed") { tr("Voice typing is not installed (Settings, Voice).").to_string() } else if let Some(m) = e.strip_prefix("microphone: ") { format!("Microphone: {m}") } else { format!("The voice engine stopped: {}", e.trim_start_matches("engine: ")) }; s.bubble(x, Tone::Error, 6000, cx); }
            } cx.notify(); take
        });
    }
    fn send(&self, text: &str) { say(&self.core, "bellyflop-live:said", json!([text])); }
    fn hear(&mut self, p: &Value, cx: &mut Context<Self>) {
        let x = |k: &str| p[k].as_str().map(String::from);
        if p["listen"] == json!(true) { self.hold = p["mic"] == json!("hold"); self.key = match p["key"].as_str().unwrap_or("0xA3") { "0xA5" => "Right Alt (AltGr)", "0x91" => "Scroll Lock", "0x13" => "Pause", _ => "Right Ctrl" }.into(); self.aloud = p["speak"] == json!(true); self.quiet(); self.line = self.idle(); if !self.hold { self.start(false, cx); } }
        if p["listen"] == json!(false) { self.quiet(); }
        if self.hold { if p["talk"] == json!(true) { self.start(true, cx); } if p["talk"] == json!(false) && self.go.get() == Go::On { self.go.set(Go::Finish); } }
        if let Some(j) = x("job") { self.busy = true; self.queued = 0; self.line = j; self.bubble(tr("Thinking…").to_string(), Tone::Think, 0, cx); }
        if let Some(d) = x("doing") { self.line = d; } if let Some(q) = x("queued") { self.queued += 1; self.bubble(format!("{} {q}", tr("Got it, adding:")), Tone::Think, 0, cx); }
        if let Some(d) = x("done") { self.busy = false; self.queued = 0; self.line = self.idle(); if self.aloud { aloud(&d); } self.bubble(d, Tone::Done, 7000, cx); }
        if let Some(e) = x("error") { self.busy = false; self.line = self.idle(); self.bubble(e, Tone::Error, 7000, cx); } if let Some(n) = x("note") { self.bubble(n, Tone::Info, 3500, cx); }
        cx.notify();
    }
}
/// The computer's own voice: free and offline.
#[cfg(windows)]
fn aloud(text: &str) {
    use windows::{Win32::{Media::Speech::{ISpVoice, SPF_IS_XML, SPF_PURGEBEFORESPEAK, SpVoice}, System::Com::*}, core::HSTRING};
    let turkish = text.chars().any(|c| "çğışöüÇĞİŞÖÜ".contains(c)) || crate::lang::turkish(); let text: String = text.chars().take(300).collect::<String>().replace('&', "&amp;").replace('<', "&lt;");
    std::thread::spawn(move || unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); if let Ok(v) = CoCreateInstance::<_, ISpVoice>(&SpVoice, None, CLSCTX_ALL) { let x = HSTRING::from(if turkish { format!("<lang langid=\"41F\">{text}</lang>") } else { text }); let _ = v.Speak(&x, (SPF_IS_XML.0 | SPF_PURGEBEFORESPEAK.0) as u32, None); } });
}
#[cfg(target_os = "macos")]
fn aloud(text: &str) {
    let turkish = text.chars().any(|c| "çğışöüÇĞİŞÖÜ".contains(c)) || crate::lang::turkish(); let text: String = text.chars().take(300).collect();
    std::thread::spawn(move || { let _ = std::process::Command::new("/usr/bin/pkill").args(["-x", "say"]).status(); let mut c = std::process::Command::new("/usr/bin/say"); if turkish { c.args(["-v", "Yelda"]); } let _ = c.arg(text).status(); });
}
impl Render for Strip { fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let th = t(cx).clone(); let text = if self.heard.is_empty() { self.line.clone() } else { self.heard.clone() }; let dark = rgba(0x101014f0); let edge = rgba(0xffffff17); let busy = self.busy;
    let logo = crate::pic::img("tools/bellyflop.png").size(px(28.)).flex_none().rounded(px(8.)); let logo = if busy { motion::pulse(logo, "strip-busy", 0.55, 700).into_any_element() } else { logo.into_any_element() };
    let pill = row().relative().min_h(px(40.)).max_w(px(WIDEST)).pl(px(6.)).pr(px(6.)).py(px(5.)).gap(px(9.)).rounded(px(20.)).bg(dark).border_1().border_color(edge).shadow_lg().child(super::kit::place("strip-pill").into_any_element()).child(logo)
        .children(self.ear.clone().map(|e| bars("strip-bars", e, 40., 16.))).child(div().min_w_0().line_clamp(6).line_height(px(19.)).text_color(if self.heard.is_empty() { rgb(0xc9c9cf) } else { rgb(0xffffff) }).child(text))
        .when(self.queued > 0, |d| d.child(div().flex_none().font_family(th.fonts.mono.clone()).font_weight(FontWeight::SEMIBOLD).text_size(px(12.)).text_color(rgb(0xff8a3d)).child(format!("+{}", self.queued))))
        .child(row().id("strip-close").control("Hide live mode (Ctrl+Alt+B)").flex_none().size(px(26.)).justify_center().rounded_full().cursor_pointer().hover(|s| s.bg(rgba(0xffffff14))).child(icon("close", 12., rgb(0x8d8d95).into())).on_click(cx.listener(|s, _, _, _| say(&s.core, "bellyflop-live:close", json!([])))));
    let leaving = self.leaving; let bubble = self.bubble.clone().map(|(id, text, tone)| row().relative().max_w(px(440.)).gap(px(9.)).px(px(14.)).py(px(9.)).rounded(px(14.)).bg(dark).border_1().border_color(if tone == Tone::Error { rgba(0xff6a2b8c) } else { edge }).shadow_lg().text_color(if tone == Tone::Think { rgb(0xb9b9c0) } else { rgb(0xececef) }).child(super::kit::place("strip-bubble").into_any_element())
        .when(tone == Tone::Think, |d| d.child(motion::ring("strip-ring", 13., rgb(0xff6a2b).into()))).child(div().min_w_0().line_clamp(4).line_height(px(19.)).child(text))
        .with_animation((if leaving { "strip-out" } else { "strip-in" }, id as usize), Animation::new(Duration::from_millis(320)).with_easing(motion::bezier([0.2, 0.8, 0.2, 1.])), move |e, v| { let k = if leaving { 1. - v } else { v }; e.opacity(k).top(px((k - 1.) * 6.)) }));
    col().size_full().items_center().gap(px(8.)).pt(px(6.)).font_family(th.fonts.ui.clone()).font_weight(FontWeight::MEDIUM).text_size(px(13.)).child(motion::rise(pill, "strip-pill-in", -6., 0, cx)).children(bubble)
} }
