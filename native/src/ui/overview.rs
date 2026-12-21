//! Overview: a wall of agent monitors, the task board, and what agents say to each other.
use super::kit::*;
use crate::{model::Store, motion::{self, Soft as _}, term::TerminalView, theme::t};
use gpui_kit::{prelude::FluentBuilder as _, *};
use serde_json::Value;
use std::{cell::Cell, rc::Rc, collections::{BTreeMap, HashMap}, time::Duration};

pub enum OverviewEvent { About(String, bool, Bounds<Pixels>), Message(String), Open(String), Home }
pub struct Overview { store: Entity<Store>, tab: usize, thread: Option<(String, String)>, screens: HashMap<String, Entity<TerminalView>>, shown: bool, wide: Rc<Cell<f32>>, _sub: Subscription }
impl EventEmitter<OverviewEvent> for Overview {}
fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }

struct Column { name: &'static str, holds: &'static [&'static str], empty: &'static str }
const COLUMNS: [Column; 4] = [
    Column { name: "Working", holds: &["working"], empty: "No agent is on a task." }, Column { name: "Waiting", holds: &["waiting"], empty: "Nobody is waiting for you." },
    Column { name: "Stalled", holds: &["stalled"], empty: "No stalled agents." }, Column { name: "Done", holds: &["done", "stopped"], empty: "Finished tasks show up here." },
];
pub fn elapsed(secs: i64) -> String {
    let s = secs.max(0); let m = s / 60; let h = m / 60;
    if s < 60 { format!("{s}s") } else if m < 60 { format!("{m}m {:02}s", s % 60) } else if h < 24 { format!("{h}h {:02}m", m % 60) } else { format!("{}d {}h", h / 24, h % 24) }
}
fn at(iso: &str) -> Option<i64> { iso.parse::<jiff::Timestamp>().ok().map(|t| t.as_second()) }
/// Two names, always in the same order, so both directions are one thread.
fn pair(a: &str, b: &str) -> (String, String) { if a < b { (a.into(), b.into()) } else { (b.into(), a.into()) } }

impl Overview {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&store, |_, _, cx| cx.notify());
        // Running tasks count up once a second while the board is on screen.
        cx.spawn(async move |this, cx| loop { cx.background_executor().timer(Duration::from_secs(1)).await; if this.update(cx, |s, cx| if s.shown && s.tab == 1 { cx.notify(); }).is_err() { break } }).detach();
        Self { store, tab: 0, thread: None, screens: HashMap::new(), shown: false, wide: Rc::new(Cell::new(944.)), _sub: sub }
    }
    pub fn show(&mut self, on: bool, cx: &mut Context<Self>) { self.shown = on; if on { self.store.update(cx, |s, cx| s.load_page("tasks:list", cx)); } else { self.screens.clear(); } }
    fn team(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let store = self.store.read(cx); let agents = store.agents.clone(); let status: Vec<_> = agents.iter().map(|a| (store.working(&a.name), store.attention.get(&a.name).cloned())).collect();
        if agents.is_empty() { return col().size_full().items_center().justify_center().gap(px(16.)).child(empty("No active agents", "Start an operation to see your team here.", cx).h(px(90.))).child(button("to-home", "New operation", false, false, cx).bg(th.raised).on_click(cx.listener(|_, _, _, cx| cx.emit(OverviewEvent::Home)))).into_any_element() }
        self.screens.retain(|n, _| agents.iter().any(|a| a.name == *n));
        // As wide as the old grid: every monitor at least 360, all the same height, never lower than 260.
        let wide = self.wide.get() - 32.; let cols = (((wide + 14.) / 374.).floor() as usize).clamp(1, agents.len()); let rows = agents.len().div_ceil(cols);
        let high = ((f32::from(window.viewport_size().height) - 56. - 40. - 46. - 32. - 14. * (rows as f32 - 1.)) / rows as f32).max(260.); let each = (wide - 14. * (cols as f32 - 1.)) / cols as f32;
        let tiles = agents.iter().zip(status).enumerate().map(|(i, (a, (busy, need)))| {
            let store = self.store.clone(); let screen = self.screens.entry(a.name.clone()).or_insert_with(|| cx.new(|cx| TerminalView::mini(a.name.clone(), store, cx))).clone(); let (n1, n2) = (a.name.clone(), a.name.clone());
            let (label, c) = match &need { Some(r) => (r.clone(), th.waiting), None if a.stopped => ("Stopped".into(), th.idle), None if busy => ("Working".into(), th.working), None => ("Idle".into(), th.idle) };
            let dot = div().size(px(6.)).rounded_full().bg(c); let dot = if busy || need.is_some() { motion::pulse(dot, ("tile-dot", i), 0.35, 1600).into_any_element() } else { dot.into_any_element() };
            let quiet = |id: &'static str, label: &'static str| { let h = th.hover; let hi = th.text; row().id((id, i)).control(format!("{label} {}", a.name)).h(px(26.)).px(px(14.)).flex_none().rounded_full().cursor_pointer().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(th.text_2).soft(h).hover(move |s| s.text_color(hi)).child(tr(label)) };
            let head = row().h(px(50.)).flex_none().pl(px(16.)).pr(px(10.)).gap(px(8.)).bg(th.raised).rounded_tl(px(22.)).rounded_tr(px(22.)).child({ let (key, who) = (SharedString::from(format!("tile-id-{}", a.name)), a.name.clone()); row().relative().id(("tile-id", i)).gap(px(8.)).flex_none().child(place(key.clone())).on_hover(cx.listener(move |_, h: &bool, _, cx| cx.emit(OverviewEvent::About(who.clone(), *h, placed(&key))))).child(provider(&a.provider, 18.)).child(display(a.name.clone(), 19., cx)) })
                .child(div().min_w_0().truncate().text_size(px(12.)).text_color(th.text_3).child(a.model.clone())).child(dot).child(div().flex_none().text_size(px(12.5)).text_color(th.text_2).child(tr(label))).child(div().flex_1())
                .child(quiet("tile-message", "Message").on_click(cx.listener(move |_, _, _, cx| cx.emit(OverviewEvent::Message(n1.clone()))))).child(quiet("tile-open", "Open").on_click(cx.listener(move |_, _, _, cx| cx.emit(OverviewEvent::Open(n2.clone())))));
            let (line, strong) = (th.line, th.line_strong);
            let tile = col().id(("tile", i)).relative().w(px(each)).h(px(high)).rounded(px(22.)).bg(th.term_bg).border_1().border_color(line).hover(move |s| s.border_color(strong).shadow(vec![BoxShadow { color: black().opacity(0.45), offset: point(px(0.), px(22.)), blur_radius: px(50.), spread_radius: px(0.), inset: false }]))
                .child(head).child(div().flex_1().min_h_0().pl(px(16.)).pt(px(12.)).pb(px(12.)).rounded_bl(px(22.)).rounded_br(px(22.)).child(screen));
            // A working agent's monitor breathes with a soft white ring.
            let tile = tile.when(busy, |d| d.child(div().absolute().inset_0().rounded(px(22.)).border_2().border_color(th.text.opacity(0.55)).with_animation(("tile-live", i), Animation::new(Duration::from_millis(2400)).repeat().with_max_fps(30.), |e, v| e.opacity(0.5 - 0.5 * (v * std::f32::consts::TAU).cos()))));
            motion::rise(div().flex_none().child(motion::lift(tile, ("tile-lift", i), div(), (0., -3.))), ("tile-in", i), 16., 70 * i.min(3) as u64, cx)
        }).collect::<Vec<_>>();
        let (seen, me) = (self.wide.clone(), cx.entity().downgrade());
        let measure = canvas(move |b, window, cx| { let w = f32::from(b.size.width); if (w - seen.get()).abs() > 0.5 { seen.set(w); let me = me.clone(); window.defer(cx, move |_, cx| { let _ = me.update(cx, |_, cx| cx.notify()); }); } }, |_, _, _, _| {}).absolute().inset_0();
        div().id("wall").relative().size_full().overflow_y_scroll().child(measure).child(div().flex().flex_wrap().items_start().gap(px(14.)).p(px(16.)).children(tiles)).into_any_element()
    }
    fn tasks(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let now = jiff::Timestamp::now().as_second(); let all = self.store.read(cx).pages.get("tasks:list").and_then(|r| r.as_ref().ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let board = COLUMNS.iter().enumerate().map(|(ci, c)| {
            let mut cards: Vec<&Value> = all.iter().filter(|x| c.holds.contains(&x["status"].as_str().unwrap_or(""))).collect(); let total = cards.len();
            if c.name == "Done" { cards.sort_by_key(|x| std::cmp::Reverse(g(x, "endedAt"))); cards.truncate(60); } else { cards.sort_by_key(|x| g(x, "startedAt")); }
            let list: Vec<AnyElement> = if cards.is_empty() { vec![div().px(px(8.)).py(px(6.)).text_size(px(12.5)).text_color(th.text_3).child(c.empty).into_any_element()] } else { cards.into_iter().enumerate().map(|(i, x)| {
                let status = g(x, "status"); let note = match status.as_str() { "waiting" => g(x, "waitReason"), "stalled" => "No progress".into(), "stopped" if g(x, "reason").is_empty() => "Stopped".into(), _ => g(x, "reason") }; let warn = matches!(status.as_str(), "waiting" | "stalled");
                let time = at(&g(x, "startedAt")).map(|s| elapsed(at(&g(x, "endedAt")).unwrap_or(now) - s)).unwrap_or_default(); let agent = g(x, "agent"); let hover = th.hover;
                let card = col().id(("task", ci * 1000 + i)).control(g(x, "title")).w_full().px(px(14.)).py(px(12.)).gap(px(3.)).rounded(px(14.)).bg(th.bg).cursor_pointer().soft(hover)
                    .child(row().gap(px(8.)).text_size(px(12.5)).child(div().font_weight(FontWeight::SEMIBOLD).text_color(th.agent(&agent)).child(agent.clone())).when(!note.is_empty(), |d| d.child(div().min_w_0().truncate().text_color(if warn { th.waiting } else { th.text_3 }).child(note))).child(div().flex_1()).child(mono(time, 11., cx).flex_none().text_color(th.text_3)))
                    .child(div().text_size(px(13.)).line_height(relative(1.45)).line_clamp(3).child(g(x, "title"))).child(div().text_size(px(12.)).text_color(th.text_3).child(format!("from {}", g(x, "lead")))).on_click(cx.listener(move |_, _, _, cx| cx.emit(OverviewEvent::Message(agent.clone()))));
                motion::rise(div().w_full().child(motion::lift(card, ("task-lift", ci * 1000 + i), div().w_full(), (0., -2.))), ("task-in", ci * 1000 + i), 16., 30 * i.min(8) as u64, cx).into_any_element()
            }).collect() };
            col().flex_1().min_w(px(200.)).h_full().rounded(px(22.)).bg(th.raised).overflow_hidden().child(row().px(px(16.)).pt(px(16.)).pb(px(10.)).child(display(c.name, 17., cx).text_color(th.text_3)).child(div().flex_1()).child(mono(total.to_string(), 11., cx).text_color(th.text_3)))
                .child(div().id(("task-list", ci)).flex_1().min_h_0().overflow_y_scroll().child(col().gap(px(6.)).px(px(8.)).pb(px(8.)).children(list)))
        }).collect::<Vec<_>>();
        col().size_full().child(div().px(px(32.)).pt(px(24.)).pb(px(14.)).child(display("Tasks", 46., cx))).child(div().px(px(32.)).mb(px(12.)).text_size(px(13.5)).line_height(relative(1.5)).text_color(th.text_2).child(crate::lang::literal("This board is how the boss keeps track of its agents; it is shown here so you can follow along. A card moves to Done when the agent reports back to its lead.")))
            .child(div().flex().flex_1().min_h_0().gap(px(14.)).px(px(24.)).pt(px(8.)).pb(px(24.)).children(board)).into_any_element()
    }
    fn messages(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let feed: Vec<_> = self.store.read(cx).messages.iter().filter(|m| m.from != "you" && m.to != "you" && m.to != "orchestrator").cloned().collect();
        let mut threads: BTreeMap<(String, String), String> = BTreeMap::new(); let mut order = vec![]; for m in &feed { let k = pair(&m.from, &m.to); if threads.insert(k.clone(), m.text.chars().take(60).collect()).is_none() { order.push(k); } }
        let item = |i: usize, name: String, note: Option<String>, count: Option<usize>, on: bool, key: Option<(String, String)>, cx: &mut Context<Self>| { let h = th.hover;
            row().id(("thread", i)).control(name.clone()).w_full().min_h(px(36.)).px(px(10.)).py(px(6.)).gap(px(10.)).rounded(px(12.)).cursor_pointer().when(on, |d| d.bg(th.selected)).when(!on, |d| d.soft(h))
                .child(col().flex_1().min_w_0().child(div().truncate().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(name)).when_some(note, |d, n| d.child(div().truncate().text_size(px(12.)).text_color(th.text_3).child(n.replace('\n', " "))))).when_some(count, |d, n| d.child(div().text_size(px(12.5)).text_color(th.text_3).child(n.to_string())))
                .on_click(cx.listener(move |s, _, _, cx| { s.thread = key.clone(); cx.notify(); })) };
        let mut rows = vec![item(0, "All messages".into(), None, Some(feed.len()), self.thread.is_none(), None, cx)];
        for (i, k) in order.iter().enumerate() { rows.push(item(i + 1, format!("{} ↔ {}", k.0, k.1), threads.get(k).cloned(), None, self.thread.as_ref() == Some(k), Some(k.clone()), cx)); }
        let left = col().id("threads").w(px(248.)).flex_none().my(px(12.)).ml(px(12.)).px(px(8.)).py(px(16.)).gap(px(2.)).rounded(px(18.)).bg(th.raised).overflow_y_scroll().child(display("Threads", 22., cx).text_color(th.text_3).ml(px(8.)).mb(px(8.))).children(rows);
        let key = self.thread.as_ref().map(|k| k.0.len() + k.1.len() * 31 + k.0.bytes().map(usize::from).sum::<usize>()).unwrap_or(0);
        let right: AnyElement = if feed.is_empty() { empty("No messages yet", "When agents talk to each other, their threads show up here.", cx).into_any_element() } else {
            let list = feed.iter().filter(|m| self.thread.as_ref().is_none_or(|k| pair(&m.from, &m.to) == *k)).enumerate().map(|(i, m)| {
                let time = m.time.parse::<jiff::Timestamp>().map(|s| s.to_zoned(jiff::tz::TimeZone::system()).strftime("%H:%M").to_string()).unwrap_or_default();
                let memo = col().max_w(px(760.)).py(px(8.)).gap(px(3.)).child(row().gap(px(8.)).text_size(px(12.5)).child(div().font_weight(FontWeight::SEMIBOLD).text_color(th.agent(&m.from)).child(m.from.clone())).child(div().text_color(th.text_3).child(format!("to {}", m.to))).child(mono(time, 11., cx).text_color(th.text_3))).child(div().text_size(px(13.5)).line_height(relative(1.6)).child(m.text.clone()));
                motion::rise(memo, ("memo", key * 10_000 + i), 8., 20 * i.min(12) as u64, cx)
            }).collect::<Vec<_>>();
            div().id("conversation").size_full().overflow_y_scroll().child(col().px(px(28.)).py(px(20.)).gap(px(4.)).children(list)).into_any_element()
        };
        div().flex().size_full().min_h_0().child(left).child(div().flex_1().min_w_0().h_full().child(right)).into_any_element()
    }
    pub fn team_tab(&self) -> bool { self.tab != 1 }
}
impl Render for Overview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity().downgrade(); let tab = self.tab; let body = match tab { 0 => self.team(window, cx), 1 => self.tasks(cx), _ => self.messages(cx) };
        col().size_full().child(section_tabs("overview-tab", &["Team", "Tasks", "Messages"], tab, move |i, _, cx| { let _ = me.update(cx, |s, cx| { s.tab = i; if i != 0 { s.screens.clear(); } if i == 1 { s.store.update(cx, |s, cx| s.load_page("tasks:list", cx)); } s.store.update(cx, |_, cx| cx.notify()); cx.notify(); }); }, cx))
            .child(motion::rise(div().flex_1().min_h_0().child(body), ("overview-in", tab), 8., 0, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn times_on_the_board() { assert_eq!(elapsed(-4), "0s"); assert_eq!(elapsed(59), "59s"); assert_eq!(elapsed(125), "2m 05s"); assert_eq!(elapsed(3 * 3600 + 240), "3h 04m"); assert_eq!(elapsed(90_000), "1d 1h"); }
    #[::core::prelude::v1::test] fn both_directions_are_one_thread() { assert_eq!(pair("writer", "boss"), pair("boss", "writer")); }
}
