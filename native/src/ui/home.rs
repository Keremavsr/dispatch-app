//! Home: a new operation on the courier print, then recent operations and workspaces.
use crate::pic::img;
use super::{kit::*, overlay::Item, pages::provider_name};
use crate::{model::Store, motion::{self, Soft as _}, theme::t};
use gpui_kit::{prelude::FluentBuilder as _, *};
use serde_json::{Value, json};

pub enum HomeEvent { Menu(Bounds<Pixels>, Vec<Item>), Started, Resume(String), Delete(String), Project(Option<String>) }
pub struct Home { store: Entity<Store>, boss: String, provider: String, model: String, /// The user chose the provider or model here; a template list that loads later must not undo it.
    picked: bool, team: String, _sub: Subscription }
impl EventEmitter<HomeEvent> for Home {}
fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }

/// Boss templates; a project copy shadows the built-in one of the same name.
pub fn bosses(templates: &Value) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    templates["items"].as_array().into_iter().flatten().filter(|x| x["extra"]["role"] == json!("boss") && seen.insert(g(x, "name").to_lowercase())).cloned().collect()
}
pub fn ago(iso: &str, now: jiff::Timestamp) -> String {
    let Ok(t) = iso.parse::<jiff::Timestamp>() else { return String::new() }; let s = (now.as_second() - t.as_second()).max(0);
    match s { 0..60 => "just now".into(), 60..3600 => format!("{} min ago", s / 60), 3600..86400 => format!("{} h ago", s / 3600), _ => t.to_zoned(jiff::tz::TimeZone::system()).strftime("%d.%m.%Y").to_string() }
}
pub fn scope_name(s: &str) -> &'static str { match s { "built-in" => "Default", "project" => "Project", "global" => "Global", _ => "Claude Code" } }

