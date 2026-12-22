//! The version in the bottom bar: a check on click, the progress of a download, then a button. What changed is shown before
//! the app restarts, when the release has a note.
use super::{Shell, kit::*, overlay::modal};
use crate::{motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::text::{TextView, TextViewState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::rc::Rc;

/// What this version brought, when it came with a note: the first line of release-notes.md names the version it belongs to.
pub fn note() -> Option<&'static str> { note_for(include_str!("../../../desktop/release-notes.md"), env!("CARGO_PKG_VERSION")) }
fn note_for<'a>(file: &'a str, version: &str) -> Option<&'a str> { let (head, text) = file.split_once('\n')?; (head.trim_start_matches('#').trim() == version && !text.trim().is_empty()).then(|| text.trim()) }

/// The words of the bottom bar, and whether an update is ready to install.
pub fn words(u: &Value, said: &str) -> (String, bool) {
    let g = |k: &str| u[k].as_str().unwrap_or(""); let now = if g("current").is_empty() { env!("CARGO_PKG_VERSION") } else { g("current") }; let next = g("available");
    if u["ready"] == json!(true) { return (format!("Update to {next}"), true) }
    let cut = !g("error").is_empty() && u["checking"] != json!(true);
    let more = if !next.is_empty() && cut { format!(" · {next} stopped at {}%, goes on by itself", u["progress"].as_f64().unwrap_or(0.).round()) } else if !next.is_empty() { format!(" · downloading {next} · {}%", u["progress"].as_f64().unwrap_or(0.).round()) } else if u["checking"] == json!(true) { " · checking…".into() } else if !said.is_empty() { format!(" · {said}") } else { String::new() };
    (format!("v{now}{more}"), false)
}
impl Shell {
    pub(super) fn version(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let u = &self.store.read(cx).update; let (text, ready) = words(u, &self.badge); let can = u["enabled"] == json!(true) && u["checking"] != json!(true);
        if ready { let b = button("update", text, true, false, cx).h(px(26.)).text_size(px(12.)).on_click(cx.listener(|s, _, _, cx| { let n = s.store.read(cx).update["notes"].as_str().unwrap_or("").to_string(); s.mine = false; s.notes = Some(cx.new(|cx| TextViewState::markdown(&n, cx))); cx.notify(); })); return motion::rise(b, "update-in", 6., 0, cx).into_any_element() }
        row().id("version").control("Check for updates").child(mono(text, 11., cx).text_color(th.text_3)).when(can, |d| d.cursor_pointer().hover(|s| s.opacity(0.7)).on_click(cx.listener(|s, _, _, cx| {
            let me = cx.entity().downgrade(); s.store.update(cx, |s, cx| s.call("update:check", json!([]), cx, move |s, v, cx| { let none = v["available"].as_str().unwrap_or("").is_empty(); let bad = !v["error"].as_str().unwrap_or("").is_empty(); s.update = v; let said = if bad { "update check failed" } else if none { "up to date" } else { "" };
                cx.spawn(async move |_, cx| { let _ = me.update(cx, |s, cx| { s.badge = said.into(); cx.notify(); }); cx.background_executor().timer(std::time::Duration::from_secs(4)).await; let _ = me.update(cx, |s, cx| { s.badge.clear(); cx.notify(); }); }).detach(); }));
        }))).into_any_element()
    }
    /// Next to the version: what this version brought. A red dot until it was opened once.
    pub(super) fn notes_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        note()?; let th = t(cx); let h = th.hover; let seen = self.seen;
        Some(row().relative().id("whats-new").control("What's new").size(px(24.)).flex_none().justify_center().rounded_full().cursor_pointer().soft(h).child(icon("notes", 14., if seen { th.text_3 } else { th.text }))
            .when(!seen, |d| d.child(div().absolute().top(px(1.)).right(px(1.)).child(motion::dot(7., th.danger, None, 0.45, 1400))))
            .tooltip(|_, cx| super::picker::hint(tr("What's new").to_string(), cx))
            .on_click(cx.listener(|s, _, _, cx| { s.seen = true; crate::native::set_pref("notes-seen", env!("CARGO_PKG_VERSION")); s.mine = true; s.notes = Some(cx.new(|cx| TextViewState::markdown(note().unwrap_or(""), cx))); cx.notify(); })).into_any_element())
    }
    pub(super) fn notes_view(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let n = self.notes.clone()?; let th = t(cx); let u = &self.store.read(cx).update; let next = u["available"].as_str().unwrap_or("").to_string(); let has = !u["notes"].as_str().unwrap_or("").is_empty();
        let me = cx.entity().downgrade(); let shut = Rc::new(move |_: &mut Window, cx: &mut App| { let _ = me.update(cx, |s, cx| { s.notes = None; cx.notify(); }); }); let s2 = shut.clone();
        if self.mine {
            let body = div().text_size(px(13.5)).line_height(relative(1.55)).child(TextView::new(&n).selectable(true)); let foot = row().justify_end().child(button("notes-no", "Close", true, false, cx).on_click(move |_, w, cx| s2(w, cx)));
            return Some(modal("update-notes", format!("What's new in {}", env!("CARGO_PKG_VERSION")), 520., body.into_any_element(), foot.into_any_element(), shut, window, cx))
        }
        let body = col().gap(px(14.)).when(has, |d| d.child(display("What changed", 15., cx).text_color(th.text_3)).child(div().text_size(px(13.5)).line_height(relative(1.55)).child(TextView::new(&n).selectable(true))))
            .child(div().text_size(px(12.5)).line_height(relative(1.5)).text_color(th.text_2).child(crate::lang::literal("Dispatch restarts to install it. Running agents stop and resume afterwards; your chats, templates and settings stay.")));
        let foot = row().justify_end().gap(px(8.)).child(button("notes-no", "Cancel", false, false, cx).on_click(move |_, w, cx| s2(w, cx))).child(button("notes-yes", "Update", true, false, cx).on_click(cx.listener(|s, _, _, cx| { s.notes = None; s.store.update(cx, |s, cx| s.act("update:install", json!([]), cx)); cx.notify(); })));
        Some(modal("update-notes", format!("Update to Dispatch {next}"), 520., body.into_any_element(), foot.into_any_element(), shut, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn a_note_belongs_to_one_version() { assert_eq!(note_for("0.2.0\n- a\n", "0.2.0"), Some("- a")); assert_eq!(note_for("# 0.2.0\r\n- a", "0.2.0"), Some("- a")); assert_eq!(note_for("0.2.0\n- a", "0.2.1"), None); assert_eq!(note_for("0.2.0\n\n", "0.2.0"), None); }
    #[::core::prelude::v1::test] fn the_bottom_bar_says_where_an_update_is() {
        assert_eq!(words(&json!({ "current": "0.2.0" }), ""), ("v0.2.0".into(), false)); assert_eq!(words(&json!({ "current": "0.2.0" }), "up to date").0, "v0.2.0 · up to date");
        assert_eq!(words(&json!({ "current": "0.2.0", "available": "0.2.1", "progress": 41.6 }), "").0, "v0.2.0 · downloading 0.2.1 · 42%"); assert_eq!(words(&json!({ "available": "0.2.1", "ready": true }), ""), ("Update to 0.2.1".into(), true));
        let broken = json!({ "current": "0.2.0", "available": "0.2.1", "progress": 41.6, "error": "The connection broke off." }); assert_eq!(words(&broken, "").0, "v0.2.0 · 0.2.1 stopped at 42%, goes on by itself"); let mut again = broken; again["checking"] = json!(true); assert_eq!(words(&again, "").0, "v0.2.0 · downloading 0.2.1 · 42%");
    }
}
