//! The window as Windows sees it: one Dispatch at a time, closing hides it while the agents go on, and the core brings it back.
use gpui_kit::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use windows::{Win32::{Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND}, System::{Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx}, Threading::CreateMutexW}, UI::{Shell::{ITaskbarList3, SetCurrentProcessExplicitAppUserModelID, TaskbarList}, WindowsAndMessaging::{CreateIconFromResourceEx, DestroyIcon, LR_DEFAULTCOLOR, ASFW_ANY, AllowSetForegroundWindow, IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow}}}, core::{HSTRING, w}};

static BOX: AtomicIsize = AtomicIsize::new(0);
pub fn window() -> Option<HWND> { let w = BOX.load(Relaxed); (w != 0).then(|| HWND(w as *mut _)) }

/// Settings written before 0.2.0 may start "Dispatch.exe" as Node (ELECTRON_RUN_AS_NODE) on one of the old scripts: an agent's tool list
/// (mcp-<name>.cjs) or the ssh proxy helper (proxy-tunnel.cjs). Each is in this program now, so the same start runs its Rust part.
pub fn as_node() -> Option<i32> {
    std::env::var_os("ELECTRON_RUN_AS_NODE")?; let args: Vec<String> = std::env::args().skip(1).collect();
    let script = args.first().map(|a| a.replace('\\', "/").rsplit('/').next().unwrap_or("").to_lowercase()).unwrap_or_default();
    let now: Vec<String> = match script.as_str() {
        "proxy-tunnel.cjs" => std::iter::once("--proxy".to_string()).chain(args[1..].iter().cloned()).collect(),
        s => match s.strip_prefix("mcp-").and_then(|x| x.strip_suffix(".cjs")) {
            Some("comfy") => vec!["--mcp".into(), "comfyui".into()], Some("voice") => vec!["--mcp".into(), "voicestudio".into()],
            Some(id @ ("memory" | "servers" | "apps" | "blender")) => vec!["--mcp".into(), id.into()],
            _ => { eprintln!("Dispatch no longer runs JavaScript: {} is not one of its parts. Start the agent again from Dispatch.", args.first().map(String::as_str).unwrap_or("")); return Some(1) }
        },
    };
    let me = std::env::current_exe().ok()?;
    Some(std::process::Command::new(me).args(now).env_remove("ELECTRON_RUN_AS_NODE").status().ok().and_then(|s| s.code()).unwrap_or(1))
}
/// False when a Dispatch window is already there: the core of this start tells it to come to the front (with the file it got).
pub fn first() -> bool {
    // A test of the packaged app, on settings of its own, may run next to the real one.
    if std::env::var_os("DISPATCH_CORE_DATA").is_some() { return true }
    if !crate::core::live() { return true }
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(w!("com.dispatch.desktop"));
        let held = CreateMutexW(None, false, w!("Local\\DispatchWindow")); let there = GetLastError() == ERROR_ALREADY_EXISTS; std::mem::forget(held);
        if there { let _ = AllowSetForegroundWindow(ASFW_ANY); crate::core::hand_over(); }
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
/// A picture of the Dispatch window as PNG, as it is on screen (Bellyflop's test looks at it).
pub fn capture() -> Option<Vec<u8>> {
    use windows::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::GetWindowRect, Foundation::RECT};
    let w = window()?; unsafe {
        let mut r = RECT::default(); GetWindowRect(w, &mut r).ok()?; let (wd, ht) = (r.right - r.left, r.bottom - r.top); if wd <= 0 || ht <= 0 { return None }
        let screen = GetDC(None); let mem = CreateCompatibleDC(Some(screen)); let bmp = CreateCompatibleBitmap(screen, wd, ht); let old = SelectObject(mem, bmp.into());
        let ok = BitBlt(mem, 0, 0, wd, ht, Some(screen), r.left, r.top, SRCCOPY).is_ok();
        let mut info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: wd, biHeight: -ht, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut px = vec![0u8; (wd * ht * 4) as usize];
        let got = ok && GetDIBits(mem, bmp, 0, ht as u32, Some(px.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS) > 0;
        SelectObject(mem, old); let _ = DeleteObject(bmp.into()); let _ = DeleteDC(mem); ReleaseDC(None, screen);
        if !got { return None }
        for p in px.chunks_exact_mut(4) { p.swap(0, 2); p[3] = 255; }
        let img = image::RgbaImage::from_raw(wd as u32, ht as u32, px)?; let mut out = std::io::Cursor::new(vec![]); img.write_to(&mut out, image::ImageFormat::Png).ok()?; Some(out.into_inner())
    }
}
