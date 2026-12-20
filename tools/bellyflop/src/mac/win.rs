//! Windows on the mac: which one is in front, the list of open ones, bringing one forward, opening apps, and the
//! screenshot fallback. A window is its number on screen (CGWindowID); its app is driven through Accessibility.
use std::time::{Duration, Instant};

use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;

use crate::mac::{Ax, CGPoint, CGSize, V};
use crate::plat::{HWND, POINT, RECT};

/// One window as the window server lists it, front to back.
#[derive(Clone, Debug, Default)]
pub struct Info { pub id: u32, pub pid: i32, pub owner: String, pub name: String, pub layer: i32, pub rect: RECT, pub alpha: f64 }

pub fn all(on_screen: bool) -> Vec<Info> {
    use core_graphics::window::*;
    let opts = if on_screen { kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements } else { kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements };
    let Some(list) = copy_window_info(opts, kCGNullWindowID) else { return vec![] };
    let mut out = vec![];
    for item in list.iter() {
        let d: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule(*item as _) };
        let num = |k: &str| d.find(CFString::new(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_f64()).unwrap_or(0.);
        let text = |k: &str| d.find(CFString::new(k)).and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default();
        let rect = d.find(CFString::new("kCGWindowBounds")).and_then(|v| v.downcast::<CFDictionary>()).map(|b| {
            let b: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule(b.as_concrete_TypeRef()) };
            let g = |k: &str| b.find(CFString::new(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_f64()).unwrap_or(0.);
            let (x, y, w, h) = (g("X"), g("Y"), g("Width"), g("Height"));
            RECT { left: x.round() as i32, top: y.round() as i32, right: (x + w).round() as i32, bottom: (y + h).round() as i32 }
        }).unwrap_or_default();
        out.push(Info { id: num("kCGWindowNumber") as u32, pid: num("kCGWindowOwnerPID") as i32, owner: text("kCGWindowOwnerName"), name: text("kCGWindowName"), layer: num("kCGWindowLayer") as i32, rect, alpha: d.find(CFString::new("kCGWindowAlpha")).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_f64()).unwrap_or(1.) });
    }
    out
}
fn info(h: HWND) -> Option<Info> { let id = h.id(); if id == 0 { return None } all(false).into_iter().find(|w| w.id == id) }

/// The Accessibility element of a window (its app's AXWindows, matched by number).
pub fn ax_window(h: HWND) -> Option<Ax> {
    let i = info(h)?; let app = Ax::app(i.pid);
    let wins = match app.get("AXWindows") { V::L(l) => l.iter().map(|w| w.ax()).collect::<Vec<_>>(), _ => vec![] };
    wins.iter().find(|w| w.window_id() == i.id).cloned().or_else(|| app.el("AXFocusedWindow").filter(|w| w.window_id() == i.id || w.window_id() == 0))
}
pub fn ax_app(h: HWND) -> Option<Ax> { info(h).map(|i| Ax::app(i.pid)) }

pub fn title(h: HWND) -> String {
    if let Some(w) = ax_window(h) { let t = w.get("AXTitle").s(); if !t.is_empty() { return t } }
    info(h).map(|i| if i.name.is_empty() { i.owner } else { i.name }).unwrap_or_default()
}
/// The kind of window: Chromium and Electron windows say so (they build their tree only once asked).
pub fn class(h: HWND) -> String {
    let p = pid(h); let path = exe_path(p as i32);
    if std::path::Path::new(&path).ancestors().any(|a| a.join("Frameworks").join("Electron Framework.framework").exists() || a.join("Frameworks").join("Google Chrome Framework.framework").exists() || a.join("Frameworks").join("Chromium Framework.framework").exists()) { "Chrome_WidgetWin_1".into() } else { "NSWindow".into() }
}
pub fn pid(h: HWND) -> u32 { info(h).map(|i| i.pid as u32).unwrap_or(0) }
fn exe_path(pid: i32) -> String {
    let mut buf = vec![0u8; 4096]; let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 { return String::new() } String::from_utf8_lossy(&buf[..n as usize]).into_owned()
}
/// The program's name, as the window server shows it ("Google Chrome", "TextEdit").
pub fn exe(h: HWND) -> String { info(h).map(|i| i.owner).unwrap_or_default() }
pub fn rect(h: HWND) -> RECT { info(h).map(|i| i.rect).unwrap_or_default() }

