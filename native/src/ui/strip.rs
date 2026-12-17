//! Any number of pictures in one row, and the big view one of them opens in. They overlap like pages once they no longer
//! fit; the one under the pointer opens up and grows, its neighbours make room.
use crate::pic::img;
use super::{kit::*, parts::{Load, picture}};
use crate::{motion, theme::t};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::{path::PathBuf, time::Instant};

pub enum StripEvent { Open(usize), Remove(usize) }
struct Card { path: PathBuf, name: String, pic: Load }
#[derive(Clone, Copy, Default)] struct Place { x: f32, g: f32 }
pub struct Strip { cards: Vec<Card>, w: f32, h: f32, grow: f32, removes: bool, pointer: Option<f32>, room: f32, now: Vec<Place>, last: Instant }
impl EventEmitter<StripEvent> for Strip {}

/// Where each card goes. `pointer` is measured from the left edge of the row.
fn goal(n: usize, w: f32, room: f32, pointer: Option<f32>) -> Vec<Place> {
    let gap = 6.; let step = if n > 1 { (w + gap).min((room - w) / (n - 1) as f32) } else { 0. };
    let near: Vec<f32> = (0..n).map(|i| pointer.map_or(0., |p| { let mid = i as f32 * step + if i + 1 == n { w } else { step.min(w) } / 2.; let d = (p - mid).abs() / step.max(30.); (-d * d / 1.1).exp() })).collect();
    let show: Vec<f32> = near.iter().enumerate().map(|(i, g)| if i + 1 == n { 0. } else { step + (step.max(w + gap) - step) * g }).collect(); let sum: f32 = show.iter().sum(); let space = room - w; let k = if sum > space && sum > 0. { space / sum } else { 1. };
    let mut x = 0.; near.iter().zip(show).map(|(g, s)| { let p = Place { x, g: *g }; x += s * k; p }).collect()
}
/// The name of a sent file without the number Dispatch puts in front of it.
pub fn own_name(p: &std::path::Path) -> String { let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(); let b = n.as_bytes(); if b.len() > 37 && b[36] == b'-' && b[8] == b'-' && b[..36].iter().all(|c| c.is_ascii_hexdigit() || *c == b'-') { n[37..].to_string() } else { n } }
impl Strip {
    pub fn new(paths: Vec<PathBuf>, w: f32, h: f32, grow: f32, removes: bool, cx: &mut Context<Self>) -> Self {
        let cards: Vec<Card> = paths.into_iter().map(|p| Card { name: own_name(&p), path: p, pic: Load::Wait }).collect();
        for (i, c) in cards.iter().enumerate() {
            let p = c.path.clone(); let job = cx.background_spawn(async move { let p = if removes { p } else { crate::core::fetch("sent", &p)? }; picture(&p, w * grow, h * grow, true) });
            cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |s: &mut Self, cx| { if let Some(c) = s.cards.get_mut(i) { c.pic = r.map_or(Load::Missing, Load::Ready); } cx.notify(); }); }).detach();
        }
        Self { cards, w, h, grow, removes, pointer: None, room: 0., now: vec![], last: Instant::now() }
    }
    pub fn files(&self) -> Vec<(String, PathBuf)> { self.cards.iter().map(|c| (c.name.clone(), match &c.pic { Load::Ready(p) if !self.removes => p.full.clone(), _ => c.path.clone() })).collect() }
    fn point(&mut self, x: Option<f32>, cx: &mut Context<Self>) { if self.pointer != x { if self.pointer.is_none() { self.last = Instant::now(); } self.pointer = x; cx.notify(); } }
}
impl Render for Strip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let (n, w, h) = (self.cards.len(), self.w, self.h); let natural = n as f32 * w + n.saturating_sub(1) as f32 * 6.; let room = if self.room > 0. { self.room.min(natural) } else { natural };
        let want = goal(n, w, room, self.pointer); if self.now.len() != n { self.now = want.clone(); } let dt = self.last.elapsed().as_secs_f32().min(0.05); self.last = Instant::now(); let f = 1. - (-dt / 0.07).exp(); let mut moving = false;
        for (a, b) in self.now.iter_mut().zip(&want) { if (a.x - b.x).abs() > 0.2 || (a.g - b.g).abs() > 0.003 { a.x += (b.x - a.x) * f; a.g += (b.g - a.g) * f; moving = true; } else { *a = *b; } } if moving { window.request_animation_frame(); }
        let me = cx.entity(); let key = SharedString::from(format!("strip-{}", me.entity_id())); let mut order: Vec<usize> = (0..n).collect(); order.sort_by(|a, b| self.now[*a].g.total_cmp(&self.now[*b].g).then(a.cmp(b)));
        let cards: Vec<AnyElement> = order.into_iter().map(|i| {
            let (c, p) = (&self.cards[i], self.now[i]); let s = 1. + (self.grow - 1.) * p.g; let group = SharedString::from(format!("card-{i}")); let shown = match &c.pic { Load::Ready(p) => Some(p.image.source()), _ => None };
            let card = div().id(("open", i)).control(format!("Open {}", c.name)).size_full().rounded(px(th.shape.sm)).overflow_hidden().bg(th.overlay).border_1().border_color(th.line_strong).shadow_md().cursor_pointer()
                .when_some(shown, |d, p| d.child(motion::rise(div().size_full().child(img(p).size_full().rounded(px(th.shape.sm - 1.)).object_fit(ObjectFit::Cover)), ("pic", i), 0., 0, cx))).when(matches!(c.pic, Load::Missing), |d| d.flex().items_center().justify_center().child(icon("file", 18., th.text_3))).on_click(cx.listener(move |_, _, _, cx| cx.emit(StripEvent::Open(i))));
            let cross = row().id(("remove", i)).control(format!("Remove {}", c.name)).absolute().top(px(4.)).right(px(4.)).size(px(20.)).justify_center().rounded_full().bg(th.bg).cursor_pointer().opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)).child(icon("x", 12., th.text)).on_click(cx.listener(move |_, _, _, cx| cx.emit(StripEvent::Remove(i))));
            div().absolute().left(px(p.x - w * (s - 1.) / 2.)).top(px(h * (1. - s))).w(px(w * s)).h(px(h * s)).group(group).child(card).when(self.removes, |d| d.child(cross)).into_any_element()
        }).collect();
        let (a, k) = (me.downgrade(), key.clone()); let meter = canvas(move |b, _, cx| { let v = f32::from(b.size.width); let _ = a.update(cx, |s, cx| if (s.room - v).abs() > 0.5 { s.room = v; cx.notify(); }); }, |_, _, _, _| {}).absolute().inset_0();
        div().id("strip").relative().w(px(natural)).max_w_full().h(px(h)).child(meter).child(place(key)).children(cards).on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| { let x = f32::from(e.position.x - placed(&k).left()); s.point(Some(x), cx); })).on_hover(cx.listener(|s, h: &bool, _, cx| if !h { s.point(None, cx); }))
    }
}

