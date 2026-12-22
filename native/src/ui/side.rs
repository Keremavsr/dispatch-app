//! The right column: the team as stacked cards, what agents say to each other, and changes / outputs / terminals.
use crate::pic::img;
use super::{Shell, Tab, kit::*};
use crate::{motion::{self, Soft as _}, theme::t};
use serde_json::json;
use gpui_kit::{prelude::FluentBuilder as _, *};

/// Ten little lamps, as on the old top bar.
pub fn meter(id: &'static str, pct: f32, cx: &App) -> impl IntoElement + use<> {
    let th = t(cx); let on = (pct / 10.).round() as usize; let c = super::cards::level(pct as f64, cx);
    row().gap(px(8.)).child(provider(id, 16.)).child(row().gap(px(2.)).children((0..10usize).map(|i| div().w(px(3.5)).h(px(12.)).rounded(px(1.5)).bg(if i < on { c } else { th.selected }).with_animation((id, i), Animation::new(std::time::Duration::from_millis(240 + 45 * i as u64)), |e, v| e.opacity(v)))))
        .child(mono(format!("{}%", pct.round()), 11., cx).text_color(if pct > 90. { c } else { th.text_2 }))
}
const PARTS: [(&str, &str); 3] = [("Team", "team"), ("Activity", "activity"), ("Files", "files")];
/// The folded cards stay folded, in the words the old app kept them in.
pub fn folded() -> std::collections::HashSet<&'static str> { let v: serde_json::Value = crate::native::pref("side-panes").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(); PARTS.iter().filter(|p| v[p.1]["open"] == serde_json::json!(false)).map(|p| p.0).collect() }
pub fn keep(now: &std::collections::HashSet<&'static str>) { let mut v: serde_json::Value = crate::native::pref("side-panes").and_then(|t| serde_json::from_str(&t).ok()).filter(serde_json::Value::is_object).unwrap_or_else(|| serde_json::json!({})); for (t, k) in PARTS { v[k]["open"] = (!now.contains(t)).into(); } crate::native::set_pref("side-panes", &v.to_string()); }
fn head(title: &'static str, count: Option<usize>, folded: bool, cx: &Context<Shell>) -> Div {
    let th = t(cx); let turn = icon("chevron-down", 13., th.text_3).with_spring((title, 9usize), SpringAnimation::new(motion::spring(cx)).to(if folded { -90f32 } else { 0f32 }), |e, v| e.with_transformation(Transformation::rotate(radians(v.to_radians()))));
    row().h(px(30.)).flex_none().px(px(2.)).gap(px(8.)).child(row().id(title).control(title).flex_1().gap(px(8.)).cursor_pointer().child(turn).child(display(title, 17., cx)).on_click(cx.listener(move |s, _, _, cx| { if !s.folded.remove(title) { s.folded.insert(title); } super::side::keep(&s.folded); cx.notify(); }))).when_some(count, |d, n| d.child(mono(n.to_string(), 11., cx).text_color(th.text_3)))
}

/// The right column keeps its picture until something in it or the app changes, so output in a terminal or a moving light
/// elsewhere does not build it again in every frame.
pub struct Column { shell: WeakEntity<Shell>, _sub: Subscription }
impl Column { pub fn new(shell: &Entity<Shell>, cx: &mut Context<Self>) -> Self { Self { shell: shell.downgrade(), _sub: cx.observe(shell, |_, _, cx| cx.notify()) } } }
impl Render for Column { fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { self.shell.update(cx, |s, cx| render(s, window, cx)).unwrap_or_else(|_| div().into_any_element()) } }
/// As much of a message as three lines can show: the rest is not worth measuring.
fn start_of(x: &str) -> String { x.char_indices().nth(260).map_or_else(|| x.to_string(), |(i, _)| format!("{}…", &x[..i])) }
pub fn full() -> StyleRefinement { StyleRefinement::default().size_full() }

/// How much an agent's card grows for its helpers: rows of 22 with 2 between them, and a little room below.
fn helpers_height(n: usize) -> f32 { if n == 0 { 0. } else { n as f32 * 24. + 4. } }
pub fn render(shell: &Shell, window: &Window, cx: &mut Context<Shell>) -> AnyElement {
    let th = t(cx); let s = shell.store.clone(); let s = s.read(cx);
    let fold = |k: &'static str| shell.folded.contains(k); let hover = th.hover;
    let cards = s.agents.iter().enumerate().map(|(i, a)| {
        let on = a.name == s.selected; let busy = s.working(&a.name); let need = s.attention.get(&a.name).cloned(); let (menu_a, menu_b) = (a.name.clone(), a.name.clone()); let dark = black().opacity(0.1);
        let (label, c) = match &need { Some(r) => (r.clone(), th.waiting), None if a.stopped => ("Stopped".into(), th.idle), None if busy => ("Working".into(), th.working), None => ("Idle".into(), th.idle) };
        let dot = div().size(px(8.)).rounded_full().bg(c).border_1().border_color(th.card_ink.opacity(0.5)); let dot = if busy || need.is_some() { motion::dot(8., c, Some(th.card_ink.opacity(0.5)), 0.35, 1300).into_any_element() } else { dot.into_any_element() };
        let name = a.name.clone(); let (own, front) = (th.cards[i % th.cards.len()], th.card_front); let paper = div().absolute().inset_0().rounded(px(18.)).with_spring(("paper", i), SpringAnimation::new(SpringConfig::new(200., 28., 1.)).to(if on { 1f32 } else { 0f32 }), move |e, v| e.bg(motion::mix(own, front, v)));
        // The helpers its CLI started lie on its own card, above the strip the next card covers: the kind, what it was asked, and whether it still runs.
        let helpers = s.helpers(&a.name); let tall = helpers_height(helpers.len()); let ink = th.card_ink;
        let subs = col().relative().w_full().overflow_hidden().pl(px(28.)).gap(px(2.)).children(helpers.into_iter().enumerate().map(|(k, (kind, what, ok))| {
            let dot = div().flex_none().size(px(6.)).rounded_full().bg(match ok { None => th.working, Some(true) => th.idle, Some(false) => th.waiting }).border_1().border_color(ink.opacity(0.5));
            let dot = if ok.is_none() { motion::dot(6., th.working, Some(ink.opacity(0.5)), 0.35, 1300).into_any_element() } else { dot.into_any_element() };
            row().id(("sub", i * 8 + k)).control(format!("{kind}: {what}")).flex_none().h(px(22.)).gap(px(8.)).min_w_0().when(ok.is_some(), |d| d.opacity(0.7)).child(dot).child(mono(kind, 11., cx).flex_none().text_color(ink)).child(div().min_w_0().truncate().text_size(px(12.)).text_color(ink.opacity(0.8)).child(what))
        })).with_spring(("subs", i), SpringAnimation::new(SpringConfig::new(300., 34., 1.)).to(tall), |e, v| e.h(px(v.max(0.))));
        let top = row().relative().items_start().w_full().min_h(px(45.)).gap(px(10.))
            .child(div().relative().pt(px(2.)).child(provider(&a.provider, 18.))).child(col().relative().flex_1().min_w_0().child(display(a.name.clone(), 19., cx)).child(row().min_w_0().child(mono(a.model.clone(), 11., cx).min_w_0().text_color(th.card_ink.opacity(0.8)).truncate()).children(super::picker::small_window(&s.templates, &a.provider, &a.model, ("ctx", i)))))
            .child(row().relative().gap(px(6.)).h(px(22.)).child(dot).child(mono(label, 11., cx)).child(row().id(("agent-more", i)).control("Agent menu").size(px(22.)).justify_center().rounded(px(7.)).soft(dark).child(icon("ellipsis", 14., th.card_ink)).on_click(cx.listener(move |s, e: &ClickEvent, _, cx| { cx.stop_propagation(); s.agent_menu(menu_a.clone(), e.position(), cx); }))));
        let card = col().id(("agent", i)).control(a.name.clone()).w_full().min_h(px(66.)).pt(px(11.)).pb(px(10.)).px(px(14.)).rounded(px(18.)).text_color(th.card_ink).cursor_pointer().shadow(vec![BoxShadow { color: black().opacity(0.45), offset: point(px(0.), px(-8.)), blur_radius: px(22.), spread_radius: px(0.), inset: false }]).child(paper).child(top).child(subs)
            .on_mouse_down(MouseButton::Right, cx.listener(move |s, e: &MouseDownEvent, _, cx| s.agent_menu(menu_b.clone(), e.position, cx))).on_click(cx.listener(move |s, _, w, cx| s.select(name.clone(), w, cx)));
        motion::rise(div().w_full().when(i > 0, |d| d.mt(px(-10.))).child(motion::lift(card, ("agent-lift", i), div().w_full(), (0., -3.))), ("card", i), 22., 60 * i as u64, cx)
    }).collect::<Vec<_>>();
    let team = div().child(head("Team", Some(s.agents.len()), fold("Team"), cx).child(row().id("enlist").control("Add an agent").size(px(24.)).justify_center().rounded(px(8.)).cursor_pointer().soft(hover).child(icon("plus", 14., th.text_2)).on_click(cx.listener(|s, _, w, cx| s.open_enlist(w, cx)))));
    let keep = s.agents.len() > 1 && s.agents.iter().any(|a| a.name == "boss"); let more = if keep { 40. } else { 0. };
    let save = keep.then(|| row().id("save-team").control("Save as team template").mt(px(10.)).h(px(30.)).px(px(8.)).gap(px(8.)).rounded(px(th.shape.sm)).cursor_pointer().soft(hover).text_size(px(13.)).text_color(th.text_2).child(icon("bookmark", 15., th.text_3)).child(crate::lang::literal("Save as team template")).on_click(cx.listener(|s, _, w, cx| s.open_sheet(super::windows::Kind::Team, String::new(), w, cx))));
    let subs: f32 = s.agents.iter().map(|a| helpers_height(s.helpers(&a.name).len())).sum(); let tall = (4. + s.agents.len() as f32 * 56. + subs + if s.agents.is_empty() { 0. } else { 10. }).min(330.).min((f32::from(window.viewport_size().height) - 420.).max(120.)); let team = panel(cx).flex_none().p(px(16.)).child(team).child(motion::fold(div().overflow_hidden().child(div().id("team").pt(px(6.)).h(px(tall + 6.)).overflow_y_scroll().child(col().pt(px(4.)).children(cards))).children(save), "team-fold", !fold("Team"), move |e, v| e.h(px((tall + 6. + more) * v)).opacity(v)));

    let feed: Vec<_> = s.messages.iter().filter(|m| m.from != "you" && m.to != "you").rev().take(30).collect();
    let talk = if feed.is_empty() { div().text_size(px(12.5)).text_color(th.text_3).child(crate::lang::literal("Messages between agents show up here.")).into_any_element() } else {
        div().id("feed").flex_1().min_h_0().overflow_y_scroll().child(col().gap(px(14.)).children(feed.into_iter().map(|m| { let key = m.id.bytes().fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64)); motion::rise(col().gap(px(3.)).child(row().gap(px(6.)).text_size(px(12.)).child(div().text_color(th.agent(&m.from)).child(m.from.clone())).child(div().text_color(th.text_3).child("to")).child(div().text_color(th.agent(&m.to)).child(m.to.clone()))).child(div().text_size(px(12.5)).text_color(th.text_2).line_clamp(3).child(start_of(&m.text))), ("feed", key), 10., 0, cx) }))).into_any_element() };
    let activity = panel(cx).p(px(16.)).child(head("Activity", None, fold("Activity"), cx)).child(motion::fold(col().flex_1().min_h_0().overflow_hidden().pt(px(8.)).child(talk), "activity-in", !fold("Activity"), |e, v| e.opacity(v)));
    let activity = motion::fold(activity.flex_basis(px(0.)).flex_shrink(1.), "activity-fold", !fold("Activity"), |e, v| e.flex_grow(v).min_h(px(62. + 28. * v)));

    let tab = shell.tab; let changed = s.changes.as_array().map_or(0, |a| a.len()); let seg = |label: &'static str, v: Tab| row().id(label).control(label).w(px(98.)).h(px(28.)).justify_center().rounded_full().cursor_pointer().text_size(px(11.)).text_color(if tab == v { th.text } else { th.text_3 }).gap(px(5.)).child(tr(label)).when(v == Tab::Changes && changed > 0, |d| d.child(div().text_color(th.text_3).child(changed.to_string()))).on_click(cx.listener(move |s, _, _, cx| { s.tab = v; cx.notify(); }));
    let tabs = div().relative().p(px(3.)).rounded_full().bg(th.bg).child(motion::glide_x(div().top(px(3.)).h(px(28.)).rounded_full().bg(th.selected), "side-tab", 3. + 98. * tab as usize as f32, 98., cx)).child(row().relative().child(seg("CHANGES", Tab::Changes)).child(seg("OUTPUTS", Tab::Outputs)).child(seg("TERMINALS", Tab::Terminals)));
    let none = |x: &'static str| vec![div().text_size(px(12.5)).text_color(th.text_3).child(x).into_any_element()];
    let list: Vec<AnyElement> = match tab {
        Tab::Changes => { let hover = th.hover; if changed == 0 { none("No changed files.") } else { vec![uniform_list("side-changes", changed, cx.processor(move |s: &mut Shell, seen: std::ops::Range<usize>, _, cx| { let th = t(cx); let a: Vec<_> = { let l = s.store.read(cx).changes.as_array(); seen.filter_map(|i| l.and_then(|l| l.get(i)).cloned()).collect() }; a.iter().map(|f| { let p = f["path"].as_str().unwrap_or(""); let p2 = p.to_string(); let (d, n) = p.rsplit_once('/').map_or(("", p), |(d, n)| (d, n)); row().id(SharedString::from(format!("change-{p}"))).control(p.to_string()).on_click(cx.listener(move |s, _, w, cx| { if s.page != "chat" { s.go("chat", w, cx); } s.show_files(true, w, cx); s.files.update(cx, |f, cx| f.open_file(p2.clone(), Some(true), None, w, cx)); })).h(px(26.)).px(px(6.)).mx(px(-6.)).rounded(px(7.)).cursor_pointer().soft(hover).gap(px(8.)).font_family(th.fonts.mono.clone()).text_size(px(12.)).child(row().flex_1().min_w_0().overflow_hidden().child(div().text_color(th.text_3).child(if d.is_empty() { String::new() } else { format!("{d}/") })).child(div().font_weight(FontWeight::MEDIUM).child(n.to_string()))).child(div().text_color(th.diff_add).child(format!("+{}", f["add"]))).child(div().text_color(th.diff_del).child(format!("−{}", f["del"]))).into_any_element() }).collect::<Vec<_>>() })).size_full().into_any_element()] } }
        Tab::Outputs => if s.outputs.is_empty() { none("Files your agents make show up here.") } else { s.outputs.iter().rev().take(60).enumerate().map(|(i, o)| { let f = o["file"].as_str().unwrap_or("").to_string(); let n = f.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("").to_string(); let pic = matches!(n.rsplit('.').next().unwrap_or("").to_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif"); let open = f.clone();
            row().id(("out", i)).control("Open file").gap(px(10.)).py(px(5.)).cursor_pointer().hover(|s| s.opacity(0.8)).child(if pic && !crate::core::away() { img(std::path::PathBuf::from(&f)).w(px(56.)).h(px(36.)).rounded(px(6.)).object_fit(ObjectFit::Cover).into_any_element() } else { row().w(px(56.)).h(px(36.)).justify_center().child(icon("file", 16., th.text_3)).into_any_element() }).child(col().min_w_0().child(div().text_size(px(12.5)).truncate().child(n)).child(div().text_size(px(11.5)).text_color(th.text_3).child(o["agent"].as_str().unwrap_or("").to_string()))).on_click(cx.listener(move |s: &mut Shell, _, _, cx| { if !crate::core::away() { return cx.open_with_system(std::path::Path::new(&open)) } let f = std::path::PathBuf::from(&open); let store = s.store.clone(); let job = cx.background_spawn(async move { crate::core::fetch("chat", &f) }); cx.spawn(async move |_, cx| { let r = job.await; let _ = cx.update(|cx| match r { Ok(p) => cx.open_with_system(&p), Err(e) => store.update(cx, |s, cx| { s.error = Some(e.to_string()); cx.notify(); }) }); }).detach(); })).into_any_element() }).collect() },
        Tab::Terminals => {
            let h2 = th.hover; let lift = th.text;
            let tile = |id: ElementId, label: String, tag: String, colours: (Hsla, Hsla), mark: AnyElement, off: bool| row().id(id).control(label).relative().h(px(54.)).justify_center().rounded(px(th.shape.sm)).bg(th.raised).cursor_pointer().when(off, |d| d.opacity(0.5)).soft(h2).hover(move |s| s.text_color(lift)).child(div().absolute().inset_0().rounded(px(th.shape.sm)).border_1().border_color(th.line_strong)).child(div().mt(px(8.)).child(mark))
                .child(row().absolute().top(px(-8.)).left(px(-2.)).right(px(-2.)).justify_center().child(div().max_w_full().px(px(6.)).rounded(px(6.)).bg(colours.0).text_color(colours.1).text_size(px(11.)).line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).truncate().child(tag)));
            let ink: Hsla = rgb(0x101114).into(); let paint = |p: &str| match p { "claude" => (rgb(0xd97757).into(), ink), "codex" => (rgb(0xebecee).into(), ink), "antigravity" | "gemini" => (rgb(0x4c8df6).into(), ink), _ => (Hsla::from(rgb(0x454a53)), th.text) };
            let mut v: Vec<AnyElement> = vec![];
            for (i, a) in s.agents.iter().enumerate() { let n = a.name.clone(); v.push(tile(("term-agent", i).into(), format!("Open {n} terminal"), n.clone(), paint(&a.provider), provider(&a.provider, 20.).into_any_element(), false).on_click(cx.listener(move |s, _, w, cx| { s.mode = super::Mode::Terminal; s.select(n.clone(), w, cx); s.focus_body(w, cx); })).into_any_element()); }
            for (i, x) in s.shells.as_array().into_iter().flatten().filter(|x| x["server"].is_null()).enumerate() { let n = x["name"].as_str().unwrap_or("").to_string(); let title = x["title"].as_str().unwrap_or("Terminal").to_string(); v.push(tile(("term-shell", i).into(), format!("Open {title}"), title.strip_prefix("Terminal ").map(|r| format!("#{r}")).unwrap_or(title), paint(""), icon("square-terminal", 20., th.text_2).into_any_element(), x["exited"] == json!(true)).on_click(cx.listener(move |s, _, w, cx| s.show_shell(n.clone(), w, cx))).into_any_element()); }
            v.push(tile("new-shell".into(), "New terminal".into(), "new".into(), (th.selected, th.text_2), icon("plus", 20., th.text_2).into_any_element(), false).on_click(cx.listener(|s, _, w, cx| s.open_shell(w, cx))).into_any_element());
            vec![div().w_full().grid().grid_cols(4).gap_x(px(8.)).gap_y(px(16.)).pt(px(12.)).px(px(2.)).pb(px(6.)).children(v).into_any_element()]
        }
    };
    let files = panel(cx).flex_1().min_h(px(150.)).p(px(16.)).gap(px(10.)).child(tabs).child(motion::rise(div().id("side-list").flex_1().min_h_0().map(|d| if tab == Tab::Changes && changed > 0 { d.children(list) } else { d.overflow_y_scroll().child(col().items_start().w_full().children(list)) }), ("side-in", tab as u64), 8., 0, cx));
    col().w(px(340. + th.shape.gutter)).h_full().pl(px(th.shape.gutter)).gap(px(th.shape.gutter)).child(team).child(activity).child(files).into_any_element()
}
