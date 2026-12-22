//! The conversation with one agent. Every message has its own entity-backed text, so a new word never redraws the rest.
use crate::pic::img;
use super::{kit::*, mention::{self, Mention, Pick, Picked}, pages::provider_name, parts::{self, Load, Piece}, question::{InTerminal, Question}, steps::Turn, strip::{Strip, StripEvent}};
use crate::{mic::{self, Heard, Mic}, model::{Step, Store}, motion::{self, Soft as _}, theme::t};
use gpui_kit::{component::{input::{self, InputEvent, Textarea, TextareaState}, message_scroller::{MessageScroller, MessageScrollerState}, text::{TextView, TextViewState}}, prelude::FluentBuilder as _, *};
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}, path::PathBuf, rc::Rc, time::{Duration, Instant}};

/// One piece of a message as it is drawn.
enum Part { Text(Entity<TextViewState>), Image(String, String), Diagram(String, String), Media { video: bool, alt: String, src: String, remote: bool }, Files(Option<Entity<Strip>>, Vec<PathBuf>) }
struct Row { key: u64, id: String, mine: bool, from: String, to: String, text: String, time: String, at: i64, via: Option<&'static str>, parts: Option<Vec<Part>>, /// How many pieces are on screen while the answer writes itself.
    seen: usize, fresh: bool, worked: Option<(Vec<Step>, Duration)>, _reveal: Option<Task<()>> }
/// What is being dragged over the window.
#[derive(Clone, PartialEq)]
struct Drop { name: String, dir: bool, mention: bool, over: bool }
/// The message box grows up to this many lines, then it scrolls.
const ROWS: usize = 9;
pub struct Chat { sending: bool, ticking: bool, /* nothing of the chat's own lies over the end of the conversation: not the message box while it is scrolled up, not the list for "@" */ pub(super) bare: bool, drop: Option<Drop>, store: Entity<Store>, agent: String, rows: Vec<Row>, scroller: Entity<MessageScrollerState>, input: Entity<TextareaState>, next: u64, tail: bool, opened: Instant, sent: u64, copied: Option<u64>, files: Vec<PathBuf>, strip: Option<Entity<Strip>>, voice: Voice,
    /// What is open (a turn, a step, a folded message), what is closing, and how tall each one is.
    pub(super) shown: HashSet<u64>, pub(super) shut: HashMap<u64, Instant>, pub(super) heights: RefCell<HashMap<u64, Rc<Cell<f32>>>>, pub(super) notes: HashMap<u64, (String, Entity<TextViewState>)>,
    pics: HashMap<String, Load>, question: Option<Entity<Question>>, mention: Entity<Mention>, at_sign: Option<usize>, jump: u64,
    /// The project in front, and what was being written in the others.
    place: PathBuf, drafts: HashMap<PathBuf, Draft>, _subs: Vec<Subscription> }
/// A message that was not sent yet: its words, the place of the caret and its files.
#[derive(Default)] struct Draft { text: String, caret: usize, files: Vec<PathBuf> }
/// What the chat asks the window to do.
pub enum Want { Play(String, PathBuf, bool), Look(Vec<(String, PathBuf)>, usize), Terminal, File(String) }
impl EventEmitter<Want> for Chat {}
#[derive(Clone, Copy, PartialEq, Default)] enum Phase { #[default] Off, Starting, On }
/// Speaking into the message box. `base` is the text without the sentence that is still open, `at` where words go, `caret`
/// where it was left after the last ones.
#[derive(Default)] struct Voice { phase: Phase, mic: Option<Mic>, base: String, at: usize, caret: usize, open: String, shown: String, stop: bool, send: bool,
    /// When the last words were asked for: pressing again a while later gives up on them. `turn` tells an old listener that it is over.
    ending: Option<Instant>, turn: u64, wave: Rc<RefCell<motion::Wave>> }

