//! Text read from a window's picture with the mac's own text recognition (Vision): free, offline, a fraction of a
//! second. Used only for windows that draw their own interface (Blender, games, canvases), where Accessibility lists
//! almost nothing. Each item is a word group as the eye would read it on a button, tab, menu or label.
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

use crate::mac::CGRect;
use crate::plat::RECT;

#[link(name = "Vision", kind = "framework")] unsafe extern "C" {}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> *mut std::ffi::c_void;
    fn CGColorSpaceRelease(c: *mut std::ffi::c_void);
    fn CGBitmapContextCreate(data: *mut u8, w: usize, h: usize, bits: usize, row: usize, space: *mut std::ffi::c_void, info: u32) -> *mut std::ffi::c_void;
    fn CGBitmapContextCreateImage(ctx: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn CGContextRelease(c: *mut std::ffi::c_void);
    fn CGImageRelease(i: *mut std::ffi::c_void);
}

/// Words that belong together, as one label, and each word on its own.
pub struct Item { pub text: String, pub rect: RECT, pub words: Vec<(String, RECT)> }

#[repr(C)] #[derive(Clone, Copy)] struct NSRange { loc: usize, len: usize }
unsafe impl objc2::Encode for NSRange { const ENCODING: objc2::Encoding = objc2::Encoding::Struct("_NSRange", &[usize::ENCODING, usize::ENCODING]); }

/// Text items in screen coordinates. `bgra` is the picture of `area` (32-bit BGRA, top-down).
pub fn read(mut bgra: Vec<u8>, w: u32, h: u32, area: RECT) -> Vec<Item> {
    if w == 0 || h == 0 || bgra.len() < (w * h * 4) as usize { return vec![] }
    let words = unsafe { recognize(&mut bgra, w, h) };
    // the picture may be bigger than the area (a Retina screen): its pixels are scaled to points
    let (kx, ky) = ((area.right - area.left) as f64 / w as f64, (area.bottom - area.top) as f64 / h as f64);
    let mut out = vec![];
    for line in words {
        let mut group: Vec<&(String, f64, f64, f64, f64)> = vec![];
        let mut flush = |g: &mut Vec<&(String, f64, f64, f64, f64)>| {
            if g.is_empty() { return; }
            let text = g.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" ");
            let place = |l: f64, t: f64, r: f64, b: f64| RECT { left: area.left + (l * kx) as i32 - 2, top: area.top + (t * ky) as i32 - 2, right: area.left + (r * kx).ceil() as i32 + 2, bottom: area.top + (b * ky).ceil() as i32 + 2 };
            let words: Vec<(String, RECT)> = g.iter().map(|w| (w.0.clone(), place(w.1, w.2, w.1 + w.3, w.2 + w.4))).collect();
            let (l, t) = (g.iter().map(|w| w.1).fold(f64::MAX, f64::min), g.iter().map(|w| w.2).fold(f64::MAX, f64::min));
            let (r, b) = (g.iter().map(|w| w.1 + w.3).fold(0.0, f64::max), g.iter().map(|w| w.2 + w.4).fold(0.0, f64::max));
            g.clear();
            if text.chars().filter(|c| c.is_alphanumeric()).count() < 2 && !text.chars().any(|c| c.is_ascii_digit()) { return; }
            out.push(Item { text, rect: place(l, t, r, b), words });
        };
        for (i, wd) in line.iter().enumerate() {
            if i > 0 { let prev = &line[i - 1]; let gap = wd.1 - (prev.1 + prev.3); if gap > wd.4.max(prev.4) * 0.9 { flush(&mut group); } }
            group.push(wd);
        }
        flush(&mut group);
    }
    out
}

/// Lines of words, each word with its box in the picture's pixels (from the top left).
unsafe fn recognize(bgra: &mut [u8], w: u32, h: u32) -> Vec<Vec<(String, f64, f64, f64, f64)>> {
    unsafe {
        let space = CGColorSpaceCreateDeviceRGB();
        // BGRA in memory: 32-bit little-endian with the alpha first (skipped)
        let ctx = CGBitmapContextCreate(bgra.as_mut_ptr(), w as usize, h as usize, 8, w as usize * 4, space, 6 | (2 << 12));
        CGColorSpaceRelease(space); if ctx.is_null() { return vec![] }
        let img = CGBitmapContextCreateImage(ctx); CGContextRelease(ctx); if img.is_null() { return vec![] }
        let opts: Retained<AnyObject> = msg_send![class!(NSDictionary), new];
        let handler: *mut AnyObject = msg_send![class!(VNImageRequestHandler), alloc];
        let handler: *mut AnyObject = msg_send![handler, initWithCGImage: img, options: &*opts];
        let req: *mut AnyObject = msg_send![class!(VNRecognizeTextRequest), new];
        if handler.is_null() || req.is_null() { CGImageRelease(img); return vec![] }
        let (handler, req) = (Retained::from_raw(handler).unwrap(), Retained::from_raw(req).unwrap());
        let _: () = msg_send![&*req, setRecognitionLevel: 0isize]; // accurate
        let _: () = msg_send![&*req, setUsesLanguageCorrection: false];
        let auto: bool = msg_send![&*req, respondsToSelector: objc2::sel!(setAutomaticallyDetectsLanguage:)];
        if auto { let _: () = msg_send![&*req, setAutomaticallyDetectsLanguage: true]; }
        let list: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*req];
        let ok: bool = msg_send![&*handler, performRequests: &*list, error: std::ptr::null_mut::<*mut AnyObject>()];
        CGImageRelease(img);
        if !ok { return vec![] }
        let results: Option<Retained<AnyObject>> = msg_send![&*req, results]; let Some(results) = results else { return vec![] };
        let n: usize = msg_send![&*results, count];
        let (fw, fh) = (w as f64, h as f64);
        let mut lines = vec![];
        for i in 0..n {
            let obs: *mut AnyObject = msg_send![&*results, objectAtIndex: i];
            let cands: Option<Retained<AnyObject>> = msg_send![obs, topCandidates: 1usize]; let Some(cands) = cands else { continue };
            let c: usize = msg_send![&*cands, count]; if c == 0 { continue }
            let best: *mut AnyObject = msg_send![&*cands, objectAtIndex: 0usize];
            let s: *mut AnyObject = msg_send![best, string]; let utf8: *const std::ffi::c_char = msg_send![s, UTF8String];
            if utf8.is_null() { continue }
            let text = std::ffi::CStr::from_ptr(utf8).to_string_lossy().into_owned();
            // each word's own box (Vision boxes are 0..1, from the bottom left)
            let mut words = vec![]; let mut at16 = 0usize;
            for part in text.split(' ') {
                let len16 = part.encode_utf16().count();
                if !part.is_empty() {
                    let range = NSRange { loc: at16, len: len16 };
                    let rect_obs: *mut AnyObject = msg_send![best, boundingBoxForRange: range, error: std::ptr::null_mut::<*mut AnyObject>()];
                    if !rect_obs.is_null() {
                        let b: CGRect = msg_send![rect_obs, boundingBox];
                        words.push((part.to_string(), b.origin.x * fw, (1. - b.origin.y - b.size.height) * fh, b.size.width * fw, b.size.height * fh));
                    }
                }
                at16 += len16 + 1;
            }
            if !words.is_empty() { lines.push(words); }
        }
        lines
    }
}
