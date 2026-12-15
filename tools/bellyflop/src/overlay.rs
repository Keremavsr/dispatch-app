//! What Bellyflop shows on screen, drawn with soft (anti-aliased) edges on per-pixel-alpha layers:
//! a status pill at the top that stays for the whole job (what it does, then "Thinking…" between
//! steps, so it never blinks away and back), a frame that glides to the element it is about to use
//! with a small label, and a ring where it clicks. Everything fades and glides; nothing pops.
//! The same thread runs the low-level hooks that notice when you take the mouse back.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::input::{LAST_USER_INPUT, TAG, TOOK_OVER, now_ms};

const ACCENT: [f32; 3] = [255.0, 106.0, 43.0]; // #FF6A2B
const GLASS: [f32; 3] = [16.0, 16.0, 20.0];
const WHITE: [f32; 3] = [255.0, 255.0, 255.0];
const WM_REDRAW: u32 = WM_APP + 1;
/// After the last step the pill says "Thinking…" (the agent is deciding), and leaves once the job is clearly over.
const THINK_AFTER: Duration = Duration::from_millis(900);
/// A helper job's Bellyflop lives only as long as the job, so its pill stays until the job ends (the process exits);
/// an agent that keeps Bellyflop open lets the pill go after a long quiet spell, when it is clearly done.
fn idle_hide() -> Duration { if std::env::var_os("BELLYFLOP_INNER").is_some() { Duration::from_secs(600) } else { Duration::from_secs(45) } }

#[derive(Default)]
struct State {
    status: Option<String>,
    status_at: Option<Instant>,
    target: Option<(RECT, String)>,
    ring: Option<(POINT, Instant)>,
    stopped: Option<Instant>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static HWND_OVERLAY: AtomicIsize = AtomicIsize::new(0);
/// True while an action runs; your input only counts as taking over then.
pub static ACTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Bellyflop is waiting for the user to let go of the mouse and keyboard before it carries on.
pub static WAITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The user pressed Esc during a step or a wait: the only thing that ends the job.
pub static ESC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The touch setting for the hooks (0 pause, 1 keep going, 2 stop), set at every step.
pub static TOUCH: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// the push-to-talk key of live mode; holding it does not count as the user taking over
pub static TALK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0xA3);
/// Keys held down right now: a held key (push to talk in a voice chat) repeats, and only its first press counts.
static HELD: Mutex<[bool; 256]> = Mutex::new([false; 256]);
/// The close button on the pill (screen pixels), while the pill is on screen. A click there ends the job.
static CLOSE_AT: Mutex<Option<RECT>> = Mutex::new(None);
static SWALLOW_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The user closed the pill: the agent's next step answers STOPPED.
pub static CLOSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn on_close(p: POINT) -> bool {
    CLOSE_AT.lock().ok().and_then(|g| *g).map(|r| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom).unwrap_or(false)
}
static LAST_PT: Mutex<Option<POINT>> = Mutex::new(None);
/// What made the last step stop (for the log), set by the hooks.
pub static TOOK_OVER_WHY: Mutex<Option<String>> = Mutex::new(None);
fn took_over(why: String) {
    if ACTING.load(Ordering::SeqCst) {
        TOOK_OVER.store(true, Ordering::SeqCst);
        if let Ok(mut g) = TOOK_OVER_WHY.try_lock() { if g.is_none() { *g = Some(why); } }
    }
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().unwrap();
    f(g.get_or_insert_with(State::default))
}

fn redraw() {
    let h = HWND_OVERLAY.load(Ordering::SeqCst);
    if h != 0 { unsafe { let _ = PostMessageW(Some(HWND(h as *mut _)), WM_REDRAW, WPARAM(0), LPARAM(0)); } }
}

pub fn status(text: &str) { crate::settings::report(text); with(|s| { s.status = Some(text.to_string()); s.status_at = Some(Instant::now()); s.stopped = None; }); redraw(); }
pub fn target(r: RECT, label: &str) { with(|s| s.target = Some((r, label.to_string()))); redraw(); }
pub fn ring(p: POINT) { with(|s| s.ring = Some((p, Instant::now()))); redraw(); }
pub fn clear_target() { with(|s| s.target = None); redraw(); }
pub fn stopped() { crate::settings::report("Stopped. You have the controls."); with(|s| { s.stopped = Some(Instant::now()); s.target = None; s.status = Some("Stopped. You have the controls.".into()); s.status_at = Some(Instant::now()); }); redraw(); }

