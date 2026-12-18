//! Media an agent shows in the chat: only real files inside the allowed folders, only common pictures, videos and sounds.
use super::js::{ext, inside, real, trim};
use serde_json::{Value, json};
use std::fs;
pub fn mime(file: &str) -> Option<&'static str> { Some(match ext(file).as_str() { ".png" => "image/png", ".jpg" | ".jpeg" => "image/jpeg", ".gif" => "image/gif", ".webp" => "image/webp", ".mp4" | ".m4v" => "video/mp4", ".webm" => "video/webm", ".mov" => "video/quicktime", ".mp3" => "audio/mpeg", ".wav" => "audio/wav", ".ogg" => "audio/ogg", ".m4a" => "audio/mp4", ".flac" => "audio/flac", _ => return None }) }
/// The Files panel shows a few more.
fn more(file: &str) -> Option<&'static str> { Some(match ext(file).as_str() { ".bmp" => "image/bmp", ".ico" => "image/x-icon", ".avif" => "image/avif", ".ogv" => "video/ogg", ".mkv" => "video/x-matroska", ".opus" | ".oga" => "audio/ogg", ".aac" => "audio/aac", _ => return None }) }
pub fn kind(file: &str) -> Option<&'static str> { mime(file)?.split('/').next() }
fn allowed(file: &str, roots: &[String]) -> Option<String> { let f = trim(file); if f.is_empty() || super::js::len(file) > 2000 { return None } let full = real(f)?; roots.iter().filter(|r| !r.is_empty()).filter_map(|r| real(r)).any(|r| inside(&r, &full)).then_some(full) }
fn size(full: &str, most: u64) -> Option<fs::Metadata> { fs::metadata(full).ok().filter(|m| m.is_file() && m.len() <= most) }
/// { path, kind, mime, size } of an allowed file under one of the roots.
pub fn info(file: &str, roots: &[String]) -> Option<Value> { let f = allowed(file, roots)?; let (k, m) = (kind(&f)?, mime(&f)?); let s = size(&f, if k == "image" { 15 << 20 } else { 500 << 20 })?; Some(json!({ "path": f, "kind": k, "mime": m, "size": s.len() })) }
/// What the Files panel plays: up to 2 GB, only from the open project.
pub fn workspace_media(file: &str, ws: &str) -> Option<Value> {
    if trim(file).is_empty() || ws.is_empty() { return None } let f = real(file)?; if !inside(&real(ws)?, &f) { return None } let m = mime(&f).or_else(|| more(&f))?; let s = size(&f, 2 << 30)?; let t = s.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(json!({ "path": f, "kind": m.split('/').next(), "mime": m, "size": s.len(), "mtime": t.as_secs() as f64 * 1000. + f64::from(t.subsec_nanos()) / 1e6 }))
}
/// data: address of an allowed picture.
pub fn image_data(file: &str, roots: &[String]) -> Option<String> { use base64::Engine as _; let i = info(file, roots).filter(|i| i["kind"] == "image")?; Some(format!("data:{};base64,{}", i["mime"].as_str()?, base64::engine::general_purpose::STANDARD.encode(fs::read(i["path"].as_str()?).ok()?))) }
/// "bytes=..." against a size: first and last byte.
pub fn range(header: &str, size: u64) -> Option<(u64, u64)> {
    let h = trim(header); if size == 0 || !h.get(..6)?.eq_ignore_ascii_case("bytes=") { return None } let (a, b) = h[6..].split_once('-')?; if !a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit()) || (a.is_empty() && b.is_empty()) { return None } let n = |s: &str| s.parse::<u64>().unwrap_or(u64::MAX);
    let (start, end) = if a.is_empty() { if n(b) == 0 { return None } (size.saturating_sub(n(b)), size - 1) } else { (n(a), if b.is_empty() { size - 1 } else { n(b).min(size - 1) }) }; (start <= end).then_some((start, end))
}
/// A diagram shown in the chat: an .html or .svg file inside the allowed folders, as text.
pub fn diagram(file: &str, roots: &[String]) -> Option<Value> { let f = allowed(file, roots)?; let e = ext(&f); if ![".html", ".htm", ".svg"].contains(&e.as_str()) { return None } size(&f, 4 << 20)?; Some(json!({ "path": f, "kind": if e == ".svg" { "svg" } else { "html" }, "text": super::js::read_text(f.as_ref())? })) }
