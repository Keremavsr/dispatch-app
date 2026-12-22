//! Every movement in the app comes from here, with the timings of the active theme, so the whole interface moves alike.
use crate::theme::{Theme, t};
use gpui_kit::*;
use std::time::Duration;

/// A CSS cubic-bezier, solved for x.
pub fn bezier(c: [f32; 4]) -> impl Fn(f32) -> f32 + 'static {
    move |x| {
        if x <= 0. { return 0. } if x >= 1. { return 1. }
        let at = |a: f32, b: f32, s: f32| { let r = 1. - s; 3. * r * r * s * a + 3. * r * s * s * b + s * s * s };
        let (mut lo, mut hi) = (0f32, 1f32);
        for _ in 0..18 { let m = (lo + hi) / 2.; if at(c[0], c[2], m) < x { lo = m } else { hi = m } }
        at(c[1], c[3], (lo + hi) / 2.)
    }
}
fn once(th: &Theme, dur: Duration, delay: Duration) -> Animation {
    let total = dur + delay; let wait = delay.as_secs_f32() / total.as_secs_f32().max(0.001); let ease = bezier(th.motion.curve);
    Animation::new(total).with_easing(move |v| ease(((v - wait) / (1. - wait)).clamp(0., 1.)))
}

/// Comes in from a little below (dy > 0) or above, fading in. Plays once per id.
pub fn rise<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>, dy: f32, delay: u64, cx: &App) -> AnimationElement<E> {
    let th = t(cx);
    el.with_animation(id, once(&th, th.slow(), Duration::from_millis(delay)), move |e, v| e.relative().top(px(dy * (1. - v))).opacity(v))
}
/// Slides in from the side.
pub fn slide<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>, dx: f32, delay: u64, cx: &App) -> AnimationElement<E> {
    let th = t(cx);
    el.with_animation(id, once(&th, th.slow(), Duration::from_millis(delay)), move |e, v| e.relative().left(px(dx * (1. - v))).opacity(v))
}
pub fn spring(cx: &App) -> SpringConfig { let s = t(cx).motion.spring; SpringConfig::new(s[0], s[1], s[2]) }
/// One pill that glides under the chosen item of a row (x and width follow with a spring).
pub fn glide_x(el: Div, id: &'static str, x: f32, w: f32, cx: &App) -> impl IntoElement {
    let s = spring(cx);
    el.absolute().with_spring((id, 0usize), SpringAnimation::new(s).to(px(x)), |e, v| e.left(v)).map_element(move |e| e.w(px(w)))
}
pub fn glide_y(el: Div, id: &'static str, y: f32, cx: &App) -> impl IntoElement { el.absolute().with_spring((id, 1usize), SpringAnimation::new(spring(cx)).to(px(y)), |e, v| e.top(v)) }
/// How far a hover and a press have faded in, kept between frames.
struct Fade { v: f32, down: f32, held: bool, last: std::time::Instant }
/// Follows the pointer over `hit`: 0 is away, 1 is on it; the second number is the same for a held button. Asks for frames only while it moves, and never touches the layout.
fn follow(key: &'static str, hit: &Hitbox, window: &mut Window) -> (f32, f32) {
    let on = hit.is_hovered(window); let goal = if on { 1f32 } else { 0. };
    let ((v, down, held), holding) = window.with_global_id(ElementId::from(key), |id, window| { let hold = window.with_element_state(id, |s: Option<std::rc::Rc<std::cell::Cell<bool>>>, _| { let s = s.unwrap_or_default(); (s.clone(), s) }); (window.with_element_state(id, |s: Option<Fade>, _| {
        let now = std::time::Instant::now(); let mut s = s.unwrap_or(Fade { v: goal, down: 0., held: false, last: now }); let dt = now.duration_since(s.last).as_secs_f32().min(1. / 30.); s.last = now;
        s.v += (goal - s.v) * (1. - (-dt * 22.).exp()); if (goal - s.v).abs() < 0.01 { s.v = goal; }
        // A quick press still shows: it lights up at once and goes out slowly.
        s.held = hold.get() && on; let aim = if s.held { 1f32 } else { 0. }; s.down += (aim - s.down) * (1. - (-dt * if s.held { 60. } else { 9. }).exp()); if (aim - s.down).abs() < 0.01 { s.down = aim; } ((s.v, s.down, s.held), s)
    }), hold) });
    if v != goal || down != if held { 1. } else { 0. } { window.request_animation_frame(); }
    let (h2, h3, at) = (holding.clone(), holding, hit.clone()); let view2 = window.current_view();
    window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| if phase == DispatchPhase::Capture && e.button == MouseButton::Left && at.is_hovered(window) { h2.set(true); cx.notify(view2); });
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| if phase == DispatchPhase::Capture && h3.replace(false) { cx.notify(view2); });
    let (view, hit) = (window.current_view(), hit.clone()); window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| if phase == DispatchPhase::Capture && hit.is_hovered(window) != on { cx.notify(view); });
    (v, down)
}
/// Lights up softly under the pointer, as a CSS transition would. Set the corners before it and the children after it.
pub trait Soft: Styled + ParentElement + Sized {
    fn soft(self, color: Hsla) -> Self { self.feel(color, white().opacity(0.09)) }
    /// The same with a colour of its own for the moment it is held down.
    fn feel(mut self, color: Hsla, press: Hsla) -> Self {
        let c = self.style().corner_radii.clone(); if self.style().position.is_none() { self = self.relative(); } let at = |r: Option<AbsoluteLength>| r.unwrap_or(px(0.).into());
        self.child(canvas(|b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal), move |b, hit, window, _| {
            let (v, down) = follow("soft", &hit, window); if v <= 0. && down <= 0. { return } let rem = window.rem_size(); let most = b.size.width.min(b.size.height) / 2.; let r = |x: Option<AbsoluteLength>| at(x).to_pixels(rem).min(most);
            let round = Corners { top_left: r(c.top_left), top_right: r(c.top_right), bottom_left: r(c.bottom_left), bottom_right: r(c.bottom_right) };
            if v > 0. { window.paint_quad(fill(b, color.opacity(v)).corner_radii(round)); } if down > 0. { window.paint_quad(fill(b, press.opacity(down)).corner_radii(round)); }
        }).absolute().inset_0())
    }
}
impl<E: Styled + ParentElement + Sized> Soft for E {}

