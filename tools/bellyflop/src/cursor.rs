//! Bellyflop's own pointer: an orange arrow with a name tag, drawn once with smooth edges
//! into a small per-pixel-alpha window and slid across the screen. Your own pointer stays
//! where you left it; the real one only visits the target for the instant of a click.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

static HWND_CUR: AtomicIsize = AtomicIsize::new(0);
static X: AtomicI32 = AtomicI32::new(i32::MIN);
static Y: AtomicI32 = AtomicI32::new(i32::MIN);
static VISIBLE: AtomicBool = AtomicBool::new(false);
pub static LAST_MOVE: AtomicU64 = AtomicU64::new(0);
/// Where the arrow's tip sits inside the sprite.
static HOT: AtomicI32 = AtomicI32::new(2);

const ORANGE: [f32; 3] = [255.0, 90.0, 31.0];
const WHITE: [f32; 3] = [255.0, 255.0, 255.0];
const PILL: [u8; 3] = [0x11, 0x12, 0x14];

fn hwnd() -> HWND { HWND(HWND_CUR.load(Ordering::SeqCst) as *mut _) }

pub fn pos() -> Option<POINT> {
    let x = X.load(Ordering::SeqCst);
    if x == i32::MIN || !VISIBLE.load(Ordering::SeqCst) { None } else { Some(POINT { x, y: Y.load(Ordering::SeqCst) }) }
}

/// Puts the tip of the pointer at (x, y) and shows it.
pub fn move_to(x: f64, y: f64) {
    let h = hwnd();
    if h.0.is_null() { return; }
    let (xi, yi) = (x.round() as i32, y.round() as i32);
    X.store(xi, Ordering::SeqCst);
    Y.store(yi, Ordering::SeqCst);
    LAST_MOVE.store(crate::input::now_ms(), Ordering::SeqCst);
    let hot = HOT.load(Ordering::SeqCst);
    let show = if VISIBLE.swap(true, Ordering::SeqCst) { SET_WINDOW_POS_FLAGS(0) } else { SWP_SHOWWINDOW };
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), xi - hot, yi - hot, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS | show);
    }
}

pub fn hide() {
    let h = hwnd();
    if h.0.is_null() || !VISIBLE.swap(false, Ordering::SeqCst) { return; }
    unsafe { let _ = ShowWindow(h, SW_HIDE); }
}

pub fn raise() {
    let h = hwnd();
    if !h.0.is_null() && VISIBLE.load(Ordering::SeqCst) {
        unsafe { let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS); }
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

        // name tag text, measured with the system font renderer
        let label: Vec<u16> = "Bellyflop".encode_utf16().collect();
        let px = (12.0 * scale).round() as i32;
        let font = CreateFontW(-px, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, (DEFAULT_PITCH.0 | FF_SWISS.0) as u32, w!("Segoe UI Variable Text"));
        let screen = GetDC(None);
        let mdc = CreateCompatibleDC(Some(screen));
        let of = SelectObject(mdc, font.into());
        let mut m = RECT::default();
        let mut tmp = label.clone();
        DrawTextW(mdc, &mut tmp, &mut m, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        let (padx, pady) = ((7.0 * scale) as i32, (3.0 * scale) as i32);
        let tag_w = (m.right - m.left) + padx * 2;
        let tag_h = (m.bottom - m.top) + pady * 2;
        let tag_x = hot + (13.0 * scale) as i32;
        let tag_y = hot + (22.0 * scale) as i32;
        let w = tag_x + tag_w + (4.0 * scale) as i32;
        let h = tag_y + tag_h + (4.0 * scale) as i32;

        // the tag: white text on the dark pill, drawn by GDI into an opaque bitmap
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(mdc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
        let ob = SelectObject(mdc, dib.into());
        let brush = CreateSolidBrush(COLORREF((PILL[2] as u32) << 16 | (PILL[1] as u32) << 8 | PILL[0] as u32));
        FillRect(mdc, &RECT { left: 0, top: 0, right: w, bottom: h }, brush);
        let _ = DeleteObject(brush.into());
        SetBkMode(mdc, TRANSPARENT);
        SetTextColor(mdc, COLORREF(0x00FFFFFF));
        let mut tr = RECT { left: tag_x + padx, top: tag_y + pady, right: tag_x + tag_w - padx, bottom: tag_y + tag_h - pady };
        let mut tmp = label.clone();
        DrawTextW(mdc, &mut tmp, &mut tr, DT_SINGLELINE | DT_NOPREFIX | DT_LEFT | DT_TOP);
        let _ = GdiFlush();
        let text = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
        SelectObject(mdc, ob);
        SelectObject(mdc, of);
        let _ = DeleteObject(dib.into());
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(mdc);
        ReleaseDC(None, screen);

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

unsafe extern "system" fn pointer_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { if m == WM_NCHITTEST { return LRESULT(-1); } DefWindowProcW(h, m, w, l) }
}

/// Creates the pointer window. Call on the overlay thread (it owns the message loop).
pub unsafe fn create(inst: HINSTANCE, show_in_capture: bool) {
    unsafe {
        let class = w!("BellyflopPointer");
        let wc = WNDCLASSW { lpfnWndProc: Some(pointer_proc), hInstance: inst, lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        let scale = windows::Win32::UI::HiDpi::GetDpiForSystem().max(96) as f32 / 96.0;
        let (px, w, h, hot) = render(scale);
        HOT.store(hot, Ordering::SeqCst);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class, w!("Bellyflop pointer"), WS_POPUP, 0, 0, w, h, None, None, Some(inst), None,
        ).unwrap_or_default();
        if hwnd.0.is_null() { return; }
        if !show_in_capture { let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE); }
        // upload the pixels once; moving the window later costs nothing
        let screen = GetDC(None);
        let mdc = CreateCompatibleDC(Some(screen));
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(mdc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len());
        let ob = SelectObject(mdc, dib.into());
        let size = SIZE { cx: w, cy: h };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let _ = UpdateLayeredWindow(hwnd, Some(screen), None, Some(&size), Some(mdc), Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
        SelectObject(mdc, ob);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mdc);
        ReleaseDC(None, screen);
        HWND_CUR.store(hwnd.0 as isize, Ordering::SeqCst);
    }
}
