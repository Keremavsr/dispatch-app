//! goggles: a small model of our own (github.com/fatihacan1/goggles) that finds buttons, icons, links, fields and
//! toggles on a picture. Used for windows that draw their own interface (game engines, image editors, games), where
//! UI Automation lists almost nothing: goggles says where the controls are, OCR says what is written on them.
//! The model and its runtime (ONNX Runtime with DirectML: any graphics card, no CUDA needed) are downloaded by Dispatch
//! when the user turns goggles on; nothing here loads before a drawn window is read with goggles on.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ort::ep::ExecutionProvider;
use ort::session::Session;
use ort::value::TensorRef;
use crate::plat::RECT;

use crate::ocr;
use crate::settings::Goggles as Mode;

/// The model's input is SIZE x SIZE.
const SIZE: usize = 384;
pub const KINDS: [&str; 5] = ["button", "icon", "link", "input", "toggle"];
/// A control counts from this score on. One that was listed a moment ago stays down to KEEP, so the list does not
/// flicker between two reads of the same screen.
pub const SURE: f32 = 0.3;
pub const KEEP: f32 = 0.2;
const MISSING: &str = "its files are not downloaded yet; the Bellyflop page in Dispatch shows the download";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found { pub kind: usize, pub score: f32, pub l: f32, pub t: f32, pub r: f32, pub b: f32 }

