//! Providers: a rack of pass cards on the left, the chosen one open on the right with its usage, models and actions.
use super::{kit::*, overlay::{Ask, Confirm, Item, drawer, modal}, picker::strings};
use crate::{model::{Feed, Store}, motion::{self, Soft as _}, term::TerminalView, theme::{Theme, t}};
use gpui_kit::{component::input::{InputEvent, InputState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::{collections::HashSet, rc::Rc};

struct Job { id: String, kind: &'static str, name: String, view: Entity<TerminalView>, done: Option<i64> }
pub struct Providers { store: Entity<Store>, custom: Entity<super::custom_ai::Custom>, rows: Vec<Value>, busy: HashSet<String>, accounts: Value, sel: String, shown: u64, task: Option<Job>, naming: Option<(String, String, String)>, name: Entity<InputState>, _subs: Vec<Subscription> }
impl EventEmitter<Ask> for Providers {}
const MANY: [&str; 3] = ["claude", "codex", "qoder"];
const ONE: [&str; 4] = ["antigravity", "opencode", "gemini", "copilot"];
fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn verb(k: &str) -> &'static str { match k { "update" => "Updating", "install" => "Installing", "uninstall" => "Uninstalling", "login" => "Signing in to", "logout" => "Signing out of", _ => "Running" } }
/// "2 d 4 h", "3 h 12 m", "now".
pub fn reset_in(secs: i64) -> String {
    if secs <= 0 { return "now".into() }
    let m = (secs + 30) / 60; let (d, h) = (m / 1440, m % 1440 / 60);
    if d > 0 { format!("{d} d {h} h") } else if h > 0 { format!("{h} h {} m", m % 60) } else { format!("{m} m") }
}
fn used(w: &Value) -> f64 { super::cards::used(w, jiff::Timestamp::now()) }
fn tightest(u: &Value) -> Option<Value> { u["windows"].as_array()?.iter().max_by(|a, b| used(a).total_cmp(&used(b))).cloned() }

impl Providers {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let custom = { let s = store.clone(); cx.new(|cx| super::custom_ai::Custom::new(s, window, cx)) };
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(crate::lang::literal("Name, e.g. Work")));
        let subs = vec![cx.subscribe(&name, |s: &mut Self, _, e: &InputEvent, cx| match e { InputEvent::PressEnter { .. } => s.named(cx), _ => cx.notify() }), cx.observe(&custom, |_, _, cx| cx.notify()), cx.subscribe(&custom, |_, _, e: &Ask, cx| cx.emit(e.clone())), cx.observe(&store, |_, _, cx| cx.notify()), cx.subscribe(&store, |s: &mut Self, _, e: &Feed, cx| match e { Feed::ProviderDone(v) => s.done(v.clone(), cx), Feed::Accounts => s.load_accounts(cx), _ => {} })];
        Self { store, custom, rows: vec![], busy: HashSet::new(), accounts: Value::Null, sel: String::new(), shown: 0, task: None, naming: None, name, _subs: subs }
    }
    fn ask(&self, channel: &'static str, args: Value, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, anyhow::Result<Value>, &mut Context<Self>) + 'static) {
        let Some(core) = self.store.read(cx).core.clone() else { return };
        let job = cx.background_spawn(async move { core.invoke(channel, args) });
        cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| { then(s, r, cx); cx.notify(); }); }).detach();
    }
    fn fail(&self, e: anyhow::Error, cx: &mut Context<Self>) { self.store.update(cx, |s, cx| { s.error = Some(e.to_string()); cx.notify(); }); }
    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.custom.update(cx, |c, cx| c.load(window, cx));
        self.load_accounts(cx);
        if !self.rows.is_empty() { for id in self.rows.iter().map(|r| g(r, "id")).collect::<Vec<_>>() { self.check(id, cx); } return }
        self.ask("providers:list", json!([]), cx, |s, r, cx| {
            let Ok(v) = r else { return }; s.rows = v.as_array().cloned().unwrap_or_default();
            for r in &mut s.rows { r["installed"] = json!(false); r["auth"] = json!("checking"); }
            for id in s.rows.iter().map(|r| g(r, "id")).collect::<Vec<_>>() { s.check(id, cx); }
        });
    }
    fn load_accounts(&mut self, cx: &mut Context<Self>) { self.ask("accounts:list", json!([]), cx, |s, r, _| if let Ok(v) = r { s.accounts = v; }); }
    fn check(&mut self, id: String, cx: &mut Context<Self>) {
        self.busy.insert(id.clone()); let i = id.clone();
        self.ask("providers:check", json!([id]), cx, move |s, r, cx| {
            s.busy.remove(&i); let Ok(v) = r else { return };
            let version = v["version"].clone(); let installed = v["installed"] == json!(true);
            if let Some(x) = s.rows.iter_mut().find(|x| g(x, "id") == i) { *x = v; }
            // Nothing chosen yet: the first installed provider opens.
            if s.shown == 0 { s.sel = s.rows.iter().find(|x| x["installed"] == json!(true)).map(|x| g(x, "id")).unwrap_or_default(); }
            if installed { let j = i.clone(); s.ask("providers:update-info", json!([i, version]), cx, move |s, r, _| if let (Ok(v), Some(x)) = (r, s.rows.iter_mut().find(|x| g(x, "id") == j)) { for (k, v) in v.as_object().into_iter().flatten() { x[k] = v.clone(); } }); }
        });
    }
    fn act(&mut self, id: String, kind: &'static str, cx: &mut Context<Self>) {
        self.stop_task(cx); let i = id.clone();
        self.ask("providers:action", json!([id, kind]), cx, move |s, r, cx| match r { Ok(v) => s.follow(i, kind, v.as_str().unwrap_or("").into(), cx), Err(e) => s.fail(e, cx) });
    }
    fn stop_task(&mut self, cx: &mut Context<Self>) { if let Some(j) = self.task.take() { self.ask("providers:close", json!([j.name]), cx, |_, _, _| {}); } }
    fn follow(&mut self, id: String, kind: &'static str, name: String, cx: &mut Context<Self>) {
        let store = self.store.clone(); let view = cx.new(|cx| TerminalView::new(name.clone(), store, cx));
        self.task = Some(Job { id, kind, name, view, done: None }); cx.notify();
    }
    /// Things that cannot be undone ask first.
    fn act_first(&mut self, id: String, kind: &'static str, title: &str, text: &str, button: &'static str, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        cx.emit(Ask::Confirm(Confirm { title: title.into(), text: text.into(), button, danger: true, act: Rc::new(move |_, _, cx| { let id = id.clone(); let _ = me.update(cx, |s, cx| s.act(id, kind, cx)); }) }));
    }
    fn done(&mut self, v: Value, cx: &mut Context<Self>) {
        let code = v["exitCode"].as_i64().unwrap_or(-1); let id = g(&v, "id");
        if let Some(j) = &mut self.task && j.name == g(&v, "name") { j.done = Some(code); }
        if code == 0 && g(&v, "kind") == "login" { let i = id.clone(); self.ask("providers:models", json!([id]), cx, move |s, _, cx| s.check(i, cx)); } else { self.check(id, cx); }
        cx.notify();
    }
    fn models(&mut self, id: String, cx: &mut Context<Self>) {
        self.busy.insert(id.clone()); let i = id.clone();
        self.ask("providers:models", json!([id]), cx, move |s, r, cx| { s.busy.remove(&i); match r { Ok(v) => if let Some(x) = s.rows.iter_mut().find(|x| g(x, "id") == i) { x["models"] = v; }, Err(e) => s.fail(e, cx) } });
    }
    fn accounts_of(&self, p: &str) -> Vec<Value> { self.accounts.as_array().into_iter().flatten().filter(|a| a["provider"] == json!(p)).cloned().collect() }
    /// Asks for the name of an account: a new one (no id) or one that is there.
    fn name_it(&mut self, p: String, id: String, label: String, window: &mut Window, cx: &mut Context<Self>) { self.name.update(cx, |n, cx| { n.set_value(label.clone(), window, cx); n.focus(window, cx); }); self.naming = Some((p, id, label)); cx.notify(); }
    fn named(&mut self, cx: &mut Context<Self>) {
        let name: String = self.name.read(cx).value().trim().chars().take(40).collect(); let Some((p, id, _)) = self.naming.clone() else { return }; if name.is_empty() && !id.is_empty() { return } self.naming = None; cx.notify();
        if !id.is_empty() { return self.ask("accounts:rename", json!([p, id, name]), cx, |s, r, cx| match r { Ok(_) => s.load_accounts(cx), Err(e) => s.fail(e, cx) }) }
        let q = p.clone(); self.stop_task(cx); self.ask("accounts:add", json!([p, name]), cx, move |s, r, cx| match r { Ok(v) => { s.load_accounts(cx); s.follow(q, "login", g(&v, "terminal"), cx) } Err(e) => s.fail(e, cx) });
    }
    fn account_menu(&mut self, p: String, at: Point<Pixels>, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade(); let mut items = vec![];
        if MANY.contains(&p.as_str()) {
            let list = self.accounts_of(&p); let n = list.len();
            for a in &list {
                let (me, p, id, on) = (me.clone(), p.clone(), g(a, "id"), a["active"] == json!(true));
                let extra = [g(a, "email"), g(a, "plan")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
                let name = if extra.is_empty() { format!("{} (not signed in yet)", g(a, "label")) } else { format!("{} · {extra}", g(a, "label")) };
                items.push(Item::new(name, move |_, _, cx| {
                    if on { return } let (p, id) = (p.clone(), id.clone());
                    let _ = me.update(cx, |s, cx| s.ask("accounts:activate", json!([p, id]), cx, move |s, r, cx| match r { Ok(_) => { s.load_accounts(cx); s.check(p, cx); } Err(e) => s.fail(e, cx) }));
                }).on(on));
            }
            if n < 10 {
                let (me, p) = (me.clone(), p.clone());
                items.push(Item::new("Add account", move |_, w, cx| { let _ = me.update(cx, |s, cx| s.name_it(p.clone(), String::new(), String::new(), w, cx)); }).line(true));
            }
            for (k, a) in list.iter().enumerate() {
                let (me, p, id, label) = (me.clone(), p.clone(), g(a, "id"), g(a, "label"));
                items.push(Item::new(format!("Rename {label}"), move |_, w, cx| { let _ = me.update(cx, |s, cx| s.name_it(p.clone(), id.clone(), label.clone(), w, cx)); }).line(k == 0));
            }
            for a in list.iter().filter(|a| a["id"] != json!("default")) {
                let (me, p, id, label) = (me.clone(), p.clone(), g(a, "id"), g(a, "label"));
                items.push(Item::new(format!("Remove {label}"), move |shell, _, cx| {
                    let (me, p, id) = (me.clone(), p.clone(), id.clone());
                    shell.confirm = Some(Confirm { title: format!("Remove {label}?").into(), text: "The account leaves Dispatch; its sign-in on this computer is deleted.".into(), button: "Remove", danger: true, act: Rc::new(move |_, _, cx| {
                        let (p, id) = (p.clone(), id.clone());
                        let _ = me.update(cx, |s, cx| s.ask("accounts:remove", json!([p, id]), cx, move |s, r, cx| match r { Ok(_) => { s.load_accounts(cx); s.check(p, cx) } Err(e) => s.fail(e, cx) }));
                    }) });
                    cx.notify();
                }).danger());
            }
        } else { items.push(Item::new("Use another account", move |_, _, cx| { let p = p.clone(); let _ = me.update(cx, |s, cx| s.act(p, "switch", cx)); })); }
        cx.emit(Ask::Menu(at, items));
    }
    fn state(&self, p: &Value, th: &Theme) -> (&'static str, Hsla) {
        if self.busy.contains(&g(p, "id")) || p["auth"] == json!("checking") { return ("Checking…", th.idle) }
        match p["auth"].as_str().unwrap_or("") { "signed-in" => ("Ready", th.working), "signed-out" => ("Signed out", th.waiting), "error" => ("Error", th.danger), "unknown" => ("Installed", th.idle), "n/a" => ("Not installed", th.idle), _ => ("Unknown", th.idle) }
    }
    fn focus(&self, p: &Value, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let id = g(p, "id"); let name = g(p, "name"); let installed = p["installed"] == json!(true); let auth = g(p, "auth"); let (label, tone) = self.state(p, &th);
        let usage = self.store.read(cx).usage[&id].clone(); let key = self.shown; let mut n = 0u64;
        // The panel rebuilds per provider, so each part rises in on its own beat.
        let mut beat = |d: Div, cx: &App| { n += 1; motion::rise(d, ("prov-beat", key * 10 + n), 10., 60 * (n - 1), cx) };
        let about = if installed {
            let v = [Some(g(p, "version")).filter(|v| !v.is_empty()).map(|v| format!("v{v}")), Some(g(p, "detail")).filter(|v| !v.is_empty())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            if v.is_empty() { "Installed".into() } else { v }
        } else { "Not found on this computer".to_string() };
        let update = match p["update"].as_str() { Some("current") => Some(("· Up to date".to_string(), th.text_2)), Some("available") => Some((format!("· Update available v{}", g(p, "latest")), th.text)), _ => None };
        let many = MANY.contains(&id.as_str()); let account = installed && (many || (ONE.contains(&id.as_str()) && auth == "signed-in"));
        let shown = if many { self.accounts_of(&id).iter().find(|a| a["active"] == json!(true)).map(|a| if g(a, "email").is_empty() { g(a, "label") } else { g(a, "email") }).unwrap_or_else(|| "Default".into()) } else if g(p, "detail").contains('@') { g(p, "detail") } else { "Signed in".into() };
        let i2 = id.clone(); let hover = th.hover;
        // Split-flap: each digit drops in like a station board.
        let flap = tightest(&usage).map(|w| {
            let tile = |s: String, w: f32, size: f32, c: Hsla, k: u64| row().relative().w(px(w)).h(px(60.)).justify_center().rounded(px(10.)).bg(th.bg).overflow_hidden()
                .child(motion::rise(display(s, size, cx).text_color(c), ("flap", key * 10 + k), -26., 120 + 90 * k, cx)).child(div().absolute().left_0().right_0().top(px(30.)).h(px(1.)).bg(black().opacity(0.5)));
            let mut tiles = format!("{:02}", used(&w).round() as i64).chars().enumerate().map(|(k, d)| tile(d.to_string(), 44., 44., th.text, k as u64)).collect::<Vec<_>>();
            tiles.push(tile("%".into(), 30., 26., th.text_2, 4));
            col().flex_none().items_end().gap(px(6.)).child(row().gap(px(4.)).children(tiles)).child(div().text_size(px(11.5)).text_color(th.text_3).child(format!("used · {}", g(&w, "label"))))
        });
        let status = row().flex_wrap().gap(px(8.)).mt(px(8.)).text_size(px(12.5)).text_color(th.text_2).child(row().gap(px(6.)).child(div().size(px(6.)).rounded_full().bg(tone)).child(label)).child(about).when_some(update, |d, (x, c)| d.child(div().text_color(c).child(x)));
        let head = row().gap(px(18.)).child(provider(&id, 56.)).child(col().flex_1().min_w_0().child(display(name.clone(), 52., cx).line_height(relative(0.95))).child(status)
            .when(account, |d| d.child(row().child(row().id("account").control("Account").mt(px(8.)).h(px(28.)).px(px(12.)).gap(px(6.)).rounded_full().bg(th.bg).cursor_pointer().soft(hover).text_size(px(12.5)).child(shown).child(icon("chevron-down", 12., th.text_3)).on_click(cx.listener(move |s, e: &ClickEvent, _, cx| s.account_menu(i2.clone(), e.position(), cx))))))).children(flap);

        let press = |bid: &'static str, label: &'static str, main: bool, kind: &'static str, cx: &mut Context<Self>| { let id = id.clone(); button(bid, label, main, false, cx).h(px(32.)).when(!main && kind != "logout", |d| d.bg(th.selected)).on_click(cx.listener(move |s, _, _, cx| s.act(id.clone(), kind, cx))) };
        let mut acts = row().flex_wrap().gap(px(8.));
        if !installed && auth != "checking" && !self.busy.contains(&id) { acts = acts.child(press("p-install", "Install", true, "install", cx)); }
        if installed && auth == "signed-out" { acts = acts.child(press("p-login", "Sign in", true, "login", cx)); }
        if installed && auth == "unknown" { acts = acts.child(press("p-login", "Open to sign in", false, "login", cx)); }
        if p["canRepair"] == json!(true) { let i = id.clone(); acts = acts.child(button("p-repair", "Repair", true, false, cx).h(px(32.)).on_click(cx.listener(move |s, _, _, cx| s.act_first(i.clone(), "repair", "Reset OpenCode data?", "Back up and reset OpenCode's data directory? This includes local sessions and credentials; you may need to sign in again. Close OpenCode first.", "Reset", cx)))); }
        match p["update"].as_str() { Some("available") => acts = acts.child(press("p-update", "Update", true, "update", cx)), Some("manual") => acts = acts.child(press("p-update", "Check for updates", false, "update", cx)), _ => {} }
        if installed {
            let (i, i3) = (id.clone(), id.clone());
            acts = acts.child(button("p-models", "Refresh models", false, self.busy.contains(&id), cx).h(px(32.)).bg(th.selected).on_click(cx.listener(move |s, _, _, cx| s.models(i.clone(), cx)))).child(div().flex_1());
            if auth == "signed-in" && p["canLogout"] == json!(true) { acts = acts.child(press("p-logout", "Sign out", false, "logout", cx)); }
            acts = acts.child(button("p-remove", "Uninstall", false, false, cx).h(px(32.)).text_color(th.text_2).on_click(cx.listener(move |s, _, _, cx| s.act_first(i3.clone(), "uninstall", "Uninstall this CLI?", "Agents of this provider stop working until it is installed again.", "Uninstall", cx))));
        }
        let title = |x: &'static str, cx: &App| display(x, 15., cx).text_color(th.text_2).mb(px(12.));
        let mut out = col().gap(px(22.)).px(px(28.)).pt(px(26.)).pb(px(28.)).rounded(px(24.)).bg(th.raised).child(beat(head, cx)).child(beat(acts, cx));
        if installed && matches!(id.as_str(), "claude" | "codex" | "antigravity" | "copilot") && !usage.is_null() { let d = col().child(title("Usage", cx)).child(self.usage(&id, &usage, cx)); out = out.child(beat(d, cx)); }
        let models = strings(&p["models"]);
        if installed && !models.is_empty() {
            let chips = row().flex_wrap().gap(px(6.)).children(models.iter().enumerate().map(|(k, m)| motion::rise(mono(m.clone(), 12., cx).px(px(11.)).py(px(5.)).rounded_full().bg(th.bg).text_color(th.text_2), ("prov-model", key * 1000 + k as u64), 10., 180 + 25 * k.min(30) as u64, cx)).collect::<Vec<_>>());
            let d = col().child(row().gap(px(8.)).child(title("Models", cx)).child(mono(models.len().to_string(), 11., cx).mb(px(12.)).text_color(th.text_3))).child(chips); out = out.child(beat(d, cx));
        }
        if !installed && auth != "checking" { out = out.child(beat(div().max_w(px(520.)).text_size(px(13.5)).line_height(relative(1.5)).text_color(th.text_2).child(format!("{name} is not on this computer yet. Install it here; Dispatch finds it on the PATH afterwards.")), cx)); }
        out.into_any_element()
    }
    fn usage(&self, id: &str, u: &Value, cx: &mut Context<Self>) -> Div {
        let th = t(cx); let now = jiff::Timestamp::now(); let manual = id == "antigravity"; let i = id.to_string(); let windows = u["windows"].as_array().cloned().unwrap_or_default();
        let refresh = button("p-usage", "Refresh", false, false, cx).h(px(30.)).bg(th.selected).on_click(cx.listener(move |s, _, _, cx| { let i = i.clone(); s.ask("usage:refresh", json!([i]), cx, |s, r, cx| match r { Err(e) => s.fail(e, cx), Ok(_) => s.ask("usage:get", json!([]), cx, |s, r, cx| if let Ok(v) = r { s.store.update(cx, |s, cx| { s.usage = v; cx.notify(); }) }) }) }));
        let rows = windows.iter().enumerate().map(|(k, w)| {
            let u = used(w) as f32; let left = (100. - u).clamp(0., 100.).round(); let c = if left < 10. { th.danger } else if left < 25. { th.waiting } else { th.working };
            let over = w["resetsAt"].as_str().and_then(|x| x.parse::<jiff::Timestamp>().ok()).is_some_and(|a| a <= now); let note = w["resetsAt"].as_str().filter(|_| !over).and_then(|x| x.parse::<jiff::Timestamp>().ok()).map(|a| format!("Resets in {} · {}", reset_in(a.as_second() - now.as_second()), super::cards::reset_clock(w["resetsAt"].as_str().unwrap_or(""), now, jiff::tz::TimeZone::system())))
                .unwrap_or_else(|| if over { "window reset since the last reading".into() } else if g(w, "note").is_empty() { "No reset time reported".into() } else { g(w, "note") });
            col().gap(px(6.)).child(row().text_size(px(13.)).child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(g(w, "label"))).child(div().text_color(th.text_2).child(super::cards::quota_left(w).map(|q|format!("{q} left · {}% used",u.round())).unwrap_or_else(||format!("{}% used · {left}% left", u.round())))))
                .child(div().h(px(6.)).rounded_full().bg(th.bg).child(div().h_full().rounded_full().bg(c).w(relative((u / 100.).clamp(0., 1.))).with_animation(("use", k as u64 + self.shown * 10), Animation::new(std::time::Duration::from_millis(520)).with_easing(ease_out_quint()), move |e, v| e.w(relative((u / 100.).clamp(0., 1.) * v)))))
                .child(div().text_size(px(12.)).text_color(th.text_3).child(note))
        }).collect::<Vec<_>>();
        let foot = if windows.is_empty() { String::new() } else { format!("{}Source: {} · updated {}{}", if g(u, "plan").is_empty() { String::new() } else { format!("Plan {} · ", g(u, "plan")) }, g(u, "source"), super::home::ago(&g(u, "updatedAt"), now), if manual { " · refreshes only when you press Refresh" } else { "" }) };
        col().gap(px(16.)).when(!g(u, "error").is_empty(), |d| d.child(div().text_size(px(12.5)).text_color(th.text_2).child(g(u, "error")))).children(rows).child(row().gap(px(12.)).child(div().flex_1().text_size(px(12.)).text_color(th.text_3).child(foot)).child(refresh))
    }
}
impl Render for Providers {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (form, mine, scroll, adding) = self.custom.update(cx, |c, cx| (c.form(window, cx), c.list(cx), c.scroll.clone(), c.is_open()));
        let th = t(cx); let usage = self.store.read(cx).usage.clone(); let hover = th.hover;
        let cards = self.rows.iter().enumerate().map(|(i, p)| {
            let id = g(p, "id"); let on = self.sel == id; let (label, tone) = self.state(p, &th); let dim = if p["installed"] != json!(true) && !on { 0.55 } else { 1. };
            let lit = tightest(&usage[&id]).map(|w| (used(&w) / 10.).round() as usize);
            let card = row().id(("prov", i)).control(g(p, "name")).w_full().min_h(px(56.)).px(px(14.)).py(px(10.)).gap(px(12.)).rounded(px(22.)).border_2().cursor_pointer().bg(if on { th.selected } else { th.raised }).border_color(if on { th.text } else { transparent_black() }).when(!on, |d| d.soft(hover))
                .child(div().opacity(dim).child(provider(&id, 26.)))
                .child(col().flex_1().min_w_0().opacity(dim).child(div().truncate().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(g(p, "name"))).child(row().gap(px(6.)).text_size(px(11.5)).text_color(th.text_2).child(div().size(px(6.)).rounded_full().bg(tone)).child(label)))
                .when_some(lit, |d, n| d.child(row().gap(px(2.)).children((0..10usize).map(|k| div().w(px(3.)).h(px(14.)).rounded(px(1.)).bg(if k < n { th.text_2 } else { th.line_strong })))))
                .on_click(cx.listener(move |s, _, _, cx| if s.sel != id { s.sel = id.clone(); s.shown += 1; cx.notify(); }));
            motion::rise(div().w_full().child(card), ("prov-in", i), 10., 45 * i as u64, cx)
        }).collect::<Vec<_>>();
        let chosen = self.rows.iter().find(|p| g(p, "id") == self.sel).or(self.rows.first()).cloned(); let focus = chosen.map(|p| self.focus(&p, cx));
        let task = self.task.as_ref().map(|j| {
            let name = self.rows.iter().find(|p| g(p, "id") == j.id).map(|p| g(p, "name")).unwrap_or_default();
            let words = match j.done { Some(0) => "Finished".into(), Some(c) => format!("Exited with code {c}"), None => format!("{} {name}…", verb(j.kind)) };
            drawer(words, "Follow the prompts below. Click the terminal and press Ctrl+V to paste. Browser sign-in opens your default browser when supported.", button("task-close", if j.done.is_some() { "Close" } else { "Cancel" }, false, false, cx).on_click(cx.listener(|s, _, _, cx| { s.stop_task(cx); cx.notify(); })).into_any_element(), j.view.clone(), cx)
        });
        col().size_full().child(div().id("providers").flex_1().min_h_0().track_scroll(&scroll).overflow_y_scroll().child(col().w_full().max_w(px(1104.)).mx_auto().px(px(32.)).pt(px(24.)).pb(px(24.)).gap(px(14.)).child(row().child(display("Providers", 46., cx).flex_1()).child(button("custom-ai", if adding { "Close" } else { "Custom AI" }, false, false, cx).bg(th.raised).on_click(cx.listener(|s, _, w, cx| s.custom.update(cx, |c, cx| if c.is_open() { c.close(cx) } else { c.start(None, w, cx) }))))).children(form)
            .child(div().flex().items_start().gap(px(20.)).child(col().w(px(280.)).flex_none().gap(px(6.)).children(cards)).child(div().flex_1().min_w_0().children(focus))).children(mine))).children(task).children(self.naming.clone().map(|(_, id, label)| {
            let me = cx.entity().downgrade(); let shut = Rc::new(move |_: &mut Window, cx: &mut App| { let _ = me.update(cx, |s, cx| { s.naming = None; cx.notify(); }); }); let s2 = shut.clone(); let new = id.is_empty(); let off = !new && self.name.read(cx).value().trim().is_empty();
            let foot = row().justify_end().gap(px(8.)).child(button("acc-no", "Cancel", false, false, cx).on_click(move |_, w, cx| s2(w, cx))).child(button("acc-yes", if new { "Sign in" } else { "Save" }, true, off, cx).when(!off, |b| b.on_click(cx.listener(|s, _, _, cx| s.named(cx)))));
            modal("account-name", if new { "Add account".into() } else { format!("Rename {label}") }, 420., labeled("Account name", "", input_box(&self.name, cx), cx).into_any_element(), foot.into_any_element(), shut, window, cx)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn resets_read_like_the_old_app() { assert_eq!(reset_in(0), "now"); assert_eq!(reset_in(3 * 3600 + 12 * 60), "3 h 12 m"); assert_eq!(reset_in(2 * 86400 + 4 * 3600), "2 d 4 h"); assert_eq!(reset_in(300), "5 m"); }
    #[::core::prelude::v1::test]
    fn the_fullest_window_leads() { assert_eq!(tightest(&json!({ "windows": [{ "label": "a", "usedPercent": 12 }, { "label": "b", "usedPercent": 91.4 }] })).unwrap()["label"], "b"); assert!(tightest(&Value::Null).is_none()); }
}
