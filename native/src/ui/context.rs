//! How full an agent's conversation is: the ring in the chat head and the panel with every number its CLI reports.
use super::{Shell, cards::{at as when, reset_in}, kit::*};
use crate::{motion::{self, Soft as _}, theme::t};
use gpui_kit::{prelude::FluentBuilder as _, *};
use serde_json::{Value, json};

pub fn tokens(n: f64) -> String {
    let trim = |s: String| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if n >= 1e6 { format!("{}M", trim(format!("{:.*}", if n >= 1e7 { 0 } else { 2 }, n / 1e6))) } else if n >= 1e3 { format!("{}k", trim(format!("{:.*}", if n >= 1e5 { 0 } else { 1 }, n / 1e3))) } else { format!("{n:.0}") }
}
pub fn exact(n: f64) -> String { let s = format!("{:.0}", n.max(0.)); let mut out = String::new(); for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { out.push(','); } out.push(c); } out }
fn span(ms: f64) -> String { let m = (ms / 60000.).round() as u64; if m < 1 { format!("{:.0} s", ms / 1000.) } else if m < 60 { format!("{m} min") } else { format!("{} h {} min", m / 60, m % 60) } }
fn tone(p: Option<f64>, cx: &App) -> Hsla { let th = t(cx); match p { None => th.idle, Some(p) if p >= 85. => th.danger, Some(p) if p >= 65. => th.waiting, _ => th.working } }
fn circle(part: f32, color: Hsla) -> impl IntoElement {
    canvas(|_, _, _| (), move |b, _, w, _| {
        let c = b.center(); let r = 7.2f32; let part = part.clamp(0., 0.9999); if part <= 0.001 { return }
        let at = |v: f32| { let a = v * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2; point(c.x + px(r * a.cos()), c.y + px(r * a.sin())) };
        let mut p = PathBuilder::stroke(px(2.7)); p.move_to(at(0.)); let n = (48. * part).ceil() as usize; for i in 1..=n { p.line_to(at(part * i as f32 / n as f32)); } if let Ok(p) = p.build() { w.paint_path(p, color); }
    }).absolute().inset_0()
}

