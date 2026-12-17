//! Bellyflop's own page: who drives, live mode, goggles, pictures and the pointer. Saved to ~/.dispatch/bellyflop.json,
//! which agents that are already working read before every step.
use super::{kit::*, overlay::{Ask, select}, picker::{Changed, Choice, Picker}};
use crate::{model::Store, motion, theme::t};
use gpui_kit::{prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::time::Duration;

fn g(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn or(v: String, other: &str) -> String { if v.is_empty() { other.into() } else { v } }
const KEYS: [(&str, &str); 4] = [("0xA3", "Right Ctrl"), ("0xA5", "Right Alt (AltGr)"), ("0x91", "Scroll Lock"), ("0x13", "Pause")];
/// Reads pictures well and gives accurate places in about 3 seconds (tested on Evren).
const SUGGESTED: &str = "qwen3.8-flash-next";

pub struct Bellyflop { store: Entity<Store>, s: Value, goggles: Value, test: Value, testing: bool, error: String, helper: Entity<Picker>, vision: Entity<Picker>, waiting: bool, scroll: ScrollHandle, _subs: Vec<Subscription> }
impl EventEmitter<Ask> for Bellyflop {}
impl Bellyflop {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (a, b) = (store.clone(), store.clone()); let helper = cx.new(|cx| Picker::new(a, Choice::default(), window, cx).simple()); let vision = cx.new(|cx| Picker::new(b, Choice::default(), window, cx).simple());
        let subs = vec![
            cx.subscribe_in(&helper, window, |s: &mut Self, p, _: &Changed, w, cx| { let c = p.read(cx).value.clone(); if let Some((who, model)) = s.saved_as(&c, cx) { s.save(json!({ "helperProvider": who, "helper": model }), w, cx); } }),
            cx.subscribe_in(&vision, window, |s: &mut Self, p, _: &Changed, w, cx| { let c = p.read(cx).value.clone(); if let Some((who, model)) = s.saved_as(&c, cx) { s.test = Value::Null; s.save(json!({ "visionProvider": who, "vision": model }), w, cx); } }),
        ];
        Self { store, s: Value::Null, goggles: Value::Null, test: Value::Null, testing: false, error: String::new(), helper, vision, waiting: false, scroll: ScrollHandle::new(), _subs: subs }
    }
    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.read(window, cx); self.goggle("status", window, cx); }
    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) { ask(&self.store.clone(), "bellyflop:get", json!([]), window, cx, |s: &mut Self, r, w, cx| match r { Ok(v) => s.take(v["settings"].clone(), w, cx), Err(e) => s.error = e.to_string() }); }
    /// What the file says is what the page shows.
    fn take(&mut self, v: Value, window: &mut Window, cx: &mut Context<Self>) {
        for (p, who, model) in [(self.helper.clone(), g(&v, "helperProvider"), g(&v, "helper")), (self.vision.clone(), g(&v, "visionProvider"), g(&v, "vision"))] { let c = self.shown_as(who, model, cx); p.update(cx, |p, cx| if p.value != c { p.show(c, window, cx); }); }
        self.s = v; cx.notify();
    }
    fn locals(&self, cx: &App) -> Vec<Value> { self.store.read(cx).templates["localProviders"].as_array().cloned().unwrap_or_default() }
    /// Kept as 'claude', 'codex' or a custom provider's name; the picker calls a custom model local:<model>.
    fn shown_as(&self, who: String, model: String, cx: &App) -> Choice { let provider = if matches!(who.as_str(), "claude" | "codex") { who } else { self.locals(cx).iter().find(|p| g(p, "model") == model).map(|p| g(p, "id")).unwrap_or(who) }; Choice { provider, model, ..Default::default() } }
    fn saved_as(&self, c: &Choice, cx: &App) -> Option<(String, String)> {
        if c.provider.starts_with("local:") { let all = self.locals(cx); let p = all.iter().find(|p| g(p, "id") == c.provider)?; return Some((or(g(p, "group"), &g(p, "name")), c.model.clone())) }
        let model = if c.model.is_empty() { self.store.read(cx).templates["models"][&c.provider][0].as_str()?.to_string() } else { c.model.clone() }; Some((c.provider.clone(), model))
    }
    fn save(&mut self, patch: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.error.clear(); if let Some(p) = patch.as_object() { for (k, v) in p { self.s[k] = v.clone(); } } cx.notify();
        ask(&self.store.clone(), "bellyflop:set", json!([patch]), window, cx, |s: &mut Self, r, w, cx| match r { Ok(v) => s.take(v, w, cx), Err(e) => { s.error = e.to_string(); s.read(w, cx); } });
    }
    /// The download turns it on when it ends and removing turns it off, so the settings are read again too.
    fn goggle(&mut self, action: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        ask(&self.store.clone(), "bellyflop:goggles", json!([action]), window, cx, |s: &mut Self, r, w, cx| match r {
            Err(e) => s.error = e.to_string(),
            Ok(v) => {
                let busy = v["busy"] == json!(true); s.goggles = v; if !busy { s.read(w, cx); return } if s.waiting { return } s.waiting = true;
                cx.spawn_in(w, async move |this, cx| { cx.background_executor().timer(Duration::from_millis(500)).await; let _ = this.update_in(cx, |s, w, cx| { s.waiting = false; s.goggle("status", w, cx); }); }).detach();
            }
        });
    }
    fn try_it(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.testing { return } self.testing = true; cx.notify(); let args = json!([g(&self.s, "vision"), g(&self.s, "visionProvider")]);
        ask(&self.store.clone(), "bellyflop:test", args, window, cx, |s: &mut Self, r, _, _| { s.testing = false; s.test = r.unwrap_or_else(|e| json!({ "error": e.to_string() })); });
    }
    fn line(&self, title: &str, note: impl IntoElement, control: impl IntoElement, cx: &App) -> AnyElement {
        let th = t(cx);
        row().gap(px(16.)).py(px(16.)).border_b_1().border_color(th.line).child(col().flex_1().min_w_0().gap(px(2.)).child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(title.to_string())).child(div().text_size(px(12.5)).line_height(relative(1.5)).text_color(th.text_3).child(note))).child(control).into_any_element()
    }
    /// One setting that is a choice between words.
    fn choice(&self, key: &'static str, title: &str, note: &str, now: String, options: &[(&str, &str)], cx: &mut Context<Self>) -> AnyElement {
        let c = select(SharedString::from(format!("bf-{key}")), title.to_string(), now, options.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), Some(240.), move |s: &mut Self, v, w, cx| s.save(json!({ key: v }), w, cx), cx); self.line(title, note.to_string(), c, cx)
    }
}
impl Render for Bellyflop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let s = self.s.clone();
        let page = |inner: Vec<AnyElement>, cx: &App| div().id("bellyflop").track_scroll(&self.scroll).size_full().overflow_y_scroll().child(col().w_full().max_w(px(1064.)).mx_auto().px(px(32.)).py(px(32.)).child(display("Bellyflop", 46., cx).mb(px(8.))).children(inner));
        if s.is_null() { return page(vec![div().text_size(px(14.)).text_color(th.text_2).child(tr(if self.error.is_empty() { "Loading…".to_string() } else { self.error.clone() })).into_any_element()], cx) }
        let live = g(&s, "live") == "on"; let get = |k: &str, d: &str| or(g(&s, k), d); let wide = |p: &Entity<Picker>| div().w(px(300.)).flex_none().child(p.clone()); let mut groups: Vec<(&'static str, Vec<AnyElement>)> = vec![];

        let mut who = vec![self.choice("driver", "Who does the steps", "A computer job takes many small steps (read, click, type), and each one is a call to the model. Hand them to a cheaper helper and an expensive agent like Opus only sends the job once and reads the one-line report.", get("driver", "self"), &[("self", "The agent itself"), ("helper", "A helper agent (cheaper)")], cx)];
        if g(&s, "driver") == "helper" || live { who.push(self.line("Helper", "Any of your providers, with only Bellyflop's tools. Claude Haiku did a whole Notepad job for under a cent in our tests; slow providers make every step slow.", wide(&self.helper), cx)); }
        groups.push(("Who drives", who));

        let mut l = vec![self.choice("live", "Live mode", "Press Ctrl+Alt+B anywhere and a strip opens at the top of the screen and keeps listening. Say a job and the helper agent above starts it; say more while it works (\"and also…\") and it takes that in at its next step, without stopping. Say \"dur\" or \"stop\" to stop. Esc and moving your mouse still stop it too.", get("live", "off"), &[("off", "Off"), ("on", "On (Ctrl+Alt+B)")], cx)];
        if live {
            l.push(self.choice("mic", "Microphone", "Always on: it listens the whole time the strip is open and sends a sentence when you pause. Hold to talk: it listens only while you hold the talk key and sends when you let go.", get("mic", "always"), &[("always", "Always on"), ("hold", "Hold a key to talk")], cx));
            l.push(self.choice("speak", "Speak answers", "Reads the short answers aloud with the computer's own voice (free, nothing is sent anywhere). They are always written on the strip too.", get("speak", "off"), &[("off", "Off"), ("on", "On")], cx));
            if g(&s, "mic") == "hold" { l.push(self.choice("talkKey", "Talk key", "The key you hold to talk. Holding it never stops what Bellyflop is doing.", get("talkKey", "0xA3"), &KEYS, cx)); }
        }
        groups.push(("Live mode", l));

        let v = self.goggles.clone(); let yes = |k: &str| v[k] == json!(true); let (busy, ready, failed) = (yes("busy"), yes("ready"), g(&v, "error")); let (done, total) = (v["done"].as_f64().unwrap_or(0.), v["total"].as_f64().unwrap_or(0.).max(1.));
        let state = if busy { format!("Downloading: {:.0} of {:.0} MB.", done / 1e6, total / 1e6) } else if !failed.is_empty() { failed.clone() } else if ready { "Downloaded, 154 MB on disk.".into() } else { "Not downloaded. The download is 140 MB.".into() };
        let word = if busy { format!("{:.0}%", (done / total * 100.).floor()) } else if ready { "Remove".into() } else if !failed.is_empty() { "Try again".into() } else { "Download".into() }; let off = busy || v.is_null();
        let press = button("bf-model", word, false, off, cx).bg(th.raised).when(!off, |b| b.on_click(cx.listener(move |s, _, w, cx| s.goggle(if ready { "remove" } else { "download" }, w, cx))));
        let bar = busy.then(|| div().mt(px(8.)).w(px(240.)).h(px(4.)).rounded_full().bg(th.raised).child(div().h_full().rounded_full().bg(th.text).with_spring(("bf-bar", 0usize), SpringAnimation::new(motion::spring(cx)).to((done / total) as f32), |e, v| e.w(relative(v.clamp(0., 1.))))));
        let about = col().child("Image editors, game engines and games show Windows almost none of their buttons. goggles finds them in the window's picture, so the agent can click them by number. We trained this small model ourselves. It runs on this computer and sends nothing anywhere.").child(div().pt(px(6.)).text_color(th.text_2).child(state)).children(bar);
        let run = format!("{}Graphics card: any card with DirectX 12 (NVIDIA, AMD or Intel), uses about 300 MB of its memory and reads a screen in about 0.15 seconds (measured on an RTX 3070 Ti). Processor: needs no graphics card, about 1.3 seconds. Automatic uses the graphics card when it can.", if ready { "" } else { "Download the model first. " });
        let on = if ready { self.choice("goggles", "Run it on", &run, get("goggles", "off"), &[("off", "Off"), ("auto", "Automatic"), ("gpu", "Graphics card"), ("cpu", "Processor")], cx) } else { self.line("Run it on", run, fixed("Off", cx), cx) };
        groups.push(("goggles", vec![self.line("Our own model", about, press, cx), on]));

        let best = self.locals(cx).into_iter().find(|p| g(p, "model") == SUGGESTED); let seeing = !g(&s, "vision").is_empty(); let home = best.as_ref().map(|p| or(g(p, "group"), &g(p, "name")));
        let note = format!("When the list is not enough (a video, a game, an icon without a name), this model looks at the picture and the agent only gets its short text answer, so your main agent never pays for pictures. Choose one that reads pictures{}. If it cannot, Dispatch tells you while Bellyflop works.", home.as_ref().map(|h| format!("; on {h}, {SUGGESTED} is quick and accurate")).unwrap_or_default());
        let first = home.map_or(json!({ "visionProvider": "claude", "vision": "claude-haiku-5-5" }), |h| json!({ "visionProvider": h, "vision": SUGGESTED }));
        let use_one = select("bf-vision", "Image model", if seeing { "on".into() } else { String::new() }, vec![(String::new(), "None: the agent looks itself".into()), ("on".into(), "An image model".into())], Some(240.), move |s: &mut Self, v, w, cx| { s.test = Value::Null; s.save(if v.is_empty() { json!({ "vision": "", "visionProvider": "" }) } else { first.clone() }, w, cx); }, cx);
        let mut p = vec![self.line("Image model", note, use_one, cx)];
        if seeing {
            p.push(self.line("Which model", "Claude and Codex look through their apps on your sign-in; custom providers use the key you saved under Providers.", wide(&self.vision), cx));
            let r = &self.test; let says = if self.testing { "Sending a picture of this window…".into() } else if !g(r, "error").is_empty() { g(r, "error") } else if !g(r, "text").is_empty() { format!("{}, {:.1} s: “{}”", or(g(r, "name"), &g(&s, "vision")), r["ms"].as_f64().unwrap_or(0.) / 1000., g(r, "text")) } else { "Sends a picture of this window and asks what it shows.".into() };
            let b = button("bf-test", if self.testing { "Testing…" } else { "Test" }, false, self.testing, cx).bg(th.raised).on_click(cx.listener(|s, _, w, cx| s.try_it(w, cx))); p.push(self.line("Try the image model", says, b, cx));
            p.push(self.choice("pictures", "Pictures", "Who sees a picture when the agent asks for one.", get("pictures", "vision"), &[("vision", "Only the image model"), ("agent", "The agent too")], cx));
        } else { p.push(self.line("Pictures", "Who sees a picture when the agent asks for one.", fixed("The agent too", cx), cx)); }
        groups.push(("Pictures", p));

        groups.push(("Pointer", vec![
            self.choice("pointer", "Whose pointer", "Bellyflop's own orange pointer glides to each target and your pointer stays where you left it; the real one only visits for the instant of a click. Or let it move your pointer.", get("pointer", "own"), &[("own", "Its own pointer"), ("real", "Move my pointer")], cx),
            self.choice("speed", "Pointer speed", "How fast the pointer travels to each target.", get("speed", "normal"), &[("slow", "Slow, easy to follow"), ("normal", "Normal"), ("fast", "Fast")], cx),
            self.choice("typing", "Typing", "Some apps drop letters when typing is too fast. Bellyflop checks every field after typing and fixes it when it can.", get("typing", "normal"), &[("careful", "Careful"), ("normal", "Normal"), ("fast", "Fast")], cx),
            self.choice("touch", "When you touch the mouse or keyboard", "Esc always stops the job. Holding a push-to-talk key or a mouse side button in a voice chat never counts.", get("touch", "pause"), &[("pause", "Pause, then carry on"), ("keep", "Keep going"), ("stop", "Stop the job")], cx),
        ]));
        let mut out = vec![div().max_w(px(720.)).mb(px(20.)).text_size(px(14.)).line_height(relative(1.5)).text_color(th.text_2).child("Bellyflop lets an agent use this computer. It reads windows as a short text list, so the agent rarely needs a picture. Changes here reach agents at their next step, even mid-task.").into_any_element()];
        if !self.error.is_empty() { out.push(div().mb(px(16.)).text_size(px(13.)).text_color(th.danger).child(self.error.clone()).into_any_element()); }
        out.extend(groups.into_iter().enumerate().map(|(i, (name, rows))| motion::rise(section(SharedString::from(format!("bf-{name}")), name, rows, &self.scroll, cx), ("bf-in", i), 12., 50 * i as u64, cx).into_any_element()));
        page(out, cx)
    }
}
/// A choice that cannot be changed now.
fn fixed(x: &str, cx: &App) -> AnyElement { let th = t(cx); row().w(px(240.)).flex_none().h(px(34.)).px(px(12.)).rounded(px(12.)).bg(th.bg).border_1().border_color(th.line).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(th.text_3).child(x.to_string()).into_any_element() }
