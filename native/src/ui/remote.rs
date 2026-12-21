//! Settings > Other computers and Mobile: share this computer on the network, work on another one, pair phones.
use super::{Shell, files::file_icon, kit::*, overlay::{self, Ask, Confirm, modal}};
use crate::{model::{Feed, Store}, motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::input::{Input, InputEvent, InputState}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::{rc::Rc, time::Duration};

fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
/// Working on another computer right now, or trying to.
pub fn away(v: &Value) -> bool { matches!(v["state"].as_str(), Some("connecting" | "connected" | "lost" | "failed")) }

pub struct Remote { store: Entity<Store>, status: Value, phone: Value, link: Entity<InputState>, url: Entity<InputState>, key: Entity<InputState>, busy: bool, error: [String; 2], copied: &'static str, shown: bool }
impl EventEmitter<Ask> for Remote {}
impl Remote {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut f = |p: &'static str, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(p)); let (link, url, key) = (f("dispatch://…", cx), f("https://abcd.supabase.co", cx), f("anon or publishable key", cx));
        for i in [&link, &url, &key] { cx.observe(i, |_, _, cx| cx.notify()).detach(); } cx.subscribe_in(&link, window, |s: &mut Self, _, e: &InputEvent, w, cx| if matches!(e, InputEvent::PressEnter { .. }) { s.join(w, cx); }).detach();
        cx.subscribe(&store, |s: &mut Self, _, e: &Feed, cx| if let Feed::Note(c, v) = e && c == "mobile:status" { s.phone = v.clone(); cx.notify(); }).detach();
        // How many computers are connected changes by itself: looked up while the page is open.
        cx.spawn_in(window, async move |this, cx| loop { cx.background_executor().timer(Duration::from_secs(4)).await; if this.update_in(cx, |s, w, cx| if s.shown { s.look(w, cx); }).is_err() { break } }).detach();
        Self { store, status: Value::Null, phone: Value::Null, link, url, key, busy: false, error: Default::default(), copied: "", shown: false }
    }
    pub fn show(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) { if on && !self.shown { self.look(window, cx); ask(&self.store, "mobile:status", json!([]), window, cx, |s, r, _, _| if let Ok(v) = r { s.phone = v; }); } self.shown = on; }
    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) { ask(&self.store, "remote:status", json!([]), window, cx, |s, r, _, _| if let Ok(v) = r { s.status = v; }); }
    /// Part 0 is Other computers, part 1 is Mobile: each answers with its new state.
    fn run(&mut self, part: usize, channel: &'static str, args: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true; self.error[part].clear(); cx.notify();
        ask(&self.store, channel, args, window, cx, move |s, r, w, cx| { s.busy = false; match r { Ok(v) if part == 1 => s.phone = v, Ok(_) => { if channel == "remote:join" { s.link.update(cx, |i, cx| i.set_value("", w, cx)); } s.look(w, cx); } Err(e) => s.error[part] = e.to_string() } });
    }
    fn join(&mut self, window: &mut Window, cx: &mut Context<Self>) { let l = self.link.read(cx).value().trim().to_string(); if !l.is_empty() && !self.busy { self.run(0, "remote:join", json!([l]), window, cx); } }
    fn copy(&mut self, what: &'static str, text: String, cx: &mut Context<Self>) { cx.write_to_clipboard(ClipboardItem::new_string(text)); self.copied = what; cx.notify(); cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_millis(1500)).await; let _ = this.update(cx, |s, cx| { s.copied = ""; cx.notify(); }); }).detach(); }
    fn confirm(&self, title: &str, text: &str, button: &'static str, part: usize, channel: &'static str, args: Value, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade(); cx.emit(Ask::Confirm(Confirm { title: title.into(), text: text.into(), button, danger: false, act: Rc::new(move |_, w, cx| { let a = args.clone(); let _ = me.update(cx, |s, cx| s.run(part, channel, a, w, cx)); }) }));
    }
    fn line(&self, title: impl Into<SharedString>, note: AnyElement, control: AnyElement, cx: &App) -> AnyElement {
        let th = t(cx); row().gap(px(24.)).py(px(14.)).border_b_1().border_color(th.line).child(col().flex_1().min_w_0().gap(px(3.)).child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(tr(title))).child(div().text_size(px(12.5)).line_height(relative(1.5)).text_color(th.text_2).child(note))).child(control).into_any_element()
    }
    fn press(&self, id: &'static str, label: impl Into<SharedString>, main: bool, off: bool, cx: &App) -> Press { let b = button(id, label, main, off, cx); if main || off { b } else { b.bg(t(cx).raised) } }
    fn field(&self, e: &Entity<InputState>, cx: &App) -> AnyElement { let th = t(cx); div().w(px(260.)).flex_none().px(px(4.)).rounded(px(12.)).bg(th.raised).text_size(px(13.)).child(Input::new(e).appearance(false).bordered(false)).into_any_element() }
    fn wrong(&self, i: usize, cx: &App) -> Option<AnyElement> { let e = self.error[i].clone(); (!e.is_empty()).then(|| div().pt(px(10.)).text_size(px(12.5)).text_color(t(cx).danger).child(e).into_any_element()) }

    pub fn computers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let th = t(cx); let st = &self.status; if st.is_null() { return vec![div().py(px(14.)).text_size(px(12.5)).text_color(th.text_3).child(crate::lang::literal("Reading…")).into_any_element()] }
        let now = self.store.read(cx).remote.clone(); let say = |s: String| div().child(s).into_any_element(); let mut rows = vec![];
        if away(&now) {
            let n = g(&now, "name"); let b = self.press("rm-leave", "Disconnect", false, self.busy, cx).on_click(cx.listener(|s, _, w, cx| s.run(0, "remote:leave", json!([]), w, cx))).into_any_element();
            rows.push(self.line(format!("Connected to {n}"), say(format!("Everything you do here runs on {n}. Your own computer is not touched.")), b, cx)); rows.extend(self.wrong(0, cx)); return rows
        }
        let on = st["share"] == json!(true); let want = on || st["wanted"] == json!(true);
        rows.push(self.line("Share on my network", say("Another computer on the same network can use this one: its agents, files, ComfyUI and voice typing. Leave this computer on. Off by default: while it is on, this computer can be reached from your local network and the connection is not encrypted, so use it only on a network you trust (home or office), never on public Wi-Fi.".into()),
            switch("rm-share", "Share on my network", want, cx).on_click(cx.listener(move |s, _, w, cx| if !s.busy { s.run(0, "remote:share", json!([!want]), w, cx) })).into_any_element(), cx));
        let why = g(st, "shareError"); if !on && want && !why.is_empty() && self.error[0].is_empty() { rows.push(div().pt(px(10.)).text_size(px(12.5)).text_color(th.danger).child(why).into_any_element()); }
        if on {
            let link = g(st, "link"); let many = st["clients"].as_u64().unwrap_or(0); let l2 = link.clone();
            let note = col().gap(px(6.)).child(format!("Paste it on the other computer under Connect to a computer. Anyone with the link on this network can use this computer.{}", if many > 0 { format!(" {many} connected now.") } else { String::new() })).child(mono(link, 12., cx).text_color(th.text)).into_any_element();
            let acts = row().flex_none().gap(px(8.)).child(self.press("rm-copy", if self.copied == "link" { "Copied" } else { "Copy" }, false, false, cx).on_click(cx.listener(move |s, _, _, cx| s.copy("link", l2.clone(), cx))))
                .child(button("rm-new", "New link", false, self.busy, cx).on_click(cx.listener(|s, _, _, cx| s.confirm("Make a new link?", "The old link stops working and connected computers are dropped.", "New link", 0, "remote:new-link", json!([]), cx)))).into_any_element();
            rows.push(self.line("Link", note, acts, cx)); let login = st["loginItem"] == json!(true);
            rows.push(self.line("Start Dispatch when this computer starts", say("So the other computer can connect after a restart.".into()), switch("rm-login", "Start Dispatch when this computer starts", login, cx).on_click(cx.listener(move |s, _, w, cx| s.run(0, "remote:login-item", json!([!login]), w, cx))).into_any_element(), cx));
        }
        let off = self.busy || self.link.read(cx).value().trim().is_empty();
        let go = row().flex_none().gap(px(8.)).child(self.field(&self.link, cx)).child(self.press("rm-join", if self.busy { "Connecting…" } else { "Connect" }, true, off, cx).when(!off, |d| d.on_click(cx.listener(|s, _, w, cx| s.join(w, cx))))).into_any_element();
        rows.push(self.line("Connect to a computer", say("Paste the link from the other computer's Settings. Dispatch reconnects to it every time it starts until you disconnect.".into()), go, cx)); rows.extend(self.wrong(0, cx)); rows
    }

    pub fn mobile(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let th = t(cx); let st = &self.phone; if st.is_null() { return vec![div().py(px(14.)).text_size(px(12.5)).text_color(th.text_3).child(crate::lang::literal("Reading…")).into_any_element()] }
        let say = |s: String| div().child(s).into_any_element(); let mut rows = vec![]; let state = g(st, "state"); let busy = self.busy;
        let sql = self.press("mb-sql", if self.copied == "sql" { "Copied" } else { "Copy setup SQL" }, false, false, cx).on_click(cx.listener(|s, _, w, cx| ask(&s.store.clone(), "mobile:setup-sql", json!([]), w, cx, |s, r, _, cx| match r { Ok(v) => s.copy("sql", v.as_str().unwrap_or("").into(), cx), Err(e) => s.error[1] = e.to_string() })));
        if st["configured"] != json!(true) || state == "off" {
            let note = col().gap(px(8.)).child(crate::lang::literal("Dispatch Mobile reaches this computer through a Supabase project of your own; nothing goes through Dispatch's servers, and messages are end-to-end encrypted. Once: create a free project on supabase.com, run the setup SQL in its SQL editor, and turn on Authentication > Sign In / Providers > Allow anonymous sign-ins."))
                .child("Push notifications (optional): create an APNs key in your Apple Developer account, deploy the function in Dispatch's source (native/assets/mobile/supabase/functions/dispatch-push) with supabase functions deploy dispatch-push --workdir desktop/electron/mobile, and set the secrets APNS_KEY, APNS_KEY_ID, APNS_TEAM_ID, APNS_BUNDLE_ID (supabase secrets set ...). Without them the app works the same, only without notifications.").into_any_element();
            rows.push(self.line("Your Supabase project", note, sql.into_any_element(), cx));
            let (u, k) = (self.url.read(cx).value().trim().to_string(), self.key.read(cx).value().trim().to_string()); let off = busy || u.is_empty() || k.is_empty();
            let form = col().flex_none().items_end().gap(px(8.)).child(self.field(&self.url, cx)).child(self.field(&self.key, cx)).child(self.press("mb-go", if busy { "Connecting…" } else { "Connect Supabase" }, true, off, cx).when(!off, |d| d.on_click(cx.listener(move |s, _, w, cx| s.run(1, "mobile:setup", json!([u, k]), w, cx))))).into_any_element();
            rows.push(self.line("Project URL and key", say("Project Settings > API: the URL and the anon (or publishable) key. Never the secret key.".into()), form, cx));
        } else {
            let online = state == "online"; let e = g(st, "error"); let name = match state.as_str() { "online" => "Connected", "connecting" => "Connecting…", "needs-setup" => "Setup SQL needed", _ => "Not connected" };
            let acts = row().flex_none().gap(px(8.)).when(state == "needs-setup", |d| d.child(sql)).when(!online, |d| d.child(self.press("mb-again", "Try again", false, busy, cx).on_click(cx.listener(|s, _, w, cx| s.run(1, "mobile:connect", json!([]), w, cx)))))
                .child(button("mb-forget", "Disconnect", false, busy, cx).on_click(cx.listener(|s, _, _, cx| s.confirm("Disconnect from Supabase?", "Paired phones stop working until you connect and pair them again.", "Confirm", 1, "mobile:forget", json!([]), cx)))).into_any_element();
            rows.push(self.line(name, say(format!("{}{}", g(st, "url"), if e.is_empty() { String::new() } else { format!(" · {e}") })), acts, cx));
            if online {
                let pairing = !st["pairing"].is_null(); let qr = super::extensions::picture(st["pairing"]["qr"].as_str().unwrap_or(""));
                let note = col().items_start().gap(px(12.)).child(if pairing { "Scan this with Dispatch Mobile (or the iPhone camera). The code works once and expires in 10 minutes." } else { "Shows a QR code for Dispatch Mobile. Each phone gets its own key and can be removed on its own." }).when_some(qr, |d, q| d.child(motion::rise(div().p(px(6.)).rounded(px(8.)).bg(white()).child(crate::pic::img(q).size(px(200.))), "mb-qr", 10., 0, cx))).into_any_element();
                let b = if pairing { button("mb-stop", "Cancel", false, busy, cx).on_click(cx.listener(|s, _, w, cx| s.run(1, "mobile:cancel-pair", json!([]), w, cx))) } else { self.press("mb-pair", "Pair a phone", true, busy, cx).on_click(cx.listener(|s, _, w, cx| s.run(1, "mobile:pair", json!([]), w, cx))) };
                rows.push(self.line("Pair a phone", note, b.into_any_element(), cx));
                for (i, d) in st["devices"].as_array().into_iter().flatten().enumerate() {
                    let (id, n) = (d["id"].clone(), g(d, "name")); let n2 = n.clone(); let on = d["online"] == json!(true); let h = th.hover;
                    let when = d["pairedAt"].as_str().and_then(|t| t.parse::<jiff::Timestamp>().ok()).or_else(|| d["pairedAt"].as_f64().and_then(|m| jiff::Timestamp::from_millisecond(m as i64).ok())).map(|t| format!("Paired {}", t.to_zoned(jiff::tz::TimeZone::system()).strftime("%-d %b %Y"))).unwrap_or_else(|| "Paired".into());
                    let b = row().id(("mb-gone", i)).control(format!("Remove {n}")).h(px(34.)).px(px(16.)).flex_none().rounded_full().text_size(px(13.)).text_color(th.text_2).cursor_pointer().soft(h).child(tr("Remove")).on_click(cx.listener(move |s, _, _, cx| s.confirm(&format!("Remove {n2}?"), "It can no longer reach this computer.", "Confirm", 1, "mobile:revoke", json!([id]), cx))).into_any_element();
                    rows.push(self.line(n, row().gap(px(8.)).child(div().size(px(7.)).rounded_full().bg(if on { th.diff_add } else { th.text_3 })).child(when).into_any_element(), b, cx));
                }
            }
        }
        rows.extend(self.wrong(1, cx)); rows
    }
}