pub fn start() {
    std::thread::spawn(|| unsafe { run() });
    for _ in 0..100 {
        if HWND_OVERLAY.load(Ordering::SeqCst) != 0 { break; }
        std::thread::sleep(Duration::from_millis(10));
    }
}

unsafe extern "system" fn mouse_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 {
            let m = &*(l.0 as *const windows::Win32::UI::WindowsAndMessaging::MSLLHOOKSTRUCT);
            // Input another program sends (a browser starting, remote control, another tool) is never the user's
            // hand: only real mouse and keyboard input counts as taking the controls back.
            let injected = m.flags & 0x1 != 0; // LLMHF_INJECTED
            // a click on the pill's close button ends the job (the click does not reach the app underneath)
            if !injected && m.dwExtraInfo != TAG {
                if w.0 as u32 == WM_LBUTTONDOWN && on_close(m.pt) {
                    CLOSED.store(true, Ordering::SeqCst);
                    ESC.store(true, Ordering::SeqCst);
                    if ACTING.load(Ordering::SeqCst) { TOOK_OVER.store(true, Ordering::SeqCst); }
                    SWALLOW_UP.store(true, Ordering::SeqCst);
                    crate::settings::report("");
                    with(|s| { s.status = None; s.target = None; s.stopped = None; });
                    redraw();
                    return LRESULT(1);
                }
                if w.0 as u32 == WM_LBUTTONUP && SWALLOW_UP.swap(false, Ordering::SeqCst) { return LRESULT(1); }
            }
            // the side buttons are push to talk in voice chats, not taking over; with "keep going" no mouse input counts
            let side = matches!(w.0 as u32, 0x20B | 0x20C);
            if m.dwExtraInfo != TAG && !injected && !side && TOUCH.load(Ordering::SeqCst) != 1 {
                let mut moved_far = true;
                if w.0 as u32 == WM_MOUSEMOVE {
                    let mut last = LAST_PT.lock().unwrap();
                    // a hand resting on the mouse jitters a few pixels: that is not taking over
                    moved_far = match *last { Some(p) => (p.x - m.pt.x).abs() + (p.y - m.pt.y).abs() > 8, None => false };
                    if moved_far || last.is_none() { *last = Some(m.pt); }
                }
                if moved_far {
                    LAST_USER_INPUT.store(now_ms(), Ordering::SeqCst);
                    took_over(format!("mouse message 0x{:x} at {},{}", w.0, m.pt.x, m.pt.y));
                }
            } else {
                *LAST_PT.lock().unwrap() = Some(m.pt);
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

unsafe extern "system" fn key_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 {
            let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
            let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            // a modifier on its own (Right Ctrl held to talk in live mode, Ctrl+Alt+B) is not taking the controls back
            let modifier = matches!(k.vkCode, 0x10..=0x12 | 0xA0..=0xA5 | 0x5B | 0x5C) || k.vkCode == TALK.load(Ordering::SeqCst);
            let injected = k.flags.0 & 0x10 != 0; // LLKHF_INJECTED
            let fresh = {
                let mut held = HELD.lock().unwrap();
                let i = (k.vkCode & 0xFF) as usize;
                let was = held[i];
                held[i] = down;
                down && !was
            };
            let counts = k.vkCode == 0x1B || TOUCH.load(Ordering::SeqCst) != 1;
            if k.dwExtraInfo != TAG && fresh && !modifier && !injected && counts {
                LAST_USER_INPUT.store(now_ms(), Ordering::SeqCst);
                took_over(format!("key 0x{:x}", k.vkCode));
                if k.vkCode == 0x1B && (ACTING.load(Ordering::SeqCst) || WAITING.load(Ordering::SeqCst)) {
                    ESC.store(true, Ordering::SeqCst);
                    // Esc stops the action and must not reach the app underneath
                    return LRESULT(1);
                }
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

// ---------- drawing: a small premultiplied BGRA canvas with signed-distance shapes ----------

struct Canvas { w: i32, h: i32, p: Vec<u8> }

fn clamp01(v: f32) -> f32 { v.clamp(0.0, 1.0) }

impl Canvas {
    fn new(w: i32, h: i32) -> Self { Canvas { w: w.max(1), h: h.max(1), p: vec![0; (w.max(1) * h.max(1) * 4) as usize] } }
    #[inline]
    fn put(&mut self, x: i32, y: i32, c: [f32; 3], a: f32) {
        if a <= 0.002 || x < 0 || y < 0 || x >= self.w || y >= self.h { return; }
        let a = a.min(1.0);
        let i = ((y * self.w + x) * 4) as usize;
        let d = &mut self.p[i..i + 4];
        let inv = 1.0 - a;
        d[0] = (c[2] * a + d[0] as f32 * inv).round() as u8;
        d[1] = (c[1] * a + d[1] as f32 * inv).round() as u8;
        d[2] = (c[0] * a + d[2] as f32 * inv).round() as u8;
        d[3] = (255.0 * a + d[3] as f32 * inv).round() as u8;
    }
    fn span(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> (i32, i32, i32, i32) {
        ((x0.floor() as i32).max(0), (y0.floor() as i32).max(0), (x1.ceil() as i32).min(self.w), (y1.ceil() as i32).min(self.h))
    }
    /// Rounded rectangle: fill coverage, stroke, or an outer glow, by its signed distance.
    fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: [f32; 3], a: f32, mode: Shape) {
        let (cx, cy, hw, hh) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
        let r = r.min(hw).min(hh).max(0.0);
        let grow = match mode { Shape::Glow(s) => s * 3.0, Shape::Stroke(t) => t, Shape::Fill => 1.0 };
        let (x0, y0, x1, y1) = self.span(x - grow - 1.0, y - grow - 1.0, x + w + grow + 1.0, y + h + grow + 1.0);
        for py in y0..y1 {
            for px in x0..x1 {
                let qx = (px as f32 + 0.5 - cx).abs() - hw + r;
                let qy = (py as f32 + 0.5 - cy).abs() - hh + r;
                let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
                let k = match mode {
                    Shape::Fill => clamp01(0.5 - d),
                    Shape::Stroke(t) => clamp01(t / 2.0 + 0.5 - d.abs()),
                    Shape::Glow(s) => if d <= 0.0 { 0.0 } else { (-(d / s).powi(2)).exp() * clamp01(d + 0.5) },
                };
                self.put(px, py, c, a * k);
            }
        }
    }
    /// A ring, or the part of it between two angles (radians, clockwise from the right).
    fn ring(&mut self, cx: f32, cy: f32, r: f32, t: f32, c: [f32; 3], a: f32, arc: Option<(f32, f32)>) {
        let (x0, y0, x1, y1) = self.span(cx - r - t - 1.0, cy - r - t - 1.0, cx + r + t + 1.0, cy + r + t + 1.0);
        for py in y0..y1 {
            for px in x0..x1 {
                let (dx, dy) = (px as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
                let mut k = clamp01(t / 2.0 + 0.5 - ((dx * dx + dy * dy).sqrt() - r).abs());
                if let Some((a0, len)) = arc {
                    let ang = (dy.atan2(dx) - a0).rem_euclid(std::f32::consts::TAU);
                    if ang > len { k = 0.0; } else { k *= clamp01(ang / 0.35).min(1.0); } // the tail fades
                }
                self.put(px, py, c, a * k);
            }
        }
    }
    /// Text from a coverage mask, kept inside [clip_l, clip_r).
    fn text(&mut self, m: &Mask, x: f32, y: f32, c: [f32; 3], a: f32, clip_l: i32, clip_r: i32) {
        if a <= 0.002 { return; }
        let (ox, oy) = (x.round() as i32, y.round() as i32);
        for my in 0..m.h { for mx in 0..m.w {
            let px = ox + mx;
            if px < clip_l || px >= clip_r { continue; }
            let cov = m.c[(my * m.w + mx) as usize] as f32 / 255.0;
            if cov > 0.0 { self.put(px, oy + my, c, a * cov); }
        } }
    }
    /// A soft light band that moves across text (drawn over it).
    fn sweep(&mut self, m: &Mask, x: f32, y: f32, at: f32, width: f32, a: f32) {
        let (ox, oy) = (x.round() as i32, y.round() as i32);
        for my in 0..m.h { for mx in 0..m.w {
            let cov = m.c[(my * m.w + mx) as usize] as f32 / 255.0;
            if cov <= 0.0 { continue; }
            let d = (mx as f32 - at) / width;
            self.put(ox + mx, oy + my, WHITE, a * cov * 0.55 * (-d * d).exp());
        } }
    }
    /// The icon, scaled and cut to a rounded square.
    fn icon(&mut self, x: f32, y: f32, size: f32, a: f32) {
        let Some(img) = icon_rgba() else { return };
        let (iw, ih) = (img.width() as f32, img.height() as f32);
        let r = size * 0.28;
        let (x0, y0, x1, y1) = self.span(x, y, x + size, y + size);
        for py in y0..y1 { for px in x0..x1 {
            let (u, v) = ((px as f32 + 0.5 - x) / size * iw, (py as f32 + 0.5 - y) / size * ih);
            let p = img.get_pixel((u as u32).min(img.width() - 1), (v as u32).min(img.height() - 1)).0;
            let qx = (px as f32 + 0.5 - x - size / 2.0).abs() - size / 2.0 + r;
            let qy = (py as f32 + 0.5 - y - size / 2.0).abs() - size / 2.0 + r;
            let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
            self.put(px, py, [p[0] as f32, p[1] as f32, p[2] as f32], a * (p[3] as f32 / 255.0) * clamp01(0.5 - d));
        } }
    }
}

#[derive(Clone, Copy)]
enum Shape { Fill, Stroke(f32), Glow(f32) }

fn icon_rgba() -> Option<&'static image::RgbaImage> {
    static ICON: std::sync::OnceLock<Option<image::RgbaImage>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| image::load_from_memory(include_bytes!("../assets/icon96.png")).ok().map(|i| i.to_rgba8())).as_ref()
}

/// Text coverage rendered by the system font renderer (grayscale anti-aliasing).
struct Mask { w: i32, h: i32, c: Vec<u8> }

unsafe fn render_text(text: &str, px: i32) -> Mask {
    unsafe {
        let font = CreateFontW(-px, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, (DEFAULT_PITCH.0 | FF_SWISS.0) as u32, w!("Segoe UI Variable Text"));
        let screen = GetDC(None);
        let mdc = CreateCompatibleDC(Some(screen));
        let of = SelectObject(mdc, font.into());
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut m = RECT::default();
        DrawTextW(mdc, &mut wide, &mut m, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        let (w, h) = ((m.right - m.left).max(1) + 2, (m.bottom - m.top).max(1));
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(mdc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
        let ob = SelectObject(mdc, dib.into());
        SetBkMode(mdc, TRANSPARENT);
        SetTextColor(mdc, COLORREF(0x00FFFFFF));
        let mut tr = RECT { left: 1, top: 0, right: w, bottom: h };
        DrawTextW(mdc, &mut wide, &mut tr, DT_SINGLELINE | DT_NOPREFIX | DT_LEFT | DT_TOP);
        let _ = GdiFlush();
        let raw = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
        let c = raw.chunks(4).map(|p| p[0].max(p[1]).max(p[2])).collect();
        SelectObject(mdc, ob);
        SelectObject(mdc, of);
        let _ = DeleteObject(dib.into());
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(mdc);
        ReleaseDC(None, screen);
        Mask { w, h, c }
    }
}

// ---------- layers ----------

struct Layer { hwnd: HWND, shown: bool, key: String, name: &'static str }

/// For checking the look without drawing on the screen: BELLYFLOP_OVERLAY_DUMP=<folder> saves each layer as a PNG instead.
fn dump_dir() -> Option<&'static str> {
    static D: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    D.get_or_init(|| std::env::var("BELLYFLOP_OVERLAY_DUMP").ok()).as_deref()
}

impl Layer {
    unsafe fn present(&mut self, x: i32, y: i32, c: &Canvas, key: String) {
        unsafe {
            if let Some(dir) = dump_dir() {
                let mut rgba = c.p.clone();
                for px in rgba.chunks_mut(4) { let a = px[3] as f32 / 255.0; let (b, r) = (px[0], px[2]); let un = |v: u8| if a > 0.0 { ((v as f32 / a).min(255.0)) as u8 } else { 0 }; px[0] = un(r); px[1] = un(px[1]); px[2] = un(b); }
                let _ = image::save_buffer(format!("{dir}/{}.png", self.name), &rgba, c.w as u32, c.h as u32, image::ColorType::Rgba8);
                self.shown = true;
                return;
            }
            if !self.shown { let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE); self.shown = true; }
            if key == self.key { return; } // nothing moved
            self.key = key;
            let screen = GetDC(None);
            let mdc = CreateCompatibleDC(Some(screen));
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: c.w, biHeight: -c.h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let dib = CreateDIBSection(Some(mdc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
            if !bits.is_null() { std::ptr::copy_nonoverlapping(c.p.as_ptr(), bits as *mut u8, c.p.len()); }
            let ob = SelectObject(mdc, dib.into());
            let size = SIZE { cx: c.w, cy: c.h };
            let dst = POINT { x, y };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(self.hwnd, Some(screen), Some(&dst), Some(&size), Some(mdc), Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
            SelectObject(mdc, ob);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mdc);
            ReleaseDC(None, screen);
        }
    }
    unsafe fn hide(&mut self) {
        if self.shown { unsafe { let _ = ShowWindow(self.hwnd, SW_HIDE); } self.shown = false; self.key.clear(); }
    }
    unsafe fn raise(&self) {
        if self.shown { unsafe { let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE); } }
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Mode { Act, Think, Stop }

struct View {
    scale: f32,
    chip: Layer, frame: Layer, label: Layer, ring: Layer,
    texts: HashMap<(String, i32), Mask>,
    // pill
    chip_a: f32, chip_w: f32, shown: String, prev: String, changed: Instant, mode: Mode,
    // frame and its label
    frame_a: f32, fr: [f32; 4], label_text: String,
    born: Instant,
}

thread_local! { static VIEW: RefCell<Option<View>> = const { RefCell::new(None) }; }

fn approach(v: &mut f32, to: f32, k: f32) -> bool {
    let d = to - *v;
    if d.abs() < 0.004 { *v = to; return false; }
    *v += d * k;
    true
}

fn short(t: &str, n: usize) -> String { if t.chars().count() <= n { t.to_string() } else { format!("{}…", t.chars().take(n - 1).collect::<String>()) } }

impl View {
    fn mask(&mut self, text: &str, px: i32) -> &Mask {
        if self.texts.len() > 48 { self.texts.clear(); }
        self.texts.entry((text.to_string(), px)).or_insert_with(|| unsafe { render_text(text, px) })
    }

    /// One frame. Returns true while something still moves.
    unsafe fn tick(&mut self) -> bool {
        unsafe {
            let s = self.scale;
            let now = Instant::now();
            let acting = ACTING.load(Ordering::SeqCst);
            let (status, target, ring) = with(|st| {
                if let Some(t) = st.stopped { if t.elapsed() > Duration::from_millis(2600) { st.stopped = None; st.status = None; } }
                if st.stopped.is_none() && !acting {
                    if let Some(t) = st.status_at { if t.elapsed() > idle_hide() { st.status = None; st.target = None; } }
                }
                if let Some((_, t)) = st.ring { if t.elapsed() > Duration::from_millis(520) { st.ring = None; } }
                // the pointer leaves a few seconds after the last step
                if !acting && now_ms().saturating_sub(crate::cursor::LAST_MOVE.load(Ordering::SeqCst)) > 3500 { crate::cursor::hide(); }
                if st.stopped.is_some() { crate::cursor::hide(); }
                let text = st.status.clone().map(|t| {
                    if st.stopped.is_some() { (t, Mode::Stop) }
                    else if !acting && st.status_at.map(|a| a.elapsed() > THINK_AFTER).unwrap_or(false) { ("Thinking…".to_string(), Mode::Think) }
                    else { (t, Mode::Act) }
                });
                (text, st.target.clone(), st.ring)
            });
            let mut moving = false;

            // ---- the pill ----
            if let Some((t, mode)) = &status {
                let t = short(t, 64);
                if t != self.shown { self.prev = std::mem::replace(&mut self.shown, t); self.changed = now; }
                self.mode = *mode;
            }
            // only the Bellyflop that acted last draws; Dispatch's live strip, when open, owns the top of the screen
            let mine = crate::settings::screen_is_mine();
            if !mine { crate::cursor::hide(); }
            let show_chip = status.is_some() && mine && !crate::settings::live_strip_on();
            moving |= approach(&mut self.chip_a, if show_chip { 1.0 } else { 0.0 }, if show_chip { 0.24 } else { 0.14 });
            if self.chip_a > 0.01 {
                let px = (13.5 * s).round() as i32;
                let tw = { let shown = self.shown.clone(); self.mask(&shown, px).w as f32 };
                let (h, pad_l, icon, gap, ind, pad_r) = (38.0 * s, 7.0 * s, 24.0 * s, 10.0 * s, 22.0 * s, 12.0 * s);
                let want = pad_l + icon + gap + tw + gap + ind + pad_r - 6.0 * s;
                if self.chip_w < 1.0 { self.chip_w = want; }
                moving |= approach(&mut self.chip_w, want, 0.28);
                let m = 14.0 * s; // room for the shadow
                let (cw, ch) = ((self.chip_w + m * 2.0).ceil() as i32, (h + m * 2.0).ceil() as i32);
                let mut c = Canvas::new(cw, ch);
                let a = self.chip_a;
                c.rrect(m, m + 2.0 * s, self.chip_w, h, h / 2.0, [0.0, 0.0, 0.0], 0.45 * a, Shape::Glow(8.0 * s));
                c.rrect(m, m, self.chip_w, h, h / 2.0, GLASS, 0.92 * a, Shape::Fill);
                c.rrect(m + 0.5, m + 0.5, self.chip_w - 1.0, h - 1.0, h / 2.0, WHITE, 0.10 * a, Shape::Stroke(1.0));
                if self.mode == Mode::Stop { c.rrect(m + 0.5, m + 0.5, self.chip_w - 1.0, h - 1.0, h / 2.0, ACCENT, 0.55 * a, Shape::Stroke(1.2 * s)); }
                c.icon(m + pad_l, m + (h - icon) / 2.0, icon, a);
                // text: the new line slides in as the old one slides out
                let k = clamp01(self.changed.elapsed().as_millis() as f32 / 180.0);
                let ease = 1.0 - (1.0 - k).powi(3);
                let tx = m + pad_l + icon + gap;
                let (clip_l, clip_r) = (tx as i32, (m + self.chip_w - pad_r - ind) as i32);
                let ink = if self.mode == Mode::Think { 0.62 } else { 0.94 };
                let (shown, prev) = (self.shown.clone(), self.prev.clone());
                if k < 1.0 && !prev.is_empty() {
                    let pm = self.mask(&prev, px) as *const Mask;
                    c.text(&*pm, tx, m + (h - (*pm).h as f32) / 2.0 - 5.0 * s * ease, WHITE, 0.94 * a * (1.0 - ease), clip_l, clip_r);
                    moving = true;
                }
                let sm = self.mask(&shown, px) as *const Mask;
                if self.mode == Mode::Think {
                    let t = self.born.elapsed().as_secs_f32();
                    let band = ((t * 0.9) % 1.6 - 0.3) * (*sm).w as f32;
                    c.sweep(&*sm, tx, m + (h - (*sm).h as f32) / 2.0, band, 22.0 * s, a);
                }
                c.text(&*sm, tx, m + (h - (*sm).h as f32) / 2.0 + 5.0 * s * (1.0 - ease), WHITE, ink * a * ease.max(if prev.is_empty() { 1.0 } else { 0.0 }), clip_l, clip_r);
                // what it is doing, on the right: a turning arc while it acts, three soft dots while it thinks
                let (ix, iy) = (m + self.chip_w - pad_r - ind / 2.0, m + h / 2.0);
                let t = self.born.elapsed().as_secs_f32();
                let sw = GetSystemMetrics(SM_CXSCREEN);
                let y = (10.0 * s - m - (1.0 - a) * 10.0 * s) as i32;
                let (left, top) = ((sw - cw) / 2, y);
                let hit = RECT { left: left + (ix - ind) as i32, top: top + m as i32, right: left + (m + self.chip_w) as i32, bottom: top + (m + h) as i32 };
                if let Ok(mut g) = CLOSE_AT.lock() { *g = Some(hit); }
                let mut cur = POINT::default();
                let _ = GetCursorPos(&mut cur);
                let hover = cur.x >= left + m as i32 && cur.x < hit.right && cur.y >= hit.top && cur.y < hit.bottom;
                if hover {
                    // a round button with an ×: click it to end the job
                    let over = on_close(cur);
                    c.rrect(ix - 11.0 * s, iy - 11.0 * s, 22.0 * s, 22.0 * s, 11.0 * s, WHITE, if over { 0.16 } else { 0.08 } * a, Shape::Fill);
                    let xm = self.mask("\u{2715}", (12.0 * s).round() as i32) as *const Mask;
                    c.text(&*xm, ix - (*xm).w as f32 / 2.0, iy - (*xm).h as f32 / 2.0, WHITE, 0.9 * a, 0, i32::MAX);
                    moving = true;
                } else { match self.mode {
                    Mode::Act => { c.ring(ix, iy, 6.0 * s, 1.0 * s, WHITE, 0.12 * a, None); c.ring(ix, iy, 6.0 * s, 1.8 * s, ACCENT, a, Some(((t * 6.0) % std::f32::consts::TAU, 4.2))); moving = true; }
                    Mode::Think => { c.ring(ix, iy, 6.0 * s, 1.0 * s, WHITE, 0.10 * a, None); c.ring(ix, iy, 6.0 * s, 1.4 * s, WHITE, 0.55 * a, Some(((t * 2.6) % std::f32::consts::TAU, 1.6 + 0.9 * (t * 1.7).sin()))); moving = true; }
                    Mode::Stop => {}
                } }
                // centered at the top of the main screen; it drops in a little as it appears
                let key = format!("{}|{}|{}|{}|{}|{:.2}|{}", cw, y, self.shown, self.prev, self.mode as u8, a, if moving { self.born.elapsed().as_nanos() } else { 0 });
                let key = format!("{key}|{hover}");
                self.chip.present((sw - cw) / 2, y, &c, key);
            } else {
                self.chip.hide(); self.shown.clear(); self.prev.clear(); self.chip_w = 0.0;
                if let Ok(mut g) = CLOSE_AT.lock() { *g = None; }
            }

            // ---- the frame around the element, and its label ----
            if let Some((r, label)) = &target {
                let want = [r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32];
                if self.frame_a < 0.05 { let g = 10.0 * s; self.fr = [want[0] - g, want[1] - g, want[2] + g * 2.0, want[3] + g * 2.0]; }
                for i in 0..4 { moving |= approach(&mut self.fr[i], want[i], 0.3); }
                if !label.is_empty() { self.label_text = short(label, 48); }
            }
            moving |= approach(&mut self.frame_a, if target.is_some() && mine { 1.0 } else { 0.0 }, if target.is_some() { 0.25 } else { 0.18 });
            if self.frame_a > 0.01 {
                let a = self.frame_a;
                let [fx, fy, fw, fh] = self.fr;
                let (pad, m) = (4.0 * s, 16.0 * s);
                let (bx, by, bw, bh) = (fx - pad, fy - pad, fw + pad * 2.0, fh + pad * 2.0);
                let (cw, ch) = ((bw + m * 2.0).ceil() as i32, (bh + m * 2.0).ceil() as i32);
                let mut c = Canvas::new(cw, ch);
                let rad = 9.0 * s;
                c.rrect(m, m, bw, bh, rad, ACCENT, 0.30 * a, Shape::Glow(7.0 * s));
                c.rrect(m, m, bw, bh, rad, ACCENT, 0.05 * a, Shape::Fill);
                c.rrect(m, m, bw, bh, rad, ACCENT, 0.55 * a, Shape::Stroke(1.3 * s));
                // corner marks, a quiet nod to a heads-up display
                let (len, th, o) = ((14.0 * s).min(bw / 3.0).min(bh / 3.0), 2.4 * s, 3.0 * s);
                for (cx, cy, sx, sy) in [(m - o, m - o, 1.0, 1.0), (m + bw + o, m - o, -1.0, 1.0), (m - o, m + bh + o, 1.0, -1.0), (m + bw + o, m + bh + o, -1.0, -1.0)] {
                    let hx = if sx > 0.0 { cx } else { cx - len };
                    let vy = if sy > 0.0 { cy } else { cy - len };
                    c.rrect(hx, if sy > 0.0 { cy } else { cy - th }, len, th, th / 2.0, ACCENT, a, Shape::Fill);
                    c.rrect(if sx > 0.0 { cx } else { cx - th }, vy, th, len, th / 2.0, ACCENT, a, Shape::Fill);
                }
                let key = format!("{:.1}|{:.1}|{:.1}|{:.1}|{:.2}", fx, fy, fw, fh, a);
                self.frame.present((bx - m).round() as i32, (by - m).round() as i32, &c, key);

                self.label.hide();
            } else { self.frame.hide(); self.label.hide(); self.label_text.clear(); }

            // ---- the click ring ----
            if let Some((p, at)) = ring {
                let k = clamp01(at.elapsed().as_millis() as f32 / 520.0);
                let e = 1.0 - (1.0 - k).powi(3);
                let size = (90.0 * s).ceil() as i32;
                let mut c = Canvas::new(size, size);
                let o = size as f32 / 2.0;
                c.ring(o, o, (7.0 + 28.0 * e) * s, (2.6 * (1.0 - k) + 0.8) * s, ACCENT, 1.0 - k, None);
                let k2 = clamp01(k * 1.6 - 0.25);
                c.ring(o, o, (5.0 + 18.0 * k2) * s, 1.0 * s, WHITE, 0.5 * (1.0 - k2), None);
                self.ring.present(p.x - size / 2, p.y - size / 2, &c, format!("{:.3}", k));
                moving = true;
            } else { self.ring.hide(); }

            moving
        }
    }
}

unsafe fn layer(inst: HINSTANCE, class: windows::core::PCWSTR, capture: bool) -> HWND {
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class, w!("Bellyflop"), WS_POPUP, 0, 0, 1, 1, None, None, Some(inst), None,
        ).unwrap_or_default();
        // keep the layers out of screenshots the model asks for
        if !capture && !hwnd.0.is_null() { let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE); }
        hwnd
    }
}

unsafe fn run() {
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = w!("BellyflopOverlay");
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst, lpszClassName: class, hCursor: HCURSOR::default(), ..Default::default() };
        RegisterClassW(&wc);
        let capture = std::env::var("BELLYFLOP_SHOW_IN_CAPTURE").is_ok();
        let chip = layer(inst, class, capture);
        if chip.0.is_null() { return; }
        let scale = windows::Win32::UI::HiDpi::GetDpiForSystem().max(96) as f32 / 96.0;
        let mk = |h: HWND, name: &'static str| Layer { hwnd: h, shown: false, key: String::new(), name };
        let view = View {
            scale, chip: mk(chip, "chip"), frame: mk(layer(inst, class, capture), "frame"), label: mk(layer(inst, class, capture), "label"), ring: mk(layer(inst, class, capture), "ring"),
            texts: HashMap::new(), chip_a: 0.0, chip_w: 0.0, shown: String::new(), prev: String::new(), changed: Instant::now(), mode: Mode::Act,
            frame_a: 0.0, fr: [0.0; 4], label_text: String::new(), born: Instant::now(),
        };
        VIEW.with(|v| *v.borrow_mut() = Some(view));
        HWND_OVERLAY.store(chip.0 as isize, Ordering::SeqCst);
        crate::cursor::create(inst, capture);
        let _ = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(inst), 0);
        let _ = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), Some(inst), 0);
        SetTimer(Some(chip), 1, 16, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_REDRAW => {
                VIEW.with(|v| if let Some(v) = v.borrow_mut().as_mut() {
                    for layer in [&v.frame, &v.label, &v.ring, &v.chip] { layer.raise(); }
                    v.tick();
                });
                crate::cursor::raise();
                LRESULT(0)
            }
            WM_TIMER => {
                VIEW.with(|v| if let Some(v) = v.borrow_mut().as_mut() { v.tick(); });
                LRESULT(0)
            }
            WM_NCHITTEST => LRESULT(-1), // HTTRANSPARENT
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

#[allow(dead_code)]
pub fn hwnd() -> isize { HWND_OVERLAY.load(Ordering::SeqCst) }