/// The icon of a round button: brighter and a little larger under the pointer, smaller while it is held. Feels the whole button.
#[derive(IntoElement)]
pub struct LiveIcon { path: SharedString, size: f32, low: Hsla, high: Hsla }
pub fn live_icon(name: &str, size: f32, low: Hsla, high: Hsla) -> LiveIcon { LiveIcon { path: format!("icons/{name}.svg").into(), size, low, high } }
impl RenderOnce for LiveIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state("live-icon", cx, |_, _| (false, false)); let (on, down) = *state.read(cx); let (a, b, c) = (state.clone(), state.clone(), state); let Self { path, size, low, high } = self;
        let put = |s: &Entity<(bool, bool)>, v: (bool, bool), cx: &mut App| if *s.read(cx) != v { s.update(cx, |s, cx| { *s = v; cx.notify(); }) };
        div().id("live-icon").absolute().inset_0().flex().items_center().justify_center().on_hover(move |h, _, cx| { let held = a.read(cx).1; put(&a, (*h, held && *h), cx) })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| { let on = b.read(cx).0; put(&b, (on, true), cx) }).on_mouse_up(MouseButton::Left, move |_, _, cx| { let on = c.read(cx).0; put(&c, (on, false), cx) })
            .child(svg().path(path).size(px(size)).flex_none().with_spring("live", SpringAnimation::new(SpringConfig::new(520., 30., 1.)).to(if down { -0.7f32 } else if on { 1. } else { 0. }), move |e, v| { let k = 1. + 0.16 * v; e.text_color(mix(low, high, v.max(0.))).with_transformation(Transformation::scale(gpui_kit::size(k, k))) }))
    }
}
/// Moves a little under the pointer. `hold` keeps the place and feels the pointer, and it never moves, so nothing around it shifts and the edge never flickers.
#[derive(IntoElement)]
pub struct Lift<E: IntoElement + Styled + 'static> { el: E, id: ElementId, hold: Div, by: (f32, f32) }
pub fn lift<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>, hold: Div, by: (f32, f32)) -> Lift<E> { Lift { el, id: id.into(), hold, by } }
impl<E: IntoElement + Styled + 'static> RenderOnce for Lift<E> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let on = window.use_keyed_state((self.id.clone(), "lift"), cx, |_, _| false); let up = *on.read(cx); let (dx, dy) = self.by;
        self.hold.id((self.id.clone(), "hold")).on_hover(move |h, _, cx| { let h = *h; on.update(cx, |v, cx| if *v != h { *v = h; cx.notify(); }); })
            .child(self.el.with_spring((self.id, "by"), SpringAnimation::new(SpringConfig::new(560., 48., 1.)).to(if up { 1f32 } else { 0f32 }), move |e, v| e.relative().left(px(dx * v)).top(px(dy * v))))
    }
}
/// A colour between two others.
pub fn mix(a: Hsla, b: Hsla, v: f32) -> Rgba { let (a, b, v) = (Rgba::from(a), Rgba::from(b), v.clamp(0., 1.)); let m = |x: f32, y: f32| x + (y - x) * v; Rgba { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: m(a.a, b.a) } }
/// Folds a panel: `set` gets 1 when it is open, 0 when it is shut, and everything between on the way.
pub fn fold(el: Div, id: impl Into<SharedString>, open: bool, set: impl Fn(Div, f32) -> Div + 'static) -> SpringAnimationElement<Div> { el.with_spring((id.into(), 5usize), SpringAnimation::new(SpringConfig::new(260., 32., 1.)).to(if open { 1f32 } else { 0f32 }), move |e, v| set(e, v.clamp(0., 1.))) }
/// Opens and closes something whose height only it knows; `full` learns it while it is drawn, `low` is what stays open.
pub fn unfold(id: impl Into<ElementId>, open: bool, low: f32, full: std::rc::Rc<std::cell::Cell<f32>>, body: AnyElement) -> impl IntoElement {
    let seen = full.clone(); let meter = canvas(move |b, w, _| { let h = f32::from(b.size.height); if (h - seen.get()).abs() > 0.5 { seen.set(h); let v = w.current_view(); w.on_next_frame(move |_, cx| cx.notify(v)); } }, |_, _, _, _| {}).absolute().inset_0();
    div().relative().w_full().overflow_hidden().with_spring(id, SpringAnimation::new(SpringConfig::new(300., 34., 1.)).to(if open { 1f32 } else { 0f32 }).from(0f32), move |e, v| { let v = v.clamp(0., 1.); e.h(px(low + (full.get() - low).max(0.) * v)).opacity(if low > 0. { 1. } else { v }) }).map_element(move |e| e.child(div().relative().w_full().child(meter).child(body)))
}
/// Something whose content comes and goes: its height glides to the new one instead of jumping. `full` learns it while it is drawn.
pub fn settle(id: impl Into<ElementId>, full: std::rc::Rc<std::cell::Cell<f32>>, body: AnyElement) -> impl IntoElement {
    let now = full.get(); let seen = full; let meter = canvas(move |b, w, _| { let h = f32::from(b.size.height); if (h - seen.get()).abs() > 0.5 { seen.set(h); let v = w.current_view(); w.on_next_frame(move |_, cx| cx.notify(v)); } }, |_, _, _, _| {}).absolute().inset_0();
    div().relative().w_full().overflow_hidden().with_spring(id, SpringAnimation::new(SpringConfig::new(340., 37., 1.)).to(now), |e, v| e.h(px(v.max(0.)))).map_element(move |e| e.child(div().relative().w_full().child(meter).child(body)))
}
/// Breathes forever: live dots, the recording ring.
pub fn pulse<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>, low: f32, ms: u64) -> AnimationElement<E> {
    el.with_animation(id, Animation::new(Duration::from_millis(ms)).repeat().with_max_fps(30.), move |e, v| e.opacity(low + (1. - low) * (0.5 + 0.5 * (v * std::f32::consts::TAU).cos())))
}
/// A round dot that breathes between `low` and full. The window fades it in the finished picture, like `ring`: one red dot that waited to be
/// clicked made the whole window draw itself thirty times a second, also when nothing else happened.
pub fn dot(size: f32, color: Hsla, line: Option<Hsla>, low: f32, ms: u64) -> Div {
    let part = |path: &'static str, color: Hsla| svg().path(path).absolute().inset_0().size(px(size)).text_color(color).with_timed_transformation(TimedTransformation::new(Duration::from_millis(ms)).from(Transformation::alpha(1.)).to(Transformation::alpha(low)).with_easing(Easing::EaseInOut).alternate().with_max_fps(30.));
    div().relative().flex_none().size(px(size)).child(part("icons/dot.svg", color)).children(line.map(|l| part("icons/dot-line.svg", l)))
}

