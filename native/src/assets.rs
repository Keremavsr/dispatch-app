//! Art, icons and fonts built into the program, with the GPUI Kit icons behind them.
use crate::pic::{Pic, img};
use gpui_kit::*;
use rust_embed::RustEmbed;
use std::borrow::Cow;
#[derive(RustEmbed)]
#[folder = "assets"]
pub struct Files;
impl Files { pub fn fonts() -> Vec<Cow<'static, [u8]>> { Files::iter().filter(|f| f.ends_with(".ttf")).filter_map(|f| Files::get(&f)).map(|f| f.data).collect() } }
pub struct Source;
impl AssetSource for Source {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> { if let Some(f) = Files::get(path) { return Ok(Some(f.data)) } gpui_kit::assets::Assets.load(path) }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> { gpui_kit::assets::Assets.list(path) }
}

/// The icons an added provider can have: id, name, file.
pub fn icons() -> &'static [(String, String, String)] {
    static ALL: std::sync::OnceLock<Vec<(String, String, String)>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| { let v: Vec<serde_json::Value> = Files::get("providers/icons.json").and_then(|f| serde_json::from_slice(&f.data).ok()).unwrap_or_default(); let g = |v: &serde_json::Value, k: &str| v[k].as_str().unwrap_or("").to_string(); v.iter().map(|i| (g(i, "id"), g(i, "label"), g(i, "src"))).collect() })
}
thread_local! { static PICTURES: std::cell::RefCell<std::collections::HashMap<String, std::sync::Arc<Image>>> = Default::default(); static OWN: std::cell::RefCell<std::collections::HashMap<String, String>> = Default::default(); }
/// One of ours by its id, or the user's own picture (a data address).
pub fn custom_icon(id: &str) -> Pic {
    if let Some(body) = id.strip_prefix("data:image/png;base64,") {
        let p = PICTURES.with_borrow_mut(|m| m.entry(id.to_string()).or_insert_with(|| { use base64::Engine as _; std::sync::Arc::new(Image::from_bytes(ImageFormat::Png, base64::engine::general_purpose::STANDARD.decode(body).unwrap_or_default())) }).clone()); return img(p).rounded(px(4.))
    }
    img(SharedString::from(icons().iter().find(|i| i.0 == id).map_or("providers/local.svg".to_string(), |i| i.2.clone())))
}
/// Remembers which icon every added provider has.
pub fn learn_icons(templates: &serde_json::Value) { if let Some(l) = templates["localProviders"].as_array() { OWN.with_borrow_mut(|m| { m.clear(); for p in l { if let (Some(id), Some(icon)) = (p["id"].as_str(), p["icon"].as_str()) { if m.is_empty() { m.insert("local".into(), icon.into()); } m.insert(id.into(), icon.into()); } } }); } }
pub fn own_icon(provider: &str) -> Pic { custom_icon(&OWN.with_borrow(|m| m.get(provider).cloned()).unwrap_or_default()) }

pub fn text(path: &str) -> Option<String> { Files::get(path).and_then(|f| String::from_utf8(f.data.into_owned()).ok()) }
pub fn bytes(path: &str) -> Option<Vec<u8>> { Files::get(path).map(|f| f.data.into_owned()) }