impl Shell {
    pub fn ring(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let s = self.store.read(cx); let c = s.contexts.get(&s.selected).filter(|c| c.is_object()).cloned(); let p = c.as_ref().and_then(|c| c["percent"].as_f64()); let used = c.as_ref().map_or(0., |c| c["used"].as_f64().unwrap_or(0.)); let color = tone(p, cx); let track = th.line_strong;
        let words = match (&c, p) { (None, _) => "–".into(), (_, None) => tokens(used), (_, Some(p)) => format!("{p:.0}%") };
        let label = match (&c, p) { (None, _) => "Context: nothing reported yet".to_string(), (_, None) => format!("Context: {} tokens", tokens(used)), (Some(c), Some(p)) => format!("Context: {p:.0}% of {} used", tokens(c["window"].as_f64().unwrap_or(0.))) };
        row().id("ctx-ring").control(label).relative().flex_none().gap(px(6.)).h(px(30.)).pl(px(7.)).pr(px(10.)).rounded_full().cursor_pointer().soft(th.hover).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(if self.ctx { th.text } else { th.text_2 }).child(place("ctx-ring"))
            .child(div().relative().size(px(18.)).flex_none().child(circle(1., track)).child(div().absolute().inset_0().with_spring("ctx-fill", SpringAnimation::new(SpringConfig::new(90., 18., 1.)).to(p.unwrap_or(0.) as f32 / 100.).from(0f32), move |e, v| e.child(circle(v, color))))).child(words)
            .on_click(cx.listener(|s, _, _, cx| { s.ctx = !s.ctx; if s.ctx { s.ctx_windows = s.windows_of(cx); } cx.notify(); })).into_any_element()
    }
    /// The context sizes the selected agent's CLI can run with, read once when the panel opens.
    fn windows_of(&self, cx: &App) -> (String, Vec<u64>, Option<u64>) {
        let st = self.store.read(cx); let Some(a) = st.agents.iter().find(|a| a.name == st.selected) else { return Default::default() };
        use crate::back::context_window as w; (a.name.clone(), w::options(&a.provider, &a.model, None), w::chosen(&a.name, &a.provider))
    }
    pub fn context_panel(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ctx || self.page != "chat" { return None }
        let th = t(cx); let s = self.store.read(cx); let name = s.selected.clone(); let a = s.agents.iter().find(|a| a.name == name)?.clone(); let busy = s.working(&name); let c = s.contexts.get(&name).filter(|c| c.is_object()).cloned();
        let n = |v: &Value, k: &str| v[k].as_f64().unwrap_or(0.); let small = |x: String| div().text_size(px(12.)).text_color(th.text_3).child(x); let surface = th.overlay; let now = jiff::Timestamp::now(); let groove = th.line_strong;
        let bar = move |h: f32, parts: Vec<(f64, Hsla)>, id: &'static str| {
            let mut b = row().h(px(h)).w_full().rounded_full().overflow_hidden().bg(groove); let last = parts.iter().rposition(|p| p.0 > 0.); let first = parts.iter().position(|p| p.0 > 0.);
            for (i, (w, color)) in parts.into_iter().enumerate() { let r = px(h / 2.); b = b.child(div().h_full().flex_none().bg(color).when(first == Some(i), |d| d.rounded_l(r)).when(last == Some(i), |d| d.rounded_r(r)).with_spring((id, i), SpringAnimation::new(SpringConfig::new(140., 24., 1.)).to(w as f32).from(0f32), |e, v| e.w(relative((v / 100.).clamp(0., 1.))))); } b
        };
        let model = c.as_ref().map(|c| ["modelName", "model"].iter().find_map(|k| c[*k].as_str().filter(|x| !x.is_empty())).unwrap_or(&a.model).to_string()).unwrap_or_else(|| a.model.clone()); let effort = c.as_ref().and_then(|c| c["effort"].as_str()).filter(|e| !e.is_empty()).map(|e| format!(", {e} effort")).unwrap_or_default();
        let mut d = col().id("ctx-panel").occlude().w(px(320.)).max_h(px(f32::from(window.viewport_size().height) - 80.)).overflow_y_scroll().px(px(16.)).py(px(14.)).gap(px(10.)).rounded(px(th.shape.md)).border_1().border_color(th.line_strong).bg(surface).shadow_lg().text_size(px(13.))
            .child(row().justify_between().gap(px(12.)).child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(14.)).child(tr("Context"))).child(small(format!("{model}{effort}")).truncate()));
        let (ref wname, ref sizes, picked) = self.ctx_windows;
        if *wname == name && sizes.len() > 1 {
            let on = picked.unwrap_or(sizes[0]); let base = sizes[0];
            let pills = sizes.iter().enumerate().map(|(i, &w)| { let n = name.clone(); pill(("ctx-w", i), tokens(w as f64), w == on, cx)
                .when(!busy && w != on, |b| b.on_click(cx.listener(move |s, _, _, cx| { let v = if w == base { Value::Null } else { json!(w) }; s.ctx_windows.2 = v.as_u64(); let n = n.clone(); s.store.update(cx, |st, cx| st.act("agent:set-context", json!([n, v]), cx)); cx.notify(); }))) }).collect::<Vec<_>>();
            d = d.child(col().gap(px(6.)).child(row().justify_between().text_color(th.text_2).child(tr("Window size")).child(small(format!("{} {}", tr("Default"), tokens(base as f64))))).child(row().flex_wrap().gap(px(6.)).children(pills)).child(small(tr(if busy { "Wait until it finishes" } else { "Changing it restarts the agent in the same chat." }).to_string())));
        }
        let Some(c) = c else { return Some(self.ctx_place(d.child(small("Nothing yet. The numbers show up after the first reply, for CLIs that report them.".into())), window, cx)) };
        let (used, cached, size, p) = (n(&c, "used"), n(&c, "cached").min(n(&c, "used")), c["window"].as_f64(), c["percent"].as_f64()); let color = tone(p, cx); let dim: Hsla = motion::mix(surface, color, 0.55).into();
        let part = |x: f64| match size { Some(w) if w > 0. => (x / w * 100.).max(if x > 0. { 0.6 } else { 0. }), _ => if used > 0. { x / used * 100. } else { 0. } };
        let line = |key: Option<Hsla>, k: &str, v: String| row().justify_between().gap(px(12.)).child(row().gap(px(7.)).text_color(th.text_2).when_some(key, |d, c| d.child(div().size(px(8.)).flex_none().rounded(px(2.)).bg(c))).child(k.to_string())).child(v);
        let (green, pale) = (th.working, Hsla::from(motion::mix(surface, th.working, 0.55)));
        d = d.child(row().items_baseline().gap(px(5.)).text_color(th.text_2).child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(th.text).child(exact(used))).child(size.map_or("tokens".into(), |w| format!("of {} tokens", exact(w)))).child(div().flex_1()).when_some(p, |d, p| d.child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(color).child(if p < 10. { format!("{p:.1}%") } else { format!("{p:.0}%") }))))
            .child(bar(10., vec![(part(cached), dim), (part((used - cached).max(0.)), color)], "ctx-bar"));
        let mut l = vec![line(Some(pale), "Cache read", exact(cached))];
        if let (Some(input), Some(write)) = (c["uncachedInput"].as_f64(), c["cacheWrite"].as_f64()) {
            l.push(line(Some(green), "Input", exact(input)));
            l.push(line(None, "Cache write", exact(write)));
        } else {
            l.push(line(Some(green), "New input", exact(used - cached)));
        }
        if let Some(w) = size { l.push(line(Some(th.line_strong), "Free", exact((w - used).max(0.)))); } l.push(line(None, "Last reply", format!("{} out", exact(n(&c, "output")))));
        if let Some(h) = c["cacheHit"].as_f64() { let warm = c["cacheUntil"].as_str().filter(|x| when(x).is_some_and(|x| x > now)).map(|x| format!(", warm for {}", reset_in(x, now))).unwrap_or_default(); l.push(line(None, "Cache hits", format!("{h:.0}%{warm}"))); }
        let s = &c["session"]; if n(s, "input") > 0. || n(s, "output") > 0. { l.push(line(None, "Session", format!("{} in, {} out", tokens(n(s, "input")), tokens(n(s, "output"))))); } if n(&c, "cost") > 0. { l.push(line(None, "API equivalent", format!("${:.2}", n(&c, "cost")))); }
        if n(&c, "durationMs") > 0. { let api = n(&c, "apiMs"); l.push(line(None, "Session time", format!("{}{}", span(n(&c, "durationMs")), if api > 0. { format!(", model {}", span(api)) } else { String::new() }))); }
        if n(&c, "linesAdded") + n(&c, "linesRemoved") > 0. { l.push(line(None, "Lines changed", format!("+{} −{}", exact(n(&c, "linesAdded")), exact(n(&c, "linesRemoved"))))); }
        d = d.child(col().gap(px(5.)).children(l)); let limits = c["limits"].as_array().cloned().unwrap_or_default();
        if !limits.is_empty() {
            d = d.child(col().gap(px(8.)).pt(px(10.)).border_t_1().border_color(th.line).children(limits.iter().zip(["ctx-l0", "ctx-l1", "ctx-l2", "ctx-l3"]).map(|(x, id)| { let p = n(x, "usedPercent"); let r = x["resetsAt"].as_str().unwrap_or("").to_string();
                col().gap(px(4.)).child(row().justify_between().text_color(th.text_2).child(x["label"].as_str().unwrap_or("").to_string()).child(div().text_color(th.text).font_weight(FontWeight::MEDIUM).child(format!("{p:.0}% used")))).child(bar(5., vec![(p, tone(Some(p), cx))], id)).when(!r.is_empty(), |d| d.child(small(format!("resets in {}", reset_in(&r, now))))) }).collect::<Vec<_>>()));
        }
        if c["guessed"] == json!(true) { d = d.child(small("The size of the window is assumed; this CLI did not report it.".into())); }
        if matches!(a.provider.as_str(), "claude" | "codex") { d = d.child(row().justify_end().child(button("ctx-compact", "Compact conversation", false, busy, cx).when(!busy, |b| b.on_click(cx.listener(move |s, _, _, cx| { s.ctx = false; let n = name.clone(); s.store.update(cx, |s, cx| s.act("context:compact", json!([n]), cx)); cx.notify(); }))))); }
        Some(self.ctx_place(d, window, cx))
    }
    fn ctx_place(&self, panel: Stateful<Div>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let r = placed("ctx-ring"); let x = (r.right() - px(320.)).min(window.viewport_size().width - px(328.)).max(px(8.)); let me = cx.entity().downgrade();
        let panel = panel.on_mouse_down_out(move |e, _, cx| if !placed("ctx-ring").contains(&e.position) { let _ = me.update(cx, |s, cx| { s.ctx = false; cx.notify(); }); });
        deferred(div().absolute().left(x).top(r.bottom() + px(6.)).child(motion::rise(div().child(panel), "ctx-in", -8., 0, cx))).with_priority(3).into_any_element()
    }
}
#[cfg(test)]
mod tests { use super::*; #[::core::prelude::v1::test] fn counts_read_like_the_old_app() { assert_eq!([950., 1000., 12_340., 152_000., 1_000_000., 1_250_000.].map(tokens), ["950", "1k", "12.3k", "152k", "1M", "1.25M"]); assert_eq!(exact(1234567.), "1,234,567"); assert_eq!(exact(0.), "0"); assert_eq!(span(7_500_000.), "2 h 5 min"); } }
