//! What a message is made of besides its words: pictures, drawings, sounds and files that stand on their own line.
use anyhow::{Context as _, Result};
use gpui_kit::*;
use image::{ImageDecoder as _, ImageReader, RgbaImage, imageops::FilterType};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::Arc};

#[derive(Clone, Debug, PartialEq)]
pub enum Piece { Text(String), Image { alt: String, src: String }, Diagram { alt: String, src: String }, Media { video: bool, alt: String, src: String, remote: bool }, Files(Vec<String>) }

fn ends(s: &str, list: &[&str]) -> bool { let s = s.to_lowercase(); list.iter().any(|e| s.ends_with(e)) }
/// Some(true) for a video, Some(false) for a sound.
fn media_kind(s: &str) -> Option<bool> { if ends(s, &[".mp4", ".webm", ".mov", ".m4v"]) { Some(true) } else if ends(s, &[".mp3", ".wav", ".ogg", ".m4a", ".flac"]) { Some(false) } else { None } }
fn unwrap(s: &str) -> &str { let s = s.trim(); s.strip_prefix('<').and_then(|x| x.strip_suffix('>')).unwrap_or(s).trim() }
/// "![alt](target)" or "[alt](target)" alone on a line.
fn alone(line: &str, image: bool) -> Option<(String, String)> {
    let x = line.trim().strip_prefix(if image { "![" } else { "[" })?.strip_suffix(')')?; let (alt, dest) = x.split_once("](")?; let dest = unwrap(dest);
    (!alt.contains(']') && !dest.is_empty()).then(|| (alt.trim().to_string(), dest.to_string()))
}
fn scheme(s: &str) -> bool { s.split_once("://").is_some_and(|(a, _)| a.len() > 1 && a.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))) || s.to_lowercase().starts_with("data:") }
fn media_at(line: &str) -> Option<Piece> {
    let (alt, raw) = alone(line, true).or_else(|| alone(line, false)).or_else(|| {
        let l = line.trim(); if l.is_empty() || l.starts_with('[') || l.starts_with('!') { return None } if l.starts_with('<') && l.ends_with('>') { return Some((String::new(), unwrap(l).to_string())) }
        let b = l.as_bytes(); let local = (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')) || ["\\\\", "/", "./", ".\\", "../", "..\\"].iter().any(|p| l.starts_with(p)); let tight = !l.contains(char::is_whitespace);
        (local || (tight && l.contains(['/', '\\']))).then(|| (String::new(), l.to_string()))
    })?;
    if scheme(&raw) { if !raw.to_lowercase().starts_with("https://") { return None } let path = raw.split(['?', '#']).next().unwrap_or(""); return media_kind(path).map(|video| Piece::Media { video, alt, src: raw.clone(), remote: true }) }
    media_kind(&raw).map(|video| Piece::Media { video, alt, src: raw.clone(), remote: false })
}
fn picture_at(line: &str) -> Option<Piece> { let (alt, src) = alone(line, true)?; if scheme(&src) { return None } Some(if ends(&src, &[".html", ".htm", ".svg"]) { Piece::Diagram { alt, src } } else { Piece::Image { alt, src } }) }

/// A link's target as a file or folder; None for web links and anchors. "file:///D:/a%20b.md:12" is "D:/a b.md".
pub fn local_target(dest: &str) -> Option<String> {
    let mut d = unwrap(dest).to_string(); let low = d.to_lowercase();
    if let Some(r) = low.strip_prefix("file://") { let at = d.len() - r.len(); let rest = d[at..].strip_prefix("localhost").unwrap_or(&d[at..]).to_string(); let b = rest.as_bytes(); d = plain_percent(if b.len() > 2 && b[0] == b'/' && b[2] == b':' { &rest[1..] } else { &rest }); }
    else if scheme(&d) || d.starts_with('#') || ["mailto:", "javascript:", "tel:"].iter().any(|p| low.starts_with(p)) { return None }
    else if !d.contains(['/', '\\', '.']) { return None }
    if let Some((a, b)) = d.rsplit_once('#') && b.trim_start_matches('L').starts_with(|c: char| c.is_ascii_digit()) { d = a.into(); }
    for _ in 0..2 { if let Some((a, b)) = d.rsplit_once(':') && !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit()) { d = a.into(); } }
    (!d.is_empty()).then_some(d)
}
pub fn plain_percent(s: &str) -> String {
    let b = s.as_bytes(); let mut out = vec![]; let mut i = 0;
    while i < b.len() { if b[i] == b'%' && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) { out.push(v); i += 3; } else { out.push(b[i]); i += 1; } }
    String::from_utf8(out).unwrap_or_else(|_| s.into())
}
/// Windows paths in links survive Markdown's backslash rules when they are written with slashes; a link to nothing becomes its words.
fn mend_links(line: &str) -> String {
    let mut out = String::new(); let mut rest = line; let mut code = false;
    while let Some(i) = rest.find(['`', '[']) {
        out.push_str(&rest[..i]); if rest[i..].starts_with('`') { code = !code; out.push('`'); rest = &rest[i + 1..]; continue }
        let tail = &rest[i..]; let image = out.ends_with('!');
        let hit = (!code && !image).then(|| { let end = tail.find("](")?; let label = &tail[1..end]; if label.is_empty() || label.contains(['[', ']']) { return None } let d = &tail[end + 2..];
            let stop = if d.starts_with('<') { d.find(">)")? + 1 } else { let mut deep = 0; d.char_indices().find_map(|(i, c)| match c { '(' => { deep += 1; None } ')' if deep == 0 => Some(i), ')' => { deep -= 1; None } c if c.is_whitespace() => Some(usize::MAX), _ => None }).filter(|i| *i != usize::MAX)? };
            Some((label, &d[..stop], end + 2 + stop + 1)) }).flatten();
        match hit {
            Some((label, dest, used)) => { let web = dest.to_lowercase(); if web.starts_with("http://") || web.starts_with("https://") { out.push_str(&tail[..used]); } else if let Some(t) = local_target(dest) { out.push_str(&format!("[{label}](<{}>)", t.replace('\\', "/"))); } else { out.push_str(label); } rest = &tail[used..]; }
            None => { out.push('['); rest = &tail[1..]; }
        }
    }
    out.push_str(rest); out
}

