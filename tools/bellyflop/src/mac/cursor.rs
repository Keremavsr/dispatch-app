//! Bellyflop's own pointer: an orange arrow with a name tag, drawn once with smooth edges
//! into a small per-pixel-alpha window and slid across the screen. Your own pointer stays
//! where you left it; the real one only visits the target for the instant of a click.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering};

use std::sync::Mutex;

use crate::plat::POINT;

static HWND_CUR: AtomicIsize = AtomicIsize::new(0);
/// The pointer window (main thread) and the pixels per point it was drawn at.
static WIN: Mutex<Option<(crate::mac::Layer, f64)>> = Mutex::new(None);
static X: AtomicI32 = AtomicI32::new(i32::MIN);
static Y: AtomicI32 = AtomicI32::new(i32::MIN);
static VISIBLE: AtomicBool = AtomicBool::new(false);
pub static LAST_MOVE: AtomicU64 = AtomicU64::new(0);
/// Where the arrow's tip sits inside the sprite.
static HOT: AtomicI32 = AtomicI32::new(2);

const ORANGE: [f32; 3] = [255.0, 90.0, 31.0];
const WHITE: [f32; 3] = [255.0, 255.0, 255.0];
const PILL: [u8; 3] = [0x11, 0x12, 0x14];


pub fn pos() -> Option<POINT> {
    let x = X.load(Ordering::SeqCst);
    if x == i32::MIN || !VISIBLE.load(Ordering::SeqCst) { None } else { Some(POINT { x, y: Y.load(Ordering::SeqCst) }) }
}

/// Puts the tip of the pointer at (x, y) and shows it.
pub fn move_to(x: f64, y: f64) {
    if HWND_CUR.load(Ordering::SeqCst) == 0 { return; }
    let (xi, yi) = (x.round() as i32, y.round() as i32);
    X.store(xi, Ordering::SeqCst);
    Y.store(yi, Ordering::SeqCst);
    LAST_MOVE.store(crate::input::now_ms(), Ordering::SeqCst);
    VISIBLE.store(true, Ordering::SeqCst);
    crate::mac::later(move || if let Ok(g) = WIN.lock() && let Some((w, k)) = g.as_ref() && VISIBLE.load(Ordering::SeqCst) {
        let hot = HOT.load(Ordering::SeqCst) as f64 / k; w.move_to(x - hot, y - hot);
    });
}

pub fn hide() {
    if HWND_CUR.load(Ordering::SeqCst) == 0 || !VISIBLE.swap(false, Ordering::SeqCst) { return; }
    crate::mac::later(|| if let Ok(g) = WIN.lock() && let Some((w, _)) = g.as_ref() { w.hide(); });
}

pub fn raise() {
    if HWND_CUR.load(Ordering::SeqCst) != 0 && VISIBLE.load(Ordering::SeqCst) {
        crate::mac::later(|| if let Ok(g) = WIN.lock() && let Some((w, _)) = g.as_ref() { w.raise(); });
    }
}

// ---- drawing ---------------------------------------------------------------------------

fn seg_dist(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((px - a.0) * dx + (py - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    ((px - a.0 - t * dx).powi(2) + (py - a.1 - t * dy).powi(2)).sqrt()
}

fn inside(px: f32, py: f32, poly: &[(f32, f32)]) -> bool {
    let mut c = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.1 > py) != (b.1 > py) && px < (b.0 - a.0) * (py - a.1) / (b.1 - a.1) + a.0 { c = !c; }
        j = i;
    }
    c
}

fn edge(px: f32, py: f32, poly: &[(f32, f32)]) -> f32 {
    (0..poly.len()).map(|i| seg_dist(px, py, poly[i], poly[(i + 1) % poly.len()])).fold(f32::MAX, f32::min)
}