fn clock(iso: &str) -> String { iso.parse::<jiff::Timestamp>().map(|s| s.to_zoned(jiff::tz::TimeZone::system()).strftime("%H:%M").to_string()).unwrap_or_default() }
fn stamp(iso: &str) -> i64 { iso.parse::<jiff::Timestamp>().map(|s| s.as_millisecond()).unwrap_or_default() }
/// "[via Telegram ...] text" from the phone: where it came from, without the mark itself.
pub fn came_from(text: &str) -> (Option<&'static str>, &str) { for (a, b) in [("[via Telegram", "telegram"), ("[via Mobile", "mobile")] { if text.starts_with(a) && let Some(i) = text.find(']') { return (Some(b), text[i + 1..].trim_start()) } } (None, text) }
/// Orders and reports between agents stay out of the way: one sentence until clicked.
fn folds(from: &str, to: &str, text: &str) -> bool { !matches!(from, "you" | "user") && !matches!(to, "you" | "user") && text.chars().count() > 220 }
/// Where the web links are in a text, without the punctuation around them.
fn link_spots(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = vec![]; let mut from = 0;
    for w in text.split_inclusive(|c: char| c.is_whitespace() || "<>\"'`".contains(c)) { let at = from; from += w.len(); let w = w.trim_end_matches(|c: char| c.is_whitespace() || "<>\"'`".contains(c)); if let Some(i) = w.find("http://").or_else(|| w.find("https://")) { let u = w[i..].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}']); if u.len() > 9 { out.push(at + i..at + i + u.len()); } } }
    out
}
pub fn links(text: &str) -> Vec<String> { let mut out: Vec<String> = vec![]; for r in link_spots(text) { let u = &text[r]; if !out.iter().any(|x| x == u) { out.push(u.into()); } } out.truncate(6); out }
fn link_label(u: &str) -> String { let x = u.split_once("://").map_or(u, |x| x.1); let x = x.split(['?', '#']).next().unwrap_or(x); x.strip_prefix("www.").unwrap_or(x).trim_end_matches('/').into() }
fn picture_file(p: &std::path::Path) -> bool { p.extension().is_some_and(|e| ["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico"].contains(&e.to_string_lossy().to_lowercase().as_str())) }

/// Files go along as their paths, in the words the agents already know from the old app.
pub fn with_files(text: &str, files: &[std::path::PathBuf]) -> String {
    if files.is_empty() { return text.into() }
    let list = format!("Attachments (open these files):\n{}", files.iter().map(|p| format!("- {}", p.display())).collect::<Vec<_>>().join("\n"));
    if text.is_empty() { list } else { format!("{text}\n\n{list}") }
}
/// Cuts a finished answer into the pieces it is shown in: short ones word by word, long ones in bigger bites, always
/// under a second, never inside a character.
pub fn bites(text: &str) -> Vec<String> {
    let n = text.chars().count(); if n == 0 { return vec![] }
    let frames = (n / 9).clamp(6, 48); let size = n.div_ceil(frames).max(1); let mut out = vec![]; let mut cur = String::new(); let mut k = 0;
    for c in text.chars() { cur.push(c); k += 1; if k >= size && (c.is_whitespace() || k >= size * 2) { out.push(std::mem::take(&mut cur)); k = 0; } }
    if !cur.is_empty() { out.push(cur); } out
}

pub struct Recipients(pub Point<Pixels>);
impl EventEmitter<Recipients> for Chat {}
/// Round picture with a ring in the sender's colour: the crown is the boss, the others show their provider.
fn avatar(name: &str, mine: bool, who: &str, tone: Hsla, cx: &App) -> Div { let th = t(cx); row().size(px(36.)).flex_none().justify_center().rounded_full().bg(th.raised).border_2().border_color(tone).child(if mine { icon("user", 18., th.text).into_any_element() } else if name == "boss" { img("crown.svg").size(px(20.)).into_any_element() } else if name == "dispatch" { img("logo-small.png").size(px(20.)).into_any_element() } else if who.is_empty() { icon("terminal", 18., th.text_2).into_any_element() } else { provider(who, 18.).into_any_element() }) }

impl Chat {
    fn provider_of(&self, name: &str, cx: &App) -> String { let s = self.store.read(cx); s.agents.iter().find(|a| a.name == name).map(|a| a.provider.clone()).filter(|p| !p.is_empty()).or_else(|| s.providers.get(name).cloned()).unwrap_or_default() }
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, ROWS).submit_on_enter(true));
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx).with_alignment(ListAlignment::Bottom));
        let mention = { let s = store.clone(); cx.new(|cx| Mention::new(s, cx)) };
        let subs = vec![
            cx.observe_in(&store, window, |s: &mut Self, _, w, cx| s.sync(w, cx)),
            cx.observe(&scroller, |_, _, cx| cx.notify()), cx.observe(&input, |_, i, cx| i.update(cx, |i, cx| { let color = Some(t(cx).link); let l = link_spots(&i.value()).into_iter().map(|r| input::TextDecoration::new(r, HighlightStyle { color, ..Default::default() })).collect(); i.set_decorations(l, cx); })), cx.subscribe_in(&mention, window, |s: &mut Self, _, e: &Picked, w, cx| s.insert(&e.0, w, cx)),
            cx.subscribe_in(&input, window, |s: &mut Self, _, e: &InputEvent, w, cx| match e { InputEvent::PressEnter { shift: false, .. } => s.submit(w, cx), InputEvent::Change => s.typed(cx), _ => {} }),
        ];
        let place = store.read(cx).project.clone(); let mut s = Self { place, drafts: HashMap::new(), sending: false, ticking: false, bare: true, drop: None, store, agent: String::new(), rows: vec![], scroller, input, next: 0, tail: false, opened: Instant::now(), sent: 0, copied: None, files: vec![], strip: None, voice: Voice::default(), shown: HashSet::new(), shut: HashMap::new(), heights: RefCell::default(), notes: HashMap::new(), pics: HashMap::new(), question: None, mention, at_sign: None, jump: 0, _subs: subs };
        s.sync(window, cx); s
    }
    pub fn focus(&self, window: &mut Window, cx: &mut App) { self.input.update(cx, |i, cx| i.focus(window, cx)); }

    /// Another project is in front: what was being written stays with its own project, and so do words that were still being spoken.
    fn move_to(&mut self, place: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.voice.phase != Phase::Off { let turn = self.voice.turn + 1; let wave = self.voice.wave.clone(); self.voice = Voice { turn, wave, ..Default::default() }; }
        let old = { let i = self.input.read(cx); Draft { text: i.value().to_string(), caret: i.cursor(), files: std::mem::take(&mut self.files) } }; let from = std::mem::replace(&mut self.place, place); if old.text.is_empty() && old.files.is_empty() { self.drafts.remove(&from); } else { self.drafts.insert(from, old); }
        let new = self.drafts.remove(&self.place).unwrap_or_default(); self.files = new.files; self.set_files(cx); self.input.update(cx, |i, cx| { i.set_value(new.text, window, cx); i.set_selected_range(new.caret..new.caret, cx); });
    }
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.store.read(cx).project.clone(); let moved = place != self.place; if moved { self.move_to(place, window, cx); }
        let store = self.store.read(cx); let agent = store.selected.clone(); let switched = moved || agent != self.agent;
        let wanted: Vec<_> = store.messages.iter().filter(|m| (m.kind.as_deref() != Some("quiet") && m.to != "orchestrator" && (m.from == agent || m.to == agent)) || (m.from == "dispatch" && m.to == "you" && agent == "boss")).cloned().collect();
        let turn = store.trails.get(&agent); let ask = store.questions.get(&agent).cloned(); let live = turn.is_some_and(|t| t.live) && !store.attention.contains_key(&agent);
        // A turn that ended without an answer keeps its steps under the last message.
        let loose = !live && turn.is_some_and(|t| !t.live && !t.steps.is_empty()) && wanted.last().is_some_and(|m| m.from != agent); let tail = live || loose || ask.is_some(); let finished = store.trails.get(&agent).filter(|t| !t.live && !t.steps.is_empty()).map(|t| (t.steps.clone(), t.took.unwrap_or_default()));
        match &ask { Some(q) if self.question.as_ref().is_none_or(|x| switched || x.read(cx).q["id"] != q["id"]) => { let (s, a, q) = (self.store.clone(), agent.clone(), q.clone()); let e = cx.new(|cx| Question::new(s, a, q, window, cx)); cx.subscribe(&e, |_, _, _: &InTerminal, cx| cx.emit(Want::Terminal)).detach(); self.question = Some(e); } None => self.question = None, _ => {} }
        if switched { self.agent = agent.clone(); self.rows.clear(); self.shown.clear(); self.shut.clear(); self.heights.borrow_mut().clear(); self.notes.clear(); self.at_sign = None; self.opened = Instant::now(); self.input.update(cx, |i, cx| i.set_placeholder(format!("Message {agent}…"), window, cx)); }
        let keep = self.rows.iter().zip(&wanted).take_while(|(r, m)| r.id == m.id || (r.id.starts_with("pending-") && r.text == m.text)).count();
        let (replaced, arrived) = (keep < self.rows.len(), keep < wanted.len()); self.rows.truncate(keep);
        for (r, m) in self.rows.iter_mut().zip(&wanted) { if r.id != m.id { r.id = m.id.clone(); r.time = clock(&m.time); r.at = stamp(&m.time); } }
        // What was already there when the chat opened is simply there; what arrives now gets its entrance.
        let arrives = !switched && self.opened.elapsed() > Duration::from_millis(1200) && wanted.len() - keep < 4;
        for m in &wanted[keep..] {
            let mine = matches!(m.from.as_str(), "you" | "user"); self.next += 1; let key = self.next; if mine { self.sent += 1; } let (phone, words) = if mine { came_from(&m.text) } else { (m.via.as_deref().filter(|v| *v == "telegram").map(|_| "telegram"), m.text.as_str()) };
            let reveal = arrives && !mine && !folds(&m.from, &m.to, &m.text); let mut seen = usize::MAX;
            let (parts, task) = if !reveal { (None, None) } else {
                let list = parts::pieces(words, false); seen = 1; let made = self.build(&list, true, cx); let (me, sc, at) = (cx.weak_entity(), self.scroller.downgrade(), self.rows.len()); let states: Vec<_> = made.iter().map(|p| if let Part::Text(b) = p { Some(b.downgrade()) } else { None }).collect();
                (Some(made), Some(cx.spawn(async move |_, cx| { cx.background_executor().timer(Duration::from_millis(120)).await;
                    for (i, (piece, state)) in list.iter().zip(states).enumerate() { let _ = me.update(cx, |s, cx| if let Some(r) = s.rows.iter_mut().find(|r| r.key == key) { r.seen = i + 1; cx.notify(); }); if let (Piece::Text(x), Some(b)) = (piece, state) { for p in bites(x) { if b.update(cx, |b, cx| b.push_str(&p, cx)).is_err() { return } let _ = sc.update(cx, |s, cx| { s.remeasure_items(at..at + 1, cx); }); cx.background_executor().timer(Duration::from_millis(18)).await; } } else { cx.background_executor().timer(Duration::from_millis(160)).await; } }
                    let _ = me.update(cx, |s, _| if let Some(r) = s.rows.iter_mut().find(|r| r.key == key) { r.seen = usize::MAX; }); })))
            };
            self.rows.push(Row { key, id: m.id.clone(), mine, from: m.from.clone(), to: m.to.clone(), text: m.text.clone(), time: clock(&m.time), at: stamp(&m.time), via: phone, parts, seen, fresh: arrives, worked: None, _reveal: task });
        }
        // The steps of a finished turn fold into one line above its answer.
        if !switched && self.tail && !live && let Some(w) = finished && let Some(ix) = self.rows.iter().rposition(|r| r.from == self.agent) && self.rows[ix].worked.is_none() && self.rows[ix].fresh { self.rows[ix].worked = Some(w); self.scroller.update(cx, |s, cx| { s.remeasure_items(ix..ix + 1, cx); }); }
        let (old, new) = (self.scroller.read(cx).item_count(), self.rows.len() + tail as usize); let was = self.tail; self.tail = tail;
        self.scroller.update(cx, |s, cx| {
            // Only what changed is put in anew: a list that starts over shows its end, also to someone who reads further up.
            if switched { s.reset(new, cx); s.scroll_to_end(cx); } else if replaced || arrived || was != tail { let at = keep.min(old); s.splice(at..old, new - at, cx); }
            if tail && new > 0 { s.remeasure_items(new - 1..new, cx); }
        });
        cx.notify();
    }
    fn build(&self, list: &[Piece], blank: bool, cx: &mut Context<Self>) -> Vec<Part> {
        list.iter().map(|p| match p.clone() { Piece::Text(x) => Part::Text(cx.new(|cx| TextViewState::markdown(if blank { "" } else { &x }, cx))), Piece::Image { alt, src } => Part::Image(alt, src), Piece::Diagram { alt, src } => Part::Diagram(alt, src), Piece::Media { video, alt, src, remote } => Part::Media { video, alt, src, remote },
            Piece::Files(f) => { let (pics, rest): (Vec<PathBuf>, Vec<PathBuf>) = f.into_iter().map(PathBuf::from).partition(|p| picture_file(p) && (crate::core::away() || p.is_file())); let one = pics.len() == 1; let strip = (!pics.is_empty()).then(|| { let s = cx.new(|cx| if one { Strip::new(pics, 220., 160., 1.04, false, cx) } else { Strip::new(pics, 132., 104., 1.28, false, cx) }); cx.subscribe(&s, |_, s, e: &StripEvent, cx| if let StripEvent::Open(i) = e { let l = s.read(cx).files(); cx.emit(Want::Look(l, *i)); }).detach(); s }); Part::Files(strip, rest) } }).collect()
    }
    /// Just before a message is drawn: its words are read and its pictures sent for. Messages far up cost nothing.
    fn prepare(&mut self, ix: usize, cx: &mut Context<Self>) {
        let steps: Option<(u64, Vec<(usize, String)>)> = match self.rows.get(ix) { Some(r) => r.worked.as_ref().filter(|_| self.showing(r.key * 1000 + 999)).map(|w| (r.key, &w.0)), None => self.store.read(cx).trails.get(&self.agent).map(|t| (self.turn_key(), &t.steps)) }.map(|(k, l)| (k, l.iter().enumerate().filter(|(_, s)| s.kind == "text").map(|(i, s)| (i, s.text.clone())).collect()));
        if let Some((k, l)) = steps { for (i, x) in l { let id = k * 1000 + i as u64; if self.notes.get(&id).is_none_or(|n| n.0 != x) { let v = cx.new(|cx| TextViewState::markdown(&x, cx)); self.notes.insert(id, (x, v)); } } }
        let Some(r) = self.rows.get(ix) else { return }; if r.parts.is_none() { if folds(&r.from, &r.to, &r.text) && !self.showing(r.key * 1000 + 998) { return } let list = parts::pieces(if r.mine { came_from(&r.text).1 } else { &r.text }, r.mine); let made = self.build(&list, false, cx); self.rows[ix].parts = Some(made); }
        let r = &self.rows[ix]; let th = t(cx); let paper: Rgba = if r.mine { th.bg } else { th.raised }.into(); let want: Vec<(String, char)> = r.parts.iter().flatten().filter_map(|p| match p { Part::Image(_, s) => Some((s.clone(), 'i')), Part::Diagram(_, s) => Some((s.clone(), 'd')), Part::Media { video: true, remote: false, src, .. } if !crate::core::away() => Some((src.clone(), 'v')), _ => None }).filter(|(s, _)| !self.pics.contains_key(s)).collect(); let Some(core) = self.store.read(cx).core.clone() else { return }; let key = r.key;
        for (src, draw) in want {
            self.pics.insert(src.clone(), Load::Wait); let (core, s, svg) = (core.clone(), src.clone(), cx.svg_renderer());
            let job = cx.background_spawn(async move { if draw == 'v' { parts::still(&allowed(&core, &s)?, 480., 300.) } else if draw == 'd' { let v = core.invoke("chat:diagram", serde_json::json!([s]))?; let text = v["text"].as_str().unwrap_or(""); let mut file = PathBuf::from(v["path"].as_str().unwrap_or("")); if crate::core::away() { let dir = std::env::temp_dir().join("dispatch-away"); file = dir.join(s.rsplit(['/', '\\']).next().unwrap_or("diagram.html")); let _ = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&file, text)); } parts::diagram(text, &file, paper, &svg) } else { parts::picture(&allowed(&core, &s)?, 832., 480., false) } });
            cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| { s.pics.insert(src, r.map_or(Load::Missing, Load::Ready)); if let Some(i) = s.rows.iter().position(|r| r.key == key) { s.scroller.update(cx, |s, cx| { s.remeasure_items(i..i + 1, cx); }); } cx.notify(); }); }).detach();
        }
    }
    /// Claude's own word for this moment ("Thundering") and its token count, when the agent of this chat is a Claude at work.
    pub(super) fn own_words(&self, who: &str, cx: &App) -> Option<(String, String)> { if who != "claude" { return None } self.store.read(cx).words.get(&self.agent).cloned() }
    pub(super) fn is_starting(&self, cx: &App) -> bool { self.store.read(cx).starting.contains(&self.agent) }
    fn turn_key(&self) -> u64 { 1 << 40 | self.sent }
    /// A file an agent linked: inside the project or anywhere else it is shown: in the editor, or in its folder when it is outside.
    fn open_path(&mut self, target: String, cx: &mut Context<Self>) { let me = cx.entity().downgrade(); self.store.update(cx, |s, cx| s.call("chat:open-path", serde_json::json!([target]), cx, move |s, r, cx| if r["missing"] == serde_json::json!(true) { s.say_toast(format!("{target} is not there any more"), cx); } else if let Some(rel) = r["rel"].as_str() { let rel = rel.to_string(); cx.defer(move |cx| { let _ = me.update(cx, |_, cx| cx.emit(Want::File(rel))); }); })); }
    /// Plays a sound or a video here; one from the web opens in the browser.
    fn open_media(&mut self, title: String, video: bool, src: String, remote: bool, cx: &mut Context<Self>) { if remote { cx.open_url(&src); return } let Some(core) = self.store.read(cx).core.clone() else { return }; let job = cx.background_spawn(async move { allowed(&core, &src) }); cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |s, cx| match r { Ok(p) => cx.emit(Want::Play(title, p, video)), Err(e) => s.store.update(cx, |s, cx| { s.error = Some(e.to_string()); cx.notify(); }) }); }).detach(); }
    /// Puts the picked file, app or skill in place of the "@word".
    fn insert(&mut self, pick: &Pick, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.at_sign.take() else { return }; let (Pick::Tag(name) | Pick::Path(name)) = pick; let add = format!("@{name} "); self.input.update(cx, |i, cx| { let v = i.value().to_string(); let end = i.cursor().clamp(at, v.len()); i.set_value(format!("{}{add}{}", &v[..at], &v[end..]), window, cx); let c = at + add.len(); i.set_selected_range(c..c, cx); i.focus(window, cx); }); cx.notify();
    }
    /// While the "@" list is open the arrows, Enter and Escape belong to it.
    /// Arrows, Enter, Tab and Escape belong to the "@" list while it is open; the text box gets them otherwise.
    fn keys(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.at_sign.is_none() { return } let m = self.mention.clone(); match key { "down" => m.update(cx, |m, cx| m.step(1, cx)), "up" => m.update(cx, |m, cx| m.step(-1, cx)), "take" => if !m.update(cx, |m, cx| m.take(cx)) { self.at_sign = None; return }, _ => { self.at_sign = None; cx.notify(); } } cx.stop_propagation();
    }
    /// Files and pictures from the clipboard go along with the message; words are pasted as usual.
    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = cx.read_from_clipboard() else { return }; let mut got = vec![];
        for e in c.entries() { match e { ClipboardEntry::ExternalPaths(p) => got.extend(p.paths().iter().cloned()), ClipboardEntry::Image(i) if !c.entries().iter().any(|e| matches!(e, ClipboardEntry::String(_))) => { let s = self.store.read(cx); let Some(op) = s.operation.clone() else { continue }; let dir = if crate::core::away() { std::env::temp_dir().join("dispatch-away") } else { s.project.join(".dispatch").join("operations").join(op).join("attachments") }; let ext = match i.format { ImageFormat::Jpeg => "jpg", ImageFormat::Webp => "webp", ImageFormat::Gif => "gif", ImageFormat::Bmp => "bmp", _ => "png" }; let n = jiff::Timestamp::now().as_nanosecond() as u128; let name = format!("{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}-image.{ext}", (i.id >> 32) as u32, (i.id >> 16) as u16, i.id & 0xfff, (n >> 48) & 0xfff, n & 0xffff_ffff_ffff); let p = dir.join(name); if std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&p, i.bytes())).is_ok() { got.push(p); } } _ => {} } }
        if !got.is_empty() { cx.stop_propagation(); self.add_files(got, window, cx); }
    }
    fn set_files(&mut self, cx: &mut Context<Self>) {
        let pics: Vec<PathBuf> = self.files.iter().filter(|p| picture_file(p)).cloned().collect(); if pics.is_empty() { self.strip = None; return } let s = cx.new(|cx| Strip::new(pics, 76., 76., 1.5, true, cx));
        cx.subscribe(&s, |s, st, e: &StripEvent, cx| { let l = st.read(cx).files(); match e { StripEvent::Open(i) => cx.emit(Want::Look(l, *i)), StripEvent::Remove(i) => { if let Some(x) = l.get(*i) { s.files.retain(|f| *f != x.1); } s.set_files(cx); cx.notify(); } } }).detach(); self.strip = Some(s);
    }
    /// The user typed while speaking: the words that follow go on from here.
    fn typed(&mut self, cx: &mut Context<Self>) { let (value, caret) = { let i = self.input.read(cx); (i.value().to_string(), i.cursor()) }; self.at_sign = mention::typed(&value, caret).map(|(at, q)| { self.mention.update(cx, |m, cx| m.look(q, cx)); at }); if self.voice.phase == Phase::On { let i = self.input.read(cx); let now = i.value().to_string(); if now != self.voice.shown { self.voice.at = i.cursor(); self.voice.caret = self.voice.at; self.voice.base = now.clone(); self.voice.shown = now; self.voice.open.clear(); } } cx.notify(); }
    fn dragged(&mut self, d: Drop, cx: &mut Context<Self>) { if self.drop.as_ref() != Some(&d) { self.drop = Some(d); cx.notify(); } }
    /// The voice shortcut: the same as pressing the microphone, or words that the recorder of other apps heard.
    pub fn voice_key(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.listen(window, cx) }
    pub fn add_words(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) { let old = self.input.read(cx).value().to_string(); let gap = if old.is_empty() || old.ends_with(char::is_whitespace) { "" } else { " " }; let text = format!("{old}{gap}{text}"); let end = text.len(); self.put_text(text, end, window, cx); self.focus(window, cx); cx.notify(); }
    /// New text in the box, which stays where it was scrolled to; at its end it follows the words.
    fn put_text(&mut self, text: String, caret: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| { let y = i.scroll_y_f64(); let line = i.line_height().map_or(0., |l| f64::from(f32::from(l))); let all = i.content_height_f64(); let end = caret >= text.len() && all.min(line * ROWS as f64) - y >= all - line / 2.; i.set_value(text, window, cx); i.set_selected_range(caret..caret, cx); i.set_scroll_y_f64(if end { -1e7 } else { y }, cx); });
    }
    fn show_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, end) = mic::put(&self.voice.base, self.voice.at, &self.voice.open); if text == self.voice.shown { return }
        // The caret goes along with the words, unless the user put it somewhere else meanwhile.
        let now = self.input.read(cx).cursor(); let caret = if now == self.voice.caret { end } else if now < self.voice.at { now } else { (now + text.len()).saturating_sub(self.voice.shown.len()) }; self.voice.caret = end; self.voice.shown = text.clone(); self.put_text(text, caret, window, cx); cx.notify();
    }
    /// The microphone button: start listening, or finish the last words and stop.
    fn listen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.voice.phase { Phase::On => { self.voice.stop = true; self.voice.ending = Some(Instant::now()); self.voice.phase = Phase::Starting; cx.notify(); return }
            Phase::Starting => { if self.voice.ending.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) { let v = &mut self.voice; v.turn += 1; v.phase = Phase::Off; v.mic = None; v.stop = false; v.send = false; v.ending = None; let name = self.agent.clone(); self.input.update(cx, |i, cx| i.set_placeholder(format!("Message {name}…"), window, cx)); cx.notify(); } return } Phase::Off => {} }
        let Some(core) = self.store.read(cx).core.clone() else { return }; self.voice.phase = Phase::Starting; self.voice.ending = None; self.voice.turn += 1; let turn = self.voice.turn; cx.notify(); let c = core.clone(); let wanted = crate::native::pref("mic").unwrap_or_default();
        let open = cx.background_spawn(async move { if c.invoke("voice:status", serde_json::json!([]))?["installed"] != serde_json::json!(true) { anyhow::bail!("Voice typing is not installed yet. Install Whisper, WhisperTurbo-FP or Qwen3-ASR under Extensions.") } let mic = Mic::open(&wanted).map_err(|e| anyhow::anyhow!("Microphone: {e}"))?; std::thread::spawn(move || { let _ = c.invoke("voice:warm", serde_json::json!([])); }); anyhow::Ok(mic) });
        cx.spawn_in(window, async move |this, cx| {
            let ear = match open.await { Ok(m) => { let ear = m.ear.clone(); let _ = this.update_in(cx, |s, w, cx| { let i = s.input.read(cx); s.voice.base = i.value().to_string(); s.voice.at = i.cursor(); s.voice.caret = s.voice.at; s.voice.open.clear(); s.voice.shown = s.voice.base.clone(); s.voice.mic = Some(m); s.voice.phase = Phase::On; s.voice.stop = false; s.voice.send = false; s.input.update(cx, |i, cx| i.set_placeholder("Listening… speak, then Enter to send", w, cx)); s.focus(w, cx); cx.notify(); }); ear } Err(e) => { let _ = this.update(cx, |s, cx| { s.voice.phase = Phase::Off; s.store.update(cx, |s, cx| { s.error = Some(e.to_string()); cx.notify(); }); cx.notify(); }); return } };
            let mut tick = 0; let mut warned = false; let mut understood = 0;
            loop {
                cx.background_executor().timer(Duration::from_millis(50)).await; tick += 1; let Ok(Some(stop)) = this.update(cx, |s, _| (s.voice.turn == turn).then_some(s.voice.stop)) else { return }; if !stop && tick % 13 != 0 { continue }
                // A microphone that gives nothing at all is muted or kept back by Windows: say so instead of waiting for words.
                let dead = !warned && ear.lock().is_ok_and(|e| e.zero > mic::RATE * 5 || (tick > 100 && e.heard == 0)); if dead { warned = true; let _ = this.update(cx, |s, cx| s.store.update(cx, |s, cx| { s.error = Some("The microphone gives no sound. Is it muted on the headset, or turned off for apps in Windows (Settings, Privacy, Microphone)?".into()); cx.notify(); })); }
                let heard = { let mut e = ear.lock().unwrap(); if stop { e.close() } else { e.check(Instant::now()) } }; let (sound, done) = match heard { Heard::Nothing => (None, stop), Heard::Growing(s) => (Some(s), false), Heard::Finished(s) => (Some(s), true) };
                if stop { let _ = this.update(cx, |s, _| s.voice.mic = None); }
                let words = match sound { None => None, Some(s) => {
                    let c = core.clone(); let mut job = cx.background_executor().spawn(async move { use base64::Engine as _; c.invoke("voice:transcribe", serde_json::json!([{ "__bin": base64::engine::general_purpose::STANDARD.encode(mic::wav(&s)), "t": "ab" }])) });
                    // A press on the microphone is heard while the engine still works; a sentence that is still open is then taken whole.
                    let r = loop { match futures::future::select(job, cx.background_executor().timer(Duration::from_millis(50))).await { futures::future::Either::Left((r, _)) => break Some(r), futures::future::Either::Right((_, j)) => { job = j; match this.update(cx, |s, _| (s.voice.turn == turn).then_some(s.voice.stop)) { Ok(Some(now)) => if now && !stop && !done { break None }, _ => return } } } };
                    if r.is_none() { continue } r
                } };
                let ended = this.update_in(cx, |s, w, cx| {
                    if s.voice.turn != turn { return true }
                    match words { Some(Ok(v)) => { let v = v.as_str().unwrap_or("").to_string(); if !v.is_empty() { understood += 1; } if done { let (text, at) = mic::put(&s.voice.base, s.voice.at, &v); s.voice.base = text; s.voice.at = at; s.voice.open.clear(); } else { s.voice.open = v; } s.show_words(w, cx); } Some(Err(e)) => s.store.update(cx, |s, cx| { s.error = Some(e.to_string()); cx.notify(); }), None => {} }
                    if stop { s.voice.ending = None; if let Ok(e) = ear.lock() { mic::log(&format!("{}, understood {understood} times", e.report())); } s.voice.phase = Phase::Off; s.voice.stop = false; s.voice.mic = None; let name = s.agent.clone(); s.input.update(cx, |i, cx| i.set_placeholder(format!("Message {name}…"), w, cx)); if std::mem::take(&mut s.voice.send) { s.submit(w, cx); } cx.notify(); } stop
                }); if ended.unwrap_or(true) { return }
            }
        }).detach();
    }
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.voice.phase == Phase::On { self.voice.send = true; return self.listen(window, cx) } if self.voice.phase == Phase::Starting { return }
        if crate::core::away() && !self.files.is_empty() { return self.submit_away(window, cx) }
        let text = with_files(self.input.read(cx).value().trim(), &self.files); if text.is_empty() { return } self.files.clear(); self.strip = None; self.at_sign = None;
        self.input.update(cx, |i, cx| i.set_value("", window, cx)); let to = self.agent.clone();
        self.store.update(cx, |s, cx| s.say(to, text, cx)); self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
    }

    /// On another computer the files go over first; the message then names them where they lie there. What was written stays
    /// in the box until that worked.
    fn submit_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending { return } self.sending = true; let files = self.files.clone(); let words = self.input.read(cx).value().trim().to_string(); let to = self.agent.clone(); let place = self.place.clone();
        let job = cx.background_spawn(async move { let v = crate::core::ask("core:attach", serde_json::json!([files]))?; anyhow::Ok(v.as_array().into_iter().flatten().filter_map(|p| p.as_str().map(PathBuf::from)).collect::<Vec<_>>()) });
        cx.spawn_in(window, async move |this, cx| { let r = job.await; let _ = this.update_in(cx, |s, w, cx| { s.sending = false; if s.place != place { return } /* it waits in its own project */ match r {
            Ok(l) => { let text = with_files(&words, &l); s.files.clear(); s.strip = None; s.at_sign = None; s.input.update(cx, |i, cx| i.set_value("", w, cx)); s.store.update(cx, |s, cx| s.say(to, text, cx)); s.scroller.update(cx, |s, cx| s.scroll_to_end(cx)); }
            Err(e) => s.store.update(cx, |s, cx| { s.error = Some(e.to_string()); cx.notify(); }) } cx.notify(); }); }).detach();
    }

    fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ask = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn_in(window, async move |this, cx| { if let Ok(Ok(Some(p))) = ask.await { let _ = this.update_in(cx, |s, w, cx| s.add_files(p, w, cx)); } }).detach();
    }
    fn add_files(&mut self, paths: Vec<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) { for p in paths { if !self.files.contains(&p) && self.files.len() < 20 { self.files.push(p); } } self.set_files(cx); self.focus(window, cx); cx.notify(); }

    /// The steps of the last turn when no answer followed them, the steps that run now, and the question of the agent.
    fn tail_view(&self, me: &Entity<Self>, cx: &App) -> AnyElement {
        let store = self.store.read(cx); let waits = store.attention.contains_key(&self.agent); let turn = store.trails.get(&self.agent).filter(|t| (t.live && !waits) || (!t.live && !t.steps.is_empty() && self.rows.last().is_none_or(|r| r.from != self.agent)));
        let trail = turn.map(|tr| motion::rise(div().child(self.trail(Turn { key: self.turn_key(), steps: &tr.steps, live: tr.live, since: tr.since, took: tr.took }, &self.provider_of(&self.agent, cx), me, cx)), ("trail", self.sent), 10., 90, cx));
        wide().child(col().w_full().pl(px(88.)).pr(px(24.)).pt(px(4.)).pb(px(12.)).gap(px(12.)).children(trail).children(self.question.clone())).into_any_element()
    }
    fn part(&self, n: usize, part: &Part, live: bool, me: &Entity<Self>, cx: &App) -> AnyElement {
        let th = t(cx); let m = me.clone(); let name = |alt: &str, src: &str| if alt.is_empty() { src.rsplit(['/', '\\']).next().unwrap_or(src).split('?').next().unwrap_or("").to_string() } else { alt.to_string() }; let quiet = |x: String| div().text_size(px(13.)).text_color(th.text_3).child(x).into_any_element();
        match part {
            Part::Text(b) => TextView::new(b).selectable(true).stream_fade(live).on_link_click(move |u, _, _, cx| { let u = u.to_string(); if u.starts_with("http://") || u.starts_with("https://") || u.starts_with("mailto:") { cx.open_url(&u); } else { let u = parts::plain_percent(&u); m.update(cx, |s, cx| s.open_path(u, cx)); } }).into_any_element(),
            Part::Image(alt, src) => match self.pics.get(src) { Some(Load::Ready(p)) => { let full = p.full.clone(); let label = name(alt, src); div().my(px(6.)).child(motion::rise(framed(p, th.shape.md).id(("shown", n)).control(format!("Open {label}")).rounded(px(th.shape.md)).border_1().border_color(th.line).cursor_pointer().on_click(move |_, _, cx| m.update(cx, |_, cx| cx.emit(Want::Look(vec![(label.clone(), full.clone())], 0)))), ("pic-in", n), 8., 0, cx)).into_any_element() } Some(Load::Missing) => quiet(format!("Image not available: {}", name(alt, src))), _ => quiet(format!("Loading image: {}", name(alt, src))) },
            Part::Diagram(alt, src) => match self.pics.get(src) { Some(Load::Ready(p)) => { let full = p.full.clone(); let h = th.text; col().my(px(10.)).items_start().gap(px(4.)).child(motion::rise(framed(p, 0.), ("draw-in", n), 8., 0, cx)).when(p.big, |d| d.child(div().id(("draw-open", n)).control("Open full size").text_size(px(13.)).text_color(th.text_3).underline().cursor_pointer().hover(move |s| s.text_color(h)).child(crate::lang::literal("Open full size")).on_click(move |_, _, cx| cx.open_with_system(&full)))).into_any_element() } Some(Load::Missing) => quiet(format!("Diagram not available: {}", name(alt, src))), _ => div().h(px(160.)).into_any_element() },
            Part::Media { video, alt, src, remote } => { let (src2, remote, video, label) = (src.clone(), *remote, *video, name(alt, src)); let l2 = label.clone();
                if let Some(Load::Ready(p)) = self.pics.get(src) { return col().my(px(6.)).items_start().gap(px(6.)).child(motion::rise(framed(p, 14.).relative().id(("media", n)).control(format!("Play {label}")).rounded(px(14.)).cursor_pointer().group("film").child(row().absolute().inset_0().justify_center().child(row().size(px(44.)).justify_center().rounded_full().bg(th.text).group_hover("film", |s| s.size(px(50.))).child(icon("play", 17., th.bg)))).on_click(move |_, _, cx| { let (s2, l2) = (src2.clone(), l2.clone()); m.update(cx, |s, cx| s.open_media(l2, video, s2, remote, cx)) }), ("film-in", n), 8., 0, cx)).child(div().text_size(px(13.)).text_color(th.text_3).child(label)).into_any_element() }
                row().id(("media", n)).control(format!("Play {label}")).my(px(6.)).gap(px(12.)).h(px(52.)).max_w(px(420.)).pl(px(8.)).pr(px(18.)).rounded(px(th.shape.md)).bg(th.overlay).border_1().border_color(th.line).cursor_pointer().soft(th.selected).child(row().size(px(36.)).flex_none().justify_center().rounded_full().bg(th.text).child(icon("play", 15., th.bg))).child(col().min_w_0().child(div().truncate().font_weight(FontWeight::MEDIUM).child(label)).child(div().text_size(px(12.)).text_color(th.text_3).child(if video { "Video" } else { "Audio" }))).on_click(move |_, _, cx| { let (s2, l2) = (src2.clone(), l2.clone()); m.update(cx, |s, cx| s.open_media(l2, video, s2, remote, cx)) }).into_any_element() }
            Part::Files(strip, rest) => col().pt(px(6.)).gap(px(8.)).children(strip.clone()).when(!rest.is_empty(), |d| d.child(row().flex_wrap().gap(px(8.)).children(rest.iter().map(|p| row().gap(px(6.)).max_w(px(240.)).px(px(10.)).h(px(30.)).rounded(px(th.shape.sm)).border_1().border_color(th.line_strong).text_size(px(13.)).text_color(th.text_2).child(icon("file", 13., th.text_3)).child(div().min_w_0().truncate().child(super::strip::own_name(p))))))).into_any_element(),
        }
    }
    fn row(&self, ix: usize, me: &Entity<Self>, cx: &App) -> AnyElement {
        let th = t(cx); let Some(r) = self.rows.get(ix) else { return self.tail_view(me, cx) };
        let (key, me2, text) = (r.key, me.clone(), if r.mine { came_from(&r.text).1.to_string() } else { r.text.clone() }); let done = self.copied == Some(key); let tone = if r.mine { th.text_2 } else { th.agent(&r.from) };
        // Like a group chat: a run of messages from the same sender to the same reader shows the picture once.
        let same = ix > 0 && r.worked.is_none() && self.rows.get(ix - 1).is_some_and(|p| p.from == r.from && p.to == r.to && r.at - p.at < 5 * 60_000); let who = self.provider_of(&r.from, cx);
        let copy = row().id(("copy", key)).control("Copy message").absolute().top(px(5.)).right(px(7.)).group_hover("msg", |s| s.opacity(1.)).opacity(if done { 1. } else { 0. }).cursor_pointer().size(px(24.)).justify_center().rounded(px(th.shape.sm)).bg(if r.mine { th.bg } else { th.raised }).soft(th.hover).child(icon(if done { "check" } else { "copy" }, 13., if done { th.working } else { th.text_3 }))
            .on_click(move |_, _, cx| { cx.write_to_clipboard(ClipboardItem::new_string(text.clone())); me2.update(cx, |s, cx| { s.copied = Some(key); cx.notify(); cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_millis(1400)).await; let _ = this.update(cx, |s, cx| { if s.copied == Some(key) { s.copied = None; cx.notify(); } }); }).detach(); }); });
        let face = col().w(px(52.)).flex_none().items_center().gap(px(3.)).when(!same, |d| d.child(avatar(&r.from, r.mine, &who, tone, cx)).child(div().max_w(px(52.)).truncate().text_size(px(11.)).text_color(th.text_2).child(if r.mine { "you".to_string() } else { r.from.clone() })));
        let mark = r.via.map(|v| if v == "mobile" { icon("phone", 12., th.text_3) } else { svg().path("tools/telegram.svg").size(px(12.)).flex_none().text_color(rgb(0x2aabee)) });
        let meta = row().gap(px(8.)).pr(px(26.)).text_size(px(12.)).children(mark).when(!r.mine, |d| d.child(div().font_weight(FontWeight::SEMIBOLD).text_color(tone).child(r.from.clone()))).when(!r.mine && !matches!(r.from.as_str(), "boss" | "dispatch"), |d| d.child(div().text_color(th.text_3).child(provider_name(&who)))).child(div().text_color(th.text_3).child(format!("→ {}", r.to))).child(mono(r.time.clone(), 11., cx).text_color(th.text_3));
        let list = || col().gap(px(4.)).children(r.parts.iter().flatten().take(r.seen).enumerate().map(|(i, p)| self.part((key as usize) * 100 + i, p, r.fresh && !r.mine, me, cx))).into_any_element(); let (m, fold) = (me.clone(), key * 1000 + 998);
        let words: AnyElement = if folds(&r.from, &r.to, &r.text) {
            let open = self.is_open(fold); let over = th.text;
            col().w_full().child(div().id(("fold", key)).control("Open message").flex().items_start().gap(px(8.)).w_full().cursor_pointer().text_color(if open { th.text_3 } else { th.text_2 }).hover(move |s| s.text_color(over)).child(div().flex_1().min_w_0().when(!open, |d| d.truncate()).when(open, |d| d.text_size(px(13.))).child(parts::first_sentence(&r.text))).child(div().pt(px(4.)).child(self.chevron(fold, open, 0., 180., th.text_3, cx))).on_click(move |_, _, cx| m.update(cx, |s, cx| s.flip(fold, cx))))
                .when(self.showing(fold), |d| d.child(motion::unfold(("fold-body", key), open, 0., self.height(fold, 0.), div().pt(px(8.)).child(list()).into_any_element()))).into_any_element()
        } else if r.mine {
            // A long message of yours shows its first lines; the rest is one click away.
            let lines: usize = r.text.lines().map(|l| l.chars().count() / 105 + 1).sum(); let full = self.height(fold, lines as f32 * 21.); let tall = full.get() > 264.; let open = self.is_open(fold); let m2 = me.clone();
            let body = motion::unfold(("tall", key), open || !tall, if tall { 252. } else { 0. }, full, list());
            col().child(body).when(tall, |d| d.child(div().id(("more", key)).control(if open { "Show less" } else { "Show more" }).pt(px(4.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(th.link).cursor_pointer().hover(|s| s.underline()).child(if open { "Show less" } else { "Show more" }).on_click(move |_, _, cx| m2.update(cx, |s, cx| s.flip(fold, cx))))).into_any_element()
        } else { list() };
        let said: SharedString = r.text.chars().take(120).collect::<String>().into(); let mut bubble = col().relative().group("msg").px(px(14.)).pt(px(8.)).pb(px(10.)).gap(px(3.)).text_size(px(14.)).line_height(relative(1.5)).max_w(px(860.)).min_w_0().child(meta).child(div().id(("said", key)).role(Role::Article).aria_label(said).test_support().min_w_0().child(words)).child(copy);
        let (big, small) = (px(18.), px(6.));
        bubble = if r.mine { bubble.bg(th.bg).rounded_tl(big).rounded_tr(small).rounded_bl(big).rounded_br(big) } else { bubble.bg(th.raised).rounded_tl(small).rounded_tr(big).rounded_bl(big).rounded_br(big) };
        let line = div().flex().items_start().w_full().gap(px(12.)).px(px(24.)).pt(px(if same { 1. } else { 8. })).pb(px(6.)).when(r.mine, |d| d.flex_row_reverse()).child(face).child(bubble);
        // Yours leaves the composer with a spring; the agent's answer settles in and then writes itself.
        let line = if !r.fresh { line.into_any_element() }
            else if r.mine { div().w_full().child(line).with_spring(("sent", key), SpringAnimation::new(SpringConfig::new(260., 22., 1.)).to(1f32).from(0f32), |e, v| e.relative().top(px(46. * (1. - v))).opacity(v.clamp(0., 1.))).into_any_element() }
            else { motion::rise(div().w_full().child(line), ("got", key), 14., 0, cx).into_any_element() };
        let worked = r.worked.as_ref().map(|(steps, time)| div().w_full().pl(px(88.)).pr(px(24.)).pt(px(4.)).pb(px(2.)).child(motion::rise(div().child(self.trail(Turn { key, steps, live: false, since: self.opened, took: Some(*time) }, &who, me, cx)), ("worked-in", key), 8., 0, cx)));
        div().w_full().child(wide().flex_col().children(worked).child(line)).into_any_element()
    }
}
/// The middle of the chat: as wide as the old one, in the middle of a very wide window.
fn wide() -> Div { div().flex().w_full().max_w(px(1240.)).mx_auto() }
/// A picture with its real size, or as large as the room between the two avatars lets it be.
fn framed(p: &parts::Pic, r: f32) -> Div { let list = f32::from(placed("chat-list").size.width); let w = if list > 0. { p.w.min((list.min(1240.) - 140.).min(832.)) } else { p.w }; div().w(px(w)).h(px(w * p.h / p.w)).overflow_hidden().child(img(p.image.source()).size_full().rounded(px(r)).object_fit(ObjectFit::Contain)) }
/// The real place of a picture or a sound an agent shows; only files Dispatch lets agents show.
fn allowed(core: &crate::core::Core, src: &str) -> anyhow::Result<PathBuf> { if crate::core::away() { return crate::core::fetch("chat", std::path::Path::new(src)) } let v = core.invoke("chat:media", serde_json::json!([src]))?; let u = v["url"].as_str().ok_or_else(|| anyhow::anyhow!("{src} is not available"))?; Ok(PathBuf::from(parts::plain_percent(u.split_once("path=").map_or("", |x| x.1)))) }