const MARK: &str = "Attachments (open these files):\n";
fn full(p: &str) -> bool { let b = p.as_bytes(); p.starts_with('/') || (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')) }
/// Cuts a message into its pieces, in order. Files the user sent along (`mine`) become one piece at the end.
pub fn pieces(text: &str, mine: bool) -> Vec<Piece> {
    let text = text.replace("\r\n", "\n"); let mut files = vec![]; let mut words = text.as_str();
    if mine && let Some(i) = text.rfind(MARK) { let l: Vec<_> = text[i + MARK.len()..].split('\n').collect(); if l.iter().all(|x| x.strip_prefix("- ").is_some_and(full)) { for x in l { let p = x[2..].to_string(); if !files.contains(&p) { files.push(p); } } words = text[..i].trim_end(); } }
    let mut out = vec![]; let mut run = String::new(); let mut fence = false;
    let mut flush = |run: &mut String, out: &mut Vec<Piece>| { let x = run.trim_matches('\n'); if !x.trim().is_empty() { out.push(Piece::Text(x.to_string())); } run.clear(); };
    for line in words.split('\n') {
        if line.trim_start().starts_with("```") { fence = !fence; } else if !fence {
            if let Some(p) = media_at(line).or_else(|| picture_at(line)) { flush(&mut run, &mut out); out.push(p); continue }
            run.push_str(&mend_links(line)); run.push('\n'); continue
        }
        run.push_str(line); run.push('\n');
    }
    flush(&mut run, &mut out); if !files.is_empty() { out.push(Piece::Files(files)); } out
}
/// The first sentence, for messages that fold to one line.
pub fn first_sentence(text: &str) -> String {
    let mut flat = String::new(); let mut fence = false;
    for l in text.lines() { if l.trim_start().starts_with("```") { fence = !fence; continue } if !fence { flat.push_str(l); flat.push(' '); } }
    let flat = flat.chars().filter(|c| !"#>*`".contains(*c)).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" "); let c: Vec<char> = flat.chars().collect();
    let end = (20..c.len()).find(|i| ".!?:".contains(c[*i]) && c.get(i + 1).is_none_or(|x| x.is_whitespace())).map_or(c.len(), |i| i + 1);
    if end > 180 { format!("{}…", c[..179].iter().collect::<String>().trim_end()) } else { c[..end].iter().collect() }
}

/// A picture ready to draw, with its size on screen. `full` is the file behind it.
#[derive(Clone)] pub enum Drawn { Still(Arc<RenderImage>), File(PathBuf) }
impl Drawn { pub fn source(&self) -> ImageSource { match self { Drawn::Still(i) => i.clone().into(), Drawn::File(p) => p.clone().into() } } }
#[derive(Clone)] pub struct Pic { pub image: Drawn, pub w: f32, pub h: f32, pub full: PathBuf, /// Drawn much smaller than it is.
    pub big: bool }
