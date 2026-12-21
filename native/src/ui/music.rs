//! What the computer plays now: the cover, the track, its buttons and bars that follow the sound. The same picture as the old
//! app's music scene, but drawn by the window itself, so it is there at once and moves with the panel.
use super::kit::*;
use crate::{media::{Player, Press as Key, Seen, Track}, motion::Soft as _, pic::img, sound::{self, BARS, STEPS, Sound}, theme::t};
use futures::{StreamExt as _, channel::mpsc::unbounded};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::{sync::Arc, time::{Duration, Instant}};

/// The cover and the words keep these places whether or not a track tells its length, so nothing jumps when it does.
const WORDS: f32 = 92.;
/// The track, its cover and colour; handed on when the panel is opened again.
#[derive(Clone, Default)] pub struct Now { looked: bool, track: Option<Track>, cover: Option<(Arc<Vec<u8>>, Arc<RenderImage>)>, color: [f32; 3], turn: u64, /** When a live broadcast came on: it has no length, so this counts instead. */ since: Option<(String, Instant)> }
pub struct Music { pub now: Now, player: Player, levels: [f32; BARS], sound: Sound, tones: [f32; STEPS], last: Instant, pressed: Option<(bool, Instant)> }

fn app(id: &str) -> String {
    let l = id.to_lowercase(); for (k, n) in [("apple music", "Apple Music"), ("spotify", "Spotify"), ("msedge", "Edge"), ("chrome", "Chrome"), ("firefox", "Firefox"), ("opera", "Opera"), ("brave", "Brave"), ("zune", "Media Player"), ("music", "Media Player")] { if l.contains(k) { return n.into() } }
    let id = id.strip_suffix(".exe").unwrap_or(id); id.split(['\\', '/', '!', '.']).filter(|x| !x.is_empty()).next_back().unwrap_or("").into()
}
fn clock(s: f64) -> String { let s = if s.is_finite() { s.max(0.) } else { 0. } as u64; if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) } }
/// The average colour of the cover, lifted so bars stay visible on the dark picture.
fn tint(p: &image::RgbaImage) -> [f32; 3] {
    let s = image::imageops::thumbnail(p, 16, 16); let (mut sum, mut n) = ([0f32; 3], 0f32);
    for d in s.pixels() { let l: u32 = d.0[..3].iter().map(|v| *v as u32).sum(); if (60..=720).contains(&l) { for (a, v) in sum.iter_mut().zip(d.0) { *a += v as f32; } n += 1.; } }
    if n == 0. { return [140., 180., 255.] } let m = sum.map(|v| v / n); let k = 200. / m[0].max(m[1]).max(m[2]).max(1.); m.map(|v| (v * k).min(255.))
}
fn read(b: &[u8]) -> Option<(Arc<RenderImage>, [f32; 3])> { let mut p = image::load_from_memory(b).ok()?.into_rgba8(); let c = tint(&p); for d in p.chunks_exact_mut(4) { d.swap(0, 2); } Some((Arc::new(RenderImage::new(vec![image::Frame::new(p)])), c)) }

fn now_ms() -> f64 { jiff::Timestamp::now().as_millisecond() as f64 }