/// A control with the words written on it (empty: an icon or a plain field).
pub struct Control { pub kind: &'static str, pub name: String, pub score: f32, pub rect: RECT }

#[derive(Default)]
pub struct Finder {
    session: Option<(Session, bool)>,
    /// the mode the session was made for, or the one that failed (not tried again until the choice changes)
    tried: Option<Mode>,
    error: String,
    env: Option<ort::environment::Environment>,
    /// answers for tiles whose pixels have not changed since the last read
    seen: HashMap<(u32, u32, u32, u32), (u64, Vec<Found>)>,
}

fn folder() -> PathBuf {
    if let Ok(p) = std::env::var("BELLYFLOP_GOGGLES_DIR") { return PathBuf::from(p); }
    crate::settings::beside("tools").join("bellyflop").join("goggles")
}

impl Finder {
    /// Everything that looks clickable in a BGRA picture, in its pixels. Err says in plain words why goggles cannot run.
    pub fn find(&mut self, bgra: &[u8], w: u32, h: u32, mode: Mode) -> Result<Vec<Found>, String> {
        if self.tried != Some(mode) {
            self.tried = Some(mode);
            self.session = None;
            self.seen.clear();
            self.error.clear();
            match self.start(&folder(), mode) {
                Ok(s) => self.session = Some(s),
                Err(e) => {
                    crate::settings::log(&format!("goggles: {e}"));
                    // still downloading: look again at the next read
                    if e == MISSING { self.tried = None; }
                    self.error = e;
                }
            }
        }
        let Some((session, gpu)) = self.session.as_mut() else { return Err(self.error.clone()) };
        // small tiles find the most; on the processor each one takes ~0.13 s, so it gets fewer and larger ones
        let parts = tiles(w, h, if *gpu { 500.0 } else { 700.0 });
        let mut now = HashMap::new();
        let mut all = vec![];
        for (i, &p) in parts.iter().enumerate() {
            let sum = digest(bgra, w, p);
            let found = match self.seen.remove(&p) {
                Some((s, f)) if s == sum => f,
                _ => {
                    let input = prepare(bgra, w, p);
                    let view = TensorRef::from_array_view(([1usize, 3, SIZE, SIZE], input.as_slice())).map_err(|e| e.to_string())?;
                    let out = session.run(ort::inputs!["input" => view]).map_err(|e| format!("goggles stopped working: {e}"))?;
                    let (_, dets) = out["dets"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
                    let (shape, logits) = out["labels"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
                    decode(dets, logits, shape[2] as usize, p, i > 0, w, h)
                }
            };
            all.extend_from_slice(&found);
            now.insert(p, (sum, found));
        }
        self.seen = now;
        Ok(merge(all))
    }

    pub fn on_gpu(&self) -> bool { self.session.as_ref().map(|s| s.1).unwrap_or(false) }

    /// Turned off: give the memory back.
    pub fn rest(&mut self) { self.session = None; self.tried = None; self.seen.clear(); }

    fn start(&mut self, dir: &Path, mode: Mode) -> Result<(Session, bool), String> {
        let (model, dll) = (dir.join("goggles-r6.onnx"), dir.join(if cfg!(windows) { "onnxruntime.dll" } else { "libonnxruntime.dylib" }));
        if !model.exists() || !dll.exists() { return Err(MISSING.into()); }
        if self.env.is_none() {
            // onnxruntime.dll looks for DirectML.dll by name: load ours first, or an old one from Windows is taken
            #[cfg(windows)] { let dml = windows::core::HSTRING::from(dir.join("DirectML.dll").as_os_str()); let _ = unsafe { windows::Win32::System::LibraryLoader::LoadLibraryW(&dml) }; }
            self.env = Some(ort::init_from(&dll).map_err(|e| format!("its runtime does not load: {e}"))?.with_telemetry(false).build().map_err(|e| e.to_string())?);
        }
        let env = self.env.as_ref().unwrap();
        if mode != Mode::Cpu {
            match open(env, &model, true) {
                Ok(s) => return Ok((s, true)),
                Err(e) if mode == Mode::Gpu => return Err(format!("it could not start on the graphics card ({e})")),
                Err(e) => crate::settings::log(&format!("goggles: no graphics card, using the processor ({e})")),
            }
        }
        open(env, &model, false).map(|s| (s, false)).map_err(|e| format!("it could not start: {e}"))
    }
}

fn open(env: &ort::environment::Environment, model: &Path, gpu: bool) -> Result<Session, String> {
    let e = |x: &dyn std::fmt::Display| x.to_string();
    let mut b = Session::builder(env).map_err(|x| e(&x))?;
    if gpu {
        // DirectML needs memory patterns off
        #[cfg(windows)] { b = b.with_memory_pattern(false).map_err(|x| e(&x))?;
        let dml = ort::ep::DirectML::default().with_performance_preference(ort::ep::directml::PerformancePreference::HighPerformance);
        dml.register(&mut b).map_err(|x| e(&x))?; }
        // the mac: Core ML (the GPU and the Neural Engine)
        #[cfg(target_os = "macos")] { ort::ep::CoreML::default().register(&mut b).map_err(|x| e(&x))?; }
    }
    let mut s = b.commit_from_file(model).map_err(|x| e(&x))?;
    // a first run on a blank picture: a driver that cannot run the model says so here, not in the middle of a job
    let blank = vec![0f32; 3 * SIZE * SIZE];
    let view = TensorRef::from_array_view(([1usize, 3, SIZE, SIZE], blank.as_slice())).map_err(|x| e(&x))?;
    s.run(ort::inputs!["input" => view]).map_err(|x| e(&x))?;
    Ok(s)
}

type Part = (u32, u32, u32, u32);

/// The whole picture, then overlapping tiles near its own size (a big window shrunk to the model's size loses its small
/// buttons). Same cut as train/tiles.py in the goggles repo, which its scores were measured with.
fn tiles(w: u32, h: u32, tile: f32) -> Vec<Part> {
    let mut parts = vec![(0, 0, w, h)];
    let (fw, fh) = (w as f32, h as f32);
    if fw.max(fh) > tile * 1.2 {
        let (nx, ny) = ((fw / tile).round().max(1.0), (fh / tile).round().max(1.0));
        let (tw, th) = (fw / nx, fh / ny);
        let (ox, oy) = (tw * 0.15, th * 0.15);
        for j in 0..ny as u32 {
            for i in 0..nx as u32 {
                let (i, j) = (i as f32, j as f32);
                parts.push(((i * tw - ox).max(0.0) as u32, (j * th - oy).max(0.0) as u32, ((i + 1.0) * tw + ox).min(fw) as u32, ((j + 1.0) * th + oy).min(fh) as u32));
            }
        }
    }
    parts
}

fn digest(bgra: &[u8], w: u32, (x0, y0, x1, y1): Part) -> u64 {
    let mut s: u64 = 0xcbf29ce484222325;
    for y in y0..y1 {
        let row = &bgra[((y * w + x0) * 4) as usize..((y * w + x1) * 4) as usize];
        for c in row.chunks_exact(8) { s = (s ^ u64::from_le_bytes(c.try_into().unwrap())).wrapping_mul(0x100000001b3).rotate_left(23); }
        for c in row.chunks_exact(8).remainder() { s = (s ^ *c as u64).wrapping_mul(0x100000001b3); }
    }
    s
}

/// The tile as the model wants it: RGB planes, SIZE x SIZE (plain bilinear, as in training), normalised.
fn prepare(bgra: &[u8], w: u32, (x0, y0, x1, y1): Part) -> Vec<f32> {
    const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
    const STD: [f32; 3] = [0.229, 0.224, 0.225];
    let axis = |from: u32, to: u32| -> Vec<(usize, usize, f32)> {
        let n = (to - from) as f32;
        (0..SIZE).map(|i| {
            let p = ((i as f32 + 0.5) * n / SIZE as f32 - 0.5).clamp(0.0, n - 1.0);
            let a = p.floor();
            ((from + a as u32) as usize, (from + (a as u32 + 1).min(to - from - 1)) as usize, p - a)
        }).collect()
    };
    let (xs, ys) = (axis(x0, x1), axis(y0, y1));
    let mut out = vec![0f32; 3 * SIZE * SIZE];
    for (j, &(ya, yb, fy)) in ys.iter().enumerate() {
        for (i, &(xa, xb, fx)) in xs.iter().enumerate() {
            for c in 0..3 {
                let at = |x: usize, y: usize| bgra[(y * w as usize + x) * 4 + 2 - c] as f32;
                let top = at(xa, ya) * (1.0 - fx) + at(xb, ya) * fx;
                let low = at(xa, yb) * (1.0 - fx) + at(xb, yb) * fx;
                out[(c * SIZE + j) * SIZE + i] = ((top * (1.0 - fy) + low * fy) / 255.0 - MEAN[c]) / STD[c];
            }
        }
    }
    out
}

/// The model's answer for one part, in pixels of the whole picture.
fn decode(dets: &[f32], logits: &[f32], classes: usize, (x0, y0, x1, y1): Part, tile: bool, w: u32, h: u32) -> Vec<Found> {
    let (pw, ph) = ((x1 - x0) as f32, (y1 - y0) as f32);
    let mut out = vec![];
    for (d, l) in dets.chunks_exact(4).zip(logits.chunks_exact(classes)) {
        let (kind, best) = l.iter().take(KINDS.len()).enumerate().fold((0, f32::MIN), |m, (i, v)| if *v > m.1 { (i, *v) } else { m });
        let score = 1.0 / (1.0 + (-best).exp());
        if score < KEEP { continue; }
        let (l, t) = (((d[0] - d[2] / 2.0) * pw).max(0.0), ((d[1] - d[3] / 2.0) * ph).max(0.0));
        let (r, b) = (((d[0] + d[2] / 2.0) * pw).min(pw), ((d[1] + d[3] / 2.0) * ph).min(ph));
        if r - l < 4.0 || b - t < 4.0 { continue; }
        // cut by a tile's edge: the next tile or the whole picture has it complete
        if tile && ((l < 2.0 && x0 > 0) || (t < 2.0 && y0 > 0) || (r > pw - 2.0 && x1 < w) || (b > ph - 2.0 && y1 < h)) { continue; }
        out.push(Found { kind, score, l: l + x0 as f32, t: t + y0 as f32, r: r + x0 as f32, b: b + y0 as f32 });
    }
    out
}

fn iou(a: &Found, b: &Found) -> f32 {
    let i = (a.r.min(b.r) - a.l.max(b.l)).max(0.0) * (a.b.min(b.b) - a.t.max(b.t)).max(0.0);
    i / ((a.r - a.l) * (a.b - a.t) + (b.r - b.l) * (b.b - b.t) - i + 1e-6)
}

/// One box per control: of boxes that overlap by half or more, the surest stays.
fn merge(mut all: Vec<Found>) -> Vec<Found> {
    all.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut keep: Vec<Found> = vec![];
    for f in all { if keep.iter().all(|k| iou(k, &f) < 0.5) { keep.push(f); } }
    keep
}

/// Puts the words OCR read onto the controls that hold them. Answers with the controls and the text that is on none.
pub fn label(found: Vec<Found>, area: RECT, items: Vec<ocr::Item>) -> (Vec<Control>, Vec<(String, RECT)>) {
    let rects: Vec<RECT> = found.iter().map(|f| RECT { left: area.left + f.l as i32, top: area.top + f.t as i32, right: area.left + f.r.ceil() as i32, bottom: area.top + f.b.ceil() as i32 }).collect();
    let size = |r: &RECT| (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
    // each word goes to the smallest control its middle lies in (an item can run over two: "File Edit")
    let home = |r: &RECT| {
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        (0..rects.len()).filter(|i| { let b = &rects[*i]; b.left <= x && x <= b.right && b.top <= y && y <= b.bottom }).min_by_key(|i| size(&rects[*i]))
    };
    let homes: Vec<Vec<Option<usize>>> = items.iter().map(|it| it.words.iter().map(|w| home(&w.1)).collect()).collect();
    let mut count = vec![0usize; rects.len()];
    for h in homes.iter().flatten().flatten() { count[*h] += 1; }
    // a "control" with a whole paragraph in it is a panel or a text area: its text stays listed on its own
    let takes = |i: usize| count[i] <= 10;
    let mut names: Vec<Vec<&str>> = vec![vec![]; rects.len()];
    let mut rest = vec![];
    for (it, hs) in items.iter().zip(&homes) {
        if hs.iter().all(|h| !matches!(h, Some(i) if takes(*i))) { rest.push((it.text.clone(), it.rect)); continue; }
        let mut left: Vec<&(String, RECT)> = vec![];
        for (w, h) in it.words.iter().zip(hs) {
            match h { Some(i) if takes(*i) => names[*i].push(&w.0), _ => left.push(w) }
        }
        let text = left.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" ");
        if text.chars().filter(|c| c.is_alphanumeric()).count() >= 2 {
            let rect = left.iter().fold(left[0].1, |a, w| RECT { left: a.left.min(w.1.left), top: a.top.min(w.1.top), right: a.right.max(w.1.right), bottom: a.bottom.max(w.1.bottom) });
            rest.push((text, rect));
        }
    }
    let controls = found.iter().zip(rects).zip(names).map(|((f, rect), n)| Control { kind: KINDS[f.kind], name: n.join(" "), score: f.score, rect }).collect();
    (controls, rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn f(l: f32, t: f32, r: f32, b: f32, score: f32) -> Found { Found { kind: 0, score, l, t, r, b } }
    fn word(t: &str, l: i32, r: i32) -> (String, RECT) { (t.into(), RECT { left: l, top: 4, right: r, bottom: 16 }) }

    #[test]
    fn tiles_cover_the_picture() {
        assert_eq!(tiles(500, 400, 500.0).len(), 1);
        let p = tiles(2576, 1408, 500.0);
        assert_eq!(p.len(), 1 + 5 * 3);
        for (x, y) in [(0, 0), (2575, 1407), (1288, 704), (2575, 0)] {
            assert!(p[1..].iter().any(|q| q.0 <= x && x < q.2 && q.1 <= y && y < q.3));
        }
    }

    #[test]
    fn the_surest_of_two_overlapping_boxes_stays() {
        let k = merge(vec![f(0., 0., 20., 20., 0.4), f(1., 1., 21., 21., 0.9), f(60., 0., 80., 20., 0.3)]);
        assert_eq!(k.iter().map(|x| x.score).collect::<Vec<_>>(), [0.9, 0.3]);
    }

    #[test]
    fn words_name_the_control_they_are_on() {
        let item = ocr::Item { text: "File Edit notes".into(), rect: RECT { left: 5, top: 4, right: 200, bottom: 16 }, words: vec![word("File", 5, 30), word("Edit", 45, 70), word("notes", 150, 200)] };
        let (c, rest) = label(vec![f(0., 0., 35., 20., 0.9), f(40., 0., 75., 20., 0.8), f(80., 0., 100., 20., 0.8)], RECT::default(), vec![item]);
        assert_eq!(c.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["File", "Edit", ""]);
        assert_eq!(rest.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["notes"]);
    }

    #[test]
    fn a_picture_is_resized_and_put_in_rgb_order() {
        let px: Vec<u8> = [255u8, 0, 0, 0].repeat(10 * 10); // blue, in BGRA
        let t = prepare(&px, 10, (0, 0, 10, 10));
        assert!((t[0] - (0.0 - 0.485) / 0.229).abs() < 1e-4);
        assert!((t[2 * SIZE * SIZE] - (1.0 - 0.406) / 0.225).abs() < 1e-4);
    }
}