/// Folders and files of the other computer, when something there asks for one.
pub struct Picker { store: Entity<Store>, ask: Option<Value>, dir: Value, pick: String, name: Entity<InputState>, error: String, copied: bool }
fn wants_folder(a: &Value) -> bool { a["mode"] == "open" && a["options"]["properties"].as_array().is_some_and(|l| l.iter().any(|p| p == "openDirectory")) }
/// What the list shows: every folder, and the files that fit what was asked for.
fn fits(a: &Value, name: &str, folder: bool) -> bool {
    if a["mode"] == "browse" || folder { return true } if wants_folder(a) { return false }
    let ends: Vec<String> = a["options"]["filters"].as_array().into_iter().flatten().flat_map(|f| f["extensions"].as_array().cloned().unwrap_or_default()).filter_map(|e| e.as_str().filter(|e| *e != "*").map(|e| format!(".{}", e.to_lowercase()))).collect();
    ends.is_empty() || ends.iter().any(|e| name.to_lowercase().ends_with(e))
}
fn joined(dir: &Value, name: &str) -> String { format!("{}{}{name}", g(dir, "path").trim_end_matches(['/', '\\']), g(dir, "sep")) }
impl Picker {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(crate::lang::literal("File name"))); cx.observe(&name, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&store, window, |s: &mut Self, _, e: &Feed, w, cx| if let Feed::Note(c, v) = e && c == "remote:dialog" {
            s.ask = Some(v.clone()); s.error.clear(); s.copied = false; let d = g(&v["options"], "defaultPath"); let save = v["mode"] == "save"; let n = if save { d.rsplit(['/', '\\']).next().unwrap_or("").to_string() } else { String::new() }; s.name.update(cx, |i, cx| i.set_value(n, w, cx));
            let pick = if v["mode"] == "browse" { g(&v["options"], "select") } else { String::new() }; s.go((!save && !d.is_empty()).then_some(d), pick, w, cx); cx.notify();
        }).detach();
        Self { store, ask: None, dir: Value::Null, pick: String::new(), name, error: String::new(), copied: false }
    }
    pub fn open(&self) -> bool { self.ask.is_some() }
    fn go(&mut self, dir: Option<String>, pick: String, window: &mut Window, cx: &mut Context<Self>) {
        ask(&self.store, "remote:list", json!([dir]), window, cx, move |s, r, w, cx| match r { Ok(v) => { s.dir = v; s.pick = pick; s.error.clear(); } Err(e) => { s.error = e.to_string(); if dir.is_some() && s.dir.is_null() { s.go(None, String::new(), w, cx); } } });
    }
    fn close(&mut self, result: Value, cx: &mut Context<Self>) { if let Some(a) = self.ask.take() && a["mode"] != "browse" { self.store.update(cx, |s, cx| s.act("remote:answer", json!([a["id"], result]), cx)); } cx.notify(); }
    fn chosen(&self, cx: &App) -> String {
        let Some(a) = &self.ask else { return String::new() }; let n = self.name.read(cx).value().trim().to_string();
        if a["mode"] == "save" { if n.is_empty() || self.dir.is_null() { String::new() } else { joined(&self.dir, &n) } } else if !self.pick.is_empty() { joined(&self.dir, &self.pick) } else if wants_folder(a) { g(&self.dir, "path") } else { String::new() }
    }
}
impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(a) = self.ask.clone() else { return div().into_any_element() }; let th = t(cx); let (browse, save, folder) = (a["mode"] == "browse", a["mode"] == "save", wants_folder(&a)); let path = g(&self.dir, "path");
        let title = { let x = g(&a["options"], "title"); if !x.is_empty() { x } else if browse { path.split(['/', '\\']).rfind(|s| !s.is_empty()).unwrap_or("Folder").into() } else if folder { "Choose a folder".into() } else if save { "Save as".into() } else { "Choose a file".into() } };
        let on = g(&self.store.read(cx).remote, "name"); let me = cx.entity().downgrade(); let shut = Rc::new(move |_: &mut Window, cx: &mut App| { let _ = me.update(cx, |s, cx| s.close(json!({ "canceled": true, "filePaths": [] }), cx)); }); let s2 = shut.clone();
        let (parent, start) = (self.dir["parent"].as_str().map(String::from), g(&self.dir, "home")); let hover = th.hover;
        let head = row().gap(px(8.)).when_some(parent, |d, p| d.child(round("pk-up", "corner-up-left", "Up one folder", cx).on_click(cx.listener(move |s, _, w, cx| s.go(Some(p.clone()), String::new(), w, cx))))).child(mono(path.clone(), 12., cx).flex_1().min_w_0().truncate().text_color(th.text_2)).child(button("pk-home", "Home", false, false, cx).on_click(cx.listener(move |s, _, w, cx| s.go(Some(start.clone()), String::new(), w, cx))));
        let list: Vec<_> = self.dir["entries"].as_array().into_iter().flatten().filter(|e| fits(&a, e["name"].as_str().unwrap_or(""), e["dir"] == json!(true))).enumerate().map(|(i, e)| {
            let (n, dir) = (g(e, "name"), e["dir"] == json!(true)); let n2 = n.clone(); let lit = self.pick == n;
            row().id(("pk", i)).control(n.clone()).h(px(34.)).px(px(10.)).gap(px(10.)).flex_none().rounded(px(10.)).cursor_pointer().text_size(px(13.)).map(|d| if lit { d.bg(th.selected) } else { d.hover(move |s| s.bg(hover)) }).child(file_icon(&n, dir, false)).child(div().min_w_0().truncate().child(n))
                .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| { s.pick = n2.clone(); if e.click_count() > 1 { let full = joined(&s.dir, &n2); if dir { s.go(Some(full), String::new(), w, cx); } else if !browse && !save { s.close(json!({ "canceled": false, "filePaths": [full] }), cx); } } cx.notify(); }))
        }).collect();
        let none = list.is_empty(); let body = col().gap(px(10.)).child(div().text_size(px(12.5)).text_color(th.text_2).child(format!("On {}", if on.is_empty() { "the other computer" } else { &on }))).child(head)
            .child(col().id("pk-list").h(px(320.)).p(px(6.)).overflow_y_scroll().rounded(px(14.)).border_1().border_color(th.line).when(none, |d| d.child(div().p(px(10.)).text_size(px(13.)).text_color(th.text_3).child(if folder { "No folders here." } else { "Nothing here." }))).children(list))
            .when(save, |d| d.child(input_box(&self.name, cx))).when(!self.error.is_empty(), |d| d.child(div().text_size(px(12.5)).text_color(th.danger).child(self.error.clone())))
            .child(div().text_size(px(12.)).text_color(th.text_3).child(if browse { "These files are on the other computer. Double-click a folder to open it." } else { "Double-click a folder to open it." }));
        let chosen = self.chosen(cx); let off = chosen.is_empty(); let copy = if self.pick.is_empty() { path } else { joined(&self.dir, &self.pick) };
        let foot = row().justify_end().gap(px(8.)).map(|d| if browse {
            d.child(button("pk-copy", if self.copied { "Copied" } else if self.pick.is_empty() { "Copy folder path" } else { "Copy path" }, false, false, cx).on_click(cx.listener(move |s, _, _, cx| { cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())); s.copied = true; cx.notify(); }))).child(button("pk-close", "Close", true, false, cx).on_click(move |_, w, cx| s2(w, cx)))
        } else {
            let word = if save { "Save".to_string() } else if folder { if self.pick.is_empty() { "Choose this folder".into() } else { format!("Open {}", self.pick) } } else { "Open".into() };
            d.child(button("pk-no", "Cancel", false, false, cx).on_click(move |_, w, cx| s2(w, cx))).child(button("pk-yes", word, true, off, cx).when(!off, |d| d.on_click(cx.listener(move |s, _, _, cx| s.close(if save { json!({ "canceled": false, "filePath": chosen }) } else { json!({ "canceled": false, "filePaths": [chosen] }) }, cx)))))
        });
        modal("remote-pick", title, 560., body.into_any_element(), foot.into_any_element(), shut, window, cx)
    }
}

