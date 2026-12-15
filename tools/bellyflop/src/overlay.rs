//! A click-through layer above every window: a frame around the element Bellyflop is about
//! to use, a short line saying what it does, a ring where it clicks, and a status chip.
//! The same thread runs the low-level hooks that notice when you take the mouse back.

use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::input::{LAST_USER_INPUT, TAG, TOOK_OVER, now_ms};

const KEY: COLORREF = COLORREF(0x00FF00FF); // magenta = see-through
const ACCENT: COLORREF = COLORREF(0x001F5AFF); // BGR of #FF5A1F
const INK: COLORREF = COLORREF(0x00FFFFFF);
const CHIP: COLORREF = COLORREF(0x00141211); // #111214
const WM_REDRAW: u32 = WM_APP + 1;

#[derive(Default)]
struct State {
    status: Option<String>,
    status_at: Option<Instant>,
    target: Option<(RECT, String)>,
    ring: Option<(POINT, Instant)>,
    stopped: Option<Instant>,
    origin: (i32, i32),
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static HWND_OVERLAY: AtomicIsize = AtomicIsize::new(0);
/// True while an action runs; your input only counts as taking over then.
pub static ACTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LAST_PT: Mutex<Option<POINT>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().unwrap();
    f(g.get_or_insert_with(State::default))
}

fn redraw() {
    let h = HWND_OVERLAY.load(Ordering::SeqCst);
    if h != 0 { unsafe { let _ = PostMessageW(Some(HWND(h as *mut _)), WM_REDRAW, WPARAM(0), LPARAM(0)); } }
}

pub fn status(text: &str) { with(|s| { s.status = Some(text.to_string()); s.status_at = Some(Instant::now()); s.stopped = None; }); redraw(); }
pub fn target(r: RECT, label: &str) { with(|s| s.target = Some((r, label.to_string()))); redraw(); }
pub fn ring(p: POINT) { with(|s| s.ring = Some((p, Instant::now()))); redraw(); }
pub fn clear_target() { with(|s| s.target = None); redraw(); }
pub fn stopped() { with(|s| { s.stopped = Some(Instant::now()); s.target = None; s.status = Some("Stopped. You have the controls.".into()); s.status_at = Some(Instant::now()); }); redraw(); }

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
            if m.dwExtraInfo != TAG {
                let mut moved_far = true;
                if w.0 as u32 == WM_MOUSEMOVE {
                    let mut last = LAST_PT.lock().unwrap();
                    moved_far = match *last { Some(p) => (p.x - m.pt.x).abs() + (p.y - m.pt.y).abs() > 3, None => false };
                    *last = Some(m.pt);
                }
                if moved_far {
                    LAST_USER_INPUT.store(now_ms(), Ordering::SeqCst);
                    if ACTING.load(Ordering::SeqCst) { TOOK_OVER.store(true, Ordering::SeqCst); }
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
            if k.dwExtraInfo != TAG && down {
                LAST_USER_INPUT.store(now_ms(), Ordering::SeqCst);
                if ACTING.load(Ordering::SeqCst) || k.vkCode == 0x1B { TOOK_OVER.store(ACTING.load(Ordering::SeqCst), Ordering::SeqCst); }
                if k.vkCode == 0x1B && ACTING.load(Ordering::SeqCst) {
                    // Esc stops the action and must not reach the app underneath
                    return LRESULT(1);
                }
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

unsafe fn run() {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("BellyflopOverlay");
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst.into(), lpszClassName: class, hCursor: HCURSOR::default(), ..Default::default() };
        RegisterClassW(&wc);
        let (vx, vy, vw, vh) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        with(|s| s.origin = (vx, vy));
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class, w!("Bellyflop"), WS_POPUP, vx, vy, vw, vh, None, None, Some(inst.into()), None,
        ).unwrap_or_default();
        if hwnd.0.is_null() { return; }
        let _ = SetLayeredWindowAttributes(hwnd, KEY, 255, LWA_COLORKEY);
        if std::env::var("BELLYFLOP_SHOW_IN_CAPTURE").is_err() {
            // keep the layer out of screenshots the model asks for
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        HWND_OVERLAY.store(hwnd.0 as isize, Ordering::SeqCst);
        crate::cursor::create(inst.into(), std::env::var("BELLYFLOP_SHOW_IN_CAPTURE").is_ok());
        let _ = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(inst.into()), 0);
        let _ = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), Some(inst.into()), 0);
        SetTimer(Some(hwnd), 1, 16, None);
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
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
                crate::cursor::raise();
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_TIMER => {
                let (busy, dirty) = with(|s| {
                    let mut dirty = false;
                    if let Some((_, t)) = s.ring { dirty = true; if t.elapsed() > Duration::from_millis(420) { s.ring = None; } }
                    if let Some(t) = s.stopped { if t.elapsed() > Duration::from_millis(2600) { s.stopped = None; s.status = None; dirty = true; } }
                    if s.stopped.is_none() && !ACTING.load(Ordering::SeqCst) {
                        if let Some(t) = s.status_at { if t.elapsed() > Duration::from_millis(2500) && s.status.is_some() { s.status = None; s.target = None; dirty = true; } }
                    }
                    // the pointer leaves a few seconds after the last step
                    if !ACTING.load(Ordering::SeqCst) && now_ms().saturating_sub(crate::cursor::LAST_MOVE.load(Ordering::SeqCst)) > 3500 { crate::cursor::hide(); }
                    if s.stopped.is_some() { crate::cursor::hide(); }
                    (s.ring.is_some(), dirty)
                });
                if dirty || busy { let _ = InvalidateRect(Some(hwnd), None, false); }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => { paint(hwnd); LRESULT(0) }
            WM_NCHITTEST => LRESULT(-1), // HTTRANSPARENT
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

fn font(px: i32, bold: bool) -> HFONT {
    unsafe {
        CreateFontW(-px, 0, 0, 0, if bold { 600 } else { 400 }, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, (DEFAULT_PITCH.0 | FF_SWISS.0) as u32, w!("Segoe UI Variable Text"))
    }
}

unsafe fn pill(dc: HDC, x: i32, y: i32, text: &str, px: i32, outline: bool) -> RECT {
    unsafe {
        let f = font(px, true);
        let old = SelectObject(dc, f.into());
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut m = RECT::default();
        DrawTextW(dc, &mut wide, &mut m, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        let pad_x = px * 3 / 4;
        let pad_y = px * 2 / 5;
        let r = RECT { left: x, top: y, right: x + (m.right - m.left) + pad_x * 2, bottom: y + (m.bottom - m.top) + pad_y * 2 };
        let brush = CreateSolidBrush(CHIP);
        let pen = CreatePen(PS_SOLID, if outline { 2 } else { 1 }, if outline { ACCENT } else { CHIP });
        let ob = SelectObject(dc, brush.into());
        let op = SelectObject(dc, pen.into());
        let rad = (r.bottom - r.top).min(24);
        let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, rad, rad);
        SelectObject(dc, ob);
        SelectObject(dc, op);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, INK);
        let mut tr = RECT { left: r.left + pad_x, top: r.top + pad_y, right: r.right - pad_x, bottom: r.bottom - pad_y };
        DrawTextW(dc, &mut wide, &mut tr, DT_SINGLELINE | DT_NOPREFIX | DT_LEFT | DT_TOP);
        SelectObject(dc, old);
        let _ = DeleteObject(f.into());
        r
    }
}

