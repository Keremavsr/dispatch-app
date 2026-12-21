//! The language of the interface. English is the source; Turkish replaces whole strings of the interface. Chats, terminals
//! and the editor are never touched.
use gpui_kit::SharedString;
use std::{collections::HashMap, sync::{LazyLock, atomic::{AtomicBool, Ordering::Relaxed}}};

static WORDS: LazyLock<HashMap<String, String>> = LazyLock::new(|| serde_json::from_str(include_str!("tr.json")).expect("tr.json"));
static TURKISH: AtomicBool = AtomicBool::new(false);
pub fn turkish() -> bool { TURKISH.load(Relaxed) }
pub fn code() -> &'static str { if turkish() { "tr" } else { "en" } }
pub fn load() { TURKISH.store(crate::native::pref("lang").as_deref() == Some("tr"), Relaxed); }
pub fn set(lang: &str) { crate::native::set_pref("lang", lang); TURKISH.store(lang == "tr", Relaxed); }
/// The same words in the language of the interface.
pub fn tr(text: impl Into<SharedString>) -> SharedString { let s = text.into(); if turkish() { known(&s).map(SharedString::from).unwrap_or(s) } else { s } }
fn known(s: &str) -> Option<&'static str> { WORDS.get(s.trim()).map(|w| w.as_str()) }
/// Capitals for headings: Turkish has two kinds of i, names keep theirs.
pub fn heading(text: impl Into<SharedString>) -> String { let s = text.into(); if let Some(t) = known(&s).filter(|_| turkish()) { t.replace('i', "İ").replace('ı', "I").to_uppercase() } else { s.to_uppercase() } }

/// UI literals only. User data and command arguments must keep their original spelling.
pub fn literal(text: &'static str) -> &'static str {
    if turkish() { known(text).unwrap_or(text) } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn routing_terms_are_translated_and_brands_are_preserved() {
        for provider in ["Claude", "Codex", "Antigravity", "GitHub Copilot", "OpenCode", "Qoder"] {
            assert_eq!(known(provider).unwrap_or(provider), provider);
        }
        assert_eq!(known("Extensions"), Some("Uzantılar"));
        assert_eq!(known("Plugins"), Some("Eklentiler"));
        assert_eq!(known("Memory"), Some("Hafıza"));
        assert_eq!(known("Open memory"), Some("Hafızayı aç"));
        for term in ["unclassified model","No eligible worker model with current limits","Manual","Suggest only","Automatic","Model selection","Balanced","Save quota","Prioritize quality","Task coordination","Track my live usage","Selected","Suggested"] {
            assert!(known(term).is_some(), "{term}");
        }
    }
    #[::core::prelude::v1::test] fn the_dictionary_is_whole() { assert!(WORDS.len() > 300); assert_eq!(known("Settings"), Some("Ayarlar")); assert_eq!(known("no such words"), None); assert!(WORDS.values().all(|v| !v.trim().is_empty())); }
}
