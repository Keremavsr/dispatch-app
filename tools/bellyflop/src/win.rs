//! Windows: which one is in front, the list of open ones, bringing one forward, opening
//! apps, and the screenshot fallback.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR};

pub fn title(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn class(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn pid(h: HWND) -> u32 {
    let mut p = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
    p
}

pub fn exe(h: HWND) -> String {
    unsafe {
        let Ok(ph) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid(h)) else { return String::new() };
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(ph, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(ph);
        if !ok { return String::new(); }
        let full = String::from_utf16_lossy(&buf[..n as usize]);
        full.rsplit('\\').next().unwrap_or("").to_string()
    }
}

pub fn rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe { let _ = GetWindowRect(h, &mut r); }
    r
}

fn cloaked(h: HWND) -> bool {
    let mut v = 0u32;
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut v as *mut _ as *mut _, 4).is_ok() && v != 0 }
}

fn all_top() -> Vec<HWND> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        unsafe { (*(l.0 as *mut Vec<HWND>)).push(h); }
        BOOL(1)
    }
    let mut v: Vec<HWND> = vec![];
    unsafe { let _ = EnumWindows(Some(cb), LPARAM(&mut v as *mut _ as isize)); }
    v
}

/// Windows a person would call "open": visible, titled, not hidden by the shell.
pub fn listed() -> Vec<HWND> {
    let me = std::process::id();
    all_top().into_iter().filter(|h| unsafe {
        IsWindowVisible(*h).as_bool()
            && !title(*h).trim().is_empty()
            && GetWindow(*h, GW_OWNER).map(|o| o.0.is_null()).unwrap_or(true)
            && (GetWindowLongW(*h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0) == 0
            && !cloaked(*h)
            && pid(*h) != me
            && !matches!(class(*h).as_str(), "Progman" | "WorkerW")
    }).collect()
}

pub fn foreground() -> HWND { unsafe { GetForegroundWindow() } }

/// The foreground window plus popups above it from the same app (menus, dropdowns).
pub fn roots() -> Vec<HWND> {
    let fg = foreground();
    if fg.0.is_null() { return vec![]; }
    let fpid = pid(fg);
    let me = std::process::id();
    let mut out = vec![fg];
    for h in all_top() {
        if h == fg { break; }
        let vis = unsafe { IsWindowVisible(h).as_bool() };
        if !vis || cloaked(h) { continue; }
        let p = pid(h);
        if p == me { continue; }
        let c = class(h);
        if p == fpid || c == "#32768" {
            let r = rect(h);
            if r.right - r.left > 4 && r.bottom - r.top > 4 { out.push(h); }
        }
    }
    // popups are on top; read them first so the model sees the open menu early
    if out.len() > 1 { out.rotate_left(1); }
    out
}

pub fn header(h: HWND) -> String {
    let r = rect(h);
    let max = unsafe { IsZoomed(h).as_bool() };
    format!("Window \"{}\" ({}) {}x{}{}", title(h), exe(h), r.right - r.left, r.bottom - r.top, if max { " maximized" } else { "" })
}

/// True when the point shows window h (or one of its children), not a window lying on top of it.
pub fn shows(h: HWND, p: POINT) -> bool {
    unsafe {
        let w = WindowFromPoint(p);
        if w.0.is_null() { return false; }
        let root = GetAncestor(w, GA_ROOT);
        if root == h { return true; }
        // Bellyflop's own see-through layers (cursor, bar) do not hide anything
        let mut pid = 0u32;
        GetWindowThreadProcessId(root, Some(&mut pid));
        pid == std::process::id()
    }
}

/// A window parked outside every monitor (some apps and tools hide windows at -32000 without minimising them).
pub fn off_screen(h: HWND) -> bool {
    let r = rect(h);
    let vs = virtual_screen();
    r.right <= vs.left || r.left >= vs.right || r.bottom <= vs.top || r.top >= vs.bottom
}

/// Moves an off-screen window onto the monitor under the mouse, keeping its size where it fits.
pub fn bring_on_screen(h: HWND) -> bool {
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let mon = MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() { return false; }
        let wa = mi.rcWork;
        let r = rect(h);
        let w = (r.right - r.left).min(wa.right - wa.left).max(200);
        let ht = (r.bottom - r.top).min(wa.bottom - wa.top).max(150);
        let x = wa.left + ((wa.right - wa.left) - w) / 2;
        let y = wa.top + ((wa.bottom - wa.top) - ht) / 2;
        SetWindowPos(h, None, x, y, w, ht, SWP_NOZORDER | SWP_NOACTIVATE).is_ok()
    }
}

pub fn focus(h: HWND) -> bool {
    unsafe {
        if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
        let fg = GetForegroundWindow();
        let ft = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        let attached = ft != 0 && ft != me && AttachThreadInput(me, ft, true).as_bool();
        let _ = BringWindowToTop(h);
        let mut ok = SetForegroundWindow(h).as_bool();
        if attached { let _ = AttachThreadInput(me, ft, false); }
        if !ok {
            crate::input::nudge_alt();
            ok = SetForegroundWindow(h).as_bool();
        }
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(800) {
            if GetForegroundWindow() == h { return true; }
            std::thread::sleep(Duration::from_millis(30));
        }
        ok && GetForegroundWindow() == h
    }
}

/// Opens a file, URL, folder or program by name without any error dialog.
/// Returns false when Windows does not know the name.
pub fn shell_open(target: &str) -> bool {
    let file = HSTRING::from(target);
    let verb = HSTRING::from("open");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        let ok = ShellExecuteExW(&mut info).is_ok();
        if !info.hProcess.is_invalid() && !info.hProcess.0.is_null() { let _ = CloseHandle(info.hProcess); }
        ok
    }
}

/// PNG of a screen area, scaled so its longest side is at most `max`.
/// The screen inside r as raw 32-bit BGRA pixels, top row first.
pub fn grab(r: RECT) -> Result<(Vec<u8>, u32, u32), String> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 { return Err("empty area".into()); }
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        let _ = BitBlt(mem, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY | CAPTUREBLT);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        GetDIBits(mem, bmp, 0, h as u32, Some(buf.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        Ok((buf, w as u32, h as u32))
    }
}

pub fn capture(r: RECT, max: u32) -> Result<(Vec<u8>, u32, u32), String> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 { return Err("empty area".into()); }
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        let _ = BitBlt(mem, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY | CAPTUREBLT);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        GetDIBits(mem, bmp, 0, h as u32, Some(buf.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for px in buf.chunks_exact(4) { rgb.extend_from_slice(&[px[2], px[1], px[0]]); }
        let mut img = image::RgbImage::from_raw(w as u32, h as u32, rgb).ok_or("bad image")?;
        let long = w.max(h) as u32;
        if long > max {
            let k = max as f64 / long as f64;
            img = image::imageops::resize(&img, ((w as f64 * k) as u32).max(1), ((h as f64 * k) as u32).max(1), image::imageops::FilterType::Triangle);
        }
        let (ow, oh) = (img.width(), img.height());
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        Ok((out.into_inner(), ow, oh))
    }
}

pub fn virtual_screen() -> RECT {
    unsafe {
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        RECT { left: x, top: y, right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN), bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN) }
    }
}

/// The rectangle of the monitor that holds a point.
pub fn monitor_of(p: POINT) -> RECT {
    unsafe {
        let m = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(m, &mut mi).as_bool() { mi.rcMonitor } else { virtual_screen() }
    }
}
