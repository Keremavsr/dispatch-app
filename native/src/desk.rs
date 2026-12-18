//! What the core needs from the desktop: file pickers, the clipboard, the tray, shortcuts that work in every app,
//! notifications, the recycle bin. The core asks over the `desk` channel and gets its answer as `desk:answer`.
use crate::core::Core;
use serde_json::{Value, json};
use std::{collections::HashMap, os::windows::ffi::OsStrExt as _, path::Path, sync::{Mutex, OnceLock, atomic::{AtomicIsize, Ordering::Relaxed}, mpsc}};
use windows::{Win32::{Foundation::*, System::{Com::*, DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*, Power::*, Ole::CF_UNICODETEXT, Threading::{REASON_CONTEXT, REASON_CONTEXT_0, POWER_REQUEST_CONTEXT_SIMPLE_STRING}}, UI::{Input::KeyboardAndMouse::*, Shell::{Common::COMDLG_FILTERSPEC, *}, WindowsAndMessaging::*}}, core::*};

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> { s.as_ref().encode_wide().chain([0]).collect() }
fn text<'a>(v: &'a Value, k: &str) -> &'a str { v[k].as_str().unwrap_or("") }
fn bytes(v: &Value, k: &str) -> Vec<u8> { use base64::Engine as _; base64::engine::general_purpose::STANDARD.decode(text(v, k)).unwrap_or_default() }

/// One request of the core. Nothing here may hold up the window, so everything runs on a thread of its own.
pub fn on(v: Value, core: Core) {
    let op = text(&v, "op").to_string();
    match op.as_str() { "key" | "keys-off" | "tray" => { let _ = helper(&core).send((v, core.clone())); wake(); return } _ => {} }
    std::thread::spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE); }
        let result = match op.as_str() {
            "pick" => pick(&v).map_or(Value::Null, |l| json!(l)), "question" => json!(question(text(&v, "text"), text(&v, "yes"))), "open" => open(text(&v, "target")).map_or(Value::Null, Value::from),
            "reveal" => { reveal(Path::new(text(&v, "target"))); Value::Null } "trash" => trash(Path::new(text(&v, "target"))).err().map_or(Value::Null, |e| json!(e.message())),
            "copy" => { let _ = copy(text(&v, "text")); Value::Null } "paste" => json!(paste().unwrap_or_default()), "awake" => { awake(v["on"] == json!(true)); Value::Null }
            "note" => { if let Err(e) = note(&v, &core) { eprintln!("notification: {e}"); } Value::Null } _ => Value::Null,
        };
        if let Some(id) = v["id"].as_str() && op != "note" { let _ = core.invoke("desk:answer", json!([id, result])); }
    });
}
fn tell(core: &Core, name: &str, value: Value) { let (core, name) = (core.clone(), name.to_string()); std::thread::spawn(move || { let _ = core.invoke("desk:event", json!([name, value])); }); }