// ── What moves for as long as an agent works ──
// The snake, the light over "Thinking…" and the turning star lie in the chat, but whatever moves inside a view makes that view and every one
// around it draw again: the whole window, sixty times a second, for minutes. So the chat only says where they are, and a thin layer over the
// window paints them (ui::Frame), while everything under it is used as it was. When something lies over the chat they paint themselves in
// their own place, so nothing shines through a dialog.
type Paint = std::rc::Rc<dyn Fn(Bounds<Pixels>, &TextStyle, Pixels, f32, &mut Window, &mut App)>;
struct Mover { owner: &'static str, id: ElementId, area: Bounds<Pixels>, mask: ContentMask<Pixels>, style: TextStyle, line: Pixels, born: std::time::Instant, paint: Paint }
#[derive(Default)] struct Layer { free: bool, frame: Option<EntityId>, movers: Vec<Mover>, seen: Vec<(ElementId, std::time::Instant, std::time::Instant)> }
thread_local! { static LAYER: std::cell::RefCell<Layer> = Default::default(); }
/// The view that paints the layer.
pub fn layer_of(frame: EntityId) { LAYER.with_borrow_mut(|l| l.frame = Some(frame)); }
/// Which page is there, and whether anything lies over it. True when that changed: the page has to be drawn again to follow.
pub fn layer_for(page: &str, free: bool) -> bool { LAYER.with_borrow_mut(|l| { l.movers.retain(|m| m.owner == page); std::mem::replace(&mut l.free, free) != free }) }
/// A page starts to draw itself: what moves on it is told anew.
pub fn layer_clear(page: &str) { LAYER.with_borrow_mut(|l| { let now = std::time::Instant::now(); let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut l.movers).into_iter().partition(|m| m.owner == page); l.movers = kept; for m in gone { l.seen.retain(|s| s.0 != m.id); l.seen.push((m.id, m.born, now)); } l.seen.retain(|s| s.2.elapsed() < Duration::from_millis(400)); }) }
pub fn layer_busy() -> bool { LAYER.with_borrow(|l| !l.movers.is_empty()) }
/// Paints everything that moves. `paint` gets its place, the text style there and how far it has faded in.
pub fn layer() -> impl IntoElement {
    div().absolute().inset_0().with_animation("moving-layer", Animation::new(Duration::from_secs(4)).repeat().with_max_fps(60.), |e, _| e.child(canvas(|_, _, _| (), |_, _, window, cx| {
        let l: Vec<_> = LAYER.with_borrow(|l| l.movers.iter().filter(|_| l.free).map(|m| (m.area, m.mask.clone(), m.style.clone(), m.line, m.born, m.paint.clone())).collect());
        for (area, mask, style, line, born, paint) in l { window.with_content_mask(Some(mask), |window| paint(area, &style, line, (born.elapsed().as_secs_f32() / 0.35).min(1.), window, cx)); }
    }).size_full()))
}
/// Fills its parent with something that moves for a long time. `free` is false where the layer would lie over something the page draws on top.
pub fn mover(owner: &'static str, id: impl Into<ElementId>, free: bool, paint: impl Fn(Bounds<Pixels>, &TextStyle, Pixels, f32, &mut Window, &mut App) + 'static) -> AnyElement {
    let (id, paint): (ElementId, Paint) = (id.into(), std::rc::Rc::new(paint));
    if !free || !LAYER.with_borrow(|l| l.free && l.frame.is_some()) { return div().absolute().inset_0().with_animation(id, Animation::new(Duration::from_secs(4)).repeat().with_max_fps(60.), move |e, _| { let paint = paint.clone(); e.child(canvas(|_, _, _| (), move |b, _, window, cx| { let (style, line) = (window.text_style(), window.line_height()); paint(b, &style, line, 1., window, cx) }).size_full()) }).into_any_element() }
    canvas(move |area, window, _| {
        let (mask, style, line) = (window.content_mask(), window.text_style(), window.line_height());
        let start = LAYER.with_borrow_mut(|l| { let first = l.movers.is_empty(); let born = l.movers.iter().find(|m| m.id == id).map(|m| m.born).or_else(|| l.seen.iter().find(|s| s.0 == id).map(|s| s.1)).unwrap_or_else(std::time::Instant::now); l.movers.retain(|m| m.id != id); l.movers.push(Mover { owner, id, area, mask, style, line, born, paint }); l.frame.filter(|_| first) });
        if let Some(f) = start { window.on_next_frame(move |_, cx| cx.notify(f)); }
    }, |_, _, _, _| {}).absolute().inset_0().into_any_element()
}
fn clock() -> f32 { static START: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now); (START.elapsed().as_millis() % 26_000) as f32 / 1000. }
/// A light that runs over a line of text: the same band as gpui-component's ShimmerText. The text itself is drawn by the page.
pub fn shine(owner: &'static str, text: SharedString, free: bool, cx: &App) -> AnyElement {
    use gpui_kit::component::{ActiveTheme as _, Colorize as _}; const LAYERS: usize = 12; let th = cx.theme(); let dark = th.is_dark(); let (near, far) = if dark { (th.foreground, th.background) } else { (th.background, th.foreground) };
    mover(owner, "shine", free, move |b, style, line, fade, window, cx| {
        let (from, target) = (style.color, if (near.l - style.color.l).abs() < 0.1 { far } else { near }); let glow = from.mix_oklab(target, 0.2).opacity((1. - (1f32 - if dark { 0.6 } else { 0.75 }).powf(1. / LAYERS as f32)) * fade);
        let w = f32::from(b.size.width); if w <= 0. { return } let size = style.font_size.to_pixels(window.rem_size()); let run = TextRun { len: text.len(), font: style.font(), color: glow, background_color: None, underline: None, strikethrough: None }; let shaped = window.text_system().shape_line(text.clone(), size, &[run], None);
        let centre = ((clock() / 2.).fract() * 1.7 - 0.35) * w;
        for i in 0..LAYERS { let r = w * 0.3 * (1. - i as f32 / LAYERS as f32); let (a, z) = ((centre - r).max(0.), (centre + r).min(w)); if z <= a { continue } let mask = ContentMask { bounds: Bounds::new(point(b.left() + px(a), b.top()), gpui_kit::size(px(z - a), b.size.height)) }; window.with_content_mask(Some(mask), |window| { let _ = shaped.paint(b.origin, line, TextAlign::Left, None, window, cx); }); }
    })
}
/// The small star the CLIs turn while they think. (No U+2733 here: Windows draws that one as a green emoji.)
pub fn star(owner: &'static str, free: bool, color: Hsla) -> AnyElement {
    const S: [&str; 10] = ["·", "✢", "✱", "✶", "✻", "✽", "✻", "✶", "✱", "✢"];
    mover(owner, "spark", free, move |b, style, line, fade, window, cx| {
        let s = S[((clock() / 1.3).fract() * 10. + 0.05) as usize % 10]; let run = TextRun { len: s.len(), font: style.font(), color: color.opacity(fade), background_color: None, underline: None, strikethrough: None }; let shaped = window.text_system().shape_line(s.into(), style.font_size.to_pixels(window.rem_size()), &[run], None);
        let _ = shaped.paint(point(b.left() + (b.size.width - shaped.width()) / 2., b.top() + (b.size.height - line) / 2.), line, TextAlign::Left, None, window, cx);
    })
}
/// Makes what lies under it breathe, by a veil in the colour of the ground: a picture cannot be faded without drawing its page again.
pub fn veil(owner: &'static str, id: impl Into<ElementId>, free: bool, ground: Hsla, low: f32, ms: u64) -> AnyElement {
    mover(owner, id, free, move |b, _, _, _, window, _| { let v = clock() * 1000. / ms as f32; window.paint_quad(fill(b, ground.opacity((1. - low) * (0.5 - 0.5 * (v * std::f32::consts::TAU).cos())))); })
}

