//! Small building blocks every screen uses. They only know theme tokens.
use crate::pic::{Pic, img};
use crate::theme::t; pub use crate::lang::tr;
use crate::motion::Soft as _;
use gpui_kit::{base::{ObservedElement, TestSupportExt as _}, prelude::FluentBuilder as _, *};

/// The modifiers as the app's shortcuts read them: Cmd on the mac is what Ctrl is on Windows.
pub fn app_keys(m: Modifiers) -> Modifiers { if cfg!(target_os = "macos") && m.platform { Modifiers { control: true, platform: false, ..m } } else { m } }
/// An app shortcut as it is written on screen: Cmd (⌘) on the mac where Windows says Ctrl.
pub fn keys(s: &str) -> String { if cfg!(target_os = "macos") { s.replace("Ctrl", "⌘") } else { s.to_string() } }
pub fn icon(name: &str, size: f32, color: Hsla) -> Svg { svg().path(SharedString::from(format!("icons/{name}.svg"))).size(px(size)).flex_none().text_color(color) }
pub fn row() -> Div { div().flex().items_center() }
pub fn col() -> Div { div().flex().flex_col() }
pub fn display(text: impl Into<SharedString>, size: f32, cx: &App) -> Div { div().font_family(t(cx).fonts.display.clone()).font_weight(FontWeight::BOLD).text_size(px(size)).line_height(relative(1.05)).child(SharedString::from(crate::lang::heading(text))) }
pub fn mono(text: impl Into<SharedString>, size: f32, cx: &App) -> Div { div().font_family(t(cx).fonts.mono.clone()).text_size(px(size)).child(text.into()) }
pub fn panel(cx: &App) -> Div { let th = t(cx); col().bg(th.surface).rounded(px(th.shape.lg)).overflow_hidden() }
pub fn provider(id: &str, size: f32) -> Pic { match id { "claude" | "codex" | "antigravity" | "gemini" | "copilot" | "opencode" | "qoder" => img(SharedString::from(format!("providers/{id}.svg"))), _ => crate::assets::own_icon(id) }.size(px(size)).flex_none() }
/// A round button that answers the pointer at once.
/// Says what a control is: to screen readers, and to the tests that click through the app.
pub type Press = ObservedElement<Stateful<Div>>;
pub trait Control { fn control(self, label: impl Into<SharedString>) -> Press; }
impl Control for Stateful<Div> { fn control(self, label: impl Into<SharedString>) -> Press { self.role(Role::Button).aria_label(tr(label)).test_support() } }
pub fn round(id: impl Into<ElementId>, name: &str, label: &'static str, cx: &App) -> Press { let th = t(cx); row().id(id).control(label).justify_center().size(px(34.)).rounded_full().flex_none().cursor_pointer().feel(white().opacity(0.11), white().opacity(0.12)).child(crate::motion::live_icon(name, 17., th.text_2, th.text)).tooltip(move |_, cx| super::picker::hint(tr(label).to_string(), cx)) }
pub fn pill(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool, cx: &App) -> Press { let th = t(cx); let (h, sel) = (th.hover, th.selected); let label = tr(label); row().id(id).control(label.clone()).px(px(12.)).h(px(30.)).rounded_full().flex_none().cursor_pointer().text_size(px(13.)).text_color(if on { th.text } else { th.text_2 }).when(on, |d| d.bg(sel)).when(!on, |d| d.bg(th.raised)).soft(h).child(tr(label)) }
pub fn empty(title: &str, hint: &str, cx: &App) -> Div { let th = t(cx); col().items_center().justify_center().gap(px(8.)).size_full().child(display(title.to_string(), 26., cx)).child(div().text_color(th.text_2).text_size(px(13.)).child(tr(hint.to_string()))) }
thread_local! { static PLACES: std::cell::RefCell<std::collections::HashMap<SharedString, Bounds<Pixels>>> = Default::default(); }
/// Remembers where its parent is on screen, so a list or a card can open right under it.
pub fn place(key: impl Into<SharedString>) -> impl IntoElement { let key = key.into(); canvas(move |b, _, _| PLACES.with_borrow_mut(|m| { m.insert(key, b); }), |_, _, _, _| {}).absolute().inset_0() }
pub fn placed(key: &str) -> Bounds<Pixels> { PLACES.with_borrow(|m| m.get(key).copied().unwrap_or_default()) }
/// On or off: the knob glides across.
pub fn switch(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool, cx: &App) -> Press {
    let th = t(cx); let (a, b) = (if on { th.switch_on } else { th.line_strong }, th.text_3);
    div().id(id).control(label).relative().flex_none().w(px(32.)).h(px(20.)).rounded_full().bg(a).cursor_pointer().when(!on, |d| d.soft(b))
        .child(div().absolute().top(px(2.)).size(px(16.)).rounded_full().bg(white()).with_spring("knob", SpringAnimation::new(crate::motion::spring(cx)).to(if on { 14f32 } else { 2f32 }), |e, v| e.left(px(v))))
}
/// Asks the core for something and hands the answer back to the page that asked.
pub fn ask<T: 'static>(store: &Entity<crate::model::Store>, channel: &'static str, args: serde_json::Value, window: &mut Window, cx: &mut Context<T>, then: impl FnOnce(&mut T, anyhow::Result<serde_json::Value>, &mut Window, &mut Context<T>) + 'static) {
    let Some(core) = store.read(cx).core.clone() else { return }; let job = cx.background_spawn(async move { core.invoke(channel, args) });
    cx.spawn_in(window, async move |this, cx| { let r = job.await; let _ = this.update_in(cx, |s, w, cx| { then(s, r, w, cx); cx.notify(); }); }).detach();
}
/// Tests cannot press a window of the system, so they name the path beforehand.
fn chosen() -> Option<std::path::PathBuf> { if cfg!(feature = "ui-driver") { std::env::var_os("DISPATCH_NATIVE_PICK").map(Into::into) } else { None } }
/// One file or folder for the agents' side: on another computer its own list comes up instead of the window of this system.
pub async fn choose(local: impl std::future::Future<Output = Option<std::path::PathBuf>>, options: serde_json::Value, cx: &gpui_kit::AsyncApp) -> Option<std::path::PathBuf> {
    if !crate::core::away() { return local.await }
    cx.background_executor().spawn(async move { crate::core::ask("core:pick", serde_json::json!([options])).ok()?.as_str().map(Into::into) }).await
}
/// Asks for one folder.
pub async fn folder(cx: &gpui_kit::AsyncApp) -> Option<std::path::PathBuf> { let cx2 = cx.clone(); choose(async move { cx2.update(|cx| cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None })).await.ok()?.ok()??.into_iter().next() }, serde_json::json!({ "folder": true }), cx).await }
/// Asks for one file, or one folder.
pub fn pick_path<T: 'static>(files: bool, window: &mut Window, cx: &mut Context<T>, then: impl FnOnce(&mut T, std::path::PathBuf, &mut Window, &mut Context<T>) + 'static) { pick_from(crate::core::away(), files, window, cx, then) }
/// `there`: from the other computer, else always from this one (a picture that is read here).
pub fn pick_from<T: 'static>(there: bool, files: bool, window: &mut Window, cx: &mut Context<T>, then: impl FnOnce(&mut T, std::path::PathBuf, &mut Window, &mut Context<T>) + 'static) {
    if let Some(p) = chosen() { cx.defer_in(window, move |s, w, cx| { then(s, p, w, cx); cx.notify(); }); return }
    let p = (!there).then(|| cx.prompt_for_paths(PathPromptOptions { files, directories: !files, multiple: false, prompt: None }));
    cx.spawn_in(window, async move |this, cx| { let here = async move { p?.await.ok()?.ok()??.into_iter().next() }; if let Some(p) = if there { choose(here, serde_json::json!({ "folder": !files }), cx).await } else { here.await } { let _ = this.update_in(cx, |s, w, cx| { then(s, p, w, cx); cx.notify(); }); } }).detach();
}
/// Asks where a .dispatch file should go, starting in Documents.
pub fn save_path<T: 'static>(name: &str, window: &mut Window, cx: &mut Context<T>, then: impl FnOnce(&mut T, String, &mut Window, &mut Context<T>) + 'static) {
    if let Some(p) = chosen() { cx.defer_in(window, move |s, w, cx| { then(s, p.to_string_lossy().into_owned(), w, cx); cx.notify(); }); return }
    let dir = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(|h| std::path::PathBuf::from(h).join("Documents")).filter(|p| p.exists()).unwrap_or_default(); let name = format!("{name}.dispatch"); let at = (!crate::core::away()).then(|| cx.prompt_for_new_path(&dir, Some(&name)));
    cx.spawn_in(window, async move |this, cx| { if let Some(p) = choose(async move { at?.await.ok()?.ok()? }, serde_json::json!({ "save": true, "name": name }), cx).await { let p = if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dispatch")) { p } else { std::path::PathBuf::from(format!("{}.dispatch", p.to_string_lossy())) }; let _ = this.update_in(cx, |s, w, cx| { then(s, p.to_string_lossy().into_owned(), w, cx); cx.notify(); }); } }).detach();
}
/// A tick box; the thing around it is what gets clicked.
pub fn checkbox(on: bool, cx: &App) -> Div { let th = t(cx); row().size(px(16.)).flex_none().justify_center().rounded(px(5.)).border_1().border_color(if on { th.text } else { th.text_3 }).when(on, |d| d.bg(th.text).child(icon("check", 12., th.bg))) }
/// A main button (white) or a quiet one; off means it cannot be pressed yet.
pub fn button(id: &'static str, label: impl Into<SharedString>, main: bool, off: bool, cx: &App) -> Press { let l = tr(label); named(id, l.clone(), l, main, off, cx) }
/// A button that shows a sign and is called something else.
pub fn named(id: &'static str, name: impl Into<SharedString>, label: SharedString, main: bool, off: bool, cx: &App) -> Press {
    let th = t(cx);
    let d = row().id(id).control(name).h(px(34.)).px(px(16.)).flex_none().justify_center().rounded_full().text_size(px(13.)).font_weight(FontWeight::MEDIUM);
    let d = if off { d.bg(th.raised).text_color(th.text_3) } else if main { d.bg(th.primary).text_color(th.on_primary).cursor_pointer().feel(black().opacity(0.14), black().opacity(0.16)) } else { let lit = th.text; d.text_color(th.text_2).cursor_pointer().hover(move |s| s.text_color(lit)).feel(white().opacity(0.11), white().opacity(0.12)) };
    d.child(tr(label))
}
/// The row of sections on top of a page, with one pill that glides under the chosen one.
pub fn section_tabs(id: &'static str, names: &[&'static str], at: usize, pick: impl Fn(usize, &mut Window, &mut App) + 'static, cx: &App) -> Div {
    let th = t(cx); let pick = std::rc::Rc::new(pick);
    row().flex_none().px(px(16.)).py(px(10.)).child(div().relative().p(px(3.)).rounded_full().bg(th.surface).child(crate::motion::glide_x(div().top(px(3.)).h(px(26.)).rounded_full().bg(th.selected), id, 3. + 104. * at as f32, 104., cx))
        .child(row().relative().children(names.iter().enumerate().map(|(i, n)| { let pick = pick.clone(); let hi = th.text; row().id((id, i)).control(*n).w(px(104.)).h(px(26.)).justify_center().rounded_full().cursor_pointer().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(if i == at { th.text } else { th.text_3 }).hover(move |s| s.text_color(hi)).child(tr(*n)).on_click(move |_, w, cx| pick(i, w, cx)) }))))
}

/// A text field in the look every page shares.
pub fn input_box(e: &Entity<gpui_kit::component::input::InputState>, cx: &App) -> Div { let th = t(cx); div().flex_1().min_w_0().px(px(4.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).text_size(px(13.)).child(gpui_kit::component::input::Input::new(e).appearance(false).bordered(false)) }
/// The same for several lines.
pub fn area_box(e: &Entity<gpui_kit::component::input::TextareaState>, cx: &App) -> Div { let th = t(cx); div().flex_1().min_w_0().px(px(4.)).py(px(2.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).text_size(px(13.)).child(gpui_kit::component::input::Textarea::new(e).appearance(false).bordered(false)) }
/// A field with its name above it and a quiet word about it.
pub fn labeled(name: impl Into<SharedString>, hint: &str, child: impl IntoElement, cx: &App) -> Div {
    let th = t(cx); col().min_w_0().gap(px(6.)).child(div().flex().flex_wrap().gap(px(6.)).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(th.text_2).child(tr(name)).when(!hint.is_empty(), |d| d.child(div().text_color(th.text_3).font_weight(FontWeight::NORMAL).child(tr(hint.to_string()))))).child(child)
}
/// A choice between a few words, with a pill that glides under the chosen one (white when it is a main choice).
pub fn segment(id: &'static str, items: &[(&str, Option<usize>)], at: usize, white: bool, pick: impl Fn(usize, &mut Window, &mut App) + 'static, cx: &App) -> Div {
    let th = t(cx); let pick = std::rc::Rc::new(pick); let wide = |i: &(&str, Option<usize>)| 7.3 * tr(i.0.to_string()).chars().count() as f32 + 30. + i.1.map(|n| 6. + 7. * n.to_string().len() as f32).unwrap_or(0.); let mut x = 3.; for i in &items[..at.min(items.len())] { x += wide(i); }
    div().flex_none().relative().p(px(3.)).rounded_full().bg(th.bg).child(crate::motion::glide_x(div().top(px(3.)).h(px(28.)).rounded_full().bg(if white { th.primary } else { th.selected }), id, x, items.get(at).map(wide).unwrap_or(0.), cx))
        .child(row().relative().children(items.iter().enumerate().map(|(i, it)| { let pick = pick.clone(); let on = i == at; let name = tr(it.0.to_string()); row().id((id, i)).control(name.clone()).w(px(wide(it))).h(px(28.)).gap(px(6.)).justify_center().rounded_full().cursor_pointer().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(if on && white { th.on_primary } else if on { th.text } else { th.text_3 }).child(name).when_some(it.1, |d, n| d.child(mono(n.to_string(), 11., cx).text_color(th.text_3))).on_click(move |_, w, cx| pick(i, w, cx)) })))
}
thread_local! { static GROUPS: std::cell::RefCell<std::collections::HashMap<SharedString, (f32, f32)>> = Default::default(); }
/// A part of a settings page: its name stays at the top of the page while its rows go by.
pub fn section(key: SharedString, name: &'static str, rows: Vec<AnyElement>, scroll: &ScrollHandle, cx: &App) -> Div {
    let gone = -f32::from(scroll.offset().y); let (top, tall) = GROUPS.with_borrow(|g| g.get(&key).copied()).unwrap_or((f32::MAX, 0.)); let down = (gone - top).clamp(0., (tall - 56.).max(0.)); let s = scroll.clone();
    div().relative().flex().items_start().gap(px(32.)).mb(px(36.)).child(canvas(move |b, window, _| { let now = (f32::from(b.top() - s.bounds().top() - s.offset().y), f32::from(b.size.height)); GROUPS.with_borrow_mut(|g| { let old = g.insert(key, now); if old.is_none_or(|o| (o.0 - now.0).abs() > 0.5 || (o.1 - now.1).abs() > 0.5) && now.0 < gone + 1. { let v = window.current_view(); window.on_next_frame(move |_, cx| cx.notify(v)); } }); }, |_, _, _, _| {}).absolute().inset_0())
        .child(div().relative().top(px(down)).w(px(200.)).flex_none().pt(px(16.)).child(display(name, 24., cx))).child(col().flex_1().min_w_0().children(rows))
}