impl Music {
    pub fn new(now: Now, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (send, mut inbox) = unbounded(); let player = Player::new(move |s| send.unbounded_send(s).is_ok());
        cx.spawn(async move |this, cx| while let Some(n) = inbox.next().await { if this.update(cx, |s, cx| s.hear(n, cx)).is_err() { break } }).detach();
        cx.on_next_frame(window, Self::tick); Self { now, player, levels: [0.; BARS], sound: Sound::new(), tones: [0.; STEPS], last: Instant::now(), pressed: None }
    }
    fn hear(&mut self, n: Seen, cx: &mut Context<Self>) {
        self.now.looked = true;
        match n {
            Seen::Nothing => { self.now.track = None; self.now.cover = None; }
            Seen::Track(mut t) => {
                // A button shows its answer at once; what Windows still says about before is not believed for a moment.
                if let Some((on, at)) = self.pressed { if t.playing == on || at.elapsed() > Duration::from_millis(900) { self.pressed = None; } else if self.now.track.as_ref().is_some_and(|x| x.key() == t.key()) { let x = self.now.track.as_ref().unwrap(); t = Track { playing: on, position: x.position, updated: x.updated, ..t }; } }
                if t.duration <= 0.5 { let key = t.key(); if self.now.since.as_ref().is_none_or(|s| s.0 != key) { self.now.since = Some((key, Instant::now())); } } else { self.now.since = None; }
                self.now.track = Some(t);
            }
            Seen::Cover(key, b) => {
                if b.is_empty() { self.now.cover = None; cx.notify(); return } if self.now.cover.as_ref().is_some_and(|c| c.0 == b) { return }
                let job = cx.background_spawn({ let b = b.clone(); async move { read(&b) } });
                cx.spawn(async move |this, cx| if let Some((p, c)) = job.await { let _ = this.update(cx, |s, cx| if s.now.track.as_ref().is_some_and(|t| t.key() == key) { s.now.cover = Some((b, p)); s.now.color = c; s.now.turn += 1; cx.notify(); }); }).detach();
            }
        }
        cx.notify();
    }
    /// Follows the screen: up to about ninety pictures a second while something is heard, and only a look now and then when not.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dt = self.last.elapsed().as_secs_f32(); if dt < if window.is_window_active() { 0.0105 } else { 0.03 } { cx.on_next_frame(window, Self::tick); return } self.last = Instant::now(); let dt = dt.min(0.1);
        let per = |keep: f32| keep.powf(dt * 60.); let (k, l) = (per(0.7), 1. - per(0.5));
        for (t, n) in self.tones.iter_mut().zip(self.sound.tones()) { *t = *t * k + n * (1. - k); }
        for (v, w) in self.levels.iter_mut().zip(sound::bars(&self.tones)) { *v += (w - *v) * l; if *v < 0.004 { *v = 0.; } }
        if self.levels.iter().any(|l| *l > 0.) { cx.notify(); cx.on_next_frame(window, Self::tick); return }
        if self.now.track.as_ref().is_some_and(|t| t.playing) { cx.notify(); }
        cx.spawn_in(window, async move |this, cx| { cx.background_executor().timer(Duration::from_millis(60)).await; let _ = this.update_in(cx, |s, w, cx| s.tick(w, cx)); }).detach();
    }
    fn go(&mut self, k: Key, cx: &mut Context<Self>) {
        if let (Key::Toggle, Some(t)) = (k, &mut self.now.track) { let now = now_ms(); t.position = t.at(now); t.updated = now; t.playing = !t.playing; self.pressed = Some((t.playing, Instant::now())); }
        self.player.press(k); cx.notify();
    }
    fn press(&self, id: &'static str, name: &'static str, label: &'static str, key: Key, on: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let main = id == "music-play"; let white = Hsla::from(rgb(0xf4f4f5)); let b = row().id(id).control(label).justify_center().flex_none().size(px(if main { 36. } else { 32. })).rounded_full();
        let b = if main { b.bg(white).when(on, |d| d.hover(|s| s.bg(gpui_kit::white()))) } else { b.when(on, |d| d.soft(white.opacity(0.14))) };
        b.child(icon(name, 18., if main { rgb(0x0b0b0d).into() } else { white })).when(!on, |d| d.opacity(0.45)).when(on, |d| d.cursor_pointer().on_click(cx.listener(move |s, _, _, cx| s.go(key, cx))))
    }
}
impl Render for Music {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let looked = self.now.looked; let empty = self.now.track.is_none(); let x = self.now.track.clone().unwrap_or_default(); let white = Hsla::from(rgb(0xf4f4f5)); let (playing, long) = (x.playing, x.duration); let at = x.at(now_ms()); let (radius, outside) = (th.shape.lg, th.bg);
        // The woodblock picture fills the width, held at the right. It stands still.
        let shade = |from: f32, to: f32| linear_gradient(90., linear_color_stop(black().opacity(from), 0.), linear_color_stop(black().opacity(to), 1.));
        let art = { let turn = self.now.turn; let cover = self.now.cover.as_ref().map(|c| c.1.clone()); let (disc, line, hole, bg) = (th.raised, th.line, th.selected, th.bg);
            let ring = |part: f32| div().absolute().left(relative((1. - part) / 2.)).top(relative((1. - part) / 2.)).size(relative(part)).rounded_full();
            let empty = div().size_full().relative().child(ring(0.76).bg(disc)).child(ring(0.6).border_1().border_color(line)).child(ring(0.44).border_1().border_color(line)).child(ring(0.22).bg(hole)).child(ring(0.05).bg(bg));
            move |side: f32| { let cover = cover.clone(); let inner = div().size_full().rounded(px(14.)).overflow_hidden().bg(white.opacity(0.06)).shadow_lg().child(match cover { Some(c) => img(c).size_full().object_fit(ObjectFit::Cover).rounded(px(14.)).into_any_element(), None => empty.into_any_element() });
                div().size(px(side)).flex_none().flex().items_center().justify_center().child(div().size_full().child(inner).with_animation(("music-cover", turn), Animation::new(Duration::from_millis(420)).with_easing(ease_out_quint()), move |e, v| e.size(px(side * (0.94 + 0.06 * v))).opacity(v))) } };
        let words = row().flex_none().w_full().max_w(px(520.)).h(px(WORDS)).items_end().gap(px(16.)).text_color(white)
            .child(col().flex_1().min_w_0().h_full().gap(px(2.)).child(div().text_size(px(11.)).line_height(px(16.)).text_color(white.opacity(0.6)).child(if !looked { "Looking for what is playing…".into() } else if empty { "Nothing playing".to_string() } else { format!("Playing on {}", app(&x.app)) }))
                .child(div().id("music-title").text_size(px(15.)).line_height(px(19.)).font_weight(FontWeight::SEMIBOLD).truncate().child(if !looked { String::new() } else if empty { "Play something in Spotify, YouTube or YouTube Music".into() } else { x.title.clone() }))
                .child(div().text_size(px(12.)).line_height(px(18.)).text_color(white.opacity(0.72)).truncate().child(if !looked { String::new() } else if empty { "It shows up here by itself, with the cover and controls.".into() } else { [x.artist.clone(), x.album.clone()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ") }))
                .when_some(self.now.since.as_ref().filter(|_| !empty && long <= 0.5), |d, s| d.child(row().mt(px(7.)).gap(px(6.)).text_size(px(11.)).line_height(px(16.)).text_color(white.opacity(0.6)).child(div().size(px(6.)).rounded_full().bg(th.danger)).child(div().text_color(white).child(crate::lang::literal("Live"))).child(clock(s.1.elapsed().as_secs_f64()))))
                .when(!empty && long > 0.5, |d| d.child(div().relative().mt(px(6.)).h(px(3.)).w_full().rounded(px(2.)).bg(white.opacity(0.18)).child(div().h_full().rounded(px(2.)).bg(white).w(relative((at / long) as f32)))).child(row().justify_between().text_size(px(11.)).line_height(px(16.)).text_color(white.opacity(0.6)).child(clock(at)).child(clock(long)))))
            .child(row().flex_none().gap(px(6.)).child(self.press("music-prev", "prev", "Previous", Key::Prev, !empty && x.prev, cx)).child(self.press("music-play", if playing { "pause-full" } else { "play-full" }, if playing { "Pause" } else { "Play" }, Key::Toggle, !empty, cx)).child(self.press("music-next", "next", "Next", Key::Next, !empty && x.next, cx)));
        let (levels, color) = (self.levels, if self.now.cover.is_some() { self.now.color } else { [140., 180., 255.] });
        let bars = canvas(|_, _, _| (), move |b, _, window, _| {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height)); let bw = ((w - 3. * (BARS as f32 - 1.)) / BARS as f32).max(2.); let c = |a: f32| Rgba { r: color[0] / 255., g: color[1] / 255., b: color[2] / 255., a: a * 0.55 };
            for (i, l) in levels.iter().enumerate() { if *l < 0.035 { continue } let bh = l * h * 0.95; let top = 0.9 - 0.65 * bh / h; window.paint_quad(fill(Bounds::new(point(b.origin.x + px(i as f32 * (bw + 3.)), b.origin.y + px(h - bh)), size(px(bw), px(bh))), linear_gradient(0., linear_color_stop(c(0.9), 0.), linear_color_stop(c(top), 1.))).corner_radii(px(3f32.min(bw / 2.)))); }
        }).size_full();
        div().id("music").relative().size_full().overflow_hidden().bg(black()).child(Fitted(Some(Box::new(move |room: Size<Pixels>| {
            let (w, h) = (f32::from(room.width), f32::from(room.height)); let k = ((w + 4.) / 1920.).max(h / 822.); let (pw, ph) = (1920. * k, 822. * k); let viz = (h * 0.18).max(32.); let side = (h - 20. - 12. - WORDS - 10. - viz).clamp(72., 280.);
            div().relative().w(room.width).h(room.height)
                .child(img("courier.jpg").absolute().left(px(w + 4. - pw)).top(px((h - ph) * 0.68)).w(px(pw)).h(px(ph)).object_fit(ObjectFit::Fill))
                .child(div().absolute().left_0().top_0().bottom_0().w(px(w * 0.32)).bg(shade(1., 0.72))).child(div().absolute().left(px(w * 0.32)).top_0().bottom_0().w(px(w * 0.3)).bg(shade(0.72, 0.)))
                .child(div().absolute().left_0().right_0().bottom_0().h(px(h * 0.4)).bg(linear_gradient(0., linear_color_stop(black().opacity(0.55), 0.), linear_color_stop(black().opacity(0.), 1.))))
                .child(div().absolute().left_0().right_0().bottom_0().h(px(viz)).child(bars))
                .child(canvas(|_, _, _| (), move |b, _, window, _| { let (r, o) = (px(radius), b.top_right()); let mut p = PathBuilder::fill(); p.move_to(o); p.line_to(point(o.x - r, o.y)); p.curve_to(point(o.x, o.y + r), o); p.line_to(o); if let Ok(p) = p.build() { window.paint_path(p, outside); } }).absolute().inset_0())
                .child(col().absolute().left(px(24.)).right(px(24.)).top(px(20.)).gap(px(12.)).child(art(side)).child(words)).into_any_element()
        }))))
    }
}
/// Builds what lies in it for the room it really got.
struct Fitted(Option<Box<dyn FnOnce(Size<Pixels>) -> AnyElement>>);
impl Element for Fitted {
    type RequestLayoutState = (); type PrepaintState = Option<AnyElement>;
    fn id(&self) -> Option<ElementId> { None } fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) { let s = gpui_kit::Style { size: size(relative(1.).into(), relative(1.).into()), ..Default::default() }; (window.request_layout(s, [], cx), ()) }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, b: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Option<AnyElement> { let mut e = self.0.take()?(b.size); e.prepaint_as_root(b.origin, b.size.into(), window, cx); Some(e) }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), p: &mut Option<AnyElement>, window: &mut Window, cx: &mut App) { if let Some(e) = p { e.paint(window, cx); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn players_have_their_names() { assert_eq!(app("MSEdge.App"), "Edge"); assert_eq!(app("SpotifyAB.SpotifyMusic!Spotify"), "Spotify"); assert_eq!(app("C:\\x\\foobar2000.exe"), "foobar2000"); assert_eq!(clock(67.8), "1:07"); assert_eq!(clock(3725.), "1:02:05"); }
}