// ── Files ──
fn item(path: &Path) -> Result<IShellItem> { let w = wide(path); unsafe { SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None) } }
fn path_of(i: &IShellItem) -> Option<String> { unsafe { let p = i.GetDisplayName(SIGDN_FILESYSPATH).ok()?; let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s } }
fn pick(v: &Value) -> Option<Vec<String>> {
    if let Some(f) = std::env::var_os("DISPATCH_NATIVE_PICK") { return Some(vec![f.to_string_lossy().into_owned()]) } // tests: the answer, without a window
    unsafe {
        let save = text(v, "mode") == "save";
        let d: IFileDialog = if save { CoCreateInstance::<_, IFileSaveDialog>(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?.cast().ok()? } else { CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?.cast().ok()? };
        let many = v["many"] == json!(true); let mut o = d.GetOptions().ok()? | FOS_FORCEFILESYSTEM; if v["folder"] == json!(true) { o |= FOS_PICKFOLDERS; } if many { o |= FOS_ALLOWMULTISELECT; } let _ = d.SetOptions(o);
        let (title, label) = (wide(text(v, "title")), wide(text(v, "button"))); if title.len() > 1 { let _ = d.SetTitle(PCWSTR(title.as_ptr())); } if label.len() > 1 { let _ = d.SetOkButtonLabel(PCWSTR(label.as_ptr())); }
        let kinds: Vec<(Vec<u16>, Vec<u16>)> = v["filters"].as_array().into_iter().flatten().map(|f| { let l: Vec<String> = f["extensions"].as_array().into_iter().flatten().filter_map(|e| e.as_str()).map(|e| if e == "*" { "*.*".into() } else { format!("*.{e}") }).collect(); (wide(text(f, "name")), wide(l.join(";"))) }).collect();
        let specs: Vec<COMDLG_FILTERSPEC> = kinds.iter().map(|(n, s)| COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(s.as_ptr()) }).collect(); if !specs.is_empty() { let _ = d.SetFileTypes(&specs); }
        if save && let Some(e) = v["filters"][0]["extensions"][0].as_str().filter(|e| *e != "*") { let e = wide(e); let _ = d.SetDefaultExtension(PCWSTR(e.as_ptr())); }
        let at = Path::new(text(v, "path")); if !at.as_os_str().is_empty() {
            let (dir, name) = if at.is_dir() { (Some(at), None) } else { (at.parent().filter(|p| p.is_dir()), at.file_name()) };
            if let Some(i) = dir.and_then(|d| item(d).ok()) { let _ = d.SetFolder(&i); } if let Some(n) = name { let n = wide(n); let _ = d.SetFileName(PCWSTR(n.as_ptr())); }
        }
        d.Show(crate::shell::window()).ok()?;
        if many && !save { let l = d.cast::<IFileOpenDialog>().ok()?.GetResults().ok()?; return Some((0..l.GetCount().ok()?).filter_map(|i| path_of(&l.GetItemAt(i).ok()?)).collect()) }
        Some(vec![path_of(&d.GetResult().ok()?)?])
    }
}
fn question(text: &str, yes: &str) -> bool { let (t, c) = (wide(text), wide(if yes.is_empty() { "Dispatch" } else { yes })); unsafe { MessageBoxW(crate::shell::window(), PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2) == IDOK } }
/// Opens a file, folder or link with what Windows uses for it. The answer is what went wrong.
fn open(target: &str) -> Option<String> { let t = wide(target); let r = unsafe { ShellExecuteW(None, w!("open"), PCWSTR(t.as_ptr()), None, None, SW_SHOWNORMAL) }; (r.0 as isize <= 32).then(|| format!("Windows could not open {target}")) }
fn reveal(f: &Path) { unsafe { let w = wide(f); let id = ILCreateFromPathW(PCWSTR(w.as_ptr())); if id.is_null() { if let Some(d) = f.parent() { open(&d.to_string_lossy()); } return } let _ = SHOpenFolderAndSelectItems(id, None, 0); ILFree(Some(id)); } }
fn trash(f: &Path) -> Result<()> { unsafe {
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?; op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FILEOPERATION_FLAGS(FOFX_RECYCLEONDELETE.0 as u32))?;
    op.DeleteItem(&item(f)?, None)?; op.PerformOperations()?; if op.GetAnyOperationsAborted()?.as_bool() { return Err(Error::new(E_ABORT, "It could not be moved to the Recycle Bin")) } Ok(())
} }

// ── Clipboard (another program may hold it for a moment) ──
fn clip<T>(f: impl FnOnce() -> Result<T>) -> Result<T> { unsafe { let mut last = Ok(()); for _ in 0..20 { last = OpenClipboard(None); if last.is_ok() { break } std::thread::sleep(std::time::Duration::from_millis(15)); } last?; let r = f(); let _ = CloseClipboard(); r } }
pub fn copy(text: &str) -> Result<()> { let w = wide(text); clip(|| unsafe {
    EmptyClipboard()?; let m = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2)?; let p = GlobalLock(m) as *mut u16; if p.is_null() { return Err(Error::from_thread()) } std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len()); let _ = GlobalUnlock(m);
    SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(m.0)))?; Ok(())
}) }
pub fn paste() -> Result<String> { clip(|| unsafe { let h = GetClipboardData(CF_UNICODETEXT.0 as u32)?; let m = HGLOBAL(h.0); let p = GlobalLock(m) as *const u16; if p.is_null() { return Err(Error::from_thread()) } let most = GlobalSize(m) / 2; let s = std::slice::from_raw_parts(p, most); let end = s.iter().position(|c| *c == 0).unwrap_or(most); let t = String::from_utf16_lossy(&s[..end]); let _ = GlobalUnlock(m); Ok(t) }) }

/// Keeps the computer from sleeping while it is shared with another one.
fn awake(on: bool) {
    static HELD: Mutex<Option<isize>> = Mutex::new(None); let mut held = HELD.lock().unwrap();
    unsafe { if on && held.is_none() {
        let mut why = wide("Dispatch works for another computer"); let r = REASON_CONTEXT { Version: 0, Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING, Reason: REASON_CONTEXT_0 { SimpleReasonString: PWSTR(why.as_mut_ptr()) } };
        if let Ok(h) = PowerCreateRequest(&r) { let _ = PowerSetRequest(h, PowerRequestSystemRequired); *held = Some(h.0 as isize); }
    } else if !on && let Some(h) = held.take() { let h = HANDLE(h as *mut _); let _ = PowerClearRequest(h, PowerRequestSystemRequired); let _ = CloseHandle(h); } }
}