/// The blue antenna: its waves go out one after the other.
fn antenna(size: f32, blue: Hsla) -> impl IntoElement {
    let wave = |id: &'static str, ic: &str, late: f32| div().absolute().inset_0().child(icon(ic, size, blue)).with_animation(id, Animation::new(std::time::Duration::from_millis(2400)).repeat().with_max_fps(30.), move |e, v| e.opacity(0.22 + 0.78 * (0.5 + 0.5 * ((v - late) * std::f32::consts::TAU).cos()).powf(1.6)));
    div().relative().size(px(size)).flex_none().child(div().absolute().inset_0().child(icon("radio-dot", size, blue))).child(wave("antenna-near", "radio-near", 0.12)).child(wave("antenna-wide", "radio-wide", 0.3))
}
impl Shell {
    fn even_out(&mut self, there: bool, cx: &mut Context<Self>) { self.store.update(cx, |s, cx| s.act("core:update", json!([if there { "there" } else { "here" }]), cx)); }
    /// Two versions that differ: says so, and updates the older computer.
    fn versions_view(&self, v: &Value, name: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let x = &v["versions"]; let (old, step, error) = (g(x, "old"), g(x, "step"), g(x, "error")); if old.is_empty() || x["later"] == json!(true) { return None } let th = t(cx); let there = old == "there"; let (mine, theirs) = (g(x, "mine"), g(x, "theirs"));
        let who = if there { name.to_string() } else { "this computer".into() };
        let pct = x["progress"].as_u64().unwrap_or(0); let (ink, paper) = (th.card_ink, th.cards[0]);
        let title = match step.as_str() { "checking" => format!("Looking for the update on {who}"), "loading" => format!("Downloading on {who}"), "installing" => format!("Installing on {who}"), _ if !error.is_empty() => format!("{} was not updated", if there { name } else { "This computer" }), _ => format!("{} has an older version", if there { name } else { "This computer" }) };
        let strong = |x: String| div().font_weight(FontWeight::BOLD).child(x); let pair = |a: String, b: String| row().flex_none().gap(px(5.)).text_size(px(12.5)).child(div().text_color(ink.opacity(0.7)).child(a)).child(strong(b));
        let quiet = step.is_empty() && error.is_empty(); let head = row().gap(px(14.)).child(div().flex_none().text_size(px(14.)).font_weight(FontWeight::BOLD).child(title)).when(quiet, |d| { let l = [pair(name.to_string(), theirs), pair("This computer".into(), mine)]; d.children(l) });
        let under = match step.as_str() { "loading" => row().gap(px(8.)).child(div().w(px(200.)).h(px(4.)).rounded_full().bg(ink.opacity(0.2)).child(div().h_full().rounded_full().bg(ink).w(relative(pct as f32 / 100.)))).child(strong(format!("{pct}%"))).into_any_element(), "installing" => "It is back in a moment.".into_any_element(), "checking" => "This takes a few seconds.".into_any_element(), _ if !error.is_empty() => error.clone().into_any_element(), _ => format!("Expect errors until both have the same version. Updating restarts Dispatch on {who}.").into_any_element() };
        let text = col().min_w_0().gap(px(2.)).text_color(ink).child(head).child(div().text_size(px(12.5)).line_height(px(16.)).child(under));
        let press = |id: &'static str, l: String| row().id(id).control(l.clone()).h(px(30.)).px(px(14.)).flex_none().rounded_full().text_size(px(13.)).font_weight(FontWeight::MEDIUM).cursor_pointer().hover(|s| s.opacity(0.8)).child(l);
        let go = if !error.is_empty() { "Try again".to_string() } else if there { format!("Update {name}") } else { "Update this computer".into() };
        let acts = step.is_empty().then(|| row().flex_none().gap(px(4.)).child(press("rv-later", "Later".into()).text_color(ink).on_click(cx.listener(|s, _, _, cx| s.store.update(cx, |s, cx| s.act("core:later", json!([]), cx))))).child(press("rv-update", go).bg(ink).text_color(paper).on_click(cx.listener(move |s, _, _, cx| s.even_out(there, cx)))));
        // At the very bottom of the window, below the message box.
        Some(div().absolute().bottom(px(6.)).left_0().right_0().flex().justify_center().child(motion::rise(row().occlude().max_w(px(900.)).gap(px(14.)).pl(px(16.)).pr(px(if step.is_empty() { 9. } else { 20. })).py(px(7.)).rounded(px(th.shape.sm)).bg(paper).shadow_lg().child(antenna(20., ink)).child(text).children(acts), "remote-versions", 14., 0, cx)).into_any_element())
    }
    /// Next to the tabs, so it is always clear which computer this window works on.
    pub(super) fn remote_badge(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let v = &self.store.read(cx).remote; if !away(v) { return None } let th = t(cx); let (n, host, h) = (g(v, "name"), g(v, "host"), th.hover); let label = format!("On {n}");
        // After Later the way to update stays here.
        let x = &v["versions"]; let there = x["old"] == "there"; let due = (x["later"] == json!(true) && !g(x, "old").is_empty() && g(v, "state") == "connected").then(|| if there { format!("Update {n}") } else { "Update this computer".into() });
        let due = due.map(|l| motion::rise(row().id("remote-due").control(l.clone()).h(px(26.)).px(px(11.)).flex_none().rounded_full().bg(th.cards[0]).text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(th.card_ink).cursor_pointer().hover(|s| s.opacity(0.85)).child(l).on_click(cx.listener(move |s, _, _, cx| s.even_out(there, cx))), "remote-due-in", 6., 0, cx));
        Some(row().flex_none().gap(px(6.)).child(motion::rise(row().id("remote-badge").control(format!("Connected to {n}")).h(px(26.)).px(px(11.)).gap(px(6.)).flex_none().rounded_full().bg(th.raised).border_1().border_color(th.line).text_size(px(12.)).text_color(th.text_2).cursor_pointer().soft(h).child(antenna(14., rgb(0x4c7dff).into())).child(label)
            .on_click(cx.listener(move |s, _, _, cx| { let n = n.clone(); s.confirm = Some(overlay::Confirm { title: format!("Connected to {n}"), text: format!("Agents, files and tools run on {n} ({host}). Disconnecting brings you back to this computer; {n} keeps running."), button: "Disconnect", danger: false, act: Rc::new(|s, _, cx| s.store.update(cx, |s, cx| s.act("remote:leave", json!([]), cx))) }); cx.notify(); })), "remote-badge-in", 6., 0, cx)).children(due).into_any_element())
    }
    /// Holds the app back until the other computer answers, and says what to do when it does not.
    pub(super) fn remote_gate(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let v = &self.store.read(cx).remote; let state = g(v, "state"); let th = t(cx); let n = { let n = g(v, "name"); if n.is_empty() { "the other computer".to_string() } else { n } };
        let leave = |id: &'static str, cx: &mut Context<Self>| button(id, "Use this computer", false, false, cx).bg(th.raised).on_click(cx.listener(|s, _, _, cx| s.store.update(cx, |s, cx| s.act("remote:leave", json!([]), cx))));
        if state == "lost" { let b = leave("rg-leave", cx); return Some(div().absolute().bottom(px(28.)).left_0().right_0().flex().justify_center().child(motion::rise(row().occlude().gap(px(12.)).pl(px(16.)).pr(px(8.)).py(px(8.)).rounded_full().bg(th.overlay).border_1().border_color(th.line_strong).shadow_lg().text_size(px(13.)).child(icon("radio", 16., th.text)).child(format!("Lost the connection to {n}. Reconnecting…")).child(b), "remote-lost", 16., 0, cx)).into_any_element()) }
        if state == "connected" { let v = v.clone(); return self.versions_view(&v, &n, cx) }
        if state != "connecting" && state != "failed" { return None }
        let wait = state == "connecting"; let e = g(v, "error"); let e = if e.is_empty() { "It did not answer.".into() } else if e.ends_with(['.', '!', '?']) { e } else { format!("{e}.") };
        let text = if wait { g(v, "host") } else { format!("{e} Check that it is on, on the same network, that Dispatch is running there with sharing turned on, and that its firewall lets Dispatch through.") };
        let acts = (!wait).then(|| row().mt(px(8.)).gap(px(8.)).child(button("rg-again", "Try again", true, false, cx).on_click(cx.listener(|s, _, _, cx| s.store.update(cx, |s, cx| s.act("remote:retry", json!([]), cx))))).child(leave("rg-leave", cx)));
        Some(div().absolute().top(px(54.)).left_0().right_0().bottom_0().occlude().flex().items_center().justify_center().bg(th.bg).child(motion::rise(col().items_center().gap(px(10.)).max_w(px(440.)).text_center().child(motion::pulse(div().child(icon("radio", 32., th.text)), "rg-sign", if wait { 0.35 } else { 1. }, 1400))
            .child(display(if wait { format!("Connecting to {n}…") } else { format!("Could not connect to {n}") }, 28., cx)).child(div().text_size(px(13.5)).line_height(relative(1.5)).text_color(th.text_2).child(text)).children(acts), ("remote-gate", wait as usize), 12., 0, cx)).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn the_picker_shows_what_fits() {
        let pack = json!({ "mode": "open", "options": { "properties": ["openFile"], "filters": [{ "extensions": ["dispatch"] }] } }); assert!(fits(&pack, "a.DISPATCH", false)); assert!(!fits(&pack, "a.txt", false)); assert!(fits(&pack, "folder", true));
        let dir = json!({ "mode": "open", "options": { "properties": ["openDirectory"] } }); assert!(wants_folder(&dir)); assert!(!fits(&dir, "a.txt", false)); assert!(fits(&json!({ "mode": "browse" }), "a.txt", false));
    }
    #[::core::prelude::v1::test] fn paths_use_the_sign_of_the_other_computer() { assert_eq!(joined(&json!({ "path": "/", "sep": "/" }), "x"), "/x"); assert_eq!(joined(&json!({ "path": "C:\\a", "sep": "\\" }), "b"), "C:\\a\\b"); }
}