/// Windows a person would call "open": normal level, titled or sized like a window, not Bellyflop's own.
pub fn listed() -> Vec<HWND> {
    let me = std::process::id() as i32;
    all(true).into_iter().filter(|w| w.layer == 0 && w.pid != me && w.alpha > 0. && w.rect.right - w.rect.left > 60 && w.rect.bottom - w.rect.top > 40 && !matches!(w.owner.as_str(), "Window Server" | "Dock" | "SystemUIServer" | "Control Center" | "Notification Center"))
        .map(|w| HWND::of(w.id)).collect()
}

/// The window that has the keyboard: the focused app's focused window.
pub fn foreground() -> HWND {
    let sys = Ax::system();
    let Some(app) = sys.el("AXFocusedApplication") else { return listed().first().copied().unwrap_or_default() };
    let pid = app.pid();
    if let Some(w) = app.el("AXFocusedWindow").or_else(|| app.el("AXMainWindow")) { let id = w.window_id(); if id != 0 { return HWND::of(id) } }
    all(true).into_iter().find(|w| w.pid == pid && w.layer == 0).map(|w| HWND::of(w.id)).unwrap_or_default()
}

/// The window in front plus menus and popups above it from the same app.
pub fn roots() -> Vec<HWND> {
    let fg = foreground(); if fg.0.is_null() { return vec![] }
    let fpid = pid(fg) as i32; let mut out = vec![fg];
    for w in all(true) { if w.id == fg.id() { break } if w.pid == fpid && w.layer > 0 && w.rect.right - w.rect.left > 4 && w.rect.bottom - w.rect.top > 4 { out.push(HWND::of(w.id)); } }
    if out.len() > 1 { out.rotate_left(1); }
    out
}

pub fn header(h: HWND) -> String {
    let r = rect(h); let zoomed = ax_window(h).map(|w| w.get("AXFullScreen").b() == Some(true)).unwrap_or(false);
    format!("Window \"{}\" ({}) {}x{}{}", title(h), exe(h), r.right - r.left, r.bottom - r.top, if zoomed { " full screen" } else { "" })
}

/// True when the point shows window h, not a window lying on top of it (Bellyflop's own layers hide nothing).
pub fn shows(h: HWND, p: POINT) -> bool {
    let me = std::process::id() as i32;
    for w in all(true) {
        let r = w.rect; if p.x < r.left || p.x >= r.right || p.y < r.top || p.y >= r.bottom || w.alpha <= 0. { continue }
        if w.pid == me { continue }
        if w.layer > 0 && w.layer >= 1000 { continue } // the cursor and the screen's own layers
        return w.id == h.id() || (w.layer > 0 && w.pid as u32 == pid(h));
    }
    false
}

pub fn off_screen(h: HWND) -> bool { let r = rect(h); let vs = virtual_screen(); r.right <= vs.left || r.left >= vs.right || r.bottom <= vs.top || r.top >= vs.bottom }

/// Moves an off-screen window onto the screen under the mouse, keeping its size where it fits.
pub fn bring_on_screen(h: HWND) -> bool {
    let Some(w) = ax_window(h) else { return false };
    let wa = monitor_of(crate::input::cursor()); let r = rect(h);
    let (ww, hh) = ((r.right - r.left).min(wa.right - wa.left).max(200), (r.bottom - r.top).min(wa.bottom - wa.top).max(150));
    let (x, y) = (wa.left + ((wa.right - wa.left) - ww) / 2, wa.top + ((wa.bottom - wa.top) - hh) / 2);
    w.set_size("AXSize", CGSize { width: ww as f64, height: hh as f64 }); w.set_point("AXPosition", CGPoint { x: x as f64, y: y as f64 })
}

pub fn focus(h: HWND) -> bool {
    let Some(i) = info(h) else { return false };
    let app = Ax::app(i.pid);
    if let Some(w) = ax_window(h) { if w.get("AXMinimized").b() == Some(true) { w.set_bool("AXMinimized", false); } w.act("AXRaise"); w.set_bool("AXMain", true); }
    app.set_bool("AXFrontmost", true);
    unsafe {
        use objc2::{class, msg_send, runtime::AnyObject};
        let a: *mut AnyObject = msg_send![class!(NSRunningApplication), runningApplicationWithProcessIdentifier: i.pid];
        if !a.is_null() { let _: bool = msg_send![a, activateWithOptions: 2usize]; } // all windows of the app come forward
    }
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(800) { if foreground() == h { return true } std::thread::sleep(Duration::from_millis(30)); }
    foreground() == h
}