/// A notification of Windows; a click on it goes back to the core by its id.
fn note(v: &Value, core: &Core) -> Result<()> {
    use windows::{Data::Xml::Dom::XmlDocument, Foundation::TypedEventHandler, UI::Notifications::*};
    if std::env::var_os("DISPATCH_NATIVE_QUIET").is_some() { return Ok(()) }
    let safe = |s: &str| s.chars().filter(|c| !c.is_control()).collect::<String>().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let x = XmlDocument::new()?; x.LoadXml(&HSTRING::from(format!("<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>", safe(text(v, "title")), safe(text(v, "body")))))?;
    let t = ToastNotification::CreateToastNotification(&x)?; let (core, id) = (core.clone(), text(v, "id").to_string());
    t.Activated(&TypedEventHandler::new(move |_, _| { tell(&core, "note", json!(id)); Ok(()) }))?;
    ToastNotificationManager::CreateToastNotifierWithId(h!("com.dispatch.desktop"))?.Show(&t)?;
    // Windows reports the click to this object: the last few are kept.
    static KEPT: Mutex<Vec<ToastNotification>> = Mutex::new(vec![]); let mut k = KEPT.lock().unwrap(); k.push(t); if k.len() > 20 { k.remove(0); } Ok(())
}

// ── Tray and shortcuts: one thread with a hidden window that Windows talks to ──
type Ask = (Value, Core);
static HELPER: OnceLock<mpsc::Sender<Ask>> = OnceLock::new(); static HIDDEN: AtomicIsize = AtomicIsize::new(0);
const ICON: u32 = WM_APP + 1; const WORK: u32 = WM_APP + 2;
fn wake() { let w = HIDDEN.load(Relaxed); if w != 0 { unsafe { let _ = PostMessageW(Some(HWND(w as *mut _)), WORK, WPARAM(0), LPARAM(0)); } } }
struct Held { rx: mpsc::Receiver<Ask>, core: Core, keys: HashMap<i32, String>, next: i32, icon: Option<HICON>, tip: String, again: u32, shown: bool }
thread_local! { static HELD: std::cell::RefCell<Option<Held>> = const { std::cell::RefCell::new(None) }; }
fn helper(core: &Core) -> mpsc::Sender<Ask> {
    HELPER.get_or_init(|| { let (tx, rx) = mpsc::channel(); let core = core.clone(); std::thread::spawn(move || unsafe {
        let Ok(me) = GetModuleHandleW(None) else { return }; let class = WNDCLASSW { lpfnWndProc: Some(heard), hInstance: me.into(), lpszClassName: w!("DispatchDesk"), ..Default::default() }; RegisterClassW(&class);
        let Ok(w) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("DispatchDesk"), w!("Dispatch"), WS_POPUP, 0, 0, 0, 0, None, None, Some(me.into()), None) else { return };
        HELD.with(|h| *h.borrow_mut() = Some(Held { rx, core, keys: HashMap::new(), next: 1, icon: None, tip: String::new(), again: RegisterWindowMessageW(w!("TaskbarCreated")), shown: false }));
        HIDDEN.store(w.0 as isize, Relaxed); wake(); let mut m = MSG::default(); while GetMessageW(&mut m, None, 0, 0).as_bool() { DispatchMessageW(&m); }
    }); tx }).clone()
}
fn data(w: HWND) -> NOTIFYICONDATAW { NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: w, uID: 1, ..Default::default() } }
impl Held {
    fn draw(&mut self, w: HWND) { unsafe {
        let mut d = data(w); let Some(i) = self.icon else { if self.shown { let _ = Shell_NotifyIconW(NIM_DELETE, &d); self.shown = false; } return };
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP; d.uCallbackMessage = ICON; d.hIcon = i; for (a, b) in d.szTip.iter_mut().take(127).zip(self.tip.encode_utf16()) { *a = b; }
        if !self.shown || !Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() { self.shown = Shell_NotifyIconW(NIM_ADD, &d).as_bool(); }
    } }
    fn work(&mut self, w: HWND) { while let Ok((v, core)) = self.rx.try_recv() { unsafe { match text(&v, "op") {
        "key" => { let ok = std::env::var_os("DISPATCH_NATIVE_QUIET").is_none() && chord(text(&v, "key")).is_some_and(|(m, k)| { let id = self.next; self.next += 1; let ok = RegisterHotKey(Some(w), id, m | MOD_NOREPEAT, k).is_ok(); if ok { self.keys.insert(id, text(&v, "key").into()); } ok }); let id = text(&v, "id").to_string(); std::thread::spawn(move || { let _ = core.invoke("desk:answer", json!([id, ok])); }); }
        "keys-off" => for (id, _) in self.keys.drain() { let _ = UnregisterHotKey(Some(w), id); },
        _ => { let old = self.icon.take(); if std::env::var_os("DISPATCH_NATIVE_QUIET").is_none() { self.icon = small(&bytes(&v, "png")); } self.tip = text(&v, "tip").into(); self.draw(w); if let Some(o) = old { let _ = DestroyIcon(o); } }
    } } } }
}
/// The icon in the size the tray uses on this screen.
fn small(png: &[u8]) -> Option<HICON> { if png.is_empty() { return None } unsafe { let s = GetSystemMetrics(SM_CXSMICON).max(16); let png = scaled(png, s as u32, s as u32, "png", 0).ok()?; CreateIconFromResourceEx(&png, true, 0x0003_0000, s, s, LR_DEFAULTCOLOR).ok() } }
unsafe extern "system" fn heard(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    HELD.with(|h| if let Ok(mut h) = h.try_borrow_mut() && let Some(h) = h.as_mut() {
        if m == WORK { h.work(w); } else if m == WM_HOTKEY { if let Some(k) = h.keys.get(&(a.0 as i32)) { crate::shell::allow_front(); tell(&h.core, "key", json!(k)); } } else if m == h.again { h.shown = false; h.draw(w); }
        else if m == ICON { let what = match b.0 as u32 { WM_LBUTTONUP => "click", WM_LBUTTONDBLCLK => "double-click", WM_RBUTTONUP => "right-click", _ => "" }; if !what.is_empty() { unsafe { let _ = SetForegroundWindow(w); } tell(&h.core, "tray", json!(what)); } }
    });
    unsafe { DefWindowProcW(w, m, a, b) }
}
/// Takes the icon away at once; without this it stays until the mouse passes over it.
pub fn close() { let w = HIDDEN.load(Relaxed); if w != 0 { unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &data(HWND(w as *mut _))); } } }

