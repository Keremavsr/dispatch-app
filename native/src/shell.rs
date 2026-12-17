//! The window as Windows sees it: one Dispatch at a time, closing hides it while the agents go on, and the core brings it back.
use gpui_kit::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use windows::{Win32::{Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND}, System::{Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx}, Threading::CreateMutexW}, UI::{Shell::{ITaskbarList3, SetCurrentProcessExplicitAppUserModelID, TaskbarList}, WindowsAndMessaging::{CreateIconFromResourceEx, DestroyIcon, LR_DEFAULTCOLOR, ASFW_ANY, AllowSetForegroundWindow, IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow}}}, core::{HSTRING, w}};

static BOX: AtomicIsize = AtomicIsize::new(0);
fn window() -> Option<HWND> { let w = BOX.load(Relaxed); (w != 0).then(|| HWND(w as *mut _)) }

/// Settings written before 0.2.0 may start "Dispatch.exe" as Node (a connection, a hook). The core can, so it gets the job.
pub fn as_node() -> Option<i32> {
    std::env::var_os("ELECTRON_RUN_AS_NODE")?; let dir = crate::core::installed()?;
    Some(std::process::Command::new(dir.join("DispatchCore.exe")).args(std::env::args_os().skip(1)).status().ok().and_then(|s| s.code()).unwrap_or(1))
}
/// False when a Dispatch window is already there: the core of this start tells it to come to the front (with the file it got).
pub fn first() -> bool {
    // A test of the packaged app, on settings of its own, may run next to the real one.
    if std::env::var_os("DISPATCH_CORE_DATA").is_some() { return true }
    if !crate::core::live() { return true }
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(w!("com.dispatch.desktop"));
        let held = CreateMutexW(None, false, w!("Local\\DispatchWindow")); let there = GetLastError() == ERROR_ALREADY_EXISTS; std::mem::forget(held);
        if there { let _ = AllowSetForegroundWindow(ASFW_ANY); if let Ok(c) = crate::core::Core::start(&crate::core::home(), &crate::core::home()) { let _ = c.wait(); } }
        !there
    }
}
pub fn begin(win: &mut Window, _: &mut App) { if let Ok(h) = HasWindowHandle::window_handle(win) && let RawWindowHandle::Win32(h) = h.as_raw() { BOX.store(h.hwnd.get(), Relaxed); } }
// From another thread: Windows answers these calls with messages that the app handles between two of its own steps.
pub fn show() { if let Some(w) = window() { let w = w.0 as isize; std::thread::spawn(move || unsafe { let w = HWND(w as *mut _); let _ = ShowWindow(w, if IsIconic(w).as_bool() { SW_RESTORE } else { SW_SHOW }); let _ = SetForegroundWindow(w); }); } }
pub fn hide() { if let Some(w) = window() { let w = w.0 as isize; std::thread::spawn(move || unsafe { let _ = ShowWindow(HWND(w as *mut _), SW_HIDE); }); } }
/// A small sign on the button in the taskbar: talking, muted or deafened in a call. Empty takes it away.
pub fn badge(png: Vec<u8>, text: &str) {
    let Some(w) = window() else { return }; let w = w.0 as isize; let text = HSTRING::from(text);
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); let Ok(bar) = CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) else { return };
        let icon = (!png.is_empty()).then(|| CreateIconFromResourceEx(&png, true, 0x0003_0000, 16, 16, LR_DEFAULTCOLOR).ok()).flatten(); let _ = bar.HrInit(); let _ = bar.SetOverlayIcon(HWND(w as *mut _), icon.unwrap_or_default(), &text); if let Some(i) = icon { let _ = DestroyIcon(i); }
    });
}
/// A window the core opens next (a file picker) may come to the front.
pub fn allow_front() { unsafe { let _ = AllowSetForegroundWindow(ASFW_ANY); } }
