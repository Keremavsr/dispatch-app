//! Servers: the saved servers with their SSH terminals, the VPNs they go through, and what agents did on them.
use crate::pic::img;
use super::{extensions::picture, kit::*, overlay::{Ask, Confirm, Item, modal, select}};
use crate::{model::{Feed, Store}, motion::{self, Soft as _}, term::TerminalView, theme::t};
use base64::Engine as _;
use gpui_kit::{component::input::{InputState, TextareaState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::{collections::HashMap, rc::Rc, sync::Arc};

pub const ACCESS: [(&str, &str, &str); 3] = [("off", "Off", "Agents do not see this server."), ("ask", "Ask me", "Agents can use it; every command waits for your OK."), ("on", "Allowed", "Agents run commands without asking.")];
const VPNS: [(&str, &str, &str); 3] = [("wireguard", "WireGuard", "A .conf from your router or provider"), ("proxy", "SOCKS5 / HTTP", "A SOCKS5 or HTTP proxy in between"), ("jump", "SSH jump host", "Hop through a bastion over SSH")];
/// Every one-line field of both forms: key, hint, hidden text.
const FIELDS: [(&str, &str, bool); 14] = [("name", "Production", false), ("host", "192.168.1.10 or example.com", false), ("port", "22", false), ("user", "root", false), ("password", "Optional: stored encrypted by your system", true), ("key", "Optional: uses ssh-agent and ~/.ssh by default", false), ("passphrase", "Optional: only if your key has one", true),
    ("v-name", "Office WireGuard", false), ("v-host", "", false), ("v-port", "1080", false), ("v-user", "Optional", false), ("v-password", "Optional: stored encrypted by your system", true), ("t-host", "e.g. 10.0.0.5", false), ("t-port", "22", false)];
#[derive(Clone)] struct Drag(String, SharedString);
impl Render for Drag { fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { let th = t(cx); row().px(px(12.)).h(px(32.)).rounded_full().bg(th.overlay).border_1().border_color(th.line_strong).text_size(px(13.)).text_color(th.text).child(self.1.clone()) } }
#[derive(Clone, Copy, PartialEq)] enum Form { Server, Vpn }
pub struct Servers {
    store: Entity<Store>, pub list: Vec<Value>, vpns: Vec<Value>, calls: Vec<Value>, icons: HashMap<String, Arc<Image>>, ready: bool, selected: Option<String>, active: Option<String>, terms: HashMap<String, Entity<TerminalView>>, error: String,
    form: Option<(Form, Value)>, fields: HashMap<&'static str, Entity<InputState>>, note: Entity<TextareaState>, conf: Entity<TextareaState>, password: bool, busy: bool, testing: bool, test: Option<(bool, String)>, form_error: String, waiting: Vec<Value>, _subs: Vec<Subscription>,
}
impl EventEmitter<Ask> for Servers {}
fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn yes(v: &Value, k: &str) -> bool { v[k] == json!(true) }
/// user@host:port, without the parts that go without saying.
pub fn address(v: &Value) -> String { let port = v["port"].as_i64().unwrap_or(22); format!("{}{}{}", if g(v, "user").is_empty() { String::new() } else { g(v, "user") + "@" }, g(v, "host"), if port != 22 && port != 0 { format!(":{port}") } else { String::new() }) }
fn through(v: &Value) -> String { match v["type"].as_str() { Some("proxy") => format!("{} · {}:{}", if g(v, "protocol").is_empty() { "SOCKS5".into() } else { g(v, "protocol").to_uppercase() }, g(v, "host"), v["port"]), Some("jump") => format!("Jump · {}", address(v)), _ => "WireGuard".into() } }
fn ago(ms: i64, now: i64) -> String { let s = (now - ms) / 1000; if s < 60 { "now".into() } else if s < 3600 { format!("{} min", (s + 30) / 60) } else { format!("{} h", (s + 1800) / 3600) } }
/// Puts the dragged one where the other one is.
pub fn reorder(list: &mut Vec<Value>, from: &str, to: &str) -> bool { let at = |l: &Vec<Value>, id: &str| l.iter().position(|x| x["id"] == json!(id)); let (Some(a), Some(b)) = (at(list, from), at(list, to)) else { return false }; if a == b { return false } let x = list.remove(a); list.insert(b, x); true }
/// A chosen picture as a small data address, the way the app has always saved it.
fn shrink(file: &std::path::Path) -> Result<String, String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?; let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) { return if bytes.len() > 200_000 { Err("That SVG is too large".into()) } else { Ok(format!("data:image/svg+xml;base64,{}", b64(&bytes))) } }
    let small = image::load_from_memory(&bytes).map_err(|_| "Could not read that image".to_string())?.resize_exact(96, 96, image::imageops::FilterType::Lanczos3); let mut out = std::io::Cursor::new(vec![]); small.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?; Ok(format!("data:image/png;base64,{}", b64(out.get_ref())))
}

