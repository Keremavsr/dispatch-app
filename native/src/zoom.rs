//! Zoom: the size of everything in the window. The window is told that its screen has another density, which is how Windows itself
//! makes a program bigger, so text, pictures, terminals and the mouse all follow together.
use gpui_kit::*;
#[cfg(windows)] use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering::Relaxed};
#[cfg(windows)] use windows::Win32::{Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM}, UI::{HiDpi::GetDpiForWindow, Shell::{DefSubclassProc, SetWindowSubclass}, WindowsAndMessaging::{GetClientRect, GetWindowRect, IsZoomed, MINMAXINFO, SIZE_MAXIMIZED, SIZE_RESTORED, SendMessageW, WM_DPICHANGED, WM_GETMINMAXINFO, WM_SIZE}}};

pub const STEPS: [u32; 10] = [70, 80, 90, 100, 110, 120, 130, 150, 175, 200];
static NOW: AtomicU32 = AtomicU32::new(100);
static BOX: AtomicIsize = AtomicIsize::new(0);

/// In percent.
pub fn now() -> u32 { NOW.load(Relaxed) }
/// The next size up or down, or back to 100.
pub fn next(now: u32, dir: i32) -> u32 { if dir == 0 { return 100 } let at = STEPS.iter().position(|s| *s >= now).unwrap_or(STEPS.len() - 1); STEPS[if dir < 0 { at.saturating_sub(1) } else { (at + 1).min(STEPS.len() - 1) }] }
pub fn known(v: f64) -> u32 { let p = (v * 100.).round() as u32; if STEPS.contains(&p) { p } else { 100 } }

#[cfg(windows)]
unsafe extern "system" fn watch(w: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    let by = |v: u32| v * now() / 100;
    unsafe {
        if msg == WM_DPICHANGED { let d = by(wp.0 as u32 & 0xffff) as usize; return DefSubclassProc(w, msg, WPARAM(d | d << 16), lp) }
        let r = DefSubclassProc(w, msg, wp, lp);
        // The smallest window stays as small as at 100 %.
        if msg == WM_GETMINMAXINFO && now() != 100 { let d = GetDpiForWindow(w) as i32; let m = &mut *(lp.0 as *mut MINMAXINFO); m.ptMinTrackSize.x = 900 * d / 96; m.ptMinTrackSize.y = 600 * d / 96; } r
    }
}
/// Called once, when the window is made.
#[cfg(windows)]
pub fn begin(window: &mut Window, percent: u32) {
    let Ok(h) = HasWindowHandle::window_handle(window) else { return }; let RawWindowHandle::Win32(h) = h.as_raw() else { return }; BOX.store(h.hwnd.get(), Relaxed);
    unsafe { let _ = SetWindowSubclass(HWND(h.hwnd.get() as *mut _), Some(watch), 0xD15, 0); } // Told once the window has drawn itself: before that nobody is listening yet.
    if percent != 100 { NOW.store(percent, Relaxed); window.on_next_frame(move |_, _| set(percent)); }
}
#[cfg(windows)]
pub fn set(percent: u32) {
    NOW.store(percent, Relaxed); let w = BOX.load(Relaxed); if w == 0 { return }
    // From another thread, so the message arrives between two of the app's own steps and never inside one.
    std::thread::spawn(move || unsafe { let w = HWND(w as *mut _); let mut r = RECT::default(); let d = GetDpiForWindow(w) as usize; if d > 0 && GetWindowRect(w, &mut r).is_ok() { SendMessageW(w, WM_DPICHANGED, Some(WPARAM(d | d << 16)), Some(LPARAM(&r as *const _ as isize))); 
        // The window itself stays as large, so nobody would tell the app to lay itself out again.
        let mut c = RECT::default(); if GetClientRect(w, &mut c).is_ok() { let kind = if IsZoomed(w).as_bool() { SIZE_MAXIMIZED } else { SIZE_RESTORED }; SendMessageW(w, WM_SIZE, Some(WPARAM(kind as usize)), Some(LPARAM((c.right | c.bottom << 16) as isize))); } } });
}

/// On the mac gpui's window has no density of its own to change: the zoom applies to the pages (web views) only.
#[cfg(not(windows))]
pub fn begin(window: &mut Window, percent: u32) { NOW.store(percent, Relaxed); let _ = window; }
#[cfg(not(windows))]
pub fn set(percent: u32) { NOW.store(percent, Relaxed); }
#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn steps_like_the_old_app() { assert_eq!(next(100, 1), 110); assert_eq!(next(100, -1), 90); assert_eq!(next(200, 1), 200); assert_eq!(next(70, -1), 70); assert_eq!(next(150, 0), 100); assert_eq!(known(1.1), 110); assert_eq!(known(0.33), 100); }
}