/// A round frame that comes and goes.
pub fn breath(owner: &'static str, id: impl Into<ElementId>, radius: f32, wide: f32, color: Hsla, ms: u64) -> AnyElement {
    mover(owner, id, true, move |b, _, _, fade, window, _| { let v = clock() * 1000. / ms as f32; let c = color.opacity((0.5 - 0.5 * (v * std::f32::consts::TAU).cos()) * fade); window.paint_quad(quad(b, px(radius), transparent_black(), px(wide), c, BorderStyle::Solid)); })
}
/// The courier's steps while an agent works: five bars that lift one after another.
pub fn wave(id: &'static str, color: Hsla) -> impl IntoElement {
    div().flex().items_end().gap(px(3.)).h(px(14.)).children((0..5usize).map(move |i| {
        div().w(px(3.)).rounded(px(1.5)).bg(color).with_animation((id, i), Animation::new(Duration::from_millis(1100)).repeat().with_max_fps(60.), move |e, v| {
            let p = (v - i as f32 * 0.09).rem_euclid(1.); let up = if p < 0.45 { (p / 0.45 * std::f32::consts::PI).sin() } else { 0. };
            e.h(px(4. + 9. * up)).opacity(0.4 + 0.6 * up)
        })
    }))
}

/// The colourful pixel light along the bottom of the message box while the microphone listens: many small waves over the whole
/// width, as in the first app. How loud the voice is lifts all of them, and its tones lift the places that carry them.
pub struct Wave { tones: [f32; crate::sound::TONES], level: f32, shown: f32, phase: f32, last: std::time::Instant }
impl Default for Wave { fn default() -> Self { Self { tones: [0.; crate::sound::TONES], level: 0., shown: 0., phase: 0., last: std::time::Instant::now() } } }
impl Wave { pub fn visible(&self) -> bool { self.shown > 0.01 } }
const LIGHT: [[f32; 3]; 7] = [[255., 201., 21.], [255., 176., 122.], [235., 100., 160.], [180., 40., 230.], [154., 160., 255.], [126., 196., 255.], [127., 217., 238.]];
const DITHER: [f32; 16] = [0., 8., 2., 10., 12., 4., 14., 6., 3., 11., 1., 9., 15., 7., 13., 5.];
fn light(x: f32) -> Rgba { let p = x.rem_euclid(1.) * 7.; let i = p as usize % 7; let k = p.fract(); let c = |n: usize| (LIGHT[i][n] + (LIGHT[(i + 1) % 7][n] - LIGHT[i][n]) * k) / 255.; Rgba { r: c(0), g: c(1), b: c(2), a: 1. } }
/// How high the light stands at `x` (0 to 1 over the width): a broad hill, two sets of waves running against each other, and the tones.
fn reach(x: f32, level: f32, phase: f32, tones: &[f32; crate::sound::TONES]) -> f32 {
    let hill = 0.62 + 0.38 * (-(x - 0.5).powi(2) / 0.12).exp(); let ripple = 0.55 + 0.25 * (x * 19. + phase * 7.).sin() + 0.2 * (x * 47. - phase * 11.).sin();
    // The tones go to and fro over the width five times, so every syllable is seen everywhere and not only in the middle.
    let back = (x * 5.).rem_euclid(2.); let at = (if back > 1. { 2. - back } else { back }) * (crate::sound::TONES - 1) as f32; let i = (at as usize).min(crate::sound::TONES - 2); let k = at - i as f32; let tone = tones[i] + (tones[i + 1] - tones[i]) * (k * k * (3. - 2. * k));
    ((0.2 + level * 1.15) * hill * ripple + level.sqrt() * tone * 0.5 * hill).min(1.05)
}
/// `hear` gives how loud the voice is now and its tones (0 to 1 each), or nothing when the microphone is off.
pub fn pixel_wave(id: &'static str, state: std::rc::Rc<std::cell::RefCell<Wave>>, radius: f32, hear: impl Fn() -> Option<(f32, [f32; crate::sound::TONES])> + 'static) -> impl IntoElement {
    let hear = std::rc::Rc::new(hear);
    div().absolute().inset_0().with_animation(id, Animation::new(Duration::from_secs(4)).repeat().with_max_fps(60.), move |e, _| { let (state, hear) = (state.clone(), hear.clone()); e.child(canvas(|_, _, _| (), move |b, _, window, _| {
        let mut s = state.borrow_mut(); let steps = (s.last.elapsed().as_secs_f32() * 60.).clamp(0., 6.); s.last = std::time::Instant::now(); let heard = hear(); let (loud, target) = heard.unwrap_or_default();
        // Up almost at once, down within a syllable, the same at any frame rate. The waves also run faster while someone speaks.
        let part = |per: f32| 1. - (1. - per).powf(steps); let (up, down) = (part(0.62), part(0.15)); for (l, w) in s.tones.iter_mut().zip(target) { *l += (w - *l) * if w > *l { up } else { down }; }
        s.level += (loud - s.level) * if loud > s.level { up } else { down }; s.shown += (if heard.is_some() { 1. } else { 0. } - s.shown) * part(0.14); s.phase += (0.012 + 0.03 * s.level) * steps;
        if s.shown <= 0.01 { return }
        // Whole pixels of the screen: a square that starts between two of them is smeared over both and runs into its neighbour.
        let scale = window.scale_factor(); let (cell, step) = ((5. * scale).round(), (5. * scale).round() + scale.round().max(1.)); let (left, right, foot) = ((f32::from(b.origin.x) * scale).ceil(), (f32::from(b.origin.x + b.size.width) * scale).floor(), (f32::from(b.origin.y + b.size.height) * scale).floor());
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height)); let (cols, rows) = (((right - left) / step) as usize + 1, (h.min(60.) * scale / step) as usize); let (ox, oy) = (f32::from(b.origin.x), f32::from(b.origin.y));
        for cx in 0..cols {
            let x = cx as f32 / cols as f32; let reach = reach(x, s.level, s.phase, &s.tones) * s.shown; let c = light(x + s.phase * 0.25);
            for cy in 0..rows {
                let strength = reach - cy as f32 / rows as f32 * 1.05; if strength <= 0. { break } if strength < (DITHER[(cy % 4) * 4 + cx % 4] + 0.5) / 16. * 0.9 { continue }
                let (x0, y0, size0) = ((left + cx as f32 * step) / scale, (foot - (cy + 1) as f32 * step) / scale, cell / scale); if !inside(x0 - ox, y0 - oy, size0, w, h, radius) { continue }
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(size0), px(size0))), Rgba { a: (0.4 + strength).min(0.95), ..c }));
            }
        }
    }).size_full()) })
}
/// Whether a small square fits inside the rounded box, so the light never sticks out of its corners.
fn inside(x: f32, y: f32, s: f32, w: f32, h: f32, r: f32) -> bool {
    let ok = |x: f32, y: f32| { if x < 0. || y < 0. || x > w || y > h { return false } let (dx, dy) = ((r - x).max(x - (w - r)).max(0.), (r - y).max(y - (h - r)).max(0.)); dx * dx + dy * dy <= r * r };
    ok(x, y) && ok(x + s, y) && ok(x, y + s) && ok(x + s, y + s)
}