impl Servers {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fields: HashMap<_, _> = FIELDS.iter().map(|(k, hint, hide)| (*k, cx.new(|cx| InputState::new(window, cx).placeholder(*hint).masked(*hide)))).collect();
        let note = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 6).placeholder(crate::lang::literal("Agents read this. e.g. Ubuntu 24, runs the shop API in /srv/shop with docker compose"))); let conf = cx.new(|cx| TextareaState::new(window, cx).auto_grow(7, 12).placeholder("[Interface]\nPrivateKey = ...\nAddress = 10.0.0.2/32\n\n[Peer]\nPublicKey = ...\nEndpoint = vpn.example.com:51820"));
        let mut subs = vec![cx.observe_in(&store, window, |s: &mut Self, st, w, cx| { if !s.ready && st.read(cx).core.is_some() { s.ready = true; s.load(w, cx); } cx.notify(); }), cx.subscribe_in(&store, window, |s: &mut Self, _, e: &Feed, w, cx| if let Feed::Note(c, v) = e { match c.as_str() { "servers-changed" | "vpns-changed" => s.load(w, cx), "servers-log" => { let same = |x: &Value| x["id"] == v["id"]; s.waiting.retain(|x| !same(x)); if g(v, "status") == "waiting" { s.waiting.push(v.clone()); } s.calls.retain(|x| !same(x)); s.calls.push(v.clone()); let n = s.calls.len().saturating_sub(100); s.calls.drain(..n); cx.notify(); } _ => {} } })];
        for e in fields.values() { subs.push(cx.observe(e, |_, _, cx| cx.notify())); } subs.push(cx.observe(&conf, |_, _, cx| cx.notify()));
        Self { store, list: vec![], vpns: vec![], calls: vec![], icons: HashMap::new(), ready: false, selected: None, active: None, terms: HashMap::new(), error: String::new(), form: None, fields, note, conf, password: false, busy: false, testing: false, test: None, form_error: String::new(), waiting: vec![], _subs: subs }
    }
    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ask(&self.store, "servers:list", json!([]), window, cx, |s: &mut Self, r, _, _| if let Ok(Value::Array(l)) = r { for x in &l { let (id, src) = (g(x, "id"), g(x, "icon")); match picture(&src) { Some(p) => { s.icons.insert(id, p); } None => { s.icons.remove(&id); } } } s.list = l; });
        ask(&self.store, "vpns:list", json!([]), window, cx, |s: &mut Self, r, _, _| if let Ok(Value::Array(l)) = r { s.vpns = l; });
        ask(&self.store, "servers:log", json!([]), window, cx, |s: &mut Self, r, _, _| if let Ok(Value::Array(l)) = r { s.calls = l; }); ask(&self.store, "servers:pending", json!([]), window, cx, |s: &mut Self, r, _, _| if let Ok(Value::Array(l)) = r { s.waiting = l; });
    }
    fn shells(&self, id: &str, cx: &App) -> Vec<Value> { self.store.read(cx).shells.as_array().into_iter().flatten().filter(|x| x["server"] == json!(id)).cloned().collect() }
    fn live(&self, id: &str, cx: &App) -> bool { self.shells(id, cx).iter().any(|x| !yes(x, "exited")) }
    fn current(&self) -> Option<Value> { self.list.iter().find(|x| x["id"].as_str() == self.selected.as_deref()).or(self.list.first()).cloned() }
    fn vpn(&self, s: &Value) -> Option<&Value> { let id = g(s, "vpnId"); (!id.is_empty()).then(|| self.vpns.iter().find(|v| g(v, "id") == id)).flatten() }
    /// From the bar at the bottom: shows the open terminal, or connects.
    pub fn open(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) { let there = self.shells(&id, cx).into_iter().find(|x| !yes(x, "exited")); self.selected = Some(id.clone()); match there { Some(x) => { self.active = Some(g(&x, "name")); cx.notify(); } None => self.connect(id, window, cx) } }
    fn connect(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.error.clear(); self.selected = Some(id.clone()); cx.notify();
        ask(&self.store, "servers:connect", json!([id]), window, cx, |s: &mut Self, r, w, cx| match r { Ok(v) => { let n = v.as_str().unwrap_or("").to_string(); let view = s.term(&n, cx); view.update(cx, |v, cx| v.focus(w, cx)); s.active = Some(n); } Err(e) => s.error = e.to_string() });
    }
    fn term(&mut self, name: &str, cx: &mut Context<Self>) -> Entity<TerminalView> { let store = self.store.clone(); self.terms.entry(name.into()).or_insert_with(|| cx.new(|cx| TerminalView::new(name.into(), store, cx))).clone() }
    fn pass(&mut self, from: &str, to: &str, window: &mut Window, cx: &mut Context<Self>) { if reorder(&mut self.list, from, to) { let ids: Vec<Value> = self.list.iter().map(|x| x["id"].clone()).collect(); ask(&self.store, "servers:order", json!([ids]), window, cx, |_: &mut Self, _, _, _| {}); cx.notify(); } }
    fn remove(&self, x: &Value, vpn: bool, cx: &mut Context<Self>) {
        let (id, name) = (g(x, "id"), g(x, "name")); let used: Vec<String> = self.list.iter().filter(|s| vpn && g(s, "vpnId") == id).map(|s| g(s, "name")).collect(); let me = cx.entity().downgrade();
        let text = if !vpn { "Only the saved entry is removed. Nothing changes on the server.".into() } else if used.is_empty() { "Only the saved VPN is removed.".into() } else { format!("Used by {} server{} ({}). Removing it will clear their VPN setting.", used.len(), if used.len() > 1 { "s" } else { "" }, used.join(", ")) };
        cx.emit(Ask::Confirm(Confirm { title: format!("Delete {name}?"), text, button: "Delete", danger: true, act: Rc::new(move |_, w, cx| { let id = id.clone(); let _ = me.update(cx, |s, cx| { if s.selected.as_deref() == Some(&id) { s.selected = None; } ask(&s.store, if vpn { "vpns:remove" } else { "servers:remove" }, json!([id]), w, cx, |s: &mut Self, r, _, _| if let Err(e) = r { s.error = e.to_string(); }); }); }) }));
    }

    // ── Forms ──────────────────────────────────────────────────────────────────────────────────────────────────
    fn val(&self, k: &'static str, cx: &App) -> String { self.fields[k].read(cx).value().trim().to_string() }
    fn put(&self, k: &'static str, v: String, window: &mut Window, cx: &mut Context<Self>) { self.fields[k].update(cx, |i, cx| i.set_value(v, window, cx)); }
    fn hint(&self, k: &'static str, v: &'static str, window: &mut Window, cx: &mut Context<Self>) { self.fields[k].update(cx, |i, cx| i.set_placeholder(v, window, cx)); }
    fn edit(&mut self, form: Form, mut x: Value, window: &mut Window, cx: &mut Context<Self>) {
        let port = |d: i64| x["port"].as_i64().unwrap_or(d).to_string(); let saved = |k: &str, d: &'static str| if yes(&x, k) { "Saved (type to change)" } else { d };
        match form {
            Form::Server => {
                for k in ["name", "host", "user", "key"] { self.put(k, g(&x, k), window, cx); } self.put("port", port(22), window, cx); self.put("password", String::new(), window, cx); self.put("passphrase", String::new(), window, cx);
                self.hint("password", saved("hasPassword", "Optional: stored encrypted by your system"), window, cx); self.hint("passphrase", saved("hasPassphrase", "Optional: only if your key has one"), window, cx); let n = g(&x, "note"); self.note.update(cx, |i, cx| i.set_value(n, window, cx)); self.password = yes(&x, "hasPassword"); if g(&x, "access").is_empty() { x["access"] = json!("off"); }
            }
            Form::Vpn => {
                for (f, k) in [("v-name", "name"), ("v-host", "host"), ("v-user", "user")] { self.put(f, g(&x, k), window, cx); } self.put("v-port", port(1080), window, cx); self.put("v-password", String::new(), window, cx); self.put("t-host", String::new(), window, cx); self.put("t-port", "22".into(), window, cx);
                self.hint("v-password", saved("hasPassword", "Optional: stored encrypted by your system"), window, cx); let c = g(&x, "config"); self.conf.update(cx, |i, cx| i.set_value(c, window, cx)); if g(&x, "type").is_empty() { x["type"] = json!("wireguard"); } if g(&x, "protocol").is_empty() { x["protocol"] = json!("socks5"); }
            }
        }
        self.fields[if form == Form::Server { "name" } else { "v-name" }].update(cx, |i, cx| i.focus(window, cx)); self.form = Some((form, x)); self.test = None; self.form_error.clear(); self.busy = false; self.testing = false; cx.notify();
    }
    fn set(&mut self, k: &'static str, v: Value, cx: &mut Context<Self>) { if let Some((_, x)) = &mut self.form { x[k] = v; } self.test = None; cx.notify(); }
    /// What the form says now. A hidden field that was not touched is left out, so the saved one stays.
    fn written(&self, cx: &App) -> Option<(Form, Value)> {
        let (form, mut x) = self.form.clone()?; let secret = |x: &mut Value, k: &'static str, f: &'static str, has: &'static str| { let v = self.fields[f].read(cx).value().to_string(); if !v.is_empty() { x[k] = json!(v); } else if x[has] == json!(false) && x["cleared"] == json!(true) { x[k] = json!(""); } }; let port = |f, d: i64| self.val(f, cx).parse::<i64>().unwrap_or(d);
        if form == Form::Server { for k in ["name", "host", "user", "key"] { x[k] = json!(self.val(k, cx)); } x["port"] = json!(port("port", 22)); x["note"] = json!(self.note.read(cx).value().to_string()); secret(&mut x, "password", "password", "hasPassword"); secret(&mut x, "passphrase", "passphrase", "hasPassphrase"); }
        else { for (f, k) in [("v-name", "name"), ("v-host", "host"), ("v-user", "user")] { x[k] = json!(self.val(f, cx)); } x["port"] = json!(port("v-port", 22)); x["config"] = json!(self.conf.read(cx).value().to_string()); secret(&mut x, "password", "v-password", "hasPassword"); }
        if let Some(o) = x.as_object_mut() { o.remove("cleared"); } Some((form, x))
    }
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((form, x)) = self.written(cx) else { return }; self.busy = true; self.form_error.clear(); cx.notify();
        ask(&self.store, if form == Form::Server { "servers:save" } else { "vpns:save" }, json!([x]), window, cx, move |s: &mut Self, r, w, cx| { s.busy = false; match r { Ok(v) => { s.form = None; if form == Form::Server { s.selected = v["id"].as_str().map(String::from); } s.load(w, cx); } Err(e) => s.form_error = e.to_string() } });
    }
    fn try_it(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((form, x)) = self.written(cx) else { return }; self.busy = true; self.testing = true; self.test = None; self.form_error.clear(); cx.notify(); let args = if form == Form::Server { json!([x]) } else { json!([x, self.val("t-host", cx), self.val("t-port", cx).parse::<i64>().unwrap_or(22)]) };
        ask(&self.store, if form == Form::Server { "servers:test" } else { "vpns:test" }, args, window, cx, |s: &mut Self, r, _, _| { s.busy = false; s.testing = false; s.test = Some(match r { Ok(v) => (yes(&v, "ok"), g(&v, "output")), Err(e) => (false, e.to_string()) }); });
    }
    fn pick(&mut self, what: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        // The key stays where the agents run; a picture or a text file is read here.
        let there = what == "key" && crate::core::away(); let p = (!there).then(|| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None }));
        cx.spawn_in(window, async move |this, cx| { let here = async move { p?.await.ok()?.ok()??.into_iter().next() }; if let Some(f) = if there { super::kit::choose(here, json!({}), cx).await } else { here.await } { let _ = this.update_in(cx, |s, w, cx| { match what {
            "key" => s.put("key", f.to_string_lossy().into_owned(), w, cx),
            "icon" => match shrink(&f) { Ok(v) => s.set("icon", json!(v), cx), Err(e) => s.form_error = e },
            _ => match std::fs::read_to_string(&f) { Ok(v) => { s.conf.update(cx, |i, cx| i.set_value(v, w, cx)); if s.val("v-name", cx).is_empty() { let n = f.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(); s.put("v-name", n, w, cx); } } Err(e) => s.form_error = e.to_string() },
        } cx.notify(); }); } }).detach();
    }
    fn badge(&self, name: &str, pic: Option<Arc<Image>>, size: f32, cx: &App) -> AnyElement { let th = t(cx); match pic { Some(p) => img(p).size(px(size)).flex_none().rounded(px(8.)).into_any_element(), None => row().size(px(size)).flex_none().justify_center().rounded(px(8.)).bg(th.selected).text_size(px(size * 0.45)).font_weight(FontWeight::SEMIBOLD).text_color(th.text).child(name.chars().next().unwrap_or('?').to_uppercase().to_string()).into_any_element() } }
    fn secret(&self, k: &'static str, has: &'static str, x: &Value, cx: &mut Context<Self>) -> Div { let some = yes(x, has) || !self.fields[k].read(cx).value().is_empty(); row().gap(px(8.)).child(input_box(&self.fields[k], cx)).when(some, |d| d.child(button(if k == "passphrase" { "clear-phrase" } else { "clear-pass" }, "Clear", false, false, cx).on_click(cx.listener(move |s, _, w, cx| { s.put(k, String::new(), w, cx); s.hint(k, "Optional", w, cx); s.set(has, json!(false), cx); s.set("cleared", json!(true), cx); })))) }
    fn server_form(&self, x: &Value, tall: f32, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let me = cx.entity().downgrade(); let name = self.val("name", cx); let soft = |x: &str| div().text_size(px(12.)).line_height(relative(1.45)).text_color(th.text_3).child(x.to_string()); let access = g(x, "access"); let pic = picture(&g(x, "icon")); let has = pic.is_some();
        let key = self.val("key", cx); let port = self.val("port", cx); let target = format!("{}@{}{}", if self.val("user", cx).is_empty() { "root".into() } else { self.val("user", cx) }, if self.val("host", cx).is_empty() { "host".into() } else { self.val("host", cx) }, if port.is_empty() || port == "22" { String::new() } else { format!(":{port}") });
        let fact = |a: &'static str, b: String| row().justify_between().gap(px(10.)).pt(px(8.)).border_t_1().border_color(th.line).child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(th.text_3).child(a)).child(div().min_w_0().truncate().text_size(px(12.5)).child(b));
        let card = col().relative().w(px(250.)).h_full().flex_none().items_start().gap(px(10.)).px(px(20.)).pt(px(22.)).pb(px(20.)).rounded(px(20.)).bg(th.raised).overflow_hidden()
            .child(div().absolute().right(px(-10.)).bottom(px(-8.)).child(motion::rise(div().child(img("rail/servers.png").size(px(128.)).opacity(0.3)), "srv-art", 16., 0, cx)))
            .child(div().id("srv-icon").control("Choose an image").relative().mb(px(4.)).cursor_pointer().child(self.badge(&name, pic, 64., cx)).child(row().absolute().right(px(-4.)).bottom(px(-4.)).size(px(22.)).justify_center().rounded_full().bg(th.overlay).border_1().border_color(th.line_strong).child(icon("pencil", 11., th.text))).on_click(cx.listener(|s, _, w, cx| s.pick("icon", w, cx))))
            .when(has, |d| d.child(div().id("srv-noicon").control("Remove image").cursor_pointer().text_size(px(11.5)).text_color(th.text_3).underline().child(crate::lang::literal("Remove image")).on_click(cx.listener(|s, _, _, cx| s.set("icon", json!(""), cx)))))
            .child(display(if name.is_empty() { "New server".into() } else { name }, 28., cx).w_full()).child(mono(target, 12.5, cx).w_full().text_color(th.text_2))
            .child(col().w_full().mt(px(8.)).gap(px(8.)).child(fact("SIGN IN", if self.password { "Password".into() } else if key.is_empty() { "SSH key".into() } else { key.rsplit(['/', '\\']).next().unwrap_or("").to_string() })).child(fact("VPN", self.vpn(x).map(|v| g(v, "name")).unwrap_or_else(|| "Direct".into()))).child(fact("AGENTS", ACCESS.iter().find(|a| a.0 == access).map(|a| a.1).unwrap_or("Off").into())))
            .when_some(self.test.clone(), |d, (ok, out)| d.child(div().flex_1()).child(motion::rise(div().w_full().p(px(10.)).rounded(px(12.)).bg(th.bg).text_size(px(12.5)).line_height(relative(1.45)).text_color(if ok { th.text } else { th.text_2 }).child(if ok { "Connected. Agents can use this server.".into() } else { format!("Could not connect: {}", out.lines().filter(|l| !l.trim().is_empty()).next_back().unwrap_or("no answer")) }), ("srv-test", ok as usize), 6., 0, cx)));
        let group = |n: usize, name: &'static str, body: Vec<AnyElement>, cx: &App| motion::rise(col().gap(px(12.)).child(display(name, 15., cx).text_color(th.text_3)).children(body), ("srv-group", n), 8., 50 * n as u64, cx);
        let m2 = me.clone(); let at = ACCESS.iter().position(|a| a.0 == access).unwrap_or(0); let mut vpns = vec![(String::new(), "None, connect directly".to_string())]; vpns.extend(self.vpns.iter().map(|v| (g(v, "id"), format!("{} ({})", g(v, "name"), match v["type"].as_str() { Some("proxy") => "Proxy", Some("jump") => "Jump host", _ => "WireGuard" }))));
        let vpn_pick = select("srv-vpn", "VPN", g(x, "vpnId"), vpns, None, |s: &mut Self, v, _, cx| s.set("vpnId", json!(v), cx), cx);
        let sign = if self.password { vec![labeled("Password", "", self.secret("password", "hasPassword", x, cx), cx).into_any_element(), soft("Typed for you in the terminal and used by agents. Leave empty to use an SSH key.").into_any_element()] }
            else { vec![labeled("Key file", "", row().gap(px(8.)).child(input_box(&self.fields["key"], cx)).child(button("srv-key", "Choose", false, false, cx).bg(th.raised).on_click(cx.listener(|s, _, w, cx| s.pick("key", w, cx)))), cx).into_any_element(), labeled("Key passphrase", "", self.secret("passphrase", "hasPassphrase", x, cx), cx).into_any_element()] };
        let fields = div().id("srv-fields").flex_1().min_w_0().h_full().overflow_y_scroll().child(col().gap(px(22.)).pl(px(2.)).pr(px(14.)).pt(px(4.)).pb(px(12.))
            .child(group(0, "Connection", vec![labeled("Name", "", input_box(&self.fields["name"], cx), cx).into_any_element(), div().flex().gap(px(12.)).child(labeled("Host", "", input_box(&self.fields["host"], cx), cx).flex_1()).child(labeled("Port", "", input_box(&self.fields["port"], cx), cx).w(px(90.)).flex_none()).into_any_element(), labeled("User", "", input_box(&self.fields["user"], cx), cx).into_any_element()], cx))
            .child(group(1, "Sign in", vec![div().flex().child(segment("srv-auth", &[("SSH key", None), ("Password", None)], self.password as usize, true, move |i, _, cx| { let _ = me.update(cx, |s, cx| { s.password = i == 1; cx.notify(); }); }, cx)).into_any_element(), motion::rise(col().gap(px(12.)).children(sign), ("srv-swap", self.password as usize), -4., 0, cx).into_any_element()], cx))
            .child(group(2, "About it", vec![labeled("What is on it", "", area_box(&self.note, cx), cx).into_any_element()], cx))
            .child(group(3, "Access", vec![labeled("VPN", "", vpn_pick, cx).into_any_element(), labeled("Agents", "", div().flex().child(segment("srv-access", &[("Off", None), ("Ask me", None), ("Allowed", None)], at, false, move |i, _, cx| { let _ = m2.update(cx, |s, cx| s.set("access", json!(ACCESS[i].0), cx)); }, cx)), cx).into_any_element(), soft(ACCESS[at].2).into_any_element()], cx))
            .when(!self.form_error.is_empty(), |d| d.child(div().text_size(px(12.5)).text_color(th.danger).child(self.form_error.clone()))));
        div().flex().h(px(tall)).gap(px(22.)).child(motion::slide(card, "srv-card", -14., 0, cx)).child(fields).into_any_element()
    }
    fn vpn_form(&self, x: &Value, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let kind = g(x, "type"); let me = cx.entity().downgrade(); let soft = |x: &str| div().text_size(px(12.)).line_height(relative(1.45)).text_color(th.text_3).child(x.to_string()); let secret = self.secret("v-password", "hasPassword", x, cx); let line = th.line_strong;
        let tiles = VPNS.iter().map(|(id, label, hint)| { let on = kind == *id; let id = *id; col().id(id).control(*label).flex_1().min_w_0().min_h(px(74.)).gap(px(4.)).px(px(14.)).py(px(12.)).rounded(px(16.)).border_1().border_color(if on { th.text } else { th.line }).bg(if on { th.primary } else { th.bg }).text_color(if on { th.on_primary } else { th.text_2 }).cursor_pointer().when(!on, |d| d.hover(move |s| s.border_color(line))).child(display(*label, 16., cx)).child(div().text_size(px(11.5)).line_height(relative(1.35)).opacity(0.75).child(*hint))
            .on_click(cx.listener(move |s, _, w, cx| { let http = s.form.as_ref().is_some_and(|f| g(&f.1, "protocol") == "http"); if id == "proxy" { s.put("v-port", if http { "8080" } else { "1080" }.into(), w, cx); } if id == "jump" { s.put("v-port", "22".into(), w, cx); } s.hint("v-host", if id == "jump" { "bastion.example.com" } else { "127.0.0.1 or proxy.example.com" }, w, cx); s.set("type", json!(id), cx); })) }).collect::<Vec<_>>();
        let import = button("vpn-import", "Import .conf", false, false, cx).bg(th.raised).h(px(30.)).on_click(cx.listener(|s, _, w, cx| s.pick("conf", w, cx)));
        let cx: &App = cx; let f = |k: &'static str| input_box(&self.fields[k], cx);
        let host = |name: &'static str| div().flex().gap(px(12.)).child(labeled(name, "", f("v-host"), cx).flex_1()).child(labeled("Port", "", f("v-port"), cx).w(px(90.)).flex_none());
        let swap = match kind.as_str() {
            "proxy" => { let http = g(x, "protocol") == "http"; col().child(labeled("Protocol", "", div().flex().child(segment("vpn-proto", &[("SOCKS5", None), ("HTTP CONNECT", None)], http as usize, false, move |i, w, cx| { let _ = me.update(cx, |s, cx| { let p = s.val("v-port", cx); if i == 1 && p == "1080" { s.put("v-port", "8080".into(), w, cx); } if i == 0 && p == "8080" { s.put("v-port", "1080".into(), w, cx); } s.set("protocol", json!(["socks5", "http"][i]), cx); }); }, cx)), cx)).child(host("Proxy host")).child(labeled("User (optional)", "", f("v-user"), cx)).child(labeled("Password (optional)", "", secret, cx)) }
            "jump" => col().child(host("Jump host")).child(labeled("Jump user (optional)", "", f("v-user"), cx)).child(soft("Uses ssh -J with your local SSH keys / ssh-agent.")),
            _ => col().child(col().gap(px(6.)).child(row().justify_between().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(th.text_2).child(crate::lang::literal("WireGuard config (.conf)")).child(import)).child(area_box(&self.conf, cx).font_family(th.fonts.mono.clone())).when(yes(x, "hasKey"), |d| d.child(soft("Private key is saved encrypted. Paste or import a new config to replace it.")))),
        };
        col().gap(px(14.)).pb(px(6.)).child(labeled("Name", "", f("v-name"), cx)).child(labeled("Type", "", div().flex().gap(px(8.)).children(tiles), cx)).child(soft("Only the servers you point at it route through this VPN. OpenVPN is not supported yet (it needs a TUN/TAP driver and admin rights)."))
            .child(motion::rise(swap.gap(px(12.)), SharedString::from(format!("vpn-{kind}")), -4., 0, cx)).when(kind != "jump", |d| d.child(div().flex().gap(px(12.)).child(labeled("Test target host (optional)", "", f("t-host"), cx).flex_1()).child(labeled("Port", "", f("t-port"), cx).w(px(90.)).flex_none())))
            .when_some(self.test.clone(), |d, (ok, out)| d.child(div().text_size(px(12.5)).text_color(if ok { th.switch_on } else { th.text_2 }).child(out))).when(!self.form_error.is_empty(), |d| d.child(div().text_size(px(12.5)).text_color(th.danger).child(self.form_error.clone()))).into_any_element()
    }
    fn form_view(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (form, x) = self.form.clone()?; let server = form == Form::Server; let editing = x["id"].is_string(); let name = g(&x, "name"); let (has_name, has_host, conf) = (!self.val(if server { "name" } else { "v-name" }, cx).is_empty(), !self.val(if server { "host" } else { "v-host" }, cx).is_empty(), !self.conf.read(cx).value().trim().is_empty());
        let can = if server || g(&x, "type") != "wireguard" { has_host } else { conf || yes(&x, "hasKey") }; let tall = (f32::from(window.viewport_size().height) - 200.).min(620.);
        let body = if server { self.server_form(&x, tall, cx) } else { self.vpn_form(&x, cx) }; let what = if server { "server" } else { "VPN" }; let me = cx.entity().downgrade(); let shut = Rc::new(move |_: &mut Window, cx: &mut App| { let _ = me.update(cx, |s, cx| { s.form = None; cx.notify(); }); }); let s2 = shut.clone(); let (no, off) = (self.busy || !can, self.busy || !can || !has_name);
        let foot = row().gap(px(8.)).child(button("srv-try", if self.testing { "Testing…" } else { "Test connection" }, false, no, cx).when(!no, |b| b.on_click(cx.listener(|s, _, w, cx| s.try_it(w, cx))))).child(div().flex_1()).child(button("srv-no", "Cancel", false, false, cx).on_click(move |_, w, cx| s2(w, cx))).child(button("srv-yes", if editing { "Save".into() } else { format!("Add {what}") }, true, off, cx).when(!off, |b| b.on_click(cx.listener(|s, _, w, cx| s.save(w, cx)))));
        Some(modal("server-form", if editing { format!("Edit {name}") } else { format!("Add {what}") }, if server { 900. } else { 620. }, body, foot.into_any_element(), shut, window, cx))
    }

    // ── The page ───────────────────────────────────────────────────────────────────────────────────────────────
    fn menu(&self, x: &Value, at: Point<Pixels>, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade(); let x = x.clone(); let open = self.live(&g(&x, "id"), cx); let item = |name: &str, f: fn(&mut Self, Value, &mut Window, &mut Context<Self>)| { let (me, x) = (me.clone(), x.clone()); Item::new(name, move |_, w, cx| { let _ = me.update(cx, |s, cx| f(s, x.clone(), w, cx)); }) };
        cx.emit(Ask::Menu(at, vec![item(if open { "New terminal" } else { "Connect" }, |s, x, w, cx| s.connect(g(&x, "id"), w, cx)), item("Edit", |s, x, w, cx| s.edit(Form::Server, x, w, cx)), item("Duplicate", |s, mut x, w, cx| { x["name"] = json!(format!("{} copy", g(&x, "name"))); if let Some(o) = x.as_object_mut() { for k in ["id", "hasPassword", "password", "hasPassphrase", "passphrase"] { o.remove(k); } } s.edit(Form::Server, x, w, cx) }), item("Delete", |s, x, _, cx| s.remove(&x, false, cx)).danger()]));
    }
    fn side(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let now = self.current().map(|x| g(&x, "id")); let (hover, sel) = (th.hover, th.selected);
        let rows = self.list.iter().enumerate().map(|(i, x)| { let id = g(x, "id"); let on = now.as_deref() == Some(&id); let live = self.live(&id, cx); let mut tags = vec![]; if self.vpn(x).is_some() { tags.push("VPN"); } match g(x, "access").as_str() { "ask" => tags.push("Agents ask"), "on" => tags.push("Agents allowed"), _ => {} } let (i1, i2, x2) = (id.clone(), id.clone(), x.clone());
            row().id(("srv", i)).control(g(x, "name")).gap(px(10.)).px(px(10.)).py(px(8.)).rounded(px(12.)).cursor_pointer().when(on, |d| d.bg(sel)).when(!on, |d| d.soft(hover)).child(self.badge(&g(x, "name"), self.icons.get(&id).cloned(), 32., cx))
                .child(col().flex_1().min_w_0().gap(px(1.)).child(row().gap(px(6.)).child(div().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(g(x, "name"))).when(live, |d| d.child(div().size(px(7.)).flex_none().rounded_full().bg(th.switch_on)))).child(div().truncate().text_size(px(12.)).text_color(th.text_2).child(address(x))).when(!tags.is_empty(), |d| d.child(div().truncate().text_size(px(12.)).text_color(th.text_3).child(tags.join(" · ")))))
                .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| if e.click_count() == 2 { s.connect(i1.clone(), w, cx) } else { s.selected = Some(i1.clone()); cx.notify(); })).on_mouse_down(MouseButton::Right, cx.listener(move |s, e: &MouseDownEvent, _, cx| { s.selected = Some(g(&x2, "id")); s.menu(&x2, e.position, cx); cx.notify(); }))
                .on_drag(Drag(id.clone(), g(x, "name").into()), |d, _, _, cx| { let d = d.clone(); cx.new(|_| d) }).on_drag_move(cx.listener(move |s, e: &DragMoveEvent<Drag>, w, cx| if e.bounds.contains(&e.event.position) { let from = e.drag(cx).0.clone(); s.pass(&from, &i2, w, cx); })) }).collect::<Vec<_>>();
        let vpns = self.vpns.iter().enumerate().map(|(i, v)| { let (v1, v2, v3) = (v.clone(), v.clone(), v.clone()); let grp = SharedString::from(format!("vpn-row-{i}"));
            row().id(("vpn", i)).control(g(v, "name")).group(grp.clone()).gap(px(10.)).px(px(10.)).py(px(7.)).rounded(px(12.)).cursor_pointer().soft(hover).child(icon("lock", 16., th.text_3)).child(col().flex_1().min_w_0().child(div().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(g(v, "name"))).child(div().truncate().text_size(px(12.)).text_color(th.text_2).child(through(v))))
                .child(row().opacity(0.).group_hover(grp, |s| s.opacity(1.)).child(round("vpn-edit", "pencil", "Edit VPN", cx).size(px(28.)).on_click(cx.listener(move |s, _, w, cx| { cx.stop_propagation(); s.edit(Form::Vpn, v1.clone(), w, cx) }))).child(round("vpn-delete", "trash", "Delete VPN", cx).size(px(28.)).on_click(cx.listener(move |s, _, _, cx| { cx.stop_propagation(); s.remove(&v2, true, cx) })))).on_click(cx.listener(move |s, _, w, cx| s.edit(Form::Vpn, v3.clone(), w, cx))) }).collect::<Vec<_>>();
        let add = |id: &'static str, label: &'static str, form: Form, cx: &mut Context<Self>| row().id(id).control(label).h(px(32.)).px(px(12.)).gap(px(6.)).rounded_full().cursor_pointer().when(form == Form::Server, |d| d.bg(sel)).soft(hover).text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(icon("plus", 13., th.text_2)).child(tr("Add")).on_click(cx.listener(move |s, _, w, cx| s.edit(form, json!({}), w, cx)));
        col().id("server-list").w(px(300.)).flex_none().my(px(12.)).ml(px(12.)).gap(px(10.)).px(px(16.)).py(px(24.)).rounded(px(18.)).bg(th.raised).overflow_y_scroll().child(row().justify_between().child(display("Servers", 40., cx)).child(add("srv-add", "Add server to the list", Form::Server, cx)))
            .map(|d| if self.list.is_empty() { d.child(col().items_center().gap(px(8.)).px(px(8.)).py(px(32.)).child(icon("server", 28., th.text_3)).child(div().text_center().text_size(px(13.)).line_height(relative(1.5)).text_color(th.text_2).child(crate::lang::literal("Save the servers you use. Open them as terminals, and let agents work on them if you want.")))) } else { d.child(col().mx(px(-6.)).gap(px(2.)).children(rows)) })
            .child(row().mt(px(14.)).justify_between().child(display("VPNs", 20., cx).text_color(th.text_3)).child(add("vpn-add", "Add VPN to the list", Form::Vpn, cx))).map(|d| if vpns.is_empty() { d.child(div().text_size(px(12.5)).line_height(relative(1.5)).text_color(th.text_3).child(crate::lang::literal("WireGuard, a SOCKS5/HTTP proxy or an SSH jump host. Pick one per server."))) } else { d.child(col().mx(px(-6.)).gap(px(2.)).children(vpns)) }).into_any_element()
    }
    fn main(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = t(cx); let Some(x) = self.current() else { return col().flex_1().h_full().items_center().justify_center().gap(px(10.)).child(display("No servers yet", 26., cx)).child(div().text_size(px(13.)).text_color(th.text_2).child(crate::lang::literal("Add one with its host and user. Passwords are typed in the terminal and never saved."))).child(button("srv-first", "Add server", true, false, cx).on_click(cx.listener(|s, _, w, cx| s.edit(Form::Server, json!({}), w, cx)))).into_any_element() };
        let (id, name) = (g(&x, "id"), g(&x, "name")); let mine = self.shells(&id, cx); let shown = mine.iter().find(|s| s["name"].as_str() == self.active.as_deref()).or(mine.last()).map(|s| g(s, "name")); let live = mine.iter().any(|s| !yes(s, "exited")); let (x1, x2, i1, i2) = (x.clone(), x.clone(), id.clone(), id.clone());
        let mut line = address(&x); if let Some(v) = self.vpn(&x) { line += &format!(" · VPN: {}", g(v, "name")); } if !g(&x, "note").is_empty() { line += &format!(" · {}", g(&x, "note").replace('\n', " ")); }
        let head = row().flex_none().gap(px(12.)).child(self.badge(&name, self.icons.get(&id).cloned(), 40., cx)).child(col().flex_1().min_w_0().gap(px(2.)).child(display(name.clone(), 24., cx)).child(div().truncate().text_size(px(12.5)).text_color(th.text_2).child(line))).child(round("srv-edit", "pencil", "Edit server", cx).on_click(cx.listener(move |s, _, w, cx| s.edit(Form::Server, x1.clone(), w, cx)))).child(round("srv-delete", "trash", "Delete server", cx).on_click(cx.listener(move |s, _, _, cx| s.remove(&x2, false, cx)))).child(button("srv-connect", if live { "New terminal" } else { "Connect" }, true, false, cx).on_click(cx.listener(move |s, _, w, cx| s.connect(i1.clone(), w, cx))));
        let body = if let Some(now) = shown {
            let view = self.term(&now, cx); let (hover, sel) = (th.hover, th.selected);
            let tabs = mine.iter().enumerate().map(|(i, s)| { let n = g(s, "name"); let on = n == now; let dead = yes(s, "exited"); let (n1, n2) = (n.clone(), n.clone()); row().id(("srv-tab", i)).control(g(s, "title")).h(px(30.)).pl(px(10.)).pr(px(4.)).gap(px(6.)).rounded(px(10.)).cursor_pointer().when(on, |d| d.bg(sel)).when(!on, |d| d.soft(hover)).text_size(px(12.5)).text_color(if dead { th.text_3 } else { th.text }).child(icon("terminal", 13., th.text_2)).child(format!("{}{}", g(s, "title"), if dead { " (closed)" } else { "" }))
                .child(round("srv-tab-x", "x", "Close terminal", cx).size(px(22.)).on_click(cx.listener(move |s, _, w, cx| { cx.stop_propagation(); s.terms.remove(&n2); ask(&s.store, "shell:close", json!([n2]), w, cx, |_: &mut Self, _, _, _| {}); }))).on_click(cx.listener(move |s, _, w, cx| { let v = s.term(&n1, cx); v.update(cx, |v, cx| { v.claim(cx); v.focus(w, cx) }); s.active = Some(n1.clone()); cx.notify(); })) }).collect::<Vec<_>>();
            motion::rise(col().flex_1().min_h(px(220.)).rounded(px(14.)).border_1().border_color(th.line).bg(th.term_bg).overflow_hidden().child(row().flex_none().gap(px(4.)).p(px(6.)).bg(th.raised).children(tabs)).child(div().flex_1().min_h_0().child(view)), SharedString::from(format!("srv-term-{now}")), 8., 0, cx).into_any_element()
        } else { col().flex_1().items_center().justify_center().gap(px(6.)).p(px(24.)).rounded(px(14.)).border_1().border_color(th.line).child(icon("terminal", 22., th.text_3)).child(div().mt(px(4.)).text_size(px(15.)).font_weight(FontWeight::MEDIUM).child(crate::lang::literal("Not connected"))).child(div().max_w(px(380.)).mb(px(10.)).text_center().text_size(px(12.5)).line_height(relative(1.5)).text_color(th.text_2).child(format!("Connect opens an SSH terminal here. If {name} asks for a password, type it in the terminal{}.", if yes(&x, "hasPassword") { " (Dispatch types the saved one for you)" } else { "" }))).child(button("srv-connect-2", format!("Connect to {name}"), false, false, cx).bg(th.raised).on_click(cx.listener(move |s, _, w, cx| s.connect(i2.clone(), w, cx)))).into_any_element() };
        let calls: Vec<&Value> = self.calls.iter().rev().filter(|c| g(c, "serverId") == id).take(30).collect(); let clock = jiff::Timestamp::now().as_millisecond(); let quiet = |x: &'static str| div().text_size(px(12.5)).text_color(th.text_3).child(x);
        let log = col().id("srv-log").flex_none().max_h(relative(0.3)).overflow_y_scroll().gap(px(6.)).child(display("Agent activity", 18., cx).text_color(th.text_3)).map(|d| if g(&x, "access") == "off" { d.child(quiet("Agents cannot use this server. Turn it on under Edit, Agents.")) } else if calls.is_empty() { d.child(quiet("No agent commands yet.")) } else { d.children(calls.into_iter().map(|c| { let st = g(c, "status"); row().gap(px(10.)).py(px(4.)).text_size(px(12.5)).child(div().w(px(64.)).flex_none().text_color(match st.as_str() { "waiting" => th.waiting, "running" => th.working, "failed" | "denied" | "error" => th.danger, _ => th.text_3 }).child(st)).child(div().flex_none().font_weight(FontWeight::MEDIUM).child(g(c, "agent"))).child(mono(g(c, "action").replace('\n', " "), 12., cx).flex_1().min_w_0().truncate().text_color(th.text_2)).child(div().flex_none().text_color(th.text_3).child(ago(c["time"].as_i64().unwrap_or(clock), clock))) })) });
        col().flex_1().min_w_0().h_full().px(px(24.)).py(px(20.)).gap(px(14.)).child(head).when(!self.error.is_empty(), |d| d.child(div().text_size(px(12.5)).text_color(th.danger).child(self.error.clone()))).child(body).child(log).into_any_element()
    }
    /// The saved servers in the bar at the bottom of the window.
    pub fn bar(&self, open: impl Fn(String, &mut Window, &mut App) + 'static, cx: &mut Context<Self>) -> Div {
        let th = t(cx); let hover = th.raised; let open = Rc::new(open);
        row().gap(px(8.)).min_w_0().overflow_hidden().when(!self.list.is_empty(), |d| d.child(display("Servers", 13., cx).mr(px(4.)).flex_none().text_color(th.text_3))).children(self.list.iter().enumerate().map(|(i, x)| { let id = g(x, "id"); let (i1, i2, open) = (id.clone(), id.clone(), open.clone());
            row().id(("bar-srv", i)).control(format!("Open {}", g(x, "name"))).h(px(30.)).pl(px(4.)).pr(px(12.)).gap(px(6.)).flex_none().rounded_full().bg(th.surface).cursor_pointer().soft(hover).active(|s| s.opacity(0.7)).text_size(px(12.5)).text_color(th.text_2).child(self.badge(&g(x, "name"), self.icons.get(&id).cloned(), 20., cx)).child(g(x, "name")).on_click(move |_, w, cx| open(i1.clone(), w, cx))
                .on_drag(Drag(id, g(x, "name").into()), |d, _, _, cx| { let d = d.clone(); cx.new(|_| d) }).on_drag_move(cx.listener(move |s, e: &DragMoveEvent<Drag>, w, cx| if e.bounds.contains(&e.event.position) { let from = e.drag(cx).0.clone(); s.pass(&from, &i2, w, cx); })) }))
    }
    /// An agent wants to run something on a server that is set to "Ask me". Shown over any page.
    pub fn approval(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.waiting.first()?; let th = t(cx); let id = c["id"].clone(); let me = cx.entity().downgrade(); let more = self.waiting.len() - 1;
        let answer = move |ok: bool| { let (me, id) = (me.clone(), id.clone()); move |w: &mut Window, cx: &mut App| { let _ = me.update(cx, |s, cx| { s.waiting.retain(|x| x["id"] != id); ask(&s.store, "servers:approve", json!([id, ok]), w, cx, |_: &mut Self, _, _, _| {}); cx.notify(); }); } }; let (no, yes_) = (answer(false), answer(true));
        let body = col().gap(px(10.)).child(div().text_size(px(12.5)).text_color(th.text_2).child(if g(c, "tool") == "server_run" { "Command to run over SSH:" } else { "File copy:" })).child(div().id("approve-cmd").max_h(px(240.)).overflow_y_scroll().px(px(12.)).py(px(10.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line).child(mono(g(c, "action"), 12.5, cx)));
        let foot = row().gap(px(8.)).when(more > 0, |d| d.child(div().text_size(px(12.)).text_color(th.text_3).child(format!("{more} more waiting")))).child(div().flex_1()).child(button("approve-no", "Deny", false, false, cx).on_click(move |_, w, cx| no(w, cx))).child(button("approve-yes", "Allow", true, false, cx).on_click(move |_, w, cx| yes_(w, cx)));
        Some(modal("approve", format!("{} wants to use {}", g(c, "agent"), g(c, "server")), 560., body.into_any_element(), foot.into_any_element(), Rc::new(answer(false)), window, cx))
    }
}
impl Render for Servers {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { let main = self.main(cx); div().flex().size_full().child(self.side(cx)).child(main).children(self.form_view(window, cx)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn an_address_leaves_out_the_usual_port() { assert_eq!(address(&json!({ "user": "root", "host": "a.b", "port": 22 })), "root@a.b"); assert_eq!(address(&json!({ "host": "a.b", "port": 2200 })), "a.b:2200"); }
    #[::core::prelude::v1::test]
    fn dragging_changes_the_order() { let mut l = vec![json!({ "id": "a" }), json!({ "id": "b" }), json!({ "id": "c" })]; assert!(reorder(&mut l, "a", "c")); assert_eq!(l, vec![json!({ "id": "b" }), json!({ "id": "c" }), json!({ "id": "a" })]); assert!(!reorder(&mut l, "a", "a")); }
    #[::core::prelude::v1::test]
    fn vpns_say_how_they_connect() { assert_eq!(through(&json!({ "type": "proxy", "protocol": "http", "host": "p", "port": 8080 })), "HTTP · p:8080"); assert_eq!(through(&json!({ "type": "jump", "user": "u", "host": "h", "port": 22 })), "Jump · u@h"); }
}