/// "Control+Alt+B", as Settings writes a shortcut.
fn chord(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut m = HOT_KEY_MODIFIERS(0); let mut key = None; let s = s.replace("++", "+Plus");
    for p in s.split('+') { match p.trim().to_ascii_lowercase().as_str() {
        "control" | "ctrl" | "commandorcontrol" | "cmdorctrl" => m |= MOD_CONTROL, "alt" | "option" => m |= MOD_ALT, "shift" => m |= MOD_SHIFT, "super" | "meta" | "command" | "cmd" => m |= MOD_WIN,
        k => { if key.is_some() { return None } key = Some(code(k)?); }
    } } key.map(|k| (m, k))
}
fn code(k: &str) -> Option<u32> {
    let mut c = k.chars(); if let (Some(x), None) = (c.next(), c.next()) { if x.is_ascii_alphanumeric() { return Some(x.to_ascii_uppercase() as u32) } let v = unsafe { VkKeyScanW(x as u16) }; return (v != -1).then_some((v & 0xff) as u32) }
    if let Some(n) = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) { return Some(0x6f + n) } if let Some(n) = k.strip_prefix("num").and_then(|n| n.parse::<u32>().ok()).filter(|n| *n < 10) { return Some(0x60 + n) }
    Some(match k { "space" => 0x20, "tab" => 9, "enter" | "return" => 13, "escape" | "esc" => 27, "backspace" => 8, "delete" => 0x2e, "insert" => 0x2d, "home" => 0x24, "end" => 0x23, "pageup" => 0x21, "pagedown" => 0x22, "up" => 0x26, "down" => 0x28, "left" => 0x25, "right" => 0x27, "plus" => 0xbb, "capslock" => 0x14, "numlock" => 0x90, "scrolllock" => 0x91, "printscreen" => 0x2c, "numadd" => 0x6b, "numsub" => 0x6d, "nummult" => 0x6a, "numdiv" => 0x6f, "numdec" => 0x6e, "mediaplaypause" => 0xb3, "medianexttrack" => 0xb0, "mediaprevioustrack" => 0xb1, "mediastop" => 0xb2, "volumeup" => 0xaf, "volumedown" => 0xae, "volumemute" => 0xad, _ => return None })
}

