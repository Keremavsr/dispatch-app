//! Text read from a window's picture with the OCR built into Windows (Windows.Media.Ocr): free, offline, ~0.1-0.3 s.
//! Used only for windows that draw their own interface (Blender, games, canvases), where UI Automation lists almost
//! nothing. Each item is a word group as the eye would read it on a button, tab, menu or label, with its box on screen.

use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::Foundation::RECT;

thread_local! {
    static ENGINE: Option<OcrEngine> = OcrEngine::TryCreateFromUserProfileLanguages().ok();
}

/// Words that belong together, as one label, and each word on its own.
pub struct Item { pub text: String, pub rect: RECT, pub words: Vec<(String, RECT)> }

/// Text items in screen coordinates. `bgra` is the picture of `area` (32-bit BGRA, top-down).
pub fn read(bgra: Vec<u8>, w: u32, h: u32, area: RECT) -> Vec<Item> {
    ENGINE.with(|e| e.as_ref().map(|e| run(e, bgra, w, h, area).unwrap_or_default()).unwrap_or_default())
}

fn run(engine: &OcrEngine, bgra: Vec<u8>, w: u32, h: u32, area: RECT) -> windows::core::Result<Vec<Item>> {
    // Read at its own size: twice the size found 20 more items in Blender, all frame numbers, and took 5x longer
    let max = OcrEngine::MaxImageDimension().unwrap_or(2600) as f64;
    let want: f64 = std::env::var("BELLYFLOP_OCR_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
    let scale = (max / w.max(h) as f64).min(want);
    let (pix, sw, sh) = if (scale - 1.0).abs() < 0.05 {
        (bgra, w, h)
    } else {
        let img = image::RgbaImage::from_raw(w, h, bgra).unwrap_or_default();
        let (nw, nh) = (((w as f64) * scale) as u32, ((h as f64) * scale) as u32);
        let big = image::imageops::resize(&img, nw.max(1), nh.max(1), image::imageops::FilterType::Triangle);
        (big.into_raw(), nw.max(1), nh.max(1))
    };
    let buf = CryptographicBuffer::CreateFromByteArray(&pix)?;
    let bmp = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(&buf, BitmapPixelFormat::Bgra8, sw as i32, sh as i32, BitmapAlphaMode::Ignore)?;
    let res = engine.RecognizeAsync(&bmp)?.join()?;
    let k = (sw as f64) / (w as f64);
    let mut out = vec![];
    for line in res.Lines()? {
        let words: Vec<(String, f64, f64, f64, f64)> = line.Words()?.into_iter().filter_map(|wd| {
            let t = String::from_utf16_lossy(&wd.Text().ok()?);
            let r = wd.BoundingRect().ok()?;
            Some((t, r.X as f64, r.Y as f64, r.Width as f64, r.Height as f64))
        }).collect();
        // one OCR line often runs across several controls (a menu bar: File Edit Render): split it at wide gaps
        let mut group: Vec<&(String, f64, f64, f64, f64)> = vec![];
        let mut flush = |g: &mut Vec<&(String, f64, f64, f64, f64)>| {
            if g.is_empty() { return; }
            let text = g.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" ");
            let place = |l: f64, t: f64, r: f64, b: f64| RECT {
                left: area.left + (l / k) as i32 - 2, top: area.top + (t / k) as i32 - 2,
                right: area.left + (r / k).ceil() as i32 + 2, bottom: area.top + (b / k).ceil() as i32 + 2,
            };
            let words: Vec<(String, RECT)> = g.iter().map(|w| (w.0.clone(), place(w.1, w.2, w.1 + w.3, w.2 + w.4))).collect();
            let (l, t) = (g.iter().map(|w| w.1).fold(f64::MAX, f64::min), g.iter().map(|w| w.2).fold(f64::MAX, f64::min));
            let (r, b) = (g.iter().map(|w| w.1 + w.3).fold(0.0, f64::max), g.iter().map(|w| w.2 + w.4).fold(0.0, f64::max));
            g.clear();
            // a lone mark (> v x •) is an arrow or a close glyph read as a letter: it says nothing on its own
            if text.chars().filter(|c| c.is_alphanumeric()).count() < 2 && !text.chars().any(|c| c.is_ascii_digit()) { return; }
            out.push(Item { text, rect: place(l, t, r, b), words });
        };
        for (i, wd) in words.iter().enumerate() {
            if i > 0 {
                let prev = &words[i - 1];
                let gap = wd.1 - (prev.1 + prev.3);
                let height = wd.4.max(prev.4);
                if gap > height * 0.9 { flush(&mut group); }
            }
            group.push(wd);
        }
        flush(&mut group);
    }
    Ok(out)
}