#[derive(Clone)] pub enum Load { Wait, Missing, Ready(Pic) }

fn frame(mut p: RgbaImage) -> Arc<RenderImage> { for x in p.chunks_exact_mut(4) { x.swap(0, 2); } Arc::new(RenderImage::new(vec![image::Frame::new(p)])) }
/// Reads a picture and makes it as big as it is shown (twice that, for sharp screens), upright as the camera held it.
pub fn picture(file: &Path, box_w: f32, box_h: f32, cover: bool) -> Result<Pic> {
    let mut d = ImageReader::open(file)?.with_guessed_format()?.into_decoder()?; let turn = d.orientation().unwrap_or(image::metadata::Orientation::NoTransforms); let mut p = image::DynamicImage::from_decoder(d)?; p.apply_orientation(turn);
    let (w, h) = (p.width() as f32, p.height() as f32); let k = if cover { (box_w / w).max(box_h / h) } else { (box_w / w).min(box_h / h).min(1.) }; let (sw, sh) = ((w * k).max(1.), (h * k).max(1.));
    if ends(&file.to_string_lossy(), &[".gif"]) && !cover { return Ok(Pic { image: Drawn::File(file.into()), w: sw, h: sh, full: file.into(), big: false }) }
    let p = if sw * 2. < w { p.resize_exact((sw * 2.) as u32, (sh * 2.) as u32, FilterType::Triangle) } else { p }; let mut p = p.into_rgba8();
    if cover { let (bw, bh) = ((box_w / sw * p.width() as f32).round().max(1.) as u32, (box_h / sh * p.height() as f32).round().max(1.) as u32); let (x, y) = ((p.width().saturating_sub(bw)) / 2, (p.height().saturating_sub(bh)) / 2); p = image::imageops::crop_imm(&p, x, y, bw.min(p.width()), bh.min(p.height())).to_image(); return Ok(Pic { image: Drawn::Still(frame(p)), w: box_w, h: box_h, full: file.into(), big: false }) }
    Ok(Pic { image: Drawn::Still(frame(p)), w: sw, h: sh, full: file.into(), big: false })
}

/// A still of a video, as Windows shows it in its folders.
#[cfg(windows)]
pub fn still(file: &Path, box_w: f32, box_h: f32) -> Result<Pic> {
    use windows::{Win32::{Foundation::SIZE, Graphics::Gdi::{BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC}, System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize}, UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY}}, core::HSTRING};
    struct Com(bool); impl Drop for Com { fn drop(&mut self) { if self.0 { unsafe { CoUninitialize() } } } }
    let path = file.to_string_lossy().replace('/', "\\");
    let p = unsafe {
        let _com = Com(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok()); let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        let map = item.GetImage(SIZE { cx: (box_w * 2.) as i32, cy: (box_h * 2.) as i32 }, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK)?;
        let mut b = BITMAP::default(); GetObjectW(map.into(), size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as *mut _)); let (w, h) = (b.bmWidth.max(0), b.bmHeight.abs()); let mut px = vec![0u8; w as usize * h as usize * 4];
        let mut info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let dc = GetDC(None); let rows = GetDIBits(dc, map, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS); ReleaseDC(None, dc); let _ = DeleteObject(map.into());
        if rows == 0 || w == 0 { anyhow::bail!("no still") } for x in px.chunks_exact_mut(4) { x.swap(0, 2); x[3] = 255; } RgbaImage::from_raw(w as u32, h as u32, px).ok_or_else(|| anyhow::anyhow!("no still"))?
    };
    // A small video is shown as large as the others: its still is only there to be clicked.
    let (w, h) = (p.width() as f32, p.height() as f32); let k = (box_w / w).min(box_h / h); Ok(Pic { image: Drawn::Still(frame(p)), w: w * k, h: h * k, full: file.into(), big: false })
}
#[cfg(not(windows))]
pub fn still(_: &Path, _: f32, _: f32) -> Result<Pic> { anyhow::bail!("no still") }

