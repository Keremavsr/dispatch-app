//! The map of the vault: a dot per note around one ring per project, drawn straight onto the window.
use super::kit::*;
use crate::{brain::{Graph, Link, Note, groups}, theme::{Theme, t}};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::{cell::RefCell, rc::Rc};

/// Where the map stands on the screen. `moved`: the user took hold of it, so a resize no longer fits it again.
#[derive(Default)] struct View { graph: Graph, x: f32, y: f32, k: f32, w: f32, h: f32, moved: bool, settle: u32, hover: Option<usize>, chosen: Option<String>, all: Vec<String> }
impl View {
    fn fit(&mut self) { let (x, y, w, h) = self.graph.bounds(); if self.w <= 0. || self.h <= 0. { return } self.k = (self.w / (w + 120.)).min(self.h / (h + 120.)).clamp(0.15, 2.2); self.x = self.w / 2. - (x + w / 2.) * self.k; self.y = self.h / 2. - (y + h / 2.) * self.k; self.moved = false; }
    fn zoom(&mut self, by: f32, sx: f32, sy: f32) { let k = (self.k * by).clamp(0.1, 6.); self.x = sx - (sx - self.x) * (k / self.k); self.y = sy - (sy - self.y) * (k / self.k); self.k = k; self.moved = true; }
}
pub enum MapEvent { Open(String), Group(String) }
struct Hand { dot: Option<usize>, from: (f32, f32), view: (f32, f32), moved: bool }
pub struct Map { view: Rc<RefCell<View>>, hand: Option<Hand>, tip: (f32, f32), focus: FocusHandle }
impl EventEmitter<MapEvent> for Map {}
/// One colour per group, the same one every time.
pub fn color(all: &[String], group: &str, th: &Theme) -> Hsla { if group == "Arsiv" { return th.text_3 } let i = all.iter().filter(|g| *g != "Arsiv").position(|g| g == group).unwrap_or(0); th.agents[i % th.agents.len()] }
impl Map {
    pub fn new(cx: &mut Context<Self>) -> Self { Self { view: Default::default(), hand: None, tip: (0., 0.), focus: cx.focus_handle() } }
    pub fn show(&mut self, notes: &[Note], edges: &[(String, String)], group: &str, archived: bool, cx: &mut Context<Self>) { let mut v = self.view.borrow_mut(); v.graph = Graph::new(notes, edges, group, archived); v.all = groups(notes); v.hover = None; v.fit(); drop(v); self.hand = None; cx.notify(); }
    pub fn select(&mut self, path: Option<String>, cx: &mut Context<Self>) { self.view.borrow_mut().chosen = path; cx.notify(); }
    fn local(p: Point<Pixels>) -> (f32, f32) { let b = placed("brain-map"); ((p.x - b.left()).into(), (p.y - b.top()).into()) }
    fn down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx); let (sx, sy) = Self::local(e.position); let mut v = self.view.borrow_mut(); let (x, y, k) = ((sx - v.x) / v.k, (sy - v.y) / v.k, v.k);
        let dot = v.graph.at(x, y, 4. / k); if let Some(i) = dot { v.graph.dots[i].fixed = true; }
        self.hand = Some(Hand { dot, from: (sx, sy), view: (v.x, v.y), moved: false }); drop(v); cx.notify();
    }
    fn moved(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.hand.is_some() && e.pressed_button != Some(MouseButton::Left) { self.let_go(cx); }
        let (sx, sy) = Self::local(e.position); let mut v = self.view.borrow_mut(); let (x, y, k) = ((sx - v.x) / v.k, (sy - v.y) / v.k, v.k);
        if let Some(h) = &mut self.hand {
            if (sx - h.from.0).hypot(sy - h.from.1) > 3. { h.moved = true; } if !h.moved { return }
            if let Some(i) = h.dot { v.graph.dots[i].x = x; v.graph.dots[i].y = y; v.graph.tick(0.05); } else { v.x = h.view.0 + sx - h.from.0; v.y = h.view.1 + sy - h.from.1; v.moved = true; }
            drop(v); return cx.notify()
        }
        let now = v.graph.at(x, y, 4. / k); if now != v.hover { v.hover = now; drop(v); self.tip = (sx, sy); cx.notify(); }
    }
    fn let_go(&mut self, cx: &mut Context<Self>) {
        let Some(h) = self.hand.take() else { return }; let mut v = self.view.borrow_mut();
        if let Some(i) = h.dot { v.graph.dots[i].fixed = false; if h.moved { v.settle = 40; } else { let d = v.graph.dots[i].clone(); cx.emit(if d.hub { MapEvent::Group(d.group) } else { MapEvent::Open(d.id) }); } } drop(v); cx.notify();
    }
    fn zoom(&mut self, by: f32, cx: &mut Context<Self>) { let mut v = self.view.borrow_mut(); let (w, h) = (v.w / 2., v.h / 2.); v.zoom(by, w, h); drop(v); cx.notify(); }
    fn key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let go = |x: f32, y: f32| { let mut v = self.view.borrow_mut(); v.x += x; v.y += y; v.moved = true; };
        match e.keystroke.key.as_str() { "left" => go(60., 0.), "right" => go(-60., 0.), "up" => go(0., 60.), "down" => go(0., -60.), "+" | "=" => self.zoom(1.25, cx), "-" => self.zoom(0.8, cx), "0" => self.view.borrow_mut().fit(), _ => return } cx.stop_propagation(); cx.notify();
    }
}
fn disc(window: &mut Window, c: Point<Pixels>, r: f32, fill: Hsla, ring: f32, line: Hsla) { let r = px(r); window.paint_quad(quad(Bounds::new(point(c.x - r, c.y - r), size(r * 2., r * 2.)), r, fill, px(ring), line, BorderStyle::Solid)); }
fn paint(v: &mut View, b: Bounds<Pixels>, th: &Theme, window: &mut Window, cx: &mut App) {
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height)); if v.w != w || v.h != h { v.w = w; v.h = h; if !v.moved { v.fit(); } } if v.settle > 0 { v.settle -= 1; v.graph.tick(0.12); window.request_animation_frame(); }
    let (ox, oy) = (f32::from(b.left()) + v.x, f32::from(b.top()) + v.y); let k = v.k; let at = |x: f32, y: f32| point(px(ox + x * k), px(oy + y * k)); let g = &v.graph; let chosen = v.chosen.as_ref().and_then(|c| g.dots.iter().position(|d| d.id == *c));
    let mut near = vec![false; g.dots.len()]; if let Some(i) = v.hover { for l in g.links.iter().filter(|l| !l.hub) { if l.a == i { near[l.b] = true; } if l.b == i { near[l.a] = true; } } }
    let dim = |i: usize, hub: bool| if v.hover.is_some_and(|h| h != i) && !near[i] && !hub { 0.35 } else { 1. };
    let mut lines = |want: &dyn Fn(&Link) -> bool, wide: f32, color: Hsla| { let mut p = PathBuilder::stroke(px(wide)); let mut any = false; for l in g.links.iter().filter(|l| want(l)) { let (a, b) = (&g.dots[l.a], &g.dots[l.b]); p.move_to(at(a.x, a.y)); p.line_to(at(b.x, b.y)); any = true; } if any && let Ok(p) = p.build() { window.paint_path(p, color); } };
    let lit = |l: &Link| v.hover.is_some_and(|i| l.a == i || l.b == i); lines(&|l| l.hub, 1., th.line_strong.opacity(0.7)); lines(&|l| !l.hub && !lit(l), 1.4, th.text_3.opacity(0.8)); lines(&|l| !l.hub && lit(l), 1.4, th.text_2);
    let none = transparent_black();
    for (i, d) in g.dots.iter().enumerate() {
        let (a, o, c, r) = (dim(i, d.hub), at(d.x, d.y), color(&v.all, &d.group, th), d.r * k);
        if d.hub { disc(window, o, r, th.raised, 2.5, c); } else if d.archived { disc(window, o, r, th.surface.opacity(a), 1.2, th.text_3.opacity(a)); } else {
            let c = if d.hidden { th.text_3 } else { c }.opacity(a);
            if d.lesson { let s = px(r * 1.25); let mut p = PathBuilder::fill(); p.move_to(point(o.x, o.y - s)); p.line_to(point(o.x + s, o.y)); p.line_to(point(o.x, o.y + s)); p.line_to(point(o.x - s, o.y)); p.close(); if let Ok(p) = p.build() { window.paint_path(p, c); } } else { disc(window, o, r, c, 0., none); }
        }
        if d.pinned { disc(window, o, r + 2.5 * k, none, 1.5, th.text.opacity(a)); } if Some(i) == chosen || Some(i) == v.hover { disc(window, o, r + 5. * k, none, 2., th.focus); }
    }
    // Names last, so no dot covers one; the same size at every zoom.
    for (i, d) in g.dots.iter().enumerate() {
        if !(d.hub || Some(i) == v.hover || Some(i) == chosen || k >= 1.7 || (d.pinned && k >= 1.)) { continue } let c = at(d.x, d.y); if c.x < b.left() - px(200.) || c.x > b.right() + px(200.) || c.y < b.top() - px(60.) || c.y > b.bottom() { continue }
        let name: String = if d.label.chars().count() > 42 { d.label.chars().take(40).chain(['…']).collect() } else { d.label.clone() }.replace('\n', " "); let mut f = font(th.fonts.ui.clone()); if d.hub { f.weight = FontWeight::SEMIBOLD; }
        let run = TextRun { len: name.len(), font: f, color: if d.hub { th.text } else { th.text_2 }.opacity(dim(i, d.hub)), background_color: None, underline: None, strikethrough: None };
        let line = window.text_system().shape_line(name.into(), px(if d.hub { 12. } else { 11. }), &[run], None); let x = c.x - line.width() / 2.; let _ = line.paint(point(x, c.y + px(d.r * k + 4.)), px(15.), TextAlign::Left, None, window, cx);
    }
}
impl Render for Map {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let view = self.view.clone(); let th2 = th.clone(); let v = self.view.borrow(); let hover = v.hover.and_then(|i| v.graph.dots.get(i)).filter(|_| self.hand.is_none()).map(|d| (d.label.clone(), (!d.hub).then(|| d.id.clone())));
        let name = format!("Map of {} notes in {} groups", v.graph.dots.len() - v.graph.groups, v.graph.groups); let wide = v.w; drop(v); let (x, y) = self.tip; let held = self.hand.as_ref().is_some_and(|h| h.dot.is_none() && h.moved); let over = hover.is_some();
        let board = div().id("brain-canvas").control(name).absolute().inset_0().track_focus(&self.focus).map(|d| if held { d.cursor_grabbing() } else if over { d.cursor_pointer() } else { d.cursor_grab() })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down)).on_mouse_move(cx.listener(Self::moved)).on_mouse_up(MouseButton::Left, cx.listener(|s, _, _, cx| s.let_go(cx))).on_mouse_up_out(MouseButton::Left, cx.listener(|s, _, _, cx| s.let_go(cx)))
            .on_hover(cx.listener(|s, h: &bool, _, cx| if !h && s.hand.is_none() { s.view.borrow_mut().hover = None; cx.notify(); })).on_key_down(cx.listener(|s, e, _, cx| s.key(e, cx)))
            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| { let (x, y) = Self::local(e.position); let d = f32::from(e.delta.pixel_delta(px(33.)).y); s.view.borrow_mut().zoom((d * 0.0015).exp(), x, y); cx.stop_propagation(); cx.notify(); }))
            .child(canvas(|_, _, _| {}, move |b, _, window, cx| paint(&mut view.borrow_mut(), b, &th2, window, cx)).absolute().inset_0());
        let tip = hover.map(|(label, path)| col().absolute().map(|d| if x > wide - 330. { d.right(px((wide - x + 14.).max(0.))) } else { d.left(px(x + 14.)) }).top(px(y + 10.)).max_w(px(320.)).px(px(10.)).py(px(6.)).rounded(px(12.)).bg(th.overlay).border_1().border_color(th.line_strong).shadow_lg().text_size(px(12.5)).child(div().font_weight(FontWeight::SEMIBOLD).child(label)).when_some(path, |d, p| d.child(mono(p, 11., cx).text_color(th.text_3))));
        let tools = row().absolute().right(px(10.)).bottom(px(10.)).p(px(3.)).gap(px(2.)).rounded_full().bg(th.raised).child(round("map-in", "plus", "Zoom in", cx).size(px(28.)).on_click(cx.listener(|s, _, _, cx| s.zoom(1.25, cx)))).child(round("map-out", "minus", "Zoom out", cx).size(px(28.)).on_click(cx.listener(|s, _, _, cx| s.zoom(0.8, cx)))).child(round("map-fit", "fit", "Fit to view", cx).size(px(28.)).on_click(cx.listener(|s, _, _, cx| { s.view.borrow_mut().fit(); cx.notify(); })));
        div().relative().size_full().rounded(px(22.)).bg(th.surface).border_1().border_color(th.line).overflow_hidden().child(place("brain-map")).child(board).children(tip).child(tools)
    }
}