fn text_width(dc: HDC, text: &str, px: i32) -> i32 {
    unsafe {
        let f = font(px, true);
        let old = SelectObject(dc, f.into());
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut m = RECT::default();
        DrawTextW(dc, &mut wide, &mut m, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(dc, old);
        let _ = DeleteObject(f.into());
        (m.right - m.left) + px * 3 / 2
    }
}

unsafe fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut cr = RECT::default();
        let _ = GetClientRect(hwnd, &mut cr);
        let (w, h) = (cr.right, cr.bottom);
        let mem = CreateCompatibleDC(Some(dc));
        let bmp = CreateCompatibleBitmap(dc, w, h);
        let ob = SelectObject(mem, bmp.into());
        let key = CreateSolidBrush(KEY);
        FillRect(mem, &cr, key);
        let _ = DeleteObject(key.into());

        let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96) as i32;
        let px = 15 * dpi / 96;
        let (status, target, ring, origin) = with(|s| (s.status.clone(), s.target.clone(), s.ring, s.origin));
        let to_local = |x: i32, y: i32| (x - origin.0, y - origin.1);

        if let Some((r, label)) = target {
            let (l, t) = to_local(r.left, r.top);
            let (rr, b) = to_local(r.right, r.bottom);
            let pad = 4 * dpi / 96;
            let pen = CreatePen(PS_SOLID, 3 * dpi / 96, ACCENT);
            let op = SelectObject(mem, pen.into());
            let obr = SelectObject(mem, GetStockObject(NULL_BRUSH));
            let rad = 10 * dpi / 96;
            let _ = RoundRect(mem, l - pad, t - pad, rr + pad, b + pad, rad, rad);
            SelectObject(mem, op);
            SelectObject(mem, obr);
            let _ = DeleteObject(pen.into());
            if !label.is_empty() {
                let lh = px + px * 4 / 5 + 4;
                let gap = 8 * dpi / 96;
                let y = if t - pad - gap - lh > 0 { t - pad - gap - lh } else { b + pad + gap };
                let tw = text_width(mem, &label, px - 1);
                let x = (l - pad).min(w - tw - 8).max(4);
                pill(mem, x, y, &label, px - 1, false);
            }
        }

        if let Some((p, at)) = ring {
            let k = (at.elapsed().as_millis() as f32 / 420.0).min(1.0);
            let (cx, cy) = to_local(p.x, p.y);
            let rad = ((8.0 + 26.0 * k) * dpi as f32 / 96.0) as i32;
            let width = (((1.0 - k) * 4.0 + 1.0) * dpi as f32 / 96.0) as i32;
            let pen = CreatePen(PS_SOLID, width.max(1), ACCENT);
            let op = SelectObject(mem, pen.into());
            let obr = SelectObject(mem, GetStockObject(NULL_BRUSH));
            let _ = Ellipse(mem, cx - rad, cy - rad, cx + rad, cy + rad);
            SelectObject(mem, op);
            SelectObject(mem, obr);
            let _ = DeleteObject(pen.into());
        }

        if let Some(text) = status {
            let line = format!("Bellyflop  ·  {text}");
            // centered at the top of the primary monitor
            let pw = GetSystemMetrics(SM_CXSCREEN);
            let tw = text_width(mem, &line, px);
            let (x0, y0) = to_local(0, 0);
            pill(mem, x0 + (pw - tw) / 2, y0 + 14 * dpi / 96, &line, px, true);
        }

        let _ = BitBlt(dc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, ob);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        let _ = EndPaint(hwnd, &ps);
    }
}

#[allow(dead_code)]
pub fn hwnd() -> isize { HWND_OVERLAY.load(Ordering::SeqCst) }
#[allow(dead_code)]
const _UNUSED: PCWSTR = PCWSTR::null();
