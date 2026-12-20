//! What the mac layers share: the app's run loop (the overlay's windows live on the main thread), the Accessibility
//! API (AXUIElement) in a small safe wrapper, and the two permissions macOS asks for: Accessibility and Screen Recording.
#![allow(non_upper_case_globals, clippy::missing_safety_doc)]
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFGetTypeID, CFRelease, CFRetain, CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use std::ffi::c_void;
use objc2::{class, msg_send, runtime::AnyObject};

#[link(name = "AppKit", kind = "framework")] unsafe extern "C" {}
#[link(name = "QuartzCore", kind = "framework")] unsafe extern "C" {}
#[link(name = "ApplicationServices", kind = "framework")] unsafe extern "C" {}

pub type AXUIElementRef = *const c_void;
pub type AXValueRef = *const c_void;
#[repr(C)] #[derive(Clone, Copy, Default, Debug)] pub struct CGPoint { pub x: f64, pub y: f64 }
#[repr(C)] #[derive(Clone, Copy, Default, Debug)] pub struct CGSize { pub width: f64, pub height: f64 }
#[repr(C)] #[derive(Clone, Copy, Default, Debug)] pub struct CGRect { pub origin: CGPoint, pub size: CGSize }
unsafe impl objc2::Encode for CGPoint { const ENCODING: objc2::Encoding = objc2::Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]); }
unsafe impl objc2::Encode for CGSize { const ENCODING: objc2::Encoding = objc2::Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]); }
unsafe impl objc2::Encode for CGRect { const ENCODING: objc2::Encoding = objc2::Encoding::Struct("CGRect", &[CGPoint::ENCODING, CGSize::ENCODING]); }

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    pub fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    pub fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    pub fn AXUIElementCopyAttributeValue(e: AXUIElementRef, attr: CFStringRef, out: *mut CFTypeRef) -> i32;
    pub fn AXUIElementCopyMultipleAttributeValues(e: AXUIElementRef, attrs: CFArrayRef, options: u32, out: *mut CFArrayRef) -> i32;
    pub fn AXUIElementSetAttributeValue(e: AXUIElementRef, attr: CFStringRef, v: CFTypeRef) -> i32;
    pub fn AXUIElementIsAttributeSettable(e: AXUIElementRef, attr: CFStringRef, out: *mut u8) -> i32;
    pub fn AXUIElementPerformAction(e: AXUIElementRef, action: CFStringRef) -> i32;
    pub fn AXUIElementCopyElementAtPosition(app: AXUIElementRef, x: f32, y: f32, out: *mut AXUIElementRef) -> i32;
    pub fn AXUIElementGetPid(e: AXUIElementRef, pid: *mut i32) -> i32;
    pub fn AXUIElementGetTypeID() -> usize;
    pub fn AXUIElementSetMessagingTimeout(e: AXUIElementRef, secs: f32) -> i32;
    pub fn AXValueGetValue(v: AXValueRef, kind: u32, out: *mut c_void) -> u8;
    pub fn AXValueGetTypeID() -> usize;
    pub fn AXIsProcessTrustedWithOptions(options: CFTypeRef) -> u8;
    pub fn _AXUIElementGetWindow(e: AXUIElementRef, id: *mut u32) -> i32;
    pub fn CGPreflightScreenCaptureAccess() -> u8;
    pub fn CGRequestScreenCaptureAccess() -> u8;
}
const kAXValueCGPointType: u32 = 1; const kAXValueCGSizeType: u32 = 2;

/// An Accessibility element, owned (released when dropped).
pub struct Ax(pub AXUIElementRef);
unsafe impl Send for Ax {} unsafe impl Sync for Ax {}
impl Clone for Ax { fn clone(&self) -> Self { unsafe { CFRetain(self.0) }; Ax(self.0) } }
impl Drop for Ax { fn drop(&mut self) { if !self.0.is_null() { unsafe { CFRelease(self.0) } } } }
impl PartialEq for Ax { fn eq(&self, o: &Self) -> bool { unsafe { core_foundation::base::CFEqual(self.0, o.0) != 0 } } }