/// Premultiplied BGRA pixels of the arrow and its tag, plus the sprite size.
unsafe fn render(scale: f32) -> (Vec<u8>, i32, i32, i32) {
    unsafe {
        let hot = (3.0 * scale).round() as i32;
        // classic pointer outline, tip at the origin
        let base = [(0.0, 0.0), (0.0, 17.5), (4.3, 13.6), (7.2, 20.0), (10.0, 18.8), (7.2, 12.6), (12.8, 12.6)];
        let k = 1.45 * scale;
        let poly: Vec<(f32, f32)> = base.iter().map(|(x, y)| (hot as f32 + x * k, hot as f32 + y * k)).collect();

        // name tag text: white on the dark pill
        let px = (12.0 * scale).round() as i32;
        let (mw, mh, mask) = crate::mac::text_mask("Bellyflop", px);
        let (padx, pady) = ((7.0 * scale) as i32, (3.0 * scale) as i32);
        let tag_w = mw + padx * 2;
        let tag_h = mh + pady * 2;
        let tag_x = hot + (13.0 * scale) as i32;
        let tag_y = hot + (22.0 * scale) as i32;
        let w = tag_x + tag_w + (4.0 * scale) as i32;
        let h = tag_y + tag_h + (4.0 * scale) as i32;
        let mut text = vec![0u8; (w * h * 4) as usize];
        for p in text.chunks_exact_mut(4) { p[0] = PILL[2]; p[1] = PILL[1]; p[2] = PILL[0]; }
        for my in 0..mh { for mx in 0..mw {
            let (x, y) = (tag_x + padx + mx, tag_y + pady + my); if x >= w || y >= h { continue }
            let c = mask[(my * mw + mx) as usize] as f32 / 255.0; let i = ((y * w + x) * 4) as usize;
            for k in 0..3 { text[i + k] = (text[i + k] as f32 * (1.0 - c) + 255.0 * c) as u8; }
        } }

        let r = tag_h as f32 / 2.0;
        let border = 1.6 * scale;
        let shadow = 3.5 * scale;
        let mut out = vec![0u8; (w * h * 4) as usize];
        const SS: i32 = 4;
        for y in 0..h {
            for x in 0..w {
                // 4x4 samples per pixel for smooth edges
                let (mut a_or, mut a_wh, mut a_sh, mut a_tag) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
                for sy in 0..SS {
                    for sx in 0..SS {
                        let fx = x as f32 + (sx as f32 + 0.5) / SS as f32;
                        let fy = y as f32 + (sy as f32 + 0.5) / SS as f32;
                        let ins = inside(fx, fy, &poly);
                        let d = edge(fx, fy, &poly);
                        if ins && d >= border { a_or += 1.0; } else if ins || d < border * 0.45 { a_wh += 1.0; }
                        // soft shadow, nudged down-right
                        let (sxp, syp) = (fx - 1.2 * scale, fy - 1.8 * scale);
                        let sd = if inside(sxp, syp, &poly) { 0.0 } else { edge(sxp, syp, &poly) };
                        if sd < shadow { a_sh += 0.32 * (1.0 - sd / shadow); }
                        // rounded pill
                        let cx = fx.clamp(tag_x as f32 + r, (tag_x + tag_w) as f32 - r);
                        let cy = fy.clamp(tag_y as f32 + r, (tag_y + tag_h) as f32 - r);
                        if ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt() <= r { a_tag += 1.0; }
                    }
                }
                let n = (SS * SS) as f32;
                let (a_or, a_wh, a_sh, a_tag) = (a_or / n, a_wh / n, a_sh / n, a_tag / n);
                let i = ((y * w + x) * 4) as usize;
                // composite: shadow, then pill, then arrow (white border, orange body); premultiplied
                let mut c = [0.0f32; 3];
                let mut a = a_sh;
                let tc = [text[i + 2] as f32, text[i + 1] as f32, text[i] as f32];
                for k in 0..3 { c[k] = c[k] * (1.0 - a_tag) + tc[k] * a_tag; }
                a = a * (1.0 - a_tag) + a_tag;
                for k in 0..3 { c[k] = c[k] * (1.0 - a_wh) + WHITE[k] * a_wh; }
                a = a * (1.0 - a_wh) + a_wh;
                for k in 0..3 { c[k] = c[k] * (1.0 - a_or) + ORANGE[k] * a_or; }
                a = a * (1.0 - a_or) + a_or;
                out[i] = c[2].min(255.0) as u8;
                out[i + 1] = c[1].min(255.0) as u8;
                out[i + 2] = c[0].min(255.0) as u8;
                out[i + 3] = (a * 255.0).min(255.0) as u8;
            }
        }
        (out, w, h, hot)
    }
}

/// Creates the pointer window. Call on the main thread.
pub fn create(show_in_capture: bool) {
    let k = crate::mac::backing();
    let (px, w, h, hot) = unsafe { render(k as f32) };
    HOT.store(hot, Ordering::SeqCst);
    let win = crate::mac::Layer::new(show_in_capture);
    win.show(-10000.0, -10000.0, w, h, k, &px);
    win.hide();
    if let Ok(mut g) = WIN.lock() { *g = Some((win, k)); }
    HWND_CUR.store(1, Ordering::SeqCst);
}
