//! Ctrl K: jump to an agent or a page.
use super::kit::*;
use crate::{motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::input::{Input, InputEvent, InputState}, prelude::FluentBuilder as _, *};
#[derive(Clone)] pub enum Pick { Agent(String), Page(&'static str) }
pub struct Done(pub Option<Pick>);
pub struct Search { items: Vec<(Pick, String, &'static str)>, input: Entity<InputState>, at: usize, _sub: Subscription }
impl EventEmitter<Done> for Search {}
impl Search {
    pub fn new(items: Vec<(Pick, String, &'static str)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(crate::lang::literal("Search agents and views…"))); input.update(cx, |i, cx| i.focus(window, cx));
        let sub = cx.subscribe(&input, |s: &mut Self, _, e: &InputEvent, cx| match e { InputEvent::Change => { s.at = 0; cx.notify(); } InputEvent::PressEnter { .. } => { let p = s.hits(cx).get(s.at).map(|x| x.0.clone()); if p.is_some() { cx.emit(Done(p)); } } _ => {} });
        Self { items, input, at: 0, _sub: sub }
    }
    fn hits(&self, cx: &App) -> Vec<(Pick, String, &'static str)> { let q = self.input.read(cx).value().to_lowercase(); self.items.iter().filter(|x| x.1.to_lowercase().contains(q.trim())).cloned().collect() }
}
impl Render for Search {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let hits = self.hits(cx); let n = hits.len();
        let rows = hits.into_iter().enumerate().map(|(i, (p, name, hint))| { let on = i == self.at; motion::rise(row().id(("hit", i)).control(name.clone()).h(px(38.)).px(px(14.)).rounded(px(th.shape.sm)).cursor_pointer().bg(if on { th.selected } else { transparent_black() }).soft(th.hover).child(div().flex_1().child(name.clone())).child(mono(hint, 11., cx).text_color(th.text_3)).on_click(cx.listener(move |_, _, _, cx| cx.emit(Done(Some(p.clone()))))), SharedString::from(format!("hit-{name}")), 6., 18 * i as u64, cx) }).collect::<Vec<_>>();
        let card = col().w(px(560.)).mt(px(110.)).p(px(10.)).gap(px(8.)).rounded(px(th.shape.lg)).bg(th.overlay).border_1().border_color(th.line_strong).shadow_lg().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(row().px(px(8.)).gap(px(4.)).child(icon("search", 15., th.text_3)).child(div().flex_1().min_w_0().child(Input::new(&self.input).appearance(false).bordered(false))).child(mono("Esc", 11., cx).px(px(7.)).py(px(2.)).rounded(px(6.)).bg(th.hover).text_color(th.text_3))).child(div().id("hits").max_h(px(390.)).overflow_y_scroll().child(col().gap(px(2.)).children(rows).when(n == 0, |d| d.child(motion::rise(div().px(px(14.)).py(px(12.)).text_size(px(13.)).text_color(th.text_3).child(crate::lang::literal("Nothing matches.")), "no-hits", 4., 0, cx)))));
        div().id("search-scrim").absolute().inset_0().flex().justify_center().items_start().bg(black().opacity(0.45)).occlude().on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(Done(None))))
            .capture_key_down(cx.listener(move |s, e: &KeyDownEvent, _, cx| { match e.keystroke.key.as_str() { "escape" => cx.emit(Done(None)), "down" => s.at = (s.at + 1).min(n.saturating_sub(1)), "up" => s.at = s.at.saturating_sub(1), _ => return } cx.stop_propagation(); cx.notify(); }))
            .child(motion::rise(card, "search-in", -14., 0, cx))
    }
}