/// Opens a file, link, folder or app by name. False when the mac does not know it.
pub fn shell_open(target: &str) -> bool {
    let t = target.replace("ms-settings:", "x-apple.systempreferences:");
    let quiet = |c: &mut std::process::Command| c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
    if quiet(std::process::Command::new("/usr/bin/open").arg(&t)) { return true }
    if quiet(std::process::Command::new("/usr/bin/open").arg("-a").arg(&t)) { return true }
    // an app by part of its name: Spotlight knows every installed one
    let o = std::process::Command::new("/usr/bin/mdfind").arg(format!("kMDItemContentType == 'com.apple.application-bundle' && kMDItemDisplayName == '*{}*'cd", t.replace('\'', ""))).output();
    if let Some(app) = o.ok().and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(String::from)).filter(|l| !l.is_empty()) { return quiet(std::process::Command::new("/usr/bin/open").arg(app)) }
    false
}

/// A picture of the screen inside r (in points): screencapture, scaled to one pixel per point.
fn shoot(r: RECT) -> Result<image::RgbaImage, String> {
    let (w, h) = (r.right - r.left, r.bottom - r.top); if w <= 0 || h <= 0 { return Err("empty area".into()) }
    if let Some(e) = crate::mac::need_record() { return Err(e) }
    let f = std::env::temp_dir().join(format!("bellyflop-{}-{}.png", std::process::id(), crate::input::now_ms()));
    let ok = std::process::Command::new("/usr/sbin/screencapture").args(["-x", "-C", "-t", "png", &format!("-R{},{},{},{}", r.left, r.top, w, h)]).arg(&f).status().map(|s| s.success()).unwrap_or(false);
    let img = if ok { image::open(&f).map(|i| i.to_rgba8()).map_err(|e| e.to_string()) } else { Err("the screen could not be captured".into()) }; let _ = std::fs::remove_file(&f);
    let img = img?; if img.width() as i32 != w { Ok(image::imageops::resize(&img, w as u32, h as u32, image::imageops::FilterType::Triangle)) } else { Ok(img) }
}
/// The screen inside r as raw 32-bit BGRA pixels, top row first.
pub fn grab(r: RECT) -> Result<(Vec<u8>, u32, u32), String> {
    let img = shoot(r)?; let (w, h) = img.dimensions(); let mut px = img.into_raw(); for p in px.chunks_exact_mut(4) { p.swap(0, 2); } Ok((px, w, h))
}
/// PNG of a screen area, scaled so its longest side is at most `max`.
pub fn capture(r: RECT, max: u32) -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::DynamicImage::ImageRgba8(shoot(r)?).to_rgb8(); let (w, h) = img.dimensions(); let long = w.max(h);
    let img = if long > max { let k = max as f64 / long as f64; image::imageops::resize(&img, ((w as f64 * k) as u32).max(1), ((h as f64 * k) as u32).max(1), image::imageops::FilterType::Triangle) } else { img };
    let (ow, oh) = img.dimensions(); let mut out = std::io::Cursor::new(Vec::new()); img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?; Ok((out.into_inner(), ow, oh))
}

fn displays() -> Vec<RECT> {
    use core_graphics::display::CGDisplay;
    CGDisplay::active_displays().unwrap_or_default().into_iter().map(|d| { let b = CGDisplay::new(d).bounds(); RECT { left: b.origin.x as i32, top: b.origin.y as i32, right: (b.origin.x + b.size.width) as i32, bottom: (b.origin.y + b.size.height) as i32 } }).collect()
}
pub fn virtual_screen() -> RECT {
    displays().into_iter().reduce(|a, b| RECT { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }).unwrap_or(RECT { left: 0, top: 0, right: 1440, bottom: 900 })
}
/// The rectangle of the screen that holds a point.
pub fn monitor_of(p: POINT) -> RECT { let d = displays(); d.iter().find(|r| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom).or(d.first()).copied().unwrap_or_else(virtual_screen) }