/// The colour snake that runs round the message box while an agent works.
pub fn snake(owner: &'static str, free: bool, radius: f32, since: std::time::Instant) -> AnyElement {
    mover(owner, "snake", free, move |b, _, _, shown, window, _| {
        let (w, h, time) = (f32::from(b.size.width), f32::from(b.size.height), since.elapsed().as_secs_f32()); let r = radius.min(w / 2.).min(h / 2.); let perim = 2. * (w - 2. * r + h - 2. * r) + std::f32::consts::TAU * r; if perim <= 1. { return }
        let long = (perim * 0.24).clamp(140f32.min(perim * 0.42), perim * 0.42); let head = time * 225.; let hue = time * 0.6; let n = (long / 1.5) as usize; let fade = (time * 3.).min(1.) * shown;
        for i in 0..n { let u = i as f32 / n as f32; let (x, y) = on_edge(head - long + u * long, w, h, r); let a = (u * 2. + hue) * std::f32::consts::TAU; let c = |k: f32| (135. + 120. * (a + std::f32::consts::TAU * k / 3.).sin()) / 255.;
            window.paint_quad(fill(Bounds::new(point(b.origin.x + px(x - 0.75), b.origin.y + px(y - 0.75)), size(px(1.6), px(1.6))), Rgba { r: c(0.), g: c(1.), b: c(2.), a: u.powf(0.75) * 0.95 * fade })); }
    })
}
/// A point `s` along the edge of a rounded box, clockwise from its top left.
fn on_edge(s: f32, w: f32, h: f32, r: f32) -> (f32, f32) {
    use std::f32::consts::{FRAC_PI_2, PI, TAU}; let (w1, h1) = (w - 1., h - 1.); let (top, side, arc) = ((w1 - 2. * r).max(0.), (h1 - 2. * r).max(0.), FRAC_PI_2 * r); let mut d = s.rem_euclid(2. * (top + side) + TAU * r);
    let bend = |cx: f32, cy: f32, from: f32, d: f32| { let a = from + d / r.max(0.01); (cx + a.cos() * r, cy + a.sin() * r) }; let (l, t, rt, bt) = (0.5, 0.5, 0.5 + w1, 0.5 + h1);
    if d < top { return (l + r + d, t) } d -= top; if d < arc { return bend(rt - r, t + r, -FRAC_PI_2, d) } d -= arc; if d < side { return (rt, t + r + d) } d -= side; if d < arc { return bend(rt - r, bt - r, 0., d) } d -= arc;
    if d < top { return (rt - r - d, bt) } d -= top; if d < arc { return bend(l + r, bt - r, FRAC_PI_2, d) } d -= arc; if d < side { return (l, bt - r - d) } bend(l + r, t + r, PI, d - side)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn the_snake_stays_on_the_edge() { for i in 0..900 { let (x, y) = on_edge(i as f32 * 3.7 - 500., 800., 110., 22.); assert!((0.0..=800.).contains(&x) && (0.0..=110.).contains(&y), "{x} {y}"); } let (a, b) = (on_edge(0., 800., 110., 22.), on_edge(-0.01, 800., 110., 22.)); assert!((a.0 - b.0).abs() < 0.1 && (a.1 - b.1).abs() < 0.1); }
    #[::core::prelude::v1::test] fn the_light_has_many_waves_and_follows_the_voice() {
        let none = [0.; crate::sound::TONES]; let line = |level: f32, tones: &[f32; crate::sound::TONES]| (0..200).map(|i| reach(i as f32 / 200., level, 1.3, tones)).collect::<Vec<_>>(); let tops = |l: &[f32]| l.windows(3).filter(|w| w[1] > w[0] && w[1] >= w[2]).count(); let mean = |l: &[f32]| l.iter().sum::<f32>() / l.len() as f32;
        let (quiet, loud) = (line(0., &none), line(0.8, &[0.6; crate::sound::TONES])); assert!(tops(&loud) >= 6, "{}", tops(&loud)); assert!(mean(&loud) > mean(&quiet) * 4., "{} {}", mean(&quiet), mean(&loud)); assert!(loud.iter().all(|v| *v <= 1.05));
    }
    #[::core::prelude::v1::test] fn the_light_stays_in_the_corners() { assert!(!inside(0., 100., 5., 800., 106., 22.)); assert!(inside(400., 100., 5., 800., 106., 22.)); assert!(inside(24., 99., 5., 800., 106., 22.)); assert!(!inside(797., 50., 5., 800., 106., 22.)); }
    #[::core::prelude::v1::test] fn the_curve_starts_and_ends_where_it_should() { let f = bezier([0.19, 1., 0.22, 1.]); assert_eq!(f(0.), 0.); assert_eq!(f(1.), 1.); assert!(f(0.3) > 0.8, "expo-out is mostly there early: {}", f(0.3)); let l = bezier([0., 0., 1., 1.]); assert!((l(0.5) - 0.5).abs() < 0.001); }
}