// ── Pictures ──
fn scaled(input: &[u8], w: u32, h: u32, to: &str, quality: u8) -> anyhow::Result<Vec<u8>> {
    let mut i = image::load_from_memory(input)?; if w > 0 && h > 0 { i = i.resize_exact(w, h, image::imageops::FilterType::Lanczos3); } let mut out = std::io::Cursor::new(vec![]);
    if to == "jpeg" { i.to_rgb8().write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100)))?; } else { i.write_to(&mut out, image::ImageFormat::Png)?; } Ok(out.into_inner())
}
/// `Dispatch.exe --picture <w> <h> <png|jpeg> <quality>`: scales the picture on its input. The core has no other way to.
pub fn picture() -> Option<i32> {
    let a: Vec<String> = std::env::args().collect(); if a.get(1).map(String::as_str) != Some("--picture") { return None } use std::io::{Read as _, Write as _};
    let n = |i: usize| a.get(i).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0); let mut b = vec![]; if std::io::stdin().read_to_end(&mut b).is_err() { return Some(1) }
    Some(match scaled(&b, n(2), n(3), a.get(4).map_or("png", |s| s), n(5) as u8) { Ok(o) => i32::from(std::io::stdout().write_all(&o).is_err()), Err(_) => 1 })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn shortcuts_are_read_as_settings_writes_them() {
        assert_eq!(chord("Control+Alt+B"), Some((MOD_CONTROL | MOD_ALT, 0x42))); assert_eq!(chord("CommandOrControl+Shift+Space"), Some((MOD_CONTROL | MOD_SHIFT, 0x20)));
        assert_eq!(chord("F9"), Some((HOT_KEY_MODIFIERS(0), 0x78))); assert_eq!(chord("Alt+num5"), Some((MOD_ALT, 0x65))); assert_eq!(chord("Control+Nothing"), None); assert_eq!(chord("Control+Alt"), None); assert_eq!(chord("A+B"), None);
    }
    /// On the real desktop: an icon appears for a moment, a shortcut nobody uses is taken and let go.
    #[test] fn the_tray_and_a_shortcut_work_on_this_windows() {
        unsafe { let me = GetModuleHandleW(None).unwrap(); let w = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("t"), WS_POPUP, 0, 0, 0, 0, None, None, Some(me.into()), None).unwrap(); let (tx, rx) = mpsc::channel(); let core = Core::nobody();
            let mut h = Held { rx, core: core.clone(), keys: HashMap::new(), next: 1, icon: None, tip: String::new(), again: 0, shown: false }; use base64::Engine as _; let png = base64::engine::general_purpose::STANDARD.encode(std::fs::read("../desktop/public/tray.png").unwrap());
            tx.send((json!({ "op": "tray", "png": png, "tip": "Dispatch test" }), core.clone())).unwrap(); tx.send((json!({ "op": "key", "key": "Control+Alt+Shift+F23", "id": "x" }), core.clone())).unwrap(); h.work(w); assert!(h.icon.is_some() && h.shown); assert_eq!(h.keys.len(), 1);
            tx.send((json!({ "op": "keys-off" }), core.clone())).unwrap(); tx.send((json!({ "op": "tray", "png": "", "tip": "" }), core)).unwrap(); h.work(w); assert!(!h.shown && h.keys.is_empty()); let _ = DestroyWindow(w); }
    }
    #[test] fn a_picture_is_scaled_and_keeps_its_transparency() {
        let mut p = image::RgbaImage::new(40, 20); p.put_pixel(0, 0, image::Rgba([255, 0, 0, 255])); let mut b = std::io::Cursor::new(vec![]); p.write_to(&mut b, image::ImageFormat::Png).unwrap();
        let s = image::load_from_memory(&scaled(b.get_ref(), 10, 5, "png", 0).unwrap()).unwrap(); assert_eq!((s.width(), s.height()), (10, 5)); assert_eq!(s.to_rgba8().get_pixel(9, 4)[3], 0);
        assert_eq!(&scaled(b.get_ref(), 0, 0, "jpeg", 88).unwrap()[..2], &[0xff, 0xd8]); assert!(scaled(b"nothing", 1, 1, "png", 0).is_err());
    }
    #[test] fn deleting_goes_to_the_recycle_bin_and_a_missing_file_says_so() {
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); } let f = std::env::temp_dir().join(format!("dispatch şğ {}.txt", std::process::id())); std::fs::write(&f, "x").unwrap(); trash(&f).unwrap(); assert!(!f.exists()); assert!(trash(&f).is_err());
    }
}
