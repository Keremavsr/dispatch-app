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
    // In the middle of an update the old version does not open: the new one does, as soon as it is there.
    if crate::core::installed().is_some() { crate::lang::load(); if crate::back::take_over::wait_instead(&crate::back::updater::folder(), &crate::lang::tr("Dispatch is being updated"), &crate::lang::tr("It opens by itself when the update is done.")) { return false } }
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(w!("com.dispatch.desktop"));
        let held = CreateMutexW(None, false, w!("Local\\DispatchWindow")); let there = GetLastError() == ERROR_ALREADY_EXISTS; std::mem::forget(held);
        if there { let _ = AllowSetForegroundWindow(ASFW_ANY); crate::core::hand_over(); }
        if !there && crate::core::installed().is_some() { std::thread::spawn(|| { let _ = shortcuts(); }); }
        !there
    }
}

/// A window of the tests: shown beside every screen and behind everything, without taking the keyboard. Windows would move one
/// that is only asked for there to the middle of the screen. It is in the taskbar; tools/drive.py brings it in when pressed.
pub fn aside(window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle}; use windows::Win32::UI::WindowsAndMessaging::{HWND_BOTTOM, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetWindowPos, ShowWindow};
    let Ok(h) = HasWindowHandle::window_handle(window) else { return }; let RawWindowHandle::Win32(h) = h.as_raw() else { return }; let h = h.hwnd.get();
    // From another thread, as the zoom does: the messages arrive between two of the app's own steps.
    std::thread::spawn(move || unsafe { let h = HWND(h as *mut _); let _ = SetWindowPos(h, Some(HWND_BOTTOM), -6000, 100, 1456, 908, SWP_NOACTIVATE); let _ = ShowWindow(h, SW_SHOWNOACTIVATE); let _ = SetWindowPos(h, Some(HWND_BOTTOM), -6000, 100, 1456, 908, SWP_NOACTIVATE); });
}

/// Windows takes a notification's icon and name from the Start menu shortcut that carries the app's id. An update keeps the
/// shortcuts it finds, and those of 0.2.0 point at DispatchCore.exe, which is gone: notifications came without our icon.
/// At every start the Start menu and desktop shortcuts point at this program again, and the Start menu one is made if missing.
fn shortcuts() -> windows::core::Result<()> {
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath}};
    let me = std::env::current_exe().map_err(|_| windows::core::Error::empty())?;
    let menu = std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Microsoft\\Windows\\Start Menu\\Programs\\Dispatch.lnk");
    let desk = unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) }.ok().map(|p| { let s = unsafe { p.to_string() }.unwrap_or_default(); unsafe { CoTaskMemFree(Some(p.0 as *const _)) }; std::path::PathBuf::from(s).join("Dispatch.lnk") });
    fix_links(&me, &[(Some(menu), true), (desk, false)])
}
/// Each shortcut that is there points at `me`; where `make` (the Start menu one) it also carries the app's id, and is made when missing.
fn fix_links(me: &std::path::Path, links: &[(Option<std::path::PathBuf>, bool)]) -> windows::core::Result<()> {
    use windows::{Win32::{Storage::EnhancedStorage::PKEY_AppUserModel_ID, System::Com::{CoTaskMemFree, IPersistFile, STGM_READWRITE}, UI::Shell::{IShellLinkW, PropertiesSystem::IPropertyStore, SHStrDupW, ShellLink}, System::{Com::StructuredStorage::{PROPVARIANT, PropVariantClear, PropVariantToStringAlloc}, Variant::VT_LPWSTR}}, core::{Interface, PCWSTR}};
    const ID: &str = "com.dispatch.desktop"; let dir = me.parent().map(|d| d.to_path_buf()).unwrap_or_default();
    unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
    for (lnk, make) in links {
        let make = *make; let Some(lnk) = lnk else { continue }; let there = lnk.is_file(); if !there && !make { continue }
        let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? }; let file: IPersistFile = link.cast()?; let path = HSTRING::from(lnk.as_os_str());
        if there {
            unsafe { file.Load(PCWSTR(path.as_ptr()), STGM_READWRITE)?; }
            let mut buf = [0u16; 1024]; unsafe { link.GetPath(&mut buf, std::ptr::null_mut(), 0)?; }
            let now = String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)]);
            let store: IPropertyStore = link.cast()?; let id = unsafe { store.GetValue(&PKEY_AppUserModel_ID).and_then(|mut v| { let s = PropVariantToStringAlloc(&v); let _ = PropVariantClear(&mut v); s }).map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as *const _)); s }) }.unwrap_or_default();
            if now.eq_ignore_ascii_case(&me.to_string_lossy()) && (!make || id == ID) { continue }
        }
        let exe = HSTRING::from(me.as_os_str());
        unsafe { link.SetPath(PCWSTR(exe.as_ptr()))?; link.SetIconLocation(PCWSTR(exe.as_ptr()), 0)?; link.SetWorkingDirectory(PCWSTR(HSTRING::from(dir.as_os_str()).as_ptr()))?; }
        if make { let store: IPropertyStore = link.cast()?; unsafe { let mut v = PROPVARIANT::default(); (*v.Anonymous.Anonymous).vt = VT_LPWSTR; (*v.Anonymous.Anonymous).Anonymous.pwszVal = SHStrDupW(&HSTRING::from(ID))?; let r = store.SetValue(&PKEY_AppUserModel_ID, &v); let _ = PropVariantClear(&mut v); r?; store.Commit()?; } }
        unsafe { file.Save(PCWSTR(path.as_ptr()), true)?; }
    }
    Ok(())
}
pub fn begin(win: &mut Window, _: &mut App) { if let Ok(h) = HasWindowHandle::window_handle(win) && let RawWindowHandle::Win32(h) = h.as_raw() { BOX.store(h.hwnd.get(), Relaxed); } }
// From another thread: Windows answers these calls with messages that the app handles between two of its own steps.
pub fn show() { if let Some(w) = window() { let w = w.0 as isize; std::thread::spawn(move || unsafe { let w = HWND(w as *mut _); let _ = ShowWindow(w, if IsIconic(w).as_bool() { SW_RESTORE } else { SW_SHOW }); let _ = SetForegroundWindow(w); }); } }
pub fn hide() { if let Some(w) = window() { let w = w.0 as isize; std::thread::spawn(move || unsafe { let _ = ShowWindow(HWND(w as *mut _), SW_HIDE); }); } }
/// Whether anybody can see the window: not in the tray, not minimised.
pub fn shown() -> bool { use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible; window().is_none_or(|w| unsafe { IsWindowVisible(w).as_bool() && !IsIconic(w).as_bool() }) }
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