thread_local! { static WHEEL: std::cell::RefCell<Wheel> = Default::default(); }
#[derive(Default)] struct Wheel { left: Point<f32>, at: Point<Pixels>, modifiers: Modifiers, last: Option<std::time::Instant>, moving: bool }
/// How much of what is left goes by in this frame.
fn share(dt: f32) -> f32 { 1. - (-dt / 0.065).exp() }
fn roll(window: &mut Window, cx: &mut App) {
    let step = WHEEL.with_borrow_mut(|w| {
        let now = std::time::Instant::now(); let dt = w.last.map_or(0.008, |l| (now - l).as_secs_f32()).clamp(0.001, 0.05); w.last = Some(now);
        let near = w.left.x.abs() < 0.6 && w.left.y.abs() < 0.6; let k = if near { 1. } else { share(dt) }; let d = point(w.left.x * k, w.left.y * k); w.left = point(w.left.x - d.x, w.left.y - d.y); if near { w.moving = false; w.last = None; }
        (d, w.at, w.modifiers, near)
    });
    let (d, position, modifiers, done) = step;
    window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position, delta: ScrollDelta::Pixels(point(px(d.x), px(d.y))), modifiers, ..Default::default() }), cx);
    if !done { window.on_next_frame(roll); }
}
/// One notch of the mouse wheel glides instead of jumping, on every page: the notch is taken here and handed on in small steps.
pub fn smooth_wheel() -> impl IntoElement {
    canvas(|_, _, _| (), |_, _, window, _| window.on_mouse_event(|e: &ScrollEvent, phase, window, cx| {
        let ScrollDelta::Lines(l) = e.delta else { return }; if phase != DispatchPhase::Capture || e.modifiers.control { return } cx.stop_propagation();
        let start = WHEEL.with_borrow_mut(|w| { let (x, y) = (l.x * 33., l.y * 33.); if w.left.y * y < 0. { w.left.y = 0.; } w.left = point(w.left.x + x, w.left.y + y); w.at = e.position; w.modifiers = e.modifiers; !std::mem::replace(&mut w.moving, true) });
        if start { window.on_next_frame(roll); } // no refresh: that would draw every part of the window again
    })).absolute().size_0()
}