/// The custom properties of a style sheet. Rules for a light screen are left out: the app is dark.
fn vars(css: &str) -> HashMap<String, String> {
    let mut out = HashMap::new(); let mut stack: Vec<bool> = vec![]; let mut run = String::new();
    let mut take = |run: &mut String, light: bool| { if !light && let Some((k, v)) = run.split_once(':') && k.trim().starts_with("--") { out.insert(k.trim().to_string(), v.replace("!important", "").trim().to_string()); } run.clear(); };
    for c in css.chars() { match c { '{' => { let light = stack.last().copied().unwrap_or(false) || run.to_lowercase().contains("light"); stack.push(light); run.clear(); } '}' => { take(&mut run, stack.last().copied().unwrap_or(false)); stack.pop(); } ';' => take(&mut run, stack.last().copied().unwrap_or(false)), c => run.push(c) } }
    out
}
fn put_vars(s: &str, v: &HashMap<String, String>) -> String {
    let mut s = s.to_string();
    for _ in 0..6 {
        let Some(_) = s.find("var(") else { break }; let mut out = String::new(); let mut rest = s.as_str();
        while let Some(i) = rest.find("var(") { out.push_str(&rest[..i]); let t = &rest[i + 4..]; let mut deep = 1; let end = t.char_indices().find_map(|(i, c)| { match c { '(' => deep += 1, ')' => deep -= 1, _ => {} } (deep == 0).then_some(i) }).unwrap_or(t.len()); let (name, other) = t[..end].split_once(',').map_or((t[..end].trim(), None), |(a, b)| (a.trim(), Some(b.trim()))); out.push_str(v.get(name).map(String::as_str).or(other).unwrap_or("none")); rest = t.get(end + 1..).unwrap_or(""); }
        out.push_str(rest); s = out;
    }
    s
}
fn between<'a>(s: &'a str, a: &str, b: &str) -> Vec<&'a str> { let mut out = vec![]; let mut rest = s; while let Some(i) = rest.find(a) { let t = &rest[i + a.len()..]; let Some(g) = t.find('>') else { break }; let Some(e) = t.find(b) else { break }; if g < e { out.push(&t[g + 1..e]); } rest = &t[e + b.len()..]; } out }
/// The drawing inside a page: its svg with the page's colours and rules written into it, on `paper`.
pub fn drawing(text: &str, paper: &str) -> Option<String> {
    let low = text.to_lowercase(); let start = low.find("<svg")?; let mut deep = 0; let mut at = start; let end = loop { let (o, c) = (low[at..].find("<svg"), low[at..].find("</svg>")?); if let Some(o) = o && o < c { deep += 1; at += o + 4; } else { deep -= 1; at += c + 6; if deep == 0 { break at } } };
    let css = between(&text[..start], "<style", "</style>").join("\n"); let inner = between(&text[start..end], "<style", "</style>").join("\n"); let mut v = vars(&format!("{css}\n{inner}")); for k in ["--color-paper", "--paper"] { v.insert(k.into(), paper.into()); }
    let mut svg = put_vars(&text[start..end], &v); for (a, b) in [("&nbsp;", "\u{a0}"), ("&middot;", "·"), ("&rarr;", "→"), ("&larr;", "←"), ("&ndash;", "–"), ("&mdash;", "—"), ("&hellip;", "…"), ("&times;", "×"), ("#2d3142", paper), ("#2D3142", paper)] { svg = svg.replace(a, b); }
    let head = svg.find('>')?; let mut extra = String::new(); if !svg[..head].contains("xmlns=") { extra.push_str(" xmlns=\"http://www.w3.org/2000/svg\""); } if svg.contains("xlink:") && !svg[..head].contains("xmlns:xlink") { extra.push_str(" xmlns:xlink=\"http://www.w3.org/1999/xlink\""); } if !svg[..head].contains(" color=") { extra.push_str(" color=\"#f2f2f2\""); }
    let rules = put_vars(&css, &v).replace("]]>", ""); let cut = if svg[..head].ends_with('/') { head - 1 } else { head };
    Some(format!("{}{extra}{}<style><![CDATA[{rules}]]></style>{}", &svg[..cut], &svg[cut..=head], &svg[head + 1..]))
}
/// Draws it, then keeps only what is really drawn: page-style drawings leave empty bands round themselves.
pub fn diagram(text: &str, file: &Path, paper: Rgba, svg: &SvgRenderer) -> Result<Pic> {
    let hex = format!("#{:02x}{:02x}{:02x}", (paper.r * 255.).round() as u8, (paper.g * 255.).round() as u8, (paper.b * 255.).round() as u8); let x = drawing(text, &hex).context("no drawing in it")?;
    let r = svg.render_parsed(&svg.parse_svg(x.as_bytes())?, 1.)?; let (w, h) = (r.size(0).width.0 as u32, r.size(0).height.0 as u32); let p = r.as_bytes(0).context("empty")?.to_vec(); let ground = [(paper.b * 255.) as i32, (paper.g * 255.) as i32, (paper.r * 255.) as i32];
    let (mut a, mut b, mut c, mut d) = (w, h, 0, 0); for (i, q) in p.chunks_exact(4).enumerate() { if q[3] > 12 && (0..3).any(|k| (q[k] as i32 - ground[k]).abs() > 10) { let (x, y) = (i as u32 % w, i as u32 / w); a = a.min(x); b = b.min(y); c = c.max(x); d = d.max(y); } }
    anyhow::ensure!(c >= a && d >= b, "nothing drawn"); let pad = 24; let (a, b) = (a.saturating_sub(pad), b.saturating_sub(pad)); let (c, d) = ((c + pad).min(w - 1), (d + pad).min(h - 1)); let all = RgbaImage::from_raw(w, h, p).context("size")?; let cut = image::imageops::crop_imm(&all, a, b, c - a + 1, d - b + 1).to_image();
    let (nw, nh) = (cut.width() as f32 / 2., cut.height() as f32 / 2.); let shown = nw.min(nw * 320. / nh); Ok(Pic { image: Drawn::Still(Arc::new(RenderImage::new(vec![image::Frame::new(cut)]))), w: shown, h: shown * nh / nw, full: file.into(), big: shown.min(832.) < nw * 0.7 })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn pictures_stand_on_their_own() {
        let p = pieces("Bak:\n![ekran](D:\\a b\\x.png)\nve\n![akış](<D:/y z/f.html>)\n![klip](D:/v.mp4)\nD:\\ses kaydı.mp3\nson", false);
        assert_eq!(p, vec![Piece::Text("Bak:".into()), Piece::Image { alt: "ekran".into(), src: "D:\\a b\\x.png".into() }, Piece::Text("ve".into()), Piece::Diagram { alt: "akış".into(), src: "D:/y z/f.html".into() }, Piece::Media { video: true, alt: "klip".into(), src: "D:/v.mp4".into(), remote: false }, Piece::Media { video: false, alt: "".into(), src: "D:\\ses kaydı.mp3".into(), remote: false }, Piece::Text("son".into())]);
        assert_eq!(pieces("```\n![x](a.png)\n```", false).len(), 1); assert_eq!(pieces("![x](https://a.b/c.png)", false), vec![Piece::Text("![x](https://a.b/c.png)".into())]);
    }
    #[::core::prelude::v1::test] fn sent_files_come_apart_from_the_words() {
        assert_eq!(pieces("Bak\n\nAttachments (open these files):\n- D:\\a.png\n- D:\\a.png", true), vec![Piece::Text("Bak".into()), Piece::Files(vec!["D:\\a.png".into()])]); assert_eq!(pieces("Attachments (open these files):\n- yok", true).len(), 1);
    }
    #[::core::prelude::v1::test] fn links_to_files_keep_their_path() {
        assert_eq!(mend_links("Bak [not](D:\\Fatih\\.dispatch\\a.md:12) ve [web](https://x.y) `[a](b.c)`"), "Bak [not](<D:/Fatih/.dispatch/a.md>) ve [web](https://x.y) `[a](b.c)`"); assert_eq!(mend_links("[x](src/(app)/page.tsx) [boş](#bas) dizi[0](1)"), "[x](<src/(app)/page.tsx>) boş dizi0");
        assert_eq!(local_target("file:///D:/a%20b.md#L4").as_deref(), Some("D:/a b.md")); assert_eq!(local_target("https://x.y"), None); assert_eq!(local_target("D:/x.rs:10:4").as_deref(), Some("D:/x.rs"));
    }
    #[::core::prelude::v1::test] fn a_long_report_folds_to_its_first_sentence() { assert_eq!(first_sentence("## Rapor\n**Bitti**: iki dosya değişti. Sonra"), "Rapor Bitti: iki dosya değişti."); assert!(first_sentence(&"a".repeat(400)).chars().count() == 180); }
    #[::core::prelude::v1::test] fn a_page_gives_its_drawing_with_its_colours() {
        let d = drawing("<html><style>:root{--color-ink:#fff;--color-paper:#000} @media (prefers-color-scheme: light){:root{--color-ink:#111}} .n{fill:var(--color-paper)}</style><svg viewBox=\"0 0 10 10\"><rect class=\"n\" stroke=\"var(--color-ink)\"/></svg></html>", "#123456").unwrap();
        assert!(d.contains("stroke=\"#fff\"") && d.contains(".n{fill:#123456}") && d.contains("xmlns="), "{d}");
    }
}
