//! Cards that show while the pointer rests on something: how much of a plan is left, and who an agent is.
use super::{Shell, kit::*, pages::provider_name};
use crate::{model::Agent, motion::{self, Soft as _}, theme::t};
use gpui_kit::{prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, PartialEq)]
pub enum About { Usage(&'static str), Agent(String) }
/// The card on screen, the thing it belongs to, and a number that goes up each time one opens.
pub struct Card { pub about: About, at: Bounds<Pixels>, id: u64 }

fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
pub fn at(iso: &str) -> Option<jiff::Timestamp> { iso.parse().ok() }
/// "3 h 12 m", "2 d 4 h", "now".
pub fn reset_in(iso: &str, now: jiff::Timestamp) -> String {
    let Some(t) = at(iso) else { return String::new() }; let ms = t.as_millisecond() - now.as_millisecond(); if ms <= 0 { return "now".into() }
    let m = (ms as f64 / 60000.).round() as i64; let (d, h) = (m / 1440, m % 1440 / 60); if d > 0 { format!("{d} d {h} h") } else if h > 0 { format!("{h} h {} m", m % 60) } else { format!("{m} m") }
}
pub fn quota_left(w: &Value) -> Option<String> {
    let left=w["remaining"].as_f64()?;
    let total=w["total"].as_f64()?;
    let amount=|n:f64| {
        if n>0. && n<0.01 {return "<0.01".to_string()}
        format!("{n:.2}").trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    Some(format!("{} / {}",amount(left),amount(total)))
}
pub fn reset_clock(iso: &str, now: jiff::Timestamp, zone: jiff::tz::TimeZone) -> String { let Some(t) = at(iso) else { return String::new() }; let (t, n) = (t.to_zoned(zone.clone()), now.to_zoned(zone)); t.strftime(if t.date() == n.date() { "%H:%M" } else if t.year()!=n.year() { "%d %b %Y %H:%M" } else if t.timestamp().as_second()-now.as_second()>=6*86400 { "%d %b %H:%M" } else { "%a %H:%M" }).to_string() }
/// A window whose reset time has passed is empty again, even before the next reading arrives.
pub fn used(w: &Value, now: jiff::Timestamp) -> f64 { if w["remaining"].is_null() && at(&g(w, "resetsAt")).is_some_and(|t| t <= now) { 0. } else { w["usedPercent"].as_f64().unwrap_or(0.) } }
/// Green, then amber under a quarter left, red under a tenth.
pub fn level(used: f64, cx: &App) -> Hsla { let th = t(cx); let left = (100. - used).round(); if left < 10. { th.danger } else if left < 25. { th.waiting } else { th.working } }

impl Shell {
    /// The pointer came to (or left) something that has a card. Small waits keep it calm: agents open after a moment, and a card stays while the pointer travels into it.
    pub fn hover_card(&mut self, about: About, here: bool, at: Bounds<Pixels>, cx: &mut Context<Self>) {
        // "Into the neighbour" can be told before "out of this one": leaving then closes nothing.
        if here { self.card_hot = Some(about.clone()); } else if self.card_hot.as_ref().is_some_and(|h| *h != about) { return } else { self.card_hot = None; }
        self.card_turn += 1; let turn = self.card_turn;
        if here {
            if self.card.as_ref().is_some_and(|c| c.about == about) { return }
            let wait = if matches!(about, About::Agent(_)) && self.card.is_none() { 320 } else if self.card.is_some() { 170 } else { 0 }; // passing over a neighbour on the way into the card does not swap it
            if wait == 0 { self.card = Some(Card { about, at, id: turn }); cx.notify(); return }
            cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_millis(wait)).await; let _ = this.update(cx, |s, cx| if s.card_turn == turn && !s.card_over { s.card = Some(Card { about, at, id: turn }); cx.notify(); }); }).detach();
        } else { cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_millis(220)).await; let _ = this.update(cx, |s, cx| if s.card_turn == turn && !s.card_over && s.card.take().is_some() { cx.notify(); }); }).detach(); }
    }
    /// The pointer is in the card itself. Kept apart from the chips: "into the card" is told before "out of the chip".
    fn over_card(&mut self, here: bool, cx: &mut Context<Self>) { self.card_over = here; if !here && self.card_hot.is_none() && let Some((about, at)) = self.card.as_ref().map(|c| (c.about.clone(), c.at)) { self.hover_card(about, false, at, cx); } }
    pub fn card_view(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.card.as_ref()?; let th = t(cx); let usage = matches!(c.about, About::Usage(_)); let wide = if matches!(c.about, About::Usage("copilot")) { 380. } else if usage { 340. } else { 280. };
        let body = match &c.about { About::Usage(p) => self.usage_card(p, cx)?, About::Agent(n) => { let s = self.store.read(cx); let a = s.agents.iter().find(|a| a.name == *n)?.clone(); self.agent_card(&a, cx) } };
        let x = c.at.left().min(window.viewport_size().width - px(wide + 8.)).max(px(8.)); 
        let card = col().w(px(wide)).rounded(px(th.shape.lg)).bg(th.overlay).border_1().border_color(th.line_strong).shadow_lg().child(body);
        // The card starts right under its chip, so the pointer never crosses a gap on its way in.
        let hold = div().id("hover-card").absolute().left(x).top(c.at.bottom()).pt(px(if usage { 4. } else { 8. })).when(usage, |d| d.occlude().on_hover(cx.listener(move |s, h: &bool, _, cx| s.over_card(*h, cx))));
        Some(deferred(hold.child(motion::rise(card, ("card-in", c.id), -4., 0, cx))).with_priority(3).into_any_element())
    }
    fn usage_card(&self, id: &'static str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let th = t(cx); let u = self.store.read(cx).usage[id].clone(); let windows = u["windows"].as_array().filter(|w| !w.is_empty())?.clone(); let now = jiff::Timestamp::now(); let zone = jiff::tz::TimeZone::system(); let busy = self.reading == Some(id);
        let rows = windows.iter().enumerate().map(|(i, w)| { let used = used(w, now).clamp(0., 100.); let c = level(used, cx); let reset = g(w, "resetsAt"); let soon = at(&reset).is_some_and(|t| t > now);
            col().gap(px(6.)).child(row().items_baseline().gap(px(12.)).child(div().flex_1().text_size(px(12.5)).child(g(w, "label"))).child(div().text_size(px(14.)).font_weight(FontWeight::BOLD).text_color(c).child(format!("{}% used", used.round()))))
                .child(div().w_full().h(px(10.)).rounded(px(5.)).bg(th.bg).overflow_hidden().child(div().h_full().rounded(px(5.)).bg(c).with_animation((id, 100 + i), Animation::new(th.slow()).with_easing(motion::bezier(th.motion.curve)), move |e, v| e.w(relative(used as f32 / 100. * v)))))
                .child(row().gap(px(12.)).text_size(px(12.5)).text_color(th.text_2).child(div().flex_1().child(quota_left(w).map(|q|format!("{q} left")).unwrap_or_else(||format!("{}% left", (100. - used).round())))).child(if soon { format!("resets in {} · {}", reset_in(&reset, now), reset_clock(&reset, now, zone.clone())) } else if w["remaining"].is_number() && at(&reset).is_some() { "Refresh for new balance".into() } else { "no reset time".into() }))
        }).collect::<Vec<_>>();
        let again = row().id("usage-refresh").control("Refresh usage").h(px(26.)).px(px(10.)).flex_none().rounded_full().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).map(|d| if busy { d.bg(th.raised).text_color(th.text_3) } else { d.bg(th.raised).cursor_pointer().soft(th.hover).on_click(cx.listener(move |s, _, _, cx| {
            s.read_usage(id, cx); })) }).child(tr(if busy { "Refreshing…" } else { "Refresh" }));
        Some(col().px(px(16.)).pt(px(14.)).pb(px(16.)).gap(px(14.)).child(row().gap(px(8.)).child(provider(id, 16.)).child(div().flex_1().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(provider_name(id))).child(div().text_size(px(12.5)).text_color(th.text_2).child(g(&u, "plan"))).child(again)).children(rows)
            .when(u["stale"] == json!(true), |d| d.child(div().text_size(px(12.)).text_color(th.text_3).child(format!("Last reading kept: {}", g(&u, "error"))))).into_any_element())
    }
    fn read_usage(&mut self, id: &'static str, cx: &mut Context<Self>) {
        let Some(core) = self.store.read(cx).core.clone() else { return }; self.reading = Some(id); cx.notify(); let job = cx.background_spawn(async move { core.invoke("usage:refresh", json!([id])) });
        cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| { s.reading = None; s.store.update(cx, |s, cx| { match r { Ok(v) => if let (Some(o), Some(n)) = (s.usage.as_object_mut(), v.as_object()) { for (k, v) in n { o.insert(k.clone(), v.clone()); } }, Err(e) => s.error = Some(e.to_string()) } cx.notify(); }); cx.notify(); }); }).detach();
    }
    fn agent_card(&self, a: &Agent, cx: &App) -> AnyElement {
        let th = t(cx); let s = self.store.read(cx); let tpl = s.templates["items"].as_array().into_iter().flatten().find(|x| g(x, "name") == a.name).cloned().unwrap_or(Value::Null);
        let kind = if a.name == "boss" { "Boss" } else { "Agent" }; let (label, tone) = if let Some(r) = s.attention.get(&a.name) { (r.clone(), th.waiting) } else if a.stopped { ("Stopped".into(), th.idle) } else if s.working(&a.name) { ("Working".into(), th.working) } else { ("Idle".into(), th.idle) };
        let line = |k: &'static str, v: AnyElement| row().items_start().gap(px(14.)).text_size(px(12.5)).child(div().w(px(76.)).flex_none().text_color(th.text_3).child(k)).child(div().flex_1().min_w_0().child(v)); let word = |s: String| s.into_any_element();
        col().p(px(12.)).gap(px(10.)).child(row().gap(px(10.)).child(provider(&a.provider, 24.)).child(col().min_w_0().child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(a.name.clone())).child(div().text_size(px(12.)).text_color(th.text_3).child(kind))))
            .when(!g(&tpl, "description").is_empty(), |d| d.child(div().text_size(px(12.5)).line_height(relative(1.5)).text_color(th.text_2).child(g(&tpl, "description"))))
            .child(col().gap(px(5.)).pt(px(10.)).border_t_1().border_color(th.line).child(line("Provider", word(provider_name(&a.provider).into()))).child(line("Model", word(a.model.clone()))).when(!a.effort.is_empty(), |d| d.child(line("Effort", word(a.effort.clone())))).when(!a.permission.is_empty(), |d| d.child(line("Permission", word(super::actions::setting("permission", &a.permission).trim_start_matches("Permission: ").into()))))
                .child(line("Reports to", word(if a.name == "boss" { "you".into() } else if a.lead.is_empty() || a.lead == "user" { "boss".into() } else { a.lead.clone() }))).child(line("Status", row().gap(px(7.)).child(div().size(px(7.)).rounded_full().bg(tone)).child(tr(label)).into_any_element()))).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn reset_times_read_like_the_old_app() {
        let now: jiff::Timestamp = "2026-12-17T12:00:00Z".parse().unwrap(); let z = jiff::tz::TimeZone::UTC;
        assert_eq!(reset_in("2026-12-17T15:12:00Z", now), "3 h 12 m"); assert_eq!(reset_in("2026-12-19T16:00:00Z", now), "2 d 4 h"); assert_eq!(reset_in("2026-12-17T12:07:00Z", now), "7 m"); assert_eq!(reset_in("2026-12-17T11:00:00Z", now), "now"); assert_eq!(reset_in("", now), "");
        assert_eq!(reset_clock("2026-12-17T15:12:00Z", now, z.clone()), "15:12"); assert_eq!(reset_clock("2026-12-18T15:12:00Z", now, z), "Fri 15:12");
    }
    #[::core::prelude::v1::test] fn credit_balance_and_local_date() {
        let t="2026-12-21T00:00:00Z".parse().unwrap();
        let w=json!({"remaining":0,"total":200,"usedPercent":100,"resetsAt":"2026-12-01T00:00:00Z"});
        assert_eq!(quota_left(&w).unwrap(),"0 / 200");
        assert_eq!(used(&w,t),100.);
        assert_eq!(quota_left(&json!({"remaining":3.5,"total":20})).unwrap(),"3.5 / 20");
        assert_eq!(reset_clock("2027-01-01T00:00:00Z",t,jiff::tz::TimeZone::fixed(jiff::tz::offset(3))),"01 Jan 2027 03:00");
    }
    #[::core::prelude::v1::test] fn a_window_past_its_reset_is_empty() { let now: jiff::Timestamp = "2026-12-17T12:00:00Z".parse().unwrap(); assert_eq!(used(&json!({ "usedPercent": 80, "resetsAt": "2026-12-17T11:00:00Z" }), now), 0.); assert_eq!(used(&json!({ "usedPercent": 80, "resetsAt": null }), now), 80.); }
}