/// A ring that turns while something is at work. The window turns it in the finished picture; drawing everything again for it
/// in every frame made the whole app slow as long as an agent worked.
pub fn ring(_: impl Into<ElementId>, size: f32, color: Hsla) -> impl IntoElement { svg().path("icons/ring.svg").size(px(size)).flex_none().text_color(color).with_timed_transformation(TimedTransformation::rotation(Duration::from_millis(800), Transformation::default())) }

/// The scroll that waits with a memory suggestion, turned by `deg` around its foot. gpui turns only drawings, so every half degree is made once.
pub fn turned_scroll(deg: f32, size: f32) -> Img {
    thread_local! { static MADE: std::cell::RefCell<std::collections::HashMap<i32, std::sync::Arc<RenderImage>>> = Default::default(); static ART: std::cell::OnceCell<image::RgbaImage> = const { std::cell::OnceCell::new() }; }
    const PAD: f32 = 1.6; let step = (deg * 2.).round() as i32;
    let pic = MADE.with_borrow_mut(|m| m.entry(step).or_insert_with(|| ART.with(|a| {
        let art = a.get_or_init(|| crate::assets::bytes("rail/brain.png").and_then(|b| image::load_from_memory(&b).ok()).map(|i| i.to_rgba8()).unwrap_or_else(|| image::RgbaImage::new(1, 1)));
        let (w, h) = (art.width() as f32, art.height() as f32); let (cx, cy) = (w * 0.6, h * 0.85); let (ow, oh) = ((w * PAD) as u32, (h * PAD) as u32); let (dx, dy) = ((ow as f32 - w) / 2., (oh as f32 - h) / 2.); let (sin, cos) = (-(step as f32) / 2.).to_radians().sin_cos();
        let at = |x: i32, y: i32| if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 { [0f32; 4] } else { let p = art.get_pixel(x as u32, y as u32).0; let a = p[3] as f32 / 255.; [p[0] as f32 * a, p[1] as f32 * a, p[2] as f32 * a, p[3] as f32] };
        let out = image::RgbaImage::from_fn(ow, oh, |x, y| {
            let (px, py) = (x as f32 - dx - cx, y as f32 - dy - cy); let (sx, sy) = (px * cos - py * sin + cx, px * sin + py * cos + cy); let (x0, y0) = (sx.floor(), sy.floor()); let (fx, fy) = (sx - x0, sy - y0); let (x0, y0) = (x0 as i32, y0 as i32);
            let (a, b, c, d) = (at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1)); let mut v = [0f32; 4]; for i in 0..4 { v[i] = (a[i] * (1. - fx) + b[i] * fx) * (1. - fy) + (c[i] * (1. - fx) + d[i] * fx) * fy; }
            let k = if v[3] > 0. { 255. / v[3] } else { 0. }; image::Rgba([(v[2] * k) as u8, (v[1] * k) as u8, (v[0] * k) as u8, v[3] as u8])
        });
        std::sync::Arc::new(RenderImage::new(vec![image::Frame::new(out)]))
    })).clone());
    let gap = size * (PAD - 1.) / 2.; img(pic).absolute().left(px(-gap)).top(px(-gap)).size(px(size * PAD))
}
/// How the waiting scroll fidgets: sideways, down and degrees, `ms` after a turn began. Uneven swings, then it rests.
pub fn nudge(ms: f32) -> (f32, f32, f32) {
    const K: [(f32, [f32; 3]); 7] = [(0., [0., 0., 0.]), (135., [-3., 0., -11.]), (297., [1., 0., 6.]), (432., [-1., -1., -4.]), (621., [0., 0., 2.]), (783., [0., 0., -0.5]), (918., [0., 0., 0.])];
    let Some(i) = K.windows(2).position(|w| ms < w[1].0) else { return (0., 0., 0.) }; let v = bezier(if i == 0 { [0.3, 0.7, 0.4, 1.] } else { [0.25, 0.1, 0.25, 1.] })((ms - K[i].0) / (K[i + 1].0 - K[i].0)); let g = |n: usize| K[i].1[n] + (K[i + 1].1[n] - K[i].1[n]) * v; (g(0), g(1), g(2))
}