#[cfg(test)] mod shortcut_repair {
    /// A shortcut left by 0.2.0 points at DispatchCore.exe, gone since: it is turned to this program, with the app's id.
    #[test] fn an_old_shortcut_points_at_this_program_again() {
        let dir = std::env::temp_dir().join(format!("dispatch-lnk-{}", std::process::id())); std::fs::create_dir_all(&dir).unwrap();
        let me = std::env::current_exe().unwrap(); let menu = dir.join("Dispatch.lnk"); let desk = dir.join("Desk.lnk"); let none = dir.join("None.lnk");
        let ps = |l: &std::path::Path, target: &str| std::process::Command::new("powershell").args(["-NoProfile", "-Command", &format!("$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $s.TargetPath='{target}'; $s.Save()", l.display())]).status().unwrap();
        ps(&menu, "C:\\nowhere\\DispatchCore.exe"); ps(&desk, "C:\\nowhere\\DispatchCore.exe");
        super::fix_links(&me, &[(Some(menu.clone()), true), (Some(desk.clone()), false), (Some(none.clone()), false)]).unwrap();
        let read = |l: &std::path::Path| String::from_utf8_lossy(&std::process::Command::new("powershell").args(["-NoProfile", "-Command", &format!("$f=(New-Object -ComObject Shell.Application).Namespace('{}').ParseName('{}'); (New-Object -ComObject WScript.Shell).CreateShortcut('{}').TargetPath; $f.ExtendedProperty('System.AppUserModel.ID')", dir.display(), l.file_name().unwrap().to_string_lossy(), l.display())]).output().unwrap().stdout).trim().to_string();
        let m = read(&menu); let d = read(&desk); let _ = std::fs::remove_dir_all(&dir);
        assert!(m.to_lowercase().starts_with(&me.to_string_lossy().to_lowercase()), "{m}"); assert!(m.ends_with("com.dispatch.desktop"), "{m}");
        assert!(d.to_lowercase().starts_with(&me.to_string_lossy().to_lowercase()), "{d}"); assert!(!none.exists());
    }
}