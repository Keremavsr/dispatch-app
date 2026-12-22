//! The window as the mac sees it: one Dispatch at a time, closing hides it while the agents go on, and the core brings it back.
use gpui_kit::*;
use objc2::{msg_send, runtime::AnyObject, class};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// The NSWindow of Dispatch.
static BOX: AtomicUsize = AtomicUsize::new(0);

/// Settings written before 0.2.0 may start Dispatch as Node (ELECTRON_RUN_AS_NODE) on one of the old scripts. Same as on Windows.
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
/// False when a Dispatch window is already there: this start hands its arguments over and the other one comes to the front.
pub fn first() -> bool {
    if std::env::var_os("DISPATCH_CORE_DATA").is_some() { return true }
    if !crate::core::live() { return true }
    let sock = crate::core::own_files().join("window.sock");
    if std::os::unix::net::UnixStream::connect(&sock).is_ok() { crate::core::hand_over(); return false }
    true
}

/// Runs on the main thread (GCD's main queue, which AppKit's run loop drains).
pub fn main_thread(f: impl FnOnce() + Send + 'static) {
    unsafe extern "C" { static _dispatch_main_q: u8; fn dispatch_async_f(q: *const u8, ctx: *mut std::ffi::c_void, work: extern "C" fn(*mut std::ffi::c_void)); }
    extern "C" fn run(ctx: *mut std::ffi::c_void) { let f = unsafe { Box::from_raw(ctx as *mut Box<dyn FnOnce()>) }; f(); }
    let b: Box<Box<dyn FnOnce()>> = Box::new(Box::new(f)); unsafe { dispatch_async_f(&raw const _dispatch_main_q, Box::into_raw(b).cast(), run); }
}
fn app() -> *mut AnyObject { unsafe { msg_send![class!(NSApplication), sharedApplication] } }
fn win() -> Option<*mut AnyObject> { let w = BOX.load(Relaxed); (w != 0).then_some(w as *mut AnyObject) }

pub fn begin(w: &mut Window, _: &mut App) {
    if let Ok(h) = HasWindowHandle::window_handle(w) && let RawWindowHandle::AppKit(h) = h.as_raw() {
        let view = h.ns_view.as_ptr() as *mut AnyObject; let nw: *mut AnyObject = unsafe { msg_send![view, window] }; BOX.store(nw as usize, Relaxed);
    }
}
pub fn show() { main_thread(|| unsafe {
    let a = app(); let _: () = msg_send![a, unhide: std::ptr::null_mut::<AnyObject>()];
    if let Some(w) = win() { let mini: bool = msg_send![w, isMiniaturized]; if mini { let _: () = msg_send![w, deminiaturize: std::ptr::null_mut::<AnyObject>()]; } let _: () = msg_send![w, makeKeyAndOrderFront: std::ptr::null_mut::<AnyObject>()]; }
    let _: () = msg_send![a, activateIgnoringOtherApps: true];
}) }
pub fn hide() { main_thread(|| unsafe { if let Some(w) = win() { let _: () = msg_send![w, orderOut: std::ptr::null_mut::<AnyObject>()]; } }) }
/// Whether anybody can see the window. Here it always counts as seen.
pub fn shown() -> bool { true }
/// A small sign on the Dock icon: talking, muted or deafened in a call. Empty takes it away. The Dock shows text, not a picture.
pub fn badge(_png: Vec<u8>, text: &str) {
    let t = text.chars().next().map(|c| c.to_string()).unwrap_or_default();
    main_thread(move || unsafe {
        let tile: *mut AnyObject = msg_send![app(), dockTile];
        let s = objc2_foundation::NSString::from_str(&t); let label: *const objc2_foundation::NSString = if t.is_empty() { std::ptr::null() } else { &*s };
        let _: () = msg_send![tile, setBadgeLabel: label];
    })
}
/// On the mac any window may come to the front when the user asked for it.
pub fn allow_front() {}
/// A picture of the Dispatch window as PNG, as it is on screen.
pub fn capture() -> Option<Vec<u8>> {
    let w = win()?; let n: isize = unsafe { msg_send![w, windowNumber] };
    let f = std::env::temp_dir().join(format!("dispatch-shot-{}.png", std::process::id()));
    let ok = std::process::Command::new("/usr/sbin/screencapture").args(["-x", "-o", &format!("-l{n}"), "-t", "png"]).arg(&f).status().ok()?.success();
    let b = ok.then(|| std::fs::read(&f).ok()).flatten(); let _ = std::fs::remove_file(&f); b
}