impl Home {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&store, |s: &mut Self, _, cx| { s.fill(cx); cx.notify(); });
        let mut s = Self { store, boss: String::new(), provider: String::new(), model: String::new(), picked: false, team: String::new(), _sub: sub }; s.fill(cx); s
    }
    pub fn load(&self, cx: &mut Context<Self>) { self.store.update(cx, |s, cx| { for c in ["operations:list", "teams:list", "ui:get"] { s.load_page(c, cx); } s.load_recent(cx); }); }
    /// The first boss template is chosen until the user picks another.
    fn fill(&mut self, cx: &mut Context<Self>) {
        let list = bosses(&self.store.read(cx).templates); if list.is_empty() || list.iter().any(|b| g(b, "file") == self.boss) { return }
        let (provider, model) = (self.provider.clone(), self.model.clone()); self.choose(&list[0].clone()); if self.picked { self.provider = provider; self.model = model; }
    }
    fn choose(&mut self, b: &Value) { self.boss = g(b, "file"); self.provider = g(b, "provider"); self.model = if g(b, "model").is_empty() { "default".into() } else { g(b, "model") }; }
    fn page(&self, channel: &str, cx: &App) -> Value { self.store.read(cx).pages.get(channel).and_then(|r| r.as_ref().ok()).cloned().unwrap_or(Value::Null) }
    fn field(&self, label: &'static str, value: String, items: impl Fn(&mut Self, &mut Context<Self>) -> Vec<Item> + 'static, cx: &mut Context<Self>) -> Div {
        let th = t(cx); let line = th.text_3;
        col().flex_1().min_w_0().gap(px(6.)).child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(th.text_2).child(row().child(tr(label)).when(label == "Provider", |d| d.children(super::picker::small_window(&self.store.read(cx).templates, &self.provider, &self.model, "home-ctx")))))
            .child(row().relative().id(label).control(label).h(px(34.)).px(px(12.)).gap(px(8.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line_strong).cursor_pointer().hover(move |s| s.border_color(line)).text_size(px(13.)).font_weight(FontWeight::MEDIUM)
                .child(place(label)).child(div().flex_1().min_w_0().truncate().child(value)).child(icon("chevron-down", 12., th.text_3)).on_click(cx.listener(move |s, _, _, cx| { let l = items(s, cx); cx.emit(HomeEvent::Menu(placed(label), l)); })))
    }
    fn who(&self, cx: &App) -> String { self.store.read(cx).templates["localProviders"].as_array().into_iter().flatten().find(|p| g(p, "id") == self.provider).map(|p| g(p, "name")).unwrap_or_else(|| provider_name(&self.provider).into()) }
    fn start(&mut self, cx: &mut Context<Self>) {
        let Some(mut b) = bosses(&self.store.read(cx).templates).into_iter().find(|b| g(b, "file") == self.boss) else { return }; b["provider"] = json!(self.provider); b["model"] = json!(self.model);
        let args = if self.team.is_empty() { json!([b]) } else { json!([b, self.team]) }; self.store.update(cx, |s, cx| s.start(args, cx)); self.picked = false; cx.emit(HomeEvent::Started);
    }
    fn hero(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let templates = self.store.read(cx).templates.clone(); let teams = self.page("teams:list", cx).as_array().cloned().unwrap_or_default(); let team = teams.iter().find(|x| g(x, "file") == self.team).cloned();
        let big = (f32::from(window.viewport_size().height) * 0.08).clamp(48., 80.);
        let boss = bosses(&templates).iter().find(|b| g(b, "file") == self.boss).map(|b| format!("{} · {}", g(b, "name"), scope_name(&g(b, "scope")))).unwrap_or_default();
        let me = cx.entity().downgrade(); let (a, b, c, d) = (me.clone(), me.clone(), me.clone(), me);
        let mut line = row().items_end().gap(px(10.)).mt(px(120.)).p(px(14.)).rounded(px(18.)).bg(th.surface.opacity(0.9));
        if !teams.is_empty() {
            let name = team.as_ref().map(|x| format!("{} · boss + {}", g(x, "name"), x["members"].as_array().map_or(0, |m| m.len()))).unwrap_or_else(|| "Boss only".into());
            line = line.child(self.field("Team", name, move |s, cx| { let me = d.clone(); let now = s.team.clone(); std::iter::once((String::new(), "Boss only".to_string())).chain(s.page("teams:list", cx).as_array().into_iter().flatten().map(|x| (g(x, "file"), g(x, "name")))).map(|(f, n)| { let (me, on) = (me.clone(), f == now); Item::new(n, move |_, _, cx| { let _ = me.update(cx, |s, cx| { s.team = f.clone(); cx.notify(); }); }).on(on) }).collect() }, cx));
        }
        if let Some(x) = &team {
            let who = x["members"].as_array().into_iter().flatten().map(|m| g(m, "name")).collect::<Vec<_>>().join(", ");
            line = line.child(div().flex_1().pb(px(8.)).text_size(px(12.5)).text_color(th.text_2).child(format!("Boss ({}) with {}. Edit it in Agents, Teams.", g(&x["boss"], "template"), if who.is_empty() { "no members".into() } else { who })));
        } else {
            line = line.child(self.field("Boss template", boss, move |s, cx| { let me = a.clone(); bosses(&s.store.read(cx).templates).into_iter().map(|b| { let (me, on) = (me.clone(), g(&b, "file") == s.boss); Item::new(format!("{} · {}", g(&b, "name"), scope_name(&g(&b, "scope"))), move |_, _, cx| { let _ = me.update(cx, |s, cx| { s.picked = false; s.choose(&b); cx.notify(); }); }).on(on) }).collect() }, cx))
                .child(self.field("Provider", self.who(cx), move |s, cx| { let me = b.clone(); let models = s.store.read(cx).templates["models"].clone(); ["claude", "codex", "antigravity", "opencode", "qoder", "gemini", "copilot"].into_iter().filter(|p| models[*p].is_array()).map(|p| { let (me, first) = (me.clone(), models[p][0].as_str().unwrap_or("default").to_string()); Item::new(provider_name(p), move |_, _, cx| { let _ = me.update(cx, |s, cx| { s.picked = true; s.provider = p.into(); s.model = first.clone(); cx.notify(); }); }).provider(p).on(p == s.provider) }).chain(s.store.read(cx).templates["localProviders"].as_array().into_iter().flatten().map(|p| { let (me, id, model) = (me.clone(), g(p, "id"), g(p, "model")); let (on, mark) = (id == s.provider, id.clone()); Item::new(g(p, "name"), move |_, _, cx| { let _ = me.update(cx, |s, cx| { s.picked = true; s.provider = id.clone(); s.model = model.clone(); cx.notify(); }); }).provider(&mark).on(on) })).collect() }, cx))
                .child(self.field("Model", self.model.clone(), move |s, cx| { let me = c.clone(); let mut v: Vec<String> = s.store.read(cx).templates["models"][&s.provider].as_array().into_iter().flatten().filter_map(|m| m.as_str().map(String::from)).collect(); if !v.contains(&s.model) { v.push(s.model.clone()); } v.into_iter().map(|m| { let (me, on) = (me.clone(), m == s.model); Item::new(m.clone(), move |_, _, cx| { let _ = me.update(cx, |s, cx| { s.picked = true; s.model = m.clone(); cx.notify(); }); }).on(on) }).chain(std::iter::once({ let (me, now) = (me.clone(), s.model.clone()); Item::new("Custom…", move |s, w, cx| { let me = me.clone(); s.open_sheet(super::windows::Kind::Model(Some(std::rc::Rc::new(move |m, cx| { let _ = me.update(cx, |s, cx| { s.picked = true; s.model = m; cx.notify(); }); }))), now.clone(), w, cx) }) })).collect() }, cx));
        }
        let go = if team.is_some() { "Start team" } else { "Start operation" };
        let line = line.child(row().id("start").control(go).h(px(34.)).px(px(16.)).flex_none().rounded_full().bg(th.primary).text_color(th.on_primary).text_size(px(13.)).font_weight(FontWeight::MEDIUM).cursor_pointer().hover(|s| s.opacity(0.88)).active(|s| s.opacity(0.75)).child(go).on_click(cx.listener(|s, _, _, cx| s.start(cx))));
        let shade = |a: f32, b: f32, deg: f32, from: f32, to: f32| div().absolute().inset_0().bg(linear_gradient(deg, linear_color_stop(black().opacity(a), from), linear_color_stop(black().opacity(b), to)));
        let lead = if team.is_some() { "The team starts together: its boss plans the work and hands it to the members." } else { "Pick a boss. It plans the work and enlists the agents it needs." };
        let body = col().relative().px(px(32.)).pt(px(44.)).pb(px(28.)).child(display("New operation", big, cx).line_height(relative(0.95))).child(div().mt(px(12.)).max_w(px(420.)).text_size(px(13.5)).line_height(relative(1.5)).text_color(th.text_2).child(lead)).child(line).children(self.usage(cx));
        div().relative().overflow_hidden().rounded(px(24.)).bg(black()).child(img("courier.jpg").absolute().inset_0().size_full().object_fit(ObjectFit::Cover).rounded(px(24.)))
            .child(shade(1., 0.12, 90., 0.05, 0.85).rounded(px(24.))).child(shade(0.7, 0., 0., 0., 0.55).rounded(px(24.))).child(body).into_any_element()
    }
    /// "Track my live usage": a switch, with an example of what it shows.
    fn usage(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let th = t(cx); let ui = self.page("ui:get", cx); if ui.is_null() { return None } let on = ui["usageTracking"] == json!(true);
        let chip = |id: &'static str, n: u32, warn: bool| row().h(px(26.)).pl(px(6.)).pr(px(9.)).gap(px(6.)).rounded_full().bg(th.raised).border_1().border_color(if warn { th.waiting } else { th.line_strong }).text_color(if warn { th.waiting } else { th.text }).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(provider(id, 16.)).child(format!("{n}%"));
        Some(row().mt(px(20.)).max_w(px(640.)).px(px(14.)).py(px(12.)).gap(px(16.)).rounded(px(18.)).bg(th.raised).border_1().border_color(th.line)
            .child(col().flex_1().min_w_0().gap(px(3.)).child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(crate::lang::literal("Track my live usage")))
                .child(div().text_size(px(12.5)).line_height(relative(1.45)).text_color(th.text_2).child(crate::lang::literal("Show Claude Code and Codex limits and the remaining credits on GitHub Copilot. Antigravity's limit is read only when you press Refresh in its section, because reading it spends one model turn. For Claude, Dispatch asks Anthropic with your Claude Code sign-in. Off until you turn it on.")))
                .child(row().mt(px(6.)).gap(px(6.)).child(chip("claude", 38, false)).child(chip("codex", 78, true)).child(chip("antigravity", 12, false)).child(div().text_size(px(12.)).text_color(th.text_2).child(crate::lang::literal("Example")))))
            .child(switch("usage-switch", "Track my live usage", on, cx).on_click(cx.listener(move |s, _, _, cx| s.store.update(cx, |s, cx| s.call("ui:set", json!([{ "usageTracking": !on }]), cx, |s, _, cx| { s.load_page("ui:get", cx); s.act("usage:refresh", json!([]), cx); }))))).into_any_element())
    }
}
impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let hover = th.hover; let now = jiff::Timestamp::now(); let hero = self.hero(window, cx); let ops = self.page("operations:list", cx).as_array().cloned().unwrap_or_default(); let spaces = self.store.read(cx).recent.clone();
        let label = |x: &'static str, cx: &App| display(x, 15., cx).text_color(t(cx).text_2).ml(px(8.)).mb(px(8.));
        let line = |id: ElementId, name: String| row().id(id).control(name).w_full().min_h(px(44.)).px(px(8.)).py(px(6.)).gap(px(10.)).rounded(px(12.)).cursor_pointer().soft(hover);
        let words = |a: String, b: String| col().flex_1().min_w_0().child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).truncate().child(a)).when(!b.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(th.text_3).truncate().child(b)));
        let rows = ops.iter().enumerate().map(|(i, o)| {
            let (id, id2) = (g(o, "id"), g(o, "id")); let agents = o["agents"].as_array().cloned().unwrap_or_default(); let names = agents.iter().map(|a| g(a, "name")).collect::<Vec<_>>().join(", "); let n = agents.len(); let key = SharedString::from(format!("op-{i}"));
            let faces = row().children(agents.iter().take(4).enumerate().map(|(k, a)| row().size(px(24.)).justify_center().rounded_full().bg(th.raised).border_2().border_color(th.surface).when(k > 0, |d| d.ml(px(-6.))).child(provider(&g(a, "provider"), 14.))));
            let r = line(key.clone().into(), format!("Resume {names}")).group(key.clone()).child(faces).child(words(if names.is_empty() { g(o, "name") } else { names }, format!("{n} agent{} · {}", if n == 1 { "" } else { "s" }, ago(&g(o, "created"), now))))
                .child(div().text_size(px(12.5)).text_color(th.text_3).opacity(0.).group_hover(key.clone(), |s| s.opacity(1.)).child(tr("Resume")))
                .child(div().opacity(0.).group_hover(key, |s| s.opacity(1.)).child(round(("op-del", i), "trash", "Delete operation", cx).on_click(cx.listener(move |_, _, _, cx| { cx.stop_propagation(); cx.emit(HomeEvent::Delete(id2.clone())); }))))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(HomeEvent::Resume(id.clone()))));
            motion::rise(r, ("op-in", i), 8., 60 + 24 * i.min(12) as u64, cx)
        }).collect::<Vec<_>>();
        let places = spaces.iter().enumerate().map(|(i, w)| { let (dir, name) = w.rsplit_once(['/', '\\']).unwrap_or(("", w)); let w2 = w.clone(); motion::rise(line(("ws", i).into(), name.to_string()).child(icon("folder", 16., th.text_3)).child(words(name.into(), dir.into())).on_click(cx.listener(move |_, _, _, cx| cx.emit(HomeEvent::Project(Some(w2.clone()))))), ("ws-in", i), 8., 90 + 24 * i.min(12) as u64, cx) }).collect::<Vec<_>>();
        let lists = div().flex().items_start().gap(px(32.)).mt(px(40.))
            .child(col().flex_1().min_w_0().child(label("Recent operations", cx)).when(rows.is_empty(), |d| d.child(div().px(px(8.)).text_size(px(12.5)).text_color(th.text_3).child(crate::lang::literal("No operations yet.")))).children(rows))
            .child(col().flex_1().min_w_0().child(label("Recent workspaces", cx)).children(places).child(line("open-folder".into(), "Open folder".into()).child(icon("plus", 16., th.text_3)).child(words("Open folder…".into(), String::new())).on_click(cx.listener(|_, _, _, cx| cx.emit(HomeEvent::Project(None))))));
        div().id("home").size_full().overflow_y_scroll().child(col().w_full().max_w(px(1080.)).mx_auto().px(px(24.)).pt(px(24.)).pb(px(40.)).child(motion::rise(div().w_full().child(hero), "home-hero", 14., 0, cx)).child(lists))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn times_read_like_the_old_app() { let now: jiff::Timestamp = "2026-12-16T12:00:00Z".parse().unwrap(); assert_eq!(ago("2026-12-16T11:59:30Z", now), "just now"); assert_eq!(ago("2026-12-16T11:59:00Z", now), "1 min ago"); assert_eq!(ago("2026-12-16T09:00:00Z", now), "3 h ago"); assert_eq!(ago("2026-12-10T12:00:00Z", now), "10.12.2026"); assert_eq!(ago("", now), ""); }
    #[::core::prelude::v1::test] fn a_project_boss_hides_the_built_in_one() { let v = json!({ "items": [{ "file": "a", "name": "boss", "extra": { "role": "boss" } }, { "file": "b", "name": "Boss", "extra": { "role": "boss" } }, { "file": "c", "name": "coder" }] }); assert_eq!(bosses(&v).iter().map(|b| g(b, "file")).collect::<Vec<_>>(), ["a"]); }
}