/// One picture over the whole window; arrows go to the next.
pub struct Look { items: Vec<(String, PathBuf)>, at: usize, sizes: Vec<Option<(u32, u32)>>, turn: u64, focus: FocusHandle }
pub struct Shut;
impl EventEmitter<Shut> for Look {}
impl Look {
    pub fn new(items: Vec<(String, PathBuf)>, at: usize, window: &mut Window, cx: &mut Context<Self>) -> Self { let focus = cx.focus_handle(); focus.focus(window, cx); Self { sizes: items.iter().map(|(_, p)| image::image_dimensions(p).ok()).collect(), items, at, turn: 0, focus } }
    fn step(&mut self, by: isize, cx: &mut Context<Self>) { let n = self.items.len() as isize; if n > 1 { self.at = (self.at as isize + by).rem_euclid(n) as usize; self.turn += 1; cx.notify(); } }
    fn arrow(&self, id: &'static str, label: &'static str, by: isize, top: f32, cx: &mut Context<Self>) -> Stateful<Div> { let th = t(cx); let over = th.selected; row().id(id).absolute().top(px(top)).size(px(40.)).justify_center().rounded_full().bg(th.raised).border_1().border_color(th.line_strong).cursor_pointer().hover(move |s| s.bg(over)).tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(label).build(w, cx)).child(icon(if by < 0 { "chevron-left" } else { "chevron-right" }, 18., th.text)).on_click(cx.listener(move |s, _, _, cx| { s.step(by, cx); cx.stop_propagation(); })) }
}
impl Render for Look {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let v = window.viewport_size(); let (bw, bh) = (f32::from(v.width) - 144., f32::from(v.height) - 96.); let (name, path) = self.items[self.at].clone(); let n = self.items.len(); let (w, h) = self.sizes[self.at].map_or((bw, bh), |(w, h)| (w as f32, h as f32)); let k = (bw / w).min(bh / h).min(1.); let (w, h) = (w * k, h * k);
        let mid = f32::from(v.height) / 2. - 20.; let (prev, next) = (self.arrow("look-prev", "Previous image", -1, mid, cx).left(px(16.)), self.arrow("look-next", "Next image", 1, mid, cx).right(px(16.)));
        let pic = div().id("look-pic").child(img(path).w(px(w)).h(px(h)).rounded(px(th.shape.md)).object_fit(ObjectFit::Contain)).on_click(|_, _, cx| cx.stop_propagation());
        let bar = row().absolute().top_0().left_0().right_0().h(px(56.)).pl(px(20.)).pr(px(16.)).gap(px(12.)).text_size(px(13.)).child(div().min_w_0().truncate().child(name)).when(n > 1, |d| d.child(div().text_color(th.text_3).child(format!("{} / {n}", self.at + 1)))).child(div().flex_1()).child(round("look-close", "x", "Close preview", cx).on_click(cx.listener(|_, _, _, cx| cx.emit(Shut))));
        let back = div().id("look").occlude().track_focus(&self.focus).size_full().flex().items_center().justify_center().pt(px(40.)).bg(th.bg.opacity(0.94)).on_click(cx.listener(|_, _, _, cx| cx.emit(Shut)))
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, _, cx| { match e.keystroke.key.as_str() { "escape" => cx.emit(Shut), "right" => s.step(1, cx), "left" => s.step(-1, cx), _ => return } cx.stop_propagation(); }))
            .child(motion::rise(div().child(pic), ("look-in", self.turn), 12., 0, cx)).child(bar).when(n > 1, |d| d.child(prev).child(next));
        div().absolute().inset_0().child(motion::rise(div().size_full().child(back), "look-back", 0., 0, cx))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn cards_that_fit_lie_side_by_side_and_others_overlap_inside_the_row() {
        let g = goal(3, 100., 312., None); assert_eq!(g.iter().map(|p| p.x).collect::<Vec<_>>(), [0., 106., 212.]);
        let g = goal(10, 100., 400., Some(200.)); assert!(g.windows(2).all(|w| w[1].x > w[0].x) && g[9].x <= 300.5, "{:?}", g.iter().map(|p| p.x).collect::<Vec<_>>());
        assert_eq!(own_name(std::path::Path::new("D:/x/0a1b2c3d-1111-4222-8333-0123456789ab-foto.png")), "foto.png");
    }
}