impl Render for Chat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        motion::layer_clear("chat"); self.bare = self.at_sign.is_none() && !self.scroller.read(cx).is_scrolled_up(); let focused = self.input.read(cx).focus_handle(cx).is_focused(window);
        let th = t(cx); let me = cx.entity(); let store = self.store.read(cx); let speaking = self.voice.phase; let has = speaking == Phase::On || !self.files.is_empty() || !self.input.read(cx).value().trim().is_empty(); let live = store.working(&self.agent); let store_since = store.trails.get(&self.agent).filter(|t| t.live).map(|t| t.since); let blank = self.rows.is_empty() && !self.tail;
        // One clock for the time of the turn, however often the chat is drawn.
        if live && !self.ticking { self.ticking = true; cx.spawn(async move |this, cx| loop { cx.background_executor().timer(Duration::from_secs(1)).await; if !this.update(cx, |s, cx| { s.ticking = s.store.read(cx).working(&s.agent); cx.notify(); s.ticking }).unwrap_or(false) { return } }).detach(); }
        let list = if blank { motion::rise(empty("Start a conversation", &format!("Send an order to {}. Live CLI output is in Terminal.", self.agent), cx), "blank", 10., 0, cx).into_any_element() }
            else { let m = me.clone(); MessageScroller::new("messages", self.scroller.clone(), move |ix, _, cx| { m.update(cx, |s, cx| for i in ix.saturating_sub(5)..=ix { s.prepare(i, cx); }); m.read(cx).row(ix, &m, cx) }).jump_button(false).with_row_style(StyleRefinement::default().pb(px(0.)).px(px(0.))).with_bottom_fade(th.surface).into_any_element() };
        // "Latest message": the list is at its end at once and glides the last bit in.
        let list = div().relative().size_full().child(place("chat-list")).child(list);
        let list = if self.jump > 0 { div().size_full().child(list).with_spring(("jump", self.jump), SpringAnimation::new(SpringConfig::new(190., 27., 1.)).to(0f32).from(1f32), |e, v| e.relative().top(px(90. * v)).opacity(1. - 0.55 * v.clamp(0., 1.))).into_any_element() } else { list.into_any_element() };
        let up = !blank && self.scroller.read(cx).is_scrolled_up(); let (over, ground) = (th.selected, th.overlay);
        let down = motion::fold(div().absolute().right_0().top(px(-44.)), "jump-in", up, |e, v| e.opacity(v).mt(px(10. * (1. - v))));
        let jump = up.then(|| row().id("jump").control("Scroll to the latest message").size(px(34.)).justify_center().rounded_full().bg(ground).shadow_md().cursor_pointer().hover(move |s| s.bg(over)).child(icon("arrow-down", 17., th.text)).on_click(cx.listener(|s, _, _, cx| { s.jump += 1; s.scroller.update(cx, |s, cx| s.scroll_to_end(cx)); cx.notify(); })));
        let down = down.map_element(move |e| e.children(jump)); let list_of = self.at_sign.is_some().then(|| div().absolute().left_0().right_0().bottom_full().pb(px(8.)).child(self.mention.clone())); let web = links(&self.input.read(cx).value());
        let stop = self.store.clone(); let agent = self.agent.clone();
        let send = row().id("send").control("Send").size(px(40.)).rounded_full().justify_center().cursor_pointer().on_click(cx.listener(|s, _, w, cx| s.submit(w, cx)))
            .with_spring("send-on", SpringAnimation::new(motion::spring(cx)).to(if has { 1f32 } else { 0f32 }), { let (on, off) = (th.primary, transparent_black()); move |e, v| e.bg(if v > 0.5 { on } else { off }).opacity(0.55 + 0.45 * v.clamp(0., 1.)).pb(px(2. * v)) }).map_element(move |e| e.child(icon("send", 17., if has { th.on_primary } else { th.text_2 })));
        let hear = self.voice.mic.as_ref().map(|m| m.ear.clone()); let wave = (speaking == Phase::On || self.voice.wave.borrow().visible()).then(|| motion::pixel_wave("wave-light", self.voice.wave.clone(), t(cx).shape.lg, move || hear.as_ref().map(|e| e.lock().map(|e| (e.level, e.tones())).unwrap_or_default())));
        let (hover, on_bg) = (t(cx).hover, t(cx).selected); let tone = if speaking == Phase::Off { t(cx).text_2 } else { t(cx).text };
        let mic = row().id("mic").control(if speaking == Phase::Off { "Speak a message" } else { "Stop listening" }).size(px(40.)).flex_none().justify_center().rounded_full().cursor_pointer().when(speaking != Phase::Off, |d| d.bg(on_bg)).when(speaking == Phase::Off, |d| d.soft(hover)).child(icon("mic", 17., tone)).on_click(cx.listener(|s, _, w, cx| s.listen(w, cx)));
        // While it listens, a soft ring swells round the button.
        let mic = if speaking == Phase::On { let ring = t(cx).text; mic.with_animation("mic-ring", Animation::new(Duration::from_millis(1600)).repeat().with_max_fps(60.), move |e, v| { let k = 0.5 - 0.5 * (v * std::f32::consts::TAU).cos(); e.shadow(vec![BoxShadow { color: ring.opacity(0.16 * k), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(6. * k), inset: false }]) }).into_any_element() } else { mic.into_any_element() };
        let th = t(cx); let empty_line = px(th.shape.lg);
        // Something is dragged over the window: the message box grows into a place to let it go, and opens up more under the hand.
        let held = cx.has_active_drag(); let (aim, over, words) = match &self.drop { Some(d) => (if !held { 0f32 } else if d.over { 2. } else { 1. }, held && d.over, Some(d.clone())), None => (0., false, None) };
        let (low, high, ink, quiet) = (th.line_strong, th.text, th.text, th.text_2);
        let hint = div().absolute().overflow_hidden().rounded(empty_line).border_1().bg(th.overlay).flex().items_center().justify_center().with_spring("drop-in", SpringAnimation::new(SpringConfig::new(340., 26., 1.)).to(aim).from(0f32), move |e, v| { let (a, b) = (v.clamp(0., 1.), (v - 1.).clamp(0., 1.3)); e.top(px(-22. * a - 12. * b)).left(px(-6. * b)).right(px(-6. * b)).bottom(px(-5. * b)).opacity(a).border_color(if b > 0.4 { high.opacity(0.75) } else { low }).shadow(vec![BoxShadow { color: high.opacity(0.10 * b.min(1.)), offset: point(px(0.), px(0.)), blur_radius: px(18.), spread_radius: px(5. * b), inset: false }]) })
            .map_element(move |e| e.children(words.map(|d| {
                let sign = div().child(icon(if d.dir { "folder-down" } else if d.mention { "file-plus" } else { "paperclip" }, 22., ink));
                let sign = if held { sign.with_animation(("drop-bob", over as usize), Animation::new(Duration::from_millis(if over { 700 } else { 1500 })).repeat(), move |e, v| e.relative().top(px(if over { -4. } else { -2.5 } * (v * std::f32::consts::TAU).sin()))).into_any_element() } else { sign.into_any_element() };
                row().gap(px(14.)).child(sign).child(col().gap(px(2.)).min_w_0().child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(ink).child(if over { "Let go to add it" } else if d.mention { "Drop it here to mention it" } else { "Drop files to attach" })).child(div().max_w(px(340.)).truncate().text_size(px(12.5)).text_color(quiet).child(d.name)))
            })));
        col().id("chat").size_full().min_h_0()
            .on_drag_move(cx.listener(|s, e: &DragMoveEvent<super::files::Held>, _, cx| { let p = e.drag(cx).0.clone(); let dir = p.ends_with('/'); s.dragged(Drop { name: p, dir, mention: true, over: e.bounds.contains(&e.event.position) }, cx); }))
            .on_drag_move(cx.listener(|s, e: &DragMoveEvent<ExternalPaths>, _, cx| { let l = e.drag(cx).paths(); let name = match l { [p] => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), l => format!("{} files", l.len()) }; s.dragged(Drop { name, dir: false, mention: false, over: e.bounds.contains(&e.event.position) }, cx); })).capture_action(cx.listener(|s, _: &input::MoveDown, _, cx| s.keys("down", cx))).capture_action(cx.listener(|s, _: &input::MoveUp, _, cx| s.keys("up", cx))).capture_action(cx.listener(|s, e: &input::Enter, _, cx| if !e.shift { s.keys("take", cx) })).capture_action(cx.listener(|s, _: &input::IndentInline, _, cx| s.keys("take", cx))).capture_action(cx.listener(|s, _: &input::Escape, _, cx| s.keys("close", cx))).capture_action(cx.listener(|s, _: &input::Paste, w, cx| s.paste(w, cx))).on_drop(cx.listener(|s, p: &ExternalPaths, w, cx| s.add_files(p.paths().to_vec(), w, cx))).on_drop(cx.listener(|s, h: &super::files::Held, w, cx| { let add = format!("@{} ", h.0); s.input.update(cx, |i, cx| { let v = i.value().to_string(); let at = i.cursor().min(v.len()); let gap = if at > 0 && !v[..at].ends_with(char::is_whitespace) { " " } else { "" }; i.set_value(format!("{}{gap}{add}{}", &v[..at], &v[at..]), w, cx); let c = at + gap.len() + add.len(); i.set_selected_range(c..c, cx); i.focus(w, cx); }); cx.notify(); })).child(div().flex_1().min_h_0().pt(px(6.)).child(list)).child(
            div().px(px(24.)).pb(px(16.)).pt(px(4.)).child(col().relative().bg(th.raised).rounded(empty_line).pt(px(12.)).pb(px(10.)).pl(px(18.)).pr(px(12.)).gap(px(8.)).border_1().border_color(if focused { th.line_strong } else { th.raised }).when_some(wave, |d, w| d.child(w)).child(down).children(list_of)
                .when(!self.files.is_empty(), |d| d.child(row().flex_wrap().items_end().gap(px(6.)).children(self.strip.clone()).children(self.files.iter().enumerate().filter(|(_, p)| !picture_file(p)).map(|(i, p)| motion::rise(row().id(("file", i)).control("Remove file").gap(px(7.)).h(px(30.)).px(px(10.)).rounded(px(th.shape.sm)).bg(th.selected).cursor_pointer().text_size(px(12.5)).child(icon("file", 13., th.text_2)).child(div().max_w(px(160.)).truncate().child(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())).child(icon("x", 12., th.text_3)).on_click(cx.listener(move |s, _, _, cx| { s.files.remove(i); cx.notify(); })), ("file-in", i), 8., 30 * i as u64, cx)))))
                .when(!web.is_empty(), |d| d.child(row().flex_wrap().gap(px(6.)).children(web.into_iter().enumerate().map(|(i, u)| { let l = th.line_strong; let f = th.focus; motion::rise(row().id(("link", i)).control(u.clone()).gap(px(6.)).h(px(26.)).max_w(px(280.)).px(px(9.)).rounded(px(th.shape.sm)).border_1().border_color(l).cursor_pointer().text_size(px(13.)).text_color(th.focus).hover(move |s| s.border_color(f)).child(icon("link", 13., th.focus)).child(div().min_w_0().truncate().child(link_label(&u))).on_click(move |_, _, cx| cx.open_url(&u)), ("link-in", i), 6., 0, cx) }))))
                .child(div().ml(px(-10.)).text_size(px(14.)).child(Textarea::new(&self.input).appearance(false).bordered(false)))
                .child(row().gap(px(6.)).ml(px(-8.)).child(round("attach", "paperclip", "Attach files", cx).on_click(cx.listener(|s, _, w, cx| s.attach(w, cx)))).child(row().id("recipient").control("Recipient").gap(px(5.)).h(px(30.)).px(px(12.)).rounded_full().bg(th.surface).cursor_pointer().soft(th.hover).text_size(px(13.)).child(div().text_color(th.text_3).child(crate::lang::literal("To"))).child(div().font_weight(FontWeight::MEDIUM).child(self.agent.clone())).child(div().pl(px(5.)).child(icon("chevron-down", 11., th.text_3))).on_click(cx.listener(|_, e: &ClickEvent, _, cx| cx.emit(Recipients(e.position())))))
                    .child(div().flex_1().min_w_0().truncate().text_right().text_size(px(12.)).text_color(th.text_3).when(speaking == Phase::Off, |d| d.child(crate::lang::literal("Enter to send · Shift Enter for new line"))))
                    .when(live, |d| d.child(motion::slide(row().id("stop").control("Stop").gap(px(6.)).h(px(32.)).px(px(12.)).rounded_full().bg(th.selected).cursor_pointer().text_size(px(12.5)).hover(|s| s.bg(th.line_strong)).child(icon("stop", 13., th.text)).child(tr("Stop")).on_click(move |_, _, cx| { let a = agent.clone(); stop.update(cx, |s, cx| s.act("agent:interrupt", serde_json::json!([a]), cx)); }), "stop-in", 12., 0, cx)))
 .child(mic).child(send)).when_some(store_since, |d, at| d.child(motion::snake("chat", !cx.has_active_drag(), th.shape.lg, at))).child(hint)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn an_answer_is_cut_without_losing_a_letter() {
        for t in ["", "Evet.", "Şu an **üç** işim var:\n\n- biri ğüşıöç\n- 👩‍🚀 diğeri", &"uzun bir cevap ".repeat(900)] { let b = bites(t); assert_eq!(b.concat(), t); assert!(b.len() <= 60, "{} pieces", b.len()); }
    }
    #[::core::prelude::v1::test] fn files_travel_as_paths() { let f = [std::path::PathBuf::from("a b.png")]; assert_eq!(with_files("Bak", &f), "Bak\n\nAttachments (open these files):\n- a b.png"); assert_eq!(with_files("", &f), "Attachments (open these files):\n- a b.png"); assert_eq!(with_files("x", &[]), "x"); }
    #[::core::prelude::v1::test] fn a_message_from_the_phone_loses_its_mark() { assert_eq!(came_from("[via Telegram @x] selam"), (Some("telegram"), "selam")); assert_eq!(came_from("[via Mobile] a"), (Some("mobile"), "a")); assert_eq!(came_from("düz"), (None, "düz")); }
    #[::core::prelude::v1::test] fn links_are_found_where_they_stand() { let t = "şu (https://x.y/ç), \"http://a.bc\" https://"; assert_eq!(link_spots(t).into_iter().map(|r| &t[r]).collect::<Vec<_>>(), ["https://x.y/ç", "http://a.bc"]); }
    #[::core::prelude::v1::test] fn links_in_the_box_become_chips() { assert_eq!(links("bak https://a.b/c, ve (https://x.y) https://a.b/c"), ["https://a.b/c", "https://x.y"]); assert_eq!(link_label("https://www.a.b/c/?q"), "a.b/c"); }
    #[::core::prelude::v1::test] fn only_traffic_between_agents_folds() { let l = "a".repeat(300); assert!(folds("boss", "p4", &l) && !folds("boss", "you", &l) && !folds("you", "boss", &l) && !folds("boss", "p4", "kısa")); }
}
