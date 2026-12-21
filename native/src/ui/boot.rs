//! What stands in the window before there is something to show: the loading mark, and the question for a folder.
use super::{Shell, kit::*};
use crate::{motion, pic::img, theme::t};
use gpui_kit::{prelude::*, *};
use std::time::{Duration, Instant};

/// The loading screen. It stays a moment after the work is done, so it can fade away with its picture.
#[derive(Default)]
pub struct Boot { text: &'static str, gone: Option<Instant>, turn: u64 }

/// A place on the rounded square around the logo; `d` runs from 0 to 1 and round again.
fn around(d: f32) -> (f32, f32) {
    const W: f32 = 90.; const R: f32 = 24.; const S: f32 = W - 2. * R; let arc = std::f32::consts::FRAC_PI_2 * R; let mut at = d.rem_euclid(1.) * 4. * (S + arc);
    let side = (at / (S + arc)).floor().min(3.); at -= side * (S + arc);
    let (x, y) = if at <= S { (R + at, 0.) } else { let a = (at - S) / R; (W - R + R * a.sin(), R - R * a.cos()) };
    let (mut x, mut y) = (x - W / 2., y - W / 2.); for _ in 0..side as usize { (x, y) = (-y, x); } (x, y)
}
fn mark(cx: &App) -> impl IntoElement {
    let th = t(cx); let (track, trace) = (th.line_strong, th.cards[2]);
    let line = move |from: f32, part: f32, width: f32, color: Hsla| canvas(|_, _, _| (), move |b, _, w, _| {
        let c = b.center(); let at = |d: f32| { let (x, y) = around(d); point(c.x + px(x), c.y + px(y)) };
        let mut p = PathBuilder::stroke(px(width)); p.move_to(at(from)); let n = (120. * part).ceil() as usize; for i in 1..=n { p.line_to(at(from + part * i as f32 / n as f32)); } if let Ok(p) = p.build() { w.paint_path(p, color); }
    }).absolute().inset_0();
    div().relative().size(px(92.)).flex().items_center().justify_center().mb(px(12.)).child(img("icon-256.png").size(px(72.)).rounded(px(18.))).child(line(0., 1., 1., track))
        .child(div().absolute().inset_0().with_animation("boot-trace", Animation::new(Duration::from_millis(1800)).repeat(), move |e, v| e.child(line(v, 0.22, 1.5, trace))))
}
impl Boot {
    pub fn render(&mut self, text: Option<&'static str>, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
        match text {
            Some(x) => { if self.text.is_empty() || self.gone.is_some() { self.turn += 1; } self.text = x; self.gone = None; }
            None if self.gone.is_none() && !self.text.is_empty() => { self.gone = Some(Instant::now()); cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_millis(600)).await; let _ = this.update(cx, |_, cx| cx.notify()); }).detach(); }
            None => if self.gone.is_some_and(|g| g.elapsed() > Duration::from_millis(550)) { self.text = ""; self.gone = None; }
        }
        let th = t(cx); let on = text.is_some(); let words = self.text;
        let body = (!words.is_empty()).then(|| motion::rise(col().items_center().child(mark(cx)).child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child("Dispatch")).child(div().mt(px(8.)).text_size(px(13.)).text_color(th.text_3).child(words)), ("boot-in", self.turn), 4., 0, cx));
        motion::fold(div().absolute().top(px(54.)).left_0().right_0().bottom_0().flex().items_center().justify_center().bg(th.bg), "boot", on, |e, v| e.opacity(v)).map_element(move |e| e.when(on, |e| e.occlude()).children(body))
    }
}

/// A tab without a project: agents need a folder to work in.
pub fn gate(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let th = t(cx);
    div().absolute().top(px(54.)).left_0().right_0().bottom_0().occlude().flex().items_center().justify_center().p(px(16.)).bg(th.bg).child(motion::rise(col().items_center().gap(px(12.)).child(img("logo-dispatch.png").size(px(64.)))
        .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).child(tr("Open a folder"))).child(div().max_w(px(420.)).mb(px(8.)).text_center().text_size(px(14.)).line_height(relative(1.5)).text_color(th.text_2).child(crate::lang::literal("Choose the project folder your agents will work in. You can switch folders later from the top bar.")))
        .child(button("gate-open", "Open folder", true, false, cx).on_click(cx.listener(|s, _, _, cx| s.open_project(cx)))).child(button("gate-blank", "Start without a folder", false, false, cx).on_click(cx.listener(|s, _, _, cx| s.tab_call("tabs:open-blank", serde_json::json!([]), cx)))), "gate", 8., 0, cx))
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test] fn the_line_goes_round_without_a_jump() { let mut last = super::around(0.); for i in 1..=400 { let p = super::around(i as f32 / 400.); let d = ((p.0 - last.0).powi(2) + (p.1 - last.1).powi(2)).sqrt(); assert!(d < 0.9, "{i}: {d}"); last = p; } }
}