/// One attribute's value, as far as Bellyflop cares.
#[derive(Clone, Debug, Default)]
pub enum V { #[default] None, S(String), B(bool), N(f64), P(CGPoint), Z(CGSize), E(AxPtr), L(Vec<AxPtr>) }
/// An element inside a value: retained for as long as the value lives.
#[derive(Debug)] pub struct AxPtr(pub AXUIElementRef);
impl Clone for AxPtr { fn clone(&self) -> Self { unsafe { CFRetain(self.0) }; AxPtr(self.0) } }
impl Drop for AxPtr { fn drop(&mut self) { unsafe { CFRelease(self.0) } } }
impl AxPtr { pub fn ax(&self) -> Ax { unsafe { CFRetain(self.0) }; Ax(self.0) } }

fn cfs(s: &str) -> CFString { CFString::new(s) }
unsafe fn read(v: CFTypeRef) -> V {
    unsafe {
        if v.is_null() { return V::None }
        let t = CFGetTypeID(v);
        if t == CFString::type_id() { return V::S(CFString::wrap_under_get_rule(v as CFStringRef).to_string()) }
        if t == core_foundation::url::CFURL::type_id() { return V::S(core_foundation::url::CFURL::wrap_under_get_rule(v as _).get_string().to_string()) }
        if t == CFBoolean::type_id() { return V::B(CFBoolean::wrap_under_get_rule(v as _) == CFBoolean::true_value()) }
        if t == CFNumber::type_id() { return V::N(CFNumber::wrap_under_get_rule(v as _).to_f64().unwrap_or(0.)) }
        if t == AXUIElementGetTypeID() { CFRetain(v); return V::E(AxPtr(v)) }
        if t == AXValueGetTypeID() {
            let mut p = CGPoint::default(); if AXValueGetValue(v, kAXValueCGPointType, (&raw mut p).cast()) != 0 { return V::P(p) }
            let mut z = CGSize::default(); if AXValueGetValue(v, kAXValueCGSizeType, (&raw mut z).cast()) != 0 { return V::Z(z) }
            return V::None
        }
        if t == CFArray::<CFType>::type_id() {
            let a = CFArray::<CFType>::wrap_under_get_rule(v as CFArrayRef); let mut out = vec![];
            for x in a.iter() { let r = x.as_CFTypeRef(); if CFGetTypeID(r) == AXUIElementGetTypeID() { CFRetain(r); out.push(AxPtr(r)); } }
            return V::L(out)
        }
        V::None
    }
}
impl V {
    pub fn s(&self) -> String { match self { V::S(s) => s.clone(), V::N(n) => if n.fract() == 0. { format!("{}", *n as i64) } else { n.to_string() }, _ => String::new() } }
    pub fn b(&self) -> Option<bool> { match self { V::B(b) => Some(*b), V::N(n) => Some(*n != 0.), _ => None } }
}

impl Ax {
    pub fn app(pid: i32) -> Ax { let a = Ax(unsafe { AXUIElementCreateApplication(pid) }); unsafe { AXUIElementSetMessagingTimeout(a.0, 1.5) }; a }
    pub fn system() -> Ax { Ax(unsafe { AXUIElementCreateSystemWide() }) }
    pub fn get(&self, attr: &str) -> V { let mut out: CFTypeRef = std::ptr::null(); let a = cfs(attr); unsafe { if AXUIElementCopyAttributeValue(self.0, a.as_concrete_TypeRef(), &mut out) != 0 || out.is_null() { return V::None } let v = read(out); CFRelease(out); v } }
    /// Several attributes in one round trip to the app.
    pub fn many(&self, attrs: &[&str]) -> Vec<V> {
        let names: Vec<CFString> = attrs.iter().map(|a| cfs(a)).collect(); let arr = CFArray::from_CFTypes(&names); let mut out: CFArrayRef = std::ptr::null();
        unsafe {
            if AXUIElementCopyMultipleAttributeValues(self.0, arr.as_concrete_TypeRef(), 0, &mut out) != 0 || out.is_null() { return attrs.iter().map(|a| self.get(a)).collect() }
            let a = CFArray::<CFType>::wrap_under_create_rule(out); let mut v: Vec<V> = a.iter().map(|x| read(x.as_CFTypeRef())).collect(); v.resize(attrs.len(), V::None); v
        }
    }
    pub fn kids(&self) -> Vec<Ax> { match self.get("AXChildren") { V::L(l) => l.iter().map(AxPtr::ax).collect(), _ => vec![] } }
    pub fn el(&self, attr: &str) -> Option<Ax> { match self.get(attr) { V::E(e) => Some(e.ax()), _ => None } }
    pub fn act(&self, action: &str) -> bool { let a = cfs(action); unsafe { AXUIElementPerformAction(self.0, a.as_concrete_TypeRef()) == 0 } }
    pub fn settable(&self, attr: &str) -> bool { let a = cfs(attr); let mut b = 0u8; unsafe { AXUIElementIsAttributeSettable(self.0, a.as_concrete_TypeRef(), &mut b) == 0 && b != 0 } }
    pub fn set_str(&self, attr: &str, v: &str) -> bool { let a = cfs(attr); let s = cfs(v); unsafe { AXUIElementSetAttributeValue(self.0, a.as_concrete_TypeRef(), s.as_CFTypeRef()) == 0 } }
    pub fn set_bool(&self, attr: &str, v: bool) -> bool { let a = cfs(attr); let b = if v { CFBoolean::true_value() } else { CFBoolean::false_value() }; unsafe { AXUIElementSetAttributeValue(self.0, a.as_concrete_TypeRef(), b.as_CFTypeRef()) == 0 } }
    pub fn set_point(&self, attr: &str, p: CGPoint) -> bool { unsafe extern "C" { fn AXValueCreate(t: u32, v: *const c_void) -> AXValueRef; } let a = cfs(attr); unsafe { let v = AXValueCreate(kAXValueCGPointType, (&raw const p).cast()); let ok = AXUIElementSetAttributeValue(self.0, a.as_concrete_TypeRef(), v) == 0; CFRelease(v); ok } }
    pub fn set_size(&self, attr: &str, z: CGSize) -> bool { unsafe extern "C" { fn AXValueCreate(t: u32, v: *const c_void) -> AXValueRef; } let a = cfs(attr); unsafe { let v = AXValueCreate(kAXValueCGSizeType, (&raw const z).cast()); let ok = AXUIElementSetAttributeValue(self.0, a.as_concrete_TypeRef(), v) == 0; CFRelease(v); ok } }
    pub fn pid(&self) -> i32 { let mut p = 0; unsafe { AXUIElementGetPid(self.0, &mut p) }; p }
    pub fn window_id(&self) -> u32 { let mut id = 0; unsafe { _AXUIElementGetWindow(self.0, &mut id) }; id }
    pub fn at(&self, x: f32, y: f32) -> Option<Ax> { let mut out: AXUIElementRef = std::ptr::null(); unsafe { (AXUIElementCopyElementAtPosition(self.0, x, y, &mut out) == 0 && !out.is_null()).then(|| Ax(out)) } }
    /// Where it is on screen, from the top left, in points.
    pub fn frame(&self) -> Option<crate::plat::RECT> {
        let v = self.many(&["AXPosition", "AXSize"]); let (V::P(p), V::Z(z)) = (&v[0], &v[1]) else { return None };
        Some(crate::plat::RECT { left: p.x.round() as i32, top: p.y.round() as i32, right: (p.x + z.width).round() as i32, bottom: (p.y + z.height).round() as i32 })
    }
    pub fn hash(&self) -> i32 { unsafe { core_foundation::base::CFHash(self.0) as i32 } }
}

/// True when Bellyflop may read and drive other apps. `ask` shows the system's own question once.
pub fn trusted(ask: bool) -> bool {
    let k = CFString::new("AXTrustedCheckOptionPrompt"); let d = CFDictionary::from_CFType_pairs(&[(k.as_CFType(), CFBoolean::from(ask).as_CFType())]);
    unsafe { AXIsProcessTrustedWithOptions(d.as_CFTypeRef()) != 0 }
}
pub fn can_record() -> bool { unsafe { CGPreflightScreenCaptureAccess() != 0 } }
pub fn ask_record() { unsafe { CGRequestScreenCaptureAccess(); } }
pub fn open_pane(which: &str) { let _ = std::process::Command::new("/usr/bin/open").arg(format!("x-apple.systempreferences:com.apple.preference.security?Privacy_{which}")).status(); }
/// What to tell the agent when a permission is missing (the pane is opened for the user once).
pub fn need_access() -> Option<String> {
    if trusted(false) { return None }
    static ASKED: std::sync::Once = std::sync::Once::new(); ASKED.call_once(|| { trusted(true); open_pane("Accessibility"); });
    Some("Bellyflop needs Accessibility access to read and use other apps. Tell the user: System Settings > Privacy & Security > Accessibility, turn on Dispatch (or bellyflop), then try again.".into())
}
pub fn need_record() -> Option<String> {
    if can_record() { return None }
    static ASKED: std::sync::Once = std::sync::Once::new(); ASKED.call_once(|| { ask_record(); open_pane("ScreenCapture"); });
    Some("Bellyflop needs Screen Recording access to see the screen. Tell the user: System Settings > Privacy & Security > Screen Recording, turn on Dispatch (or bellyflop), then try again.".into())
}

pub fn init() {}

/// Runs `f` (the MCP loop) on a thread of its own while the main thread runs AppKit for the overlay; ends with `f`.
pub fn with_app(f: fn()) {
    std::thread::spawn(move || { f(); std::process::exit(0); });
    unsafe {
        use objc2::{class, msg_send, runtime::AnyObject};
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: bool = msg_send![app, setActivationPolicy: 1isize]; // accessory: no Dock icon, may show its see-through layers
        let _: () = msg_send![app, run];
    }
}

/// Runs on the main thread (GCD's main queue) and waits for it to finish.
pub fn on_main<R: Send + 'static, F: FnOnce() -> R + Send + 'static>(f: F) -> R {
    unsafe extern "C" { static _dispatch_main_q: u8; fn dispatch_sync_f(q: *const u8, ctx: *mut c_void, work: extern "C" fn(*mut c_void)); fn pthread_main_np() -> i32; }
    if unsafe { pthread_main_np() } != 0 { return f() }
    struct Job<F, R> { f: Option<F>, r: Option<R> }
    extern "C" fn run<F: FnOnce() -> R, R>(ctx: *mut c_void) { let j = unsafe { &mut *(ctx as *mut Job<F, R>) }; j.r = Some((j.f.take().unwrap())()); }
    let mut j = Job { f: Some(f), r: None }; unsafe { dispatch_sync_f(&raw const _dispatch_main_q, (&raw mut j).cast(), run::<F, R>); } j.r.unwrap()
}
/// Runs on the main thread later, without waiting.
pub fn later(f: impl FnOnce() + Send + 'static) {
    unsafe extern "C" { static _dispatch_main_q: u8; fn dispatch_async_f(q: *const u8, ctx: *mut c_void, work: extern "C" fn(*mut c_void)); }
    extern "C" fn run(ctx: *mut c_void) { let f = unsafe { Box::from_raw(ctx as *mut Box<dyn FnOnce()>) }; f(); }
    let b: Box<Box<dyn FnOnce()>> = Box::new(Box::new(f)); unsafe { dispatch_async_f(&raw const _dispatch_main_q, Box::into_raw(b).cast(), run); }
}

// ── drawing on screen: text coverage and see-through layer windows ──

/// White text rendered by the system font (semibold), as coverage 0..255 per pixel, top row first.
pub fn text_mask(text: &str, px: i32) -> (i32, i32, Vec<u8>) {
    use core_foundation::attributed_string::CFMutableAttributedString;
    use core_foundation::base::CFRange;
    use core_foundation::boolean::CFBoolean;
    use core_graphics::color_space::CGColorSpace;
    use core_graphics::context::CGContext;
    let font = core_text::font::new_ui_font_for_language(3, px as f64, None); // emphasized system font
    let mut s = CFMutableAttributedString::new();
    s.replace_str(&CFString::new(text), CFRange::init(0, 0));
    let n = s.char_len();
    unsafe {
        s.set_attribute(CFRange::init(0, n), core_text::string_attributes::kCTFontAttributeName, &font);
        s.set_attribute(CFRange::init(0, n), core_text::string_attributes::kCTForegroundColorFromContextAttributeName, &CFBoolean::true_value());
    }
    let line = core_text::line::CTLine::new_with_attributed_string(s.as_concrete_TypeRef());
    let b = line.get_typographic_bounds();
    let (w, h) = ((b.width.ceil() as i32).max(1) + 2, ((b.ascent + b.descent).ceil() as i32).max(1));
    let mut ctx = CGContext::create_bitmap_context(None, w as usize, h as usize, 8, w as usize, &CGColorSpace::create_device_gray(), 0);
    ctx.set_should_antialias(true); ctx.set_should_smooth_fonts(false);
    ctx.set_gray_fill_color(1.0, 1.0);
    ctx.set_text_position(1.0, b.descent);
    line.draw(&ctx);
    let c = ctx.data().to_vec();
    (w, h, c)
}

/// The height of the main screen in points: AppKit counts y from the bottom of it, the screen list from the top.
pub fn main_height() -> f64 { core_graphics::display::CGDisplay::main().bounds().size.height }
/// Pixels per point on the main screen (2 on a Retina display).
pub fn backing() -> f64 { on_main(|| unsafe { let s: *mut AnyObject = msg_send![class!(NSScreen), mainScreen]; if s.is_null() { 1.0 } else { msg_send![s, backingScaleFactor] } }) }

/// The height of the menu bar on the main screen, in points.
pub fn menu_bar() -> f64 {
    on_main(|| unsafe {
        let s: *mut AnyObject = msg_send![class!(NSScreen), mainScreen]; if s.is_null() { return 0.0 }
        let f: CGRect = msg_send![s, frame]; let v: CGRect = msg_send![s, visibleFrame];
        (f.origin.y + f.size.height - (v.origin.y + v.size.height)).max(0.0)
    })
}

/// A borderless, see-through window above everything that the mouse goes through, holding one picture.
/// Main thread only.
pub struct Layer { win: *mut AnyObject, view: *mut AnyObject }
unsafe impl Send for Layer {}
impl Layer {
    pub fn new(show_in_capture: bool) -> Layer {
        unsafe {
            let w: *mut AnyObject = msg_send![class!(NSWindow), alloc];
            let r = CGRect { origin: CGPoint { x: 0., y: 0. }, size: CGSize { width: 1., height: 1. } };
            let w: *mut AnyObject = msg_send![w, initWithContentRect: r, styleMask: 0usize, backing: 2usize, defer: false];
            let clear: *mut AnyObject = msg_send![class!(NSColor), clearColor];
            let _: () = msg_send![w, setOpaque: false];
            let _: () = msg_send![w, setBackgroundColor: clear];
            let _: () = msg_send![w, setHasShadow: false];
            let _: () = msg_send![w, setIgnoresMouseEvents: true];
            let _: () = msg_send![w, setReleasedWhenClosed: false];
            let _: () = msg_send![w, setLevel: 1000isize]; // above menus and full-screen apps (screen saver level)
            // on every desktop, over full-screen apps, never in the window list or Mission Control
            let _: () = msg_send![w, setCollectionBehavior: (1usize << 0) | (1usize << 4) | (1usize << 6) | (1usize << 8)];
            if !show_in_capture { let _: () = msg_send![w, setSharingType: 0usize]; } // kept out of screenshots
            let v: *mut AnyObject = msg_send![w, contentView];
            let _: () = msg_send![v, setWantsLayer: true];
            Layer { win: w, view: v }
        }
    }
    /// Shows `px` (premultiplied BGRA, top row first, w × h pixels) with its top left at (x, y) in screen points.
    pub fn show(&self, x: f64, y: f64, w: i32, h: i32, k: f64, px: &[u8]) {
        unsafe {
            let space = core_graphics::color_space::CGColorSpace::create_device_rgb();
            let mut buf = px.to_vec();
            let ctx = core_graphics::context::CGContext::create_bitmap_context(Some(buf.as_mut_ptr().cast()), w as usize, h as usize, 8, w as usize * 4, &space, 2 | (2 << 12));
            let img = ctx.create_image();
            let (pw, ph) = (w as f64 / k, h as f64 / k);
            let frame = CGRect { origin: CGPoint { x, y: main_height() - y - ph }, size: CGSize { width: pw, height: ph } };
            let _: () = msg_send![class!(CATransaction), begin];
            let _: () = msg_send![class!(CATransaction), setDisableActions: true];
            let _: () = msg_send![self.win, setFrame: frame, display: false];
            let layer: *mut AnyObject = msg_send![self.view, layer];
            if let Some(img) = img {
                use foreign_types::ForeignType;
                let _: () = msg_send![layer, setContents: img.as_ptr() as *mut AnyObject];
                let _: () = msg_send![layer, setContentsScale: k];
            }
            let _: () = msg_send![class!(CATransaction), commit];
            let vis: bool = msg_send![self.win, isVisible];
            if !vis { let _: () = msg_send![self.win, orderFrontRegardless]; }
        }
    }
    /// Moves the window so its top left sits at (x, y) in screen points.
    pub fn move_to(&self, x: f64, y: f64) {
        unsafe {
            let f: CGRect = msg_send![self.win, frame];
            let _: () = msg_send![self.win, setFrameOrigin: CGPoint { x, y: main_height() - y - f.size.height }];
            let vis: bool = msg_send![self.win, isVisible];
            if !vis { let _: () = msg_send![self.win, orderFrontRegardless]; }
        }
    }
    pub fn hide(&self) { unsafe { let _: () = msg_send![self.win, orderOut: std::ptr::null::<AnyObject>()]; } }
    pub fn raise(&self) { unsafe { let vis: bool = msg_send![self.win, isVisible]; if vis { let _: () = msg_send![self.win, orderFrontRegardless]; } } }
}
