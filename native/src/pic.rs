//! Pictures. The graphics card only blends four neighbouring dots when it draws a picture smaller, so a big one drawn small
//! looks jagged. Here every picture is first made at the size it has on the screen, dot for dot, and kept.
use gpui_kit::{ImgResourceLoader, *};
use image::{Frame, RgbaImage, imageops::{self, FilterType}};
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}, rc::Rc, sync::Arc, time::{Duration, Instant}};

type Key = (usize, u32, u32);
struct Made { pic: Arc<RenderImage>, used: Instant, bytes: usize }
#[derive(Default)] struct Kept { made: HashMap<Key, Made>, doing: HashSet<usize>, bytes: usize }
thread_local! { static KEPT: RefCell<Kept> = RefCell::default(); }
/// Pictures up to this many dots are made at once; bigger ones in the background.
const QUICK: u32 = 256 * 256;
const ROOM: usize = 160 << 20;

/// Like gpui's own `img`, but sharp at every size.
#[derive(Clone, Copy, PartialEq)] enum Fit { Fill, Contain, Cover, None }
pub struct Pic { inner: Img, fit: Fit, aim: Rc<Cell<Option<(Size<f32>, Fit)>>> }
pub fn img(source: impl Into<ImageSource>) -> Pic {
    let source: ImageSource = source.into(); let aim: Rc<Cell<Option<(Size<f32>, Fit)>>> = Rc::default(); let goal = aim.clone();
    let inner = gpui_kit::img(ImageSource::Custom(Arc::new(move |window: &mut Window, cx: &mut App| {
        let data = match &source { ImageSource::Resource(r) => window.use_asset::<ImgResourceLoader>(r, cx), ImageSource::Render(d) => Some(Ok(d.clone())), ImageSource::Image(i) => i.clone().use_render_image(window, cx).map(Ok), ImageSource::Custom(f) => f(window, cx) }?;
        Some(data.map(|d| match goal.get() { Some((room, fit)) => sized(d, room, fit, window, cx), None => d }))
    })));
    Pic { inner, fit: Fit::Contain, aim }
}
/// The dots a picture needs in a place of this size; none when it is not drawn clearly smaller.
fn wanted(from: (u32, u32), room: Size<f32>, fit: Fit) -> Option<(u32, u32)> {
    let (w, h) = (from.0 as f32, from.1 as f32); if w < 1. || h < 1. || room.width < 1. || room.height < 1. { return None }
    let (x, y) = (room.width / w, room.height / h); let (x, y) = match fit { Fit::Fill => (x, y), Fit::Cover => (x.max(y), x.max(y)), Fit::Contain => (x.min(y), x.min(y)), Fit::None => return None };
    if x.min(y) > 0.96 { return None } Some((((w * x.min(1.)).round() as u32).max(1), ((h * y.min(1.)).round() as u32).max(1)))
}
fn smaller(bgra: &[u8], from: (u32, u32), to: (u32, u32)) -> Option<RgbaImage> {
    // Colour is weighed by how solid a dot is, or see-through edges would get a dark rim.
    let mut p = bgra.to_vec(); for d in p.chunks_exact_mut(4) { let a = d[3] as u32; if a < 255 { for c in &mut d[..3] { *c = ((*c as u32 * a + 127) / 255) as u8; } } }
    let mut p = RgbaImage::from_raw(from.0, from.1, p)?;
    // A very big picture is first averaged down, which is quick and loses nothing that would be seen.
    if from.0 > to.0 * 4 && from.1 > to.1 * 4 { p = imageops::thumbnail(&p, to.0 * 2, to.1 * 2); }
    let mut out = imageops::resize(&p, to.0, to.1, FilterType::CatmullRom);
    for d in out.chunks_exact_mut(4) { let a = d[3] as u32; if a > 0 && a < 255 { for c in &mut d[..3] { *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8; } } } Some(out)
}
fn keep(key: Key, p: RgbaImage) -> Arc<RenderImage> {
    let bytes = p.len(); let pic = Arc::new(RenderImage::new(vec![Frame::new(p)]));
    KEPT.with_borrow_mut(|k| { k.bytes += bytes; if let Some(o) = k.made.insert(key, Made { pic: pic.clone(), used: Instant::now(), bytes }) { k.bytes -= o.bytes; } }); pic
}
fn sized(d: Arc<RenderImage>, room: Size<f32>, fit: Fit, window: &mut Window, cx: &mut App) -> Arc<RenderImage> {
    if d.frame_count() != 1 { return d } let s = d.size(0); let from = (s.width.0.max(0) as u32, s.height.0.max(0) as u32); let Some(to) = wanted(from, room, fit) else { return d }; let id = d.id.0; let key = (id, to.0, to.1);
    if let Some(p) = KEPT.with_borrow_mut(|k| k.made.get_mut(&key).map(|m| { m.used = Instant::now(); m.pic.clone() })) { return p }
    tidy(window, cx);
    if from.0 * from.1 <= QUICK { return d.as_bytes(0).and_then(|b| smaller(b, from, to)).map(|p| keep(key, p)).unwrap_or(d) }
    // Meanwhile the closest size there is.
    let near = KEPT.with_borrow_mut(|k| { let near = k.made.iter_mut().filter(|(x, _)| x.0 == id).min_by_key(|(x, _)| x.1.abs_diff(to.0)).map(|(_, m)| { m.used = Instant::now(); m.pic.clone() }); (near, k.doing.insert(id)) });
    if near.1 { let d = d.clone(); let job = cx.background_spawn(async move { d.as_bytes(0).and_then(|b| smaller(b, from, to)) }); cx.spawn(async move |cx| { let p = job.await; KEPT.with_borrow_mut(|k| k.doing.remove(&id)); if let Some(p) = p { keep(key, p); cx.update(|cx| cx.refresh_windows()); } }).detach(); }
    near.0.unwrap_or(d)
}
/// Sizes nobody has looked at for a while go when there are too many.
fn tidy(window: &mut Window, cx: &mut App) {
    let old: Vec<Arc<RenderImage>> = KEPT.with_borrow_mut(|k| { if k.bytes < ROOM && k.made.len() < 900 { return vec![] } let keys: Vec<Key> = k.made.iter().filter(|(_, m)| m.used.elapsed() > Duration::from_secs(8)).map(|(x, _)| *x).collect(); keys.iter().filter_map(|x| k.made.remove(x)).map(|m| { k.bytes -= m.bytes; m.pic }).collect() });
    if !old.is_empty() { window.defer(cx, move |window, cx| for p in old { cx.drop_image(p, Some(window)); }); }
}
impl Styled for Pic { fn style(&mut self) -> &mut StyleRefinement { self.inner.style() } }
impl StyledImage for Pic { fn image_style(&mut self) -> &mut ImageStyle { self.inner.image_style() }
    fn object_fit(mut self, f: ObjectFit) -> Self { self.fit = match f { ObjectFit::Fill => Fit::Fill, ObjectFit::Contain | ObjectFit::ScaleDown => Fit::Contain, ObjectFit::Cover => Fit::Cover, ObjectFit::None => Fit::None }; self.inner = self.inner.object_fit(f); self }
}
impl InteractiveElement for Pic { fn interactivity(&mut self) -> &mut Interactivity { self.inner.interactivity() } }
impl Element for Pic {
    type RequestLayoutState = <Img as Element>::RequestLayoutState; type PrepaintState = <Img as Element>::PrepaintState;
    fn id(&self) -> Option<ElementId> { Element::id(&self.inner) }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { self.inner.source_location() }
    fn request_layout(&mut self, id: Option<&GlobalElementId>, i: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, Self::RequestLayoutState) { self.aim.set(None); self.inner.request_layout(id, i, window, cx) }
    fn prepaint(&mut self, id: Option<&GlobalElementId>, i: Option<&InspectorElementId>, b: Bounds<Pixels>, l: &mut Self::RequestLayoutState, window: &mut Window, cx: &mut App) -> Self::PrepaintState { self.inner.prepaint(id, i, b, l, window, cx) }
    fn paint(&mut self, id: Option<&GlobalElementId>, i: Option<&InspectorElementId>, b: Bounds<Pixels>, l: &mut Self::RequestLayoutState, p: &mut Self::PrepaintState, window: &mut Window, cx: &mut App) {
        let s = window.scale_factor(); let fit = self.fit; self.aim.set(Some((size(f32::from(b.size.width) * s, f32::from(b.size.height) * s), fit))); self.inner.paint(id, i, b, l, p, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn only_smaller_pictures_are_made() {
        let at = |w, h| size(w, h); assert_eq!(wanted((96, 96), at(45., 45.), Fit::Contain), Some((45, 45))); assert_eq!(wanted((96, 96), at(96., 96.), Fit::Contain), None); assert_eq!(wanted((32, 32), at(60., 60.), Fit::Contain), None);
        assert_eq!(wanted((400, 200), at(100., 100.), Fit::Contain), Some((100, 50))); assert_eq!(wanted((400, 200), at(100., 100.), Fit::Cover), Some((200, 100)));
    }
    #[::core::prelude::v1::test] fn see_through_edges_keep_their_colour() {
        let mut p = vec![]; for i in 0..64 { p.extend(if i % 8 < 4 { [10u8, 20, 240, 255] } else { [0, 0, 0, 0] }); } let s = smaller(&p, (8, 8), (3, 3)).unwrap(); let d = s.get_pixel(1, 1).0; assert!(d[3] > 20 && d[3] < 235, "{d:?}"); assert!(d[2] > 225, "the edge went dark: {d:?}");
    }
}
