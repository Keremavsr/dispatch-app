//! Bellyflop: computer use for any model. It reads the screen as a short numbered list
//! of elements instead of screenshots, reports only what changed after each action, and
//! moves a visible pointer you can take back at any moment.

#[cfg_attr(target_os = "macos", path = "mac/cursor.rs")] mod cursor;
mod goggles;
#[cfg_attr(target_os = "macos", path = "mac/input.rs")] mod input;
#[cfg_attr(target_os = "macos", path = "mac/ocr.rs")] mod ocr;
#[cfg_attr(target_os = "macos", path = "mac/overlay.rs")] mod overlay;
mod plat;
mod settings;
#[cfg_attr(target_os = "macos", path = "mac/uia.rs")] mod uia;
#[cfg_attr(target_os = "macos", path = "mac/win.rs")] mod win;
#[cfg(target_os = "macos")] mod mac;

use std::io::{BufRead, Write};
use std::sync::atomic::Ordering;
use std::thread::sleep;
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{Value, json};
use plat::{HWND, POINT, RECT};

use uia::{Res, Snapshot, Uia};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const INSTRUCTIONS: &str = "Bellyflop controls this Windows computer for the user. It shows the screen as a numbered list of elements (buttons, fields, menu items, list items) read from Windows itself, not as pictures, so it is exact and cheap.\n\
How to work:\n\
1. Call look first. Act on elements by their [number] with click, type, scroll. Numbers stay the same for the same element between calls.\n\
2. Every action answers with only what changed: '+' new, '-' gone, '~' changed, or '(no visible change)'. Read it to confirm the action worked before the next step. If a new window came to the front you get its full list.\n\
3. Prefer the fastest sure path: open apps with open, use keyboard shortcuts with key (ctrl+s, ctrl+l, alt+f4, win+r), type into fields with type. The keyboard is often one step where clicking is many: type '37*23=' into Calculator instead of clicking each key.\n\
4. When you already know the next few steps, send them in one do call (click 5, type into 9, press enter): one answer for all of them, much faster. Look again only when you need to see the result.\n\
5. To reach something that is not on screen (further down a page, deep in a long list), call look with find: 'its words', then click its number: Bellyflop scrolls to it. No need to scroll and look again and again.\n\
6. Use see only when the list lacks what you need (a canvas, a game, an image, unlabeled icons), with a precise question. Crop it to an element with id when you can.\n\
7. Before anything that cannot be undone or that reaches other people (deleting files, sending messages or email, buying, submitting forms, changing account or security settings), ask the user first.\n\
8. If a call answers PAUSED, the user used the mouse or keyboard and has let go: call look, check, and carry on. If it answers STOPPED, the user pressed Esc: stop and wait for the user. Do not repeat the action.\n\
Elements shown as '(no label)' have no name; call see with their id if you need to know what they are.\n\
When the user set Bellyflop to use a helper agent, call task with the whole job in one message instead (what to do and what to report back); a cheaper model does the steps and answers with the result.";

struct Shot { area: RECT, w: u32, h: u32 }

struct Agent {
    uia: Uia,
    last: Option<Snapshot>,
    wins: Vec<(HWND,u32)>,
    target: Option<(HWND,u32)>,
    shot: Option<Shot>,
    /// look with all: true lists a browser's tabs and toolbars too
    all: bool,
    /// elements found with look find (often off screen), so they can be clicked by number
    found: std::collections::HashMap<u32, uia::Node>,
    goggles: goggles::Finder,
}

fn label_of(line: &str) -> String {
    // 'button "Save" focused' -> 'Save', else the kind
    if let Some(a) = line.find('"') {
        if let Some(b) = line[a + 1..].find('"') { return line[a + 1..a + 1 + b].to_string(); }
    }
    line.split_whitespace().next().unwrap_or("element").to_string()
}

fn short(s: &str, n: usize) -> String { if s.chars().count() > n { format!("{}…", s.chars().take(n).collect::<String>()) } else { s.to_string() } }

/// The front-most open window that belongs to what `open` was asked for ("notepad", "calc", a path).
fn matching_window(app: &str) -> Option<HWND> {
    let stem = app.rsplit(['\\', '/']).next().unwrap_or(app).to_lowercase();
    let stem = stem.strip_suffix(".exe").unwrap_or(&stem).to_string();
    let alias = match stem.as_str() { "calc" => "calculator", "mspaint" => "paint", "explorer" => "file explorer", "control" => "control panel", s => s };
    win::listed().into_iter().find(|h| {
        let exe = win::exe(*h).to_lowercase();
        let title = win::title(*h).to_lowercase();
        exe.trim_end_matches(".exe") == stem || title.contains(&stem) || title.contains(alias)
    })
}

/// Below this many elements a window draws its own interface and the list cannot show what happens in it.
const BLIND: usize = 15;
const BLIND_NOTE: &str = "(this window draws its own interface: only its text is read (ocr), so a change without text (an icon, a highlight, a 3D view) does not show here; check with see when it matters)";
const BLIND_FIRST: &str = "Note: this app draws its own interface, so Windows lists almost nothing. Items marked ocr were read from its picture (text only): click them by number like any other. Icons without text are not listed: use see for those (it gives x,y).";

const GOGGLES_NOTE: &str = "(this window draws its own interface: its controls and text are read from the picture, so a highlight or a change in a 3D view or canvas does not show here; check with see when it matters)";
const GOGGLES_FIRST: &str = "Note: this app draws its own interface. Its controls were found in its picture by a small model and named by the text on them, so a few can be wrong or missing. Click any of them by number. Those without a label show their place in the window (x,y): call see with an id to learn what one is.";

/// Browsers whose page Windows lists in full: Bellyflop shows only the page there.
fn is_browser(exe: &str) -> bool {
    matches!(exe.to_ascii_lowercase().as_str(), "chrome.exe" | "msedge.exe" | "brave.exe" | "vivaldi.exe" | "opera.exe" | "firefox.exe" | "arc.exe")
}

fn center(r: &RECT) -> POINT { POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 } }

impl Agent {
    fn new() -> Res<Self> { Ok(Agent { uia: Uia::new()?, last: None, wins: vec![], target: None, shot: None, all: false, found: std::collections::HashMap::new(), goggles: goggles::Finder::default() }) }

    fn select_target(&mut self, h: HWND) {
        let id = (h, win::pid(h));
        if self.target != Some(id) {
            self.last = None;
            self.shot = None;
            self.found.clear();
            self.target = Some(id);
        }
    }
    fn check_target(&self) -> Res<()> {
        if let Some((h,pid)) = self.target {
            if pid == 0 || win::pid(h) != pid {
                return Err("TARGET_CLOSED: the selected window closed. No other window was read. Call windows to select a new target.".into());
            }
            if win::foreground() != h {
                return Err("TARGET_CHANGED: focus moved. Check windows and focus the intended window before continuing.".into());
            }
        }
        Ok(())
    }

    /// Reads the screen. With a baseline of the same window, answers with the changes.
    fn observe(&mut self, full: bool, settle: bool) -> Res<String> {
        if settle { sleep(Duration::from_millis(350)); }
        let mut retry = settle;
        let mut waited = false;
        loop {
            let fg = win::foreground();
            self.check_target()?;
            // a window in front but parked off every monitor (a link opened in a hidden browser window): show it
            if win::off_screen(fg) && win::bring_on_screen(fg) { sleep(Duration::from_millis(400)); }
            let roots = win::roots();
            self.uia.browser = !self.all && is_browser(&win::exe(fg));
            if roots.is_empty() { self.last = None; return Ok("No window is in front (desktop).".into()); }
            let mut snap = self.uia.snapshot(&roots, win::header(fg))?;
            self.check_target()?;
            if settle && self.uia.browser {
                // a page keeps changing while it loads: wait until two reads agree (at most ~3 s)
                let t0 = Instant::now();
                while t0.elapsed() < Duration::from_millis(2500) {
                    sleep(Duration::from_millis(300));
                    self.check_target()?;
                    let again = self.uia.snapshot(&win::roots(), win::header(win::foreground()))?;
                    let same = again.nodes.len() == snap.nodes.len() && again.header == snap.header;
                    snap = again;
                    if same { break; }
                }
            }
            if snap.nodes.len() < 8 && !waited && win::class(fg).starts_with("Chrome_WidgetWin") {
                // Chromium and Electron switch accessibility on after the first read
                waited = true;
                sleep(Duration::from_millis(450));
                continue;
            }
            let mut seen = false;
            if !self.uia.browser && snap.nodes.len() < BLIND {
                // the app draws itself: read its text from the picture (free, offline, a fraction of a second)
                let vs = win::virtual_screen();
                let r = win::rect(fg);
                let area = RECT { left: r.left.max(vs.left), top: r.top.max(vs.top), right: r.right.min(vs.right), bottom: r.bottom.min(vs.bottom) };
                let t0 = Instant::now();
                let shot = win::grab(area);
                // goggles, when the user turned it on: where the controls are (the text alone misses every icon)
                let mode = settings::get().goggles;
                let controls = match &shot {
                    Ok((px, w, h)) if mode != settings::Goggles::Off => {
                        let r = self.goggles.find(px, *w, *h, mode);
                        if let Ok(f) = &r { settings::log(&format!("goggles {w}x{h} on the {}: {} boxes in {} ms", if self.goggles.on_gpu() { "graphics card" } else { "processor" }, f.len(), t0.elapsed().as_millis())); }
                        Some(r)
                    }
                    _ => { self.goggles.rest(); None }
                };
                let t0 = Instant::now();
                let mut items = shot.map(|(px, w, h)| ocr::read(px, w, h, area)).unwrap_or_default();
                let all = items.len();
                // text of another window lying over this one is not this window's
                items.retain(|i| win::shows(fg, center(&i.rect)));
                settings::log(&format!("ocr {}x{}: {} items ({} under other windows) in {} ms", area.right - area.left, area.bottom - area.top, items.len(), all - items.len(), t0.elapsed().as_millis()));
                match controls {
                    Some(Ok(found)) => {
                        let (mut controls, texts) = goggles::label(found, area, items);
                        controls.retain(|c| win::shows(fg, center(&c.rect)));
                        let old = self.last.as_ref().filter(|o| o.hwnd == snap.hwnd);
                        self.uia.add_controls(&mut snap, old, controls, texts);
                        seen = true;
                    }
                    other => {
                        self.uia.add_text(&mut snap, items.into_iter().map(|i| (i.text, i.rect)).collect());
                        if let Some(Err(e)) = other { snap.notes.push(format!("(goggles is on but did not run: {e})")); }
                    }
                }
            }
            let same = !full && self.last.as_ref().map(|o| o.hwnd == snap.hwnd).unwrap_or(false);
            let text = if same {
                let old = self.last.as_ref().unwrap();
                self.uia.rematch(old, &mut snap);
                match uia::diff(old, &snap) {
                    Some(d) if d.starts_with("(no visible change)") && retry => {
                        // slow apps: give it a moment before saying nothing happened
                        retry = false;
                        sleep(Duration::from_millis(700));
                        continue;
                    }
                    // A window that shows Windows almost nothing (Blender, games, canvases) cannot report changes in a
                    // list: saying 'no visible change' there made agents think their typing failed.
                    Some(d) if d.starts_with("(no visible change)") && (snap.drawn || snap.nodes.len() < BLIND) => format!("{}\n{}", snap.header, if seen { GOGGLES_NOTE } else { BLIND_NOTE }),
                    Some(d) => format!("{}\n{}", snap.header, d),
                    None => format!("Most of the window changed. Current list:\n{}", snap.render()),
                }
            } else if !full && self.last.is_some() {
                format!("A different window is in front now:\n{}", snap.render())
            } else {
                let mut t = snap.render();
                if snap.drawn || snap.nodes.len() < BLIND { t.push_str("\n"); t.push_str(if seen { GOGGLES_FIRST } else { BLIND_FIRST }); }
                t
            };
            self.check_target()?;
            self.last = Some(snap);
            return Ok(text);
        }
    }

    /// Runs a step with the overlay on, stops cleanly if the user takes over.
    fn act(&mut self, status: &str, f: impl FnOnce(&mut Self) -> Result<Result<(), input::Stopped>, String>) -> Res<String> {
        // The user touching the mouse or keyboard pauses Bellyflop, it does not end the job: it waits until they let go,
        // then carries on. Only Esc ends the job.
        if overlay::CLOSED.swap(false, Ordering::SeqCst) {
            settings::log(&format!("stopped before \"{status}\": the user closed the pill"));
            return Ok("STOPPED: the user closed Bellyflop's bar to end this job. Stop now, tell the user, and wait for new instructions.".into());
        }
        let st = settings::get();
        overlay::TOUCH.store(st.touch, Ordering::SeqCst);
        overlay::TALK.store(st.talk_key, Ordering::SeqCst);
        if settings::get().touch == 0 { if let Some(r) = self.hands_off(status) { return Ok(r); } }
        // one step at a time across every agent using this computer
        let Some(_screen) = settings::lock_screen(Duration::from_secs(25)) else {
            settings::log(&format!("busy before \"{status}\": another Bellyflop held the screen for 25 s"));
            return Ok("BUSY: another agent is using this computer right now. Wait a little and try again, or tell the user.".into());
        };
        self.check_target()?;
        settings::claim_screen();
        input::TOOK_OVER.store(false, Ordering::SeqCst);
        overlay::ESC.store(false, Ordering::SeqCst);
        if let Ok(mut g) = overlay::TOOK_OVER_WHY.lock() { *g = None; }
        overlay::ACTING.store(true, Ordering::SeqCst);
        overlay::status(status);
        let r = f(self);
        overlay::ACTING.store(false, Ordering::SeqCst);
        let interrupted = input::TOOK_OVER.swap(false, Ordering::SeqCst) || matches!(r, Ok(Err(_)));
        if overlay::ESC.swap(false, Ordering::SeqCst) {
            settings::log(&format!("stopped during \"{status}\": Esc"));
            overlay::stopped();
            return Ok("STOPPED: the user pressed Esc. Stop now, tell the user, and wait for new instructions.".into());
        }
        if interrupted && settings::get().touch == 2 {
            let why = overlay::TOOK_OVER_WHY.lock().ok().and_then(|mut g| g.take()).unwrap_or_default();
            settings::log(&format!("stopped during \"{status}\": {why}"));
            overlay::stopped();
            return Ok("STOPPED: the user took over the mouse or keyboard. Stop now, tell the user, and wait for new instructions.".into());
        }
        if interrupted {
            let why = overlay::TOOK_OVER_WHY.lock().ok().and_then(|mut g| g.take()).unwrap_or_default();
            settings::log(&format!("paused during \"{status}\": {why}"));
            drop(_screen);
            if let Some(r) = self.hands_off(status) { return Ok(r); }
            overlay::clear_target();
            return Ok(format!("PAUSED: the user used the mouse or keyboard during this step, so it may not have finished. Bellyflop waited until they let go. This is not a stop: call look, check where things are, and carry on with the task.\n{}", self.observe(true, false)?));
        }
        let _ = r?;
        sleep(Duration::from_millis(120));
        overlay::clear_target();
        self.observe(false, true)
    }

    /// Waits while the user is using the mouse or keyboard (paused, shown on screen). None: go on. Some: the answer
    /// to give the agent instead (Esc, or a whole minute of the user working).
    fn hands_off(&mut self, status: &str) -> Option<String> {
        let idle = || input::now_ms().saturating_sub(input::LAST_USER_INPUT.load(Ordering::SeqCst)) >= 1500;
        if idle() { return None; }
        overlay::ESC.store(false, Ordering::SeqCst);
        overlay::WAITING.store(true, Ordering::SeqCst);
        overlay::status("Paused while you use the computer · Esc stops");
        let t = Instant::now();
        let out = loop {
            if overlay::ESC.swap(false, Ordering::SeqCst) {
                settings::log(&format!("stopped while waiting to \"{status}\": Esc"));
                overlay::WAITING.store(false, Ordering::SeqCst);
                overlay::stopped();
                break Some("STOPPED: the user pressed Esc. Stop now, tell the user, and wait for new instructions.".into());
            }
            if idle() { break None; }
            if t.elapsed() > Duration::from_secs(60) {
                settings::log(&format!("busy before \"{status}\": the user kept working for a minute"));
                break Some("BUSY: the user has been using the mouse and keyboard for a minute. Ask the user whether to go on.".into());
            }
            sleep(Duration::from_millis(100));
        };
        overlay::WAITING.store(false, Ordering::SeqCst);
        if out.is_none() { overlay::status(status); }
        out
    }

    /// An element from the last list, or one found with look find.
    fn node(&self, id: u32) -> Option<&uia::Node> {
        self.last.as_ref().and_then(|s| s.get(id)).or_else(|| self.found.get(&id))
    }

    fn node_rect(&mut self, id: u32) -> Res<(RECT, String)> {
        if self.last.is_none() && self.found.is_empty() { return Err("Call look first.".into()); }
        let node = self.node(id).cloned().ok_or_else(|| format!("There is no [{id}] in the current list. Call look to see the screen again."))?;
        if node.ocr { return Ok((node.rect, node.line.clone())); }
        let mut rect = self.uia.current_rect(&node.elem).ok_or_else(|| format!("[{id}] is no longer on screen. Call look."))?;
        // further down a page or a long list: let the app scroll it into view, like a person would
        let w = win::rect(win::foreground());
        let outside = rect.bottom <= w.top || rect.top >= w.bottom || rect.right <= w.left || rect.left >= w.right;
        if (outside || self.uia.offscreen(&node.elem)) && self.uia.scroll_into_view(&node.elem) {
            overlay::status(&format!("Scrolling to “{}”", short(&label_of(&node.line), 40)));
            sleep(Duration::from_millis(450));
            rect = self.uia.current_rect(&node.elem).ok_or_else(|| format!("[{id}] is no longer on screen. Call look."))?;
        }
        Ok((rect, node.line.clone()))
    }

    /// look with find: what matches the words anywhere in the window, on screen or not.
    fn find(&mut self, q: &str) -> Res<Value> {
        let q = q.trim().to_lowercase();
        if q.is_empty() { return Err("find needs words to look for".into()); }
        let fg = win::foreground();
        let roots = win::roots();
        if roots.is_empty() { return Ok(text("No window is in front (desktop).".into())); }
        self.uia.browser = is_browser(&win::exe(fg));
        self.uia.find = Some(q.clone());
        let mut snap = self.uia.snapshot(&roots, win::header(fg));
        // Chromium and Electron switch accessibility on only after the first read: a page can look empty once
        if matches!(&snap, Ok(sn) if sn.nodes.is_empty()) && win::class(fg).starts_with("Chrome_WidgetWin") {
            sleep(Duration::from_millis(600));
            snap = self.uia.snapshot(&roots, win::header(fg));
        }
        self.uia.find = None;
        let snap = snap?;
        if snap.nodes.is_empty() {
            return Ok(text(format!("{}\nNothing in this window matches \"{q}\". Try other words, or look to see the screen.", snap.header)));
        }
        let mut s = format!("{}\nMatches for \"{q}\" (click by number; off-screen ones are scrolled into view first):\n", snap.header);
        for n in &snap.nodes {
            s.push_str(&format!("[{}] {}\n", n.id, n.line));
            self.found.insert(n.id, n.clone());
        }
        if snap.nodes.len() >= 40 { s.push_str("(more matches: use more exact words)\n"); }
        Ok(text(s))
    }

    /// A point inside the element that really lands on it (not on something covering it).
    fn aim(&mut self, id: u32, rect: RECT) -> Res<POINT> {
        let vs = win::virtual_screen();
        let r = RECT { left: rect.left.max(vs.left), top: rect.top.max(vs.top), right: rect.right.min(vs.right), bottom: rect.bottom.min(vs.bottom) };
        if r.right <= r.left || r.bottom <= r.top { return Err(format!("[{id}] is outside the screen. Scroll to it first.")); }
        let c = center(&r);
        let candidates = [c, POINT { x: r.left + ((r.right - r.left) / 5).min(14), y: c.y }, POINT { x: c.x, y: r.top + (r.bottom - r.top) / 3 }];
        let node = self.last.as_ref().and_then(|s| s.get(id)).or_else(|| self.found.get(&id)).ok_or("gone")?;
        // text read from the picture has no element of its own to test against
        if node.ocr { return Ok(c); }
        let mut blocker = String::new();
        for p in candidates {
            match self.uia.hits(node, p) {
                Ok(None) | Err(_) => return Ok(p),
                Ok(Some(other)) => blocker = other,
            }
        }
        Err(format!("[{id}] is covered by {blocker}. Close or move that first, then try again."))
    }

    fn click(&mut self, args: &Value) -> Res<Value> {
        let button = match args["button"].as_str().unwrap_or("left") { "right" => input::Button::Right, "middle" => input::Button::Middle, _ => input::Button::Left };
        let double = args["double"].as_bool().unwrap_or(false);
        let verb = match (button, double) { (input::Button::Right, _) => "Right-clicking", (_, true) => "Double-clicking", _ => "Clicking" };
        let (pt, rect, name) = if let Some(id) = args["id"].as_u64() {
            let (rect, line) = self.node_rect(id as u32)?;
            let pt = self.aim(id as u32, rect)?;
            (pt, Some(rect), label_of(&line))
        } else if let (Some(x), Some(y)) = (args["x"].as_f64(), args["y"].as_f64()) {
            let s = self.shot.as_ref().ok_or("x and y are pixels of the last screenshot; take one first, or use an element id.")?;
            let sx = s.area.left + (x * (s.area.right - s.area.left) as f64 / s.w as f64).round() as i32;
            let sy = s.area.top + (y * (s.area.bottom - s.area.top) as f64 / s.h as f64).round() as i32;
            (POINT { x: sx, y: sy }, None, format!("{x:.0},{y:.0}"))
        } else {
            return Err("Give id, or x and y from the last screenshot.".into());
        };
        let label = format!("{verb} “{}”", short(&name, 48));
        let out = self.act(&label, |_| {
            if let Some(r) = rect { overlay::target(r, &label); }
            Ok(input::glide(pt.x, pt.y).and_then(|_| { overlay::ring(pt); demo_shot(&label); input::click_at(pt, button, double) }))
        })?;
        Ok(text(out))
    }

    fn type_(&mut self, args: &Value) -> Res<Value> {
        let t = args["text"].as_str().ok_or("text is required")?.to_string();
        let clear = args["clear"].as_bool().unwrap_or(false);
        let enter = args["enter"].as_bool().unwrap_or(false);
        let target = match args["id"].as_u64() {
            Some(id) => { let (rect, line) = self.node_rect(id as u32)?; let pt = self.aim(id as u32, rect)?; Some((rect, pt, label_of(&line))) }
            None => None,
        };
        let label = match &target { Some((_, _, n)) => format!("Typing into “{}”", short(n, 40)), None => format!("Typing “{}”", short(&t, 40)) };
        let at = match (args["x"].as_f64(), args["y"].as_f64(), self.shot.as_ref()) {
            (Some(x), Some(y), Some(s)) => Some(POINT { x: s.area.left + (x * (s.area.right - s.area.left) as f64 / s.w as f64).round() as i32,
                                                        y: s.area.top + (y * (s.area.bottom - s.area.top) as f64 / s.h as f64).round() as i32 }),
            _ => None,
        };
        let out = self.act(&label, |_| {
            let mut step = Ok(());
            if let Some((r, pt, _)) = target {
                overlay::target(r, &label);
                step = input::glide(pt.x, pt.y).and_then(|_| { overlay::ring(pt); demo_shot(&label); input::click_at(pt, input::Button::Left, false) });
                sleep(Duration::from_millis(120));
            }
            if step.is_ok() && clear {
                step = input::combo(input::SELECT_ALL).and_then(|_| input::combo(input::DELETE));
            }
            // no field given: like key, the text goes over the window in front (apps such as Blender type into the
            // panel under the mouse)
            let away = target.is_none() && input::ghost();
            let write = || { input::type_text(&t)?; if enter { sleep(Duration::from_millis(80)); input::combo(input::ENTER)?; } Ok(()) };
            if step.is_ok() { step = if away { input::visit_slow(at.unwrap_or_else(|| center(&win::rect(win::foreground()))), write) } else { write() }; }
            Ok(step)
        })?;
        if out.starts_with("STOPPED") || out.starts_with("BUSY") { return Ok(text(out)); }
        // check that every character arrived; fix the field when it can be written directly
        let mut note = String::new();
        if let Some(id) = args["id"].as_u64() {
            let el = self.node(id as u32).filter(|n| !n.ocr).map(|n| n.elem.clone());
            if let Some(el) = el {
                if let Some(v) = self.uia.value(&el) {
                    let norm = |s: &str| s.split_whitespace().collect::<String>();
                    if !norm(&v).contains(&norm(&t)) {
                        if clear && self.uia.set_value(&el, &t) {
                            note = "\nNote: some typed characters did not arrive; the field was set to the exact text directly.".into();
                        } else {
                            note = format!("\nWarning: the field now shows \"{}\", which is not exactly what was typed. Check it.", short(&v, 200));
                        }
                    }
                }
            }
        }
        Ok(text(out + &note))
    }

    fn key(&mut self, args: &Value) -> Res<Value> {
        let keys = args["keys"].as_str().ok_or("keys is required, like ctrl+s or enter")?;
        let vks = input::parse_combo(keys)?;
        let n = args["repeat"].as_u64().unwrap_or(1).clamp(1, 50);
        let pretty: Vec<String> = keys.split('+').map(|k| { let mut c = k.trim().chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }).collect();
        let label = format!("Pressing {}{}", pretty.join("+"), if n > 1 { format!(" ×{n}") } else { String::new() });
        // Some apps (Blender, many games and editors) send a shortcut to the panel under the mouse, not to the
        // focused one. With Bellyflop's own pointer the real one may sit elsewhere, so it visits the spot for the
        // keys: x,y from the last screenshot, or else the middle of the window in front.
        let at = if let (Some(x), Some(y)) = (args["x"].as_f64(), args["y"].as_f64()) {
            let s = self.shot.as_ref().ok_or("x and y are pixels of the last screenshot; take one first.")?;
            Some(POINT { x: s.area.left + (x * (s.area.right - s.area.left) as f64 / s.w as f64).round() as i32,
                         y: s.area.top + (y * (s.area.bottom - s.area.top) as f64 / s.h as f64).round() as i32 })
        } else {
            // the middle of the window in front (the real pointer may sit over another panel of the same window)
            Some(center(&win::rect(win::foreground())))
        };
        let out = self.act(&label, |_| {
            let press = || { for _ in 0..n { input::combo(&vks)?; sleep(Duration::from_millis(60)); } Ok(()) };
            Ok(match at { Some(p) if input::ghost() => input::visit_slow(p, press), Some(p) => input::glide(p.x, p.y).and_then(|_| press()), None => press() })
        })?;
        Ok(text(out))
    }

    fn scroll(&mut self, args: &Value) -> Res<Value> {
        let dir = args["direction"].as_str().unwrap_or("down");
        let amount = args["amount"].as_i64().unwrap_or(5).clamp(1, 30) as i32;
        let (notches, horiz) = match dir { "up" => (amount, false), "left" => (-amount, true), "right" => (amount, true), _ => (-amount, false) };
        let (pt, rect, name) = match args["id"].as_u64() {
            Some(id) => { let (r, line) = self.node_rect(id as u32)?; (center(&r), Some(r), label_of(&line)) }
            None => (center(&win::rect(win::foreground())), None, "window".into()),
        };
        let label = format!("Scrolling {dir} in “{}”", short(&name, 40));
        let out = self.act(&label, |_| {
            if let Some(r) = rect { overlay::target(r, &label); }
            Ok(input::glide(pt.x, pt.y).and_then(|_| input::wheel_at(pt, notches, horiz)))
        })?;
        Ok(text(out))
    }

    fn drag(&mut self, args: &Value) -> Res<Value> {
        let from = args["from"].as_u64().ok_or("from (element id) is required")? as u32;
        let to = args["to"].as_u64().ok_or("to (element id) is required")? as u32;
        let (fr, fl) = self.node_rect(from)?;
        let (tr, tl) = self.node_rect(to)?;
        let (a, b) = (self.aim(from, fr)?, center(&tr));
        let label = format!("Dragging “{}” to “{}”", short(&label_of(&fl), 30), short(&label_of(&tl), 30));
        let out = self.act(&label, |_| {
            overlay::target(fr, &label);
            Ok(input::glide(a.x, a.y).and_then(|_| { overlay::target(tr, &label); input::drag(a, b) }))
        })?;
        Ok(text(out))
    }

    fn windows(&mut self) -> Res<Value> {
        self.wins = win::listed().into_iter().map(|h| (h,win::pid(h))).collect();
        let fg = win::foreground();
        let mut s = String::from("Open windows (front to back):\n");
        for (i, (h,_)) in self.wins.iter().enumerate() {
            s.push_str(&format!("[w{}] \"{}\" ({}){}{}\n", i + 1, short(&win::title(*h), 80), win::exe(*h), if *h == fg { " in front" } else { "" }, if win::off_screen(*h) { " (off screen: focus moves it onto the screen)" } else { "" }));
        }
        Ok(text(s))
    }

    fn focus(&mut self, args: &Value) -> Res<Value> {
        let q = args["window"].as_str().ok_or("window is required: w2 from windows, or part of its title or program name")?.trim().to_string();
        if q.is_empty() { return Err("Specify a window.".into()); }
        let h = if let Some(n) = q.strip_prefix('w').and_then(|n| n.parse::<usize>().ok()) {
            self.wins.get(n.wrapping_sub(1)).copied().filter(|(h,p)| *p!=0 && win::pid(*h)==*p).map(|(h,_)|h)
        } else {
            let l = q.to_lowercase();
            let mut candidates = win::listed().into_iter().filter(|h| win::title(*h).to_lowercase().contains(&l) || win::exe(*h).to_lowercase().contains(&l));
            let first = candidates.next();
            if candidates.next().is_some() { return Err("Multiple matching windows. Call windows and specify a unique w-number.".into()); }
            first
        }.ok_or_else(|| format!("No open window matches '{q}'. Call windows to see them."))?;
        let name = win::title(h);
        self.select_target(h);
        overlay::status(&format!("Switching to “{}”", short(&name, 40)));
        if !win::focus(h) { return Err(format!("Windows did not let me bring '{name}' to the front.")); }
        // a window parked off every monitor cannot be clicked, scrolled or seen: put it where it can
        let moved = win::off_screen(h) && win::bring_on_screen(h);
        sleep(Duration::from_millis(if moved { 450 } else { 250 }));
        let list = self.observe(true, false)?;
        Ok(text(if moved { format!("(This window was outside the screen; Bellyflop moved it onto the screen.)\n{list}") } else { list }))
    }

    fn open(&mut self, args: &Value) -> Res<Value> {
        let app = args["app"].as_str().ok_or("app is required: a program name, file, folder or URL")?.trim().to_string();
        let before = win::foreground();
        let label = format!("Opening “{}”", short(&app, 40));
        let shelled = win::shell_open(&app);
        let r = self.act(&label, |_| {
            if shelled { return Ok(Ok(())); }
            // not a known program name: search for it in Start, like a person would
            Ok(input::combo(input::SEARCH).and_then(|_| { sleep(Duration::from_millis(900)); input::type_text(&app) }).and_then(|_| { sleep(Duration::from_millis(1300)); input::combo(input::ENTER) }))
        })?;
        if r.starts_with("STOPPED") || r.starts_with("BUSY") { return Ok(text(r)); }
        let t = Instant::now();
        let mut nudged = false;
        while t.elapsed() < Duration::from_secs(8) {
            let fg = win::foreground();
            if fg != before && !fg.0.is_null() && !win::title(fg).is_empty() && !matches!(win::exe(fg).to_lowercase().as_str(), "searchhost.exe" | "startmenuexperiencehost.exe") { break; }
            // Windows often keeps an app that was already running in the background: bring its window forward
            if !nudged && t.elapsed() > Duration::from_millis(2500) {
                nudged = true;
                if let Some(h) = matching_window(&app) { win::focus(h); }
            }
            sleep(Duration::from_millis(150));
        }
        sleep(Duration::from_millis(700));
        self.select_target(win::foreground());
        Ok(text(self.observe(true, false)?))
    }

    fn read(&mut self, args: &Value) -> Res<Value> {
        let id = args["id"].as_u64().ok_or("id is required")? as u32;
        let node = self.node(id).ok_or_else(|| format!("There is no [{id}] in the current list. Call look first."))?;
        let max = args["max_chars"].as_u64().unwrap_or(6000).clamp(100, 50_000) as usize;
        let t = if node.ocr { label_of(&node.line) } else { self.uia.read(&node.elem, max) };
        Ok(text(if t.is_empty() { "(empty)".into() } else { t }))
    }

    fn see(&mut self, args: &Value) -> Res<Value> {
        let area = if let Some(id) = args["id"].as_u64() {
            let (r, _) = self.node_rect(id as u32)?;
            let pad = 24;
            RECT { left: r.left - pad, top: r.top - pad, right: r.right + pad, bottom: r.bottom + pad }
        } else if args["screen"].as_bool().unwrap_or(false) {
            win::virtual_screen()
        } else {
            win::rect(win::foreground())
        };
        let vs = win::virtual_screen();
        let area = RECT { left: area.left.max(vs.left), top: area.top.max(vs.top), right: area.right.min(vs.right), bottom: area.bottom.min(vs.bottom) };
        let s = settings::get();
        // Image models behind an API often shrink a big picture before they look, and then give x,y in the shrunk
        // picture, which land in the wrong place. A picture no wider than 768 is read as sent.
        let max = if args["id"].is_u64() { 640 } else if s.vision && !s.pictures_to_agent && s.vision_small { 768 } else { 1280 };
        let (png, w, h) = win::capture(area, max)?;
        self.shot = Some(Shot { area, w, h });
        let b64 = base64::engine::general_purpose::STANDARD.encode(png);
        let question = args["question"].as_str().unwrap_or("Describe what is on screen: the app, the main controls and any text that matters.");
        if s.vision && !s.pictures_to_agent {
            // the chosen image model looks; the agent only reads its answer
            overlay::status("Reading the screen with the image model");
            return match settings::see(&b64, question, w, h) {
                Ok(answer) => Ok(text(format!("{answer}\nThe picture was {w}x{h}. To click a spot named above, call click with that x and y."))),
                Err(e) => Err(format!("The image model could not read the screen: {e}")),
            };
        }
        Ok(json!({ "content": [
            { "type": "image", "data": b64, "mimeType": "image/png" },
            { "type": "text", "text": format!("Screenshot {w}x{h} (question: {question}). To click a spot in it, call click with x and y in this image's pixels.") }
        ]}))
    }

    /// Several steps in one call, so the model does not wait for an answer between steps it already knows. Ids are
    /// the ones from the list the model last read (an element keeps its number). Stops at the first step that fails or
    /// is stopped; answers once, with what changed since before the first step.
    fn batch(&mut self, args: &Value) -> Res<Value> {
        let steps = args["steps"].as_array().cloned().unwrap_or_default();
        if steps.is_empty() { return Err("do needs steps, e.g. [{\"tool\":\"click\",\"id\":5},{\"tool\":\"type\",\"id\":9,\"text\":\"hello\",\"enter\":true}]".into()); }
        if steps.len() > 15 { return Err("at most 15 steps in one do; split the rest into another call".into()); }
        let before = self.last.clone();
        let mut done: Vec<String> = vec![];
        for (i, st) in steps.iter().enumerate() {
            let name = st["tool"].as_str().unwrap_or("");
            if !matches!(name, "click" | "type" | "key" | "scroll" | "drag" | "focus" | "open" | "wait") {
                return Err(format!("step {}: '{name}' cannot be a step here (use click, type, key, scroll, drag, focus, open or wait); nothing was done", i + 1));
            }
            let mut brief = st.clone();
            if let Some(o) = brief.as_object_mut() { o.remove("tool"); }
            let brief = format!("{name} {}", short(&brief.to_string(), 50));
            let out = match self.call(name, st) {
                Ok(v) => v["content"][0]["text"].as_str().unwrap_or("").to_string(),
                Err(e) => {
                    let now = "Check the target before continuing.";
                    let ok = if done.is_empty() { "nothing".to_string() } else { done.join(", ") };
                    return Ok(text(format!("Step {} ({brief}) failed: {e}\nThe steps after it were skipped. Done before it: {ok}.\n{now}", i + 1)));
                }
            };
            if out.starts_with("STOPPED") || out.starts_with("BUSY") || out.starts_with("PAUSED") {
                return Ok(text(format!("Step {} ({brief}) was interrupted; the steps after it were skipped.\n{out}", i + 1)));
            }
            done.push(brief);
        }
        let now = self.since(before)?;
        Ok(text(format!("Done {} steps: {}.\n{now}", done.len(), done.join("; "))))
    }

    /// What changed on screen since an earlier list (the whole list when the window is a different one).
    fn since(&mut self, before: Option<uia::Snapshot>) -> Res<String> {
        self.last = before;
        self.observe(false, false)
    }

    fn call(&mut self, name: &str, args: &Value) -> Res<Value> {
        if name=="look" && !args["window"].is_string() {
            self.check_target()?;
            self.select_target(win::foreground());
        } else if !matches!(name,"focus"|"open"|"windows"|"look"|"do") {
            if self.target.is_none() { self.select_target(win::foreground()); }
            self.check_target()?;
        }
        match name {
            "look" => {
                if let Some(wn) = args["window"].as_str() { return self.focus(&json!({ "window": wn })); }
                if let Some(q) = args["find"].as_str() { return self.find(q); }
                self.all = args["all"].as_bool().unwrap_or(false);
                let r = self.observe(true, false);
                self.all = false;
                Ok(text(r?))
            }
            "click" => self.click(args),
            "type" => self.type_(args),
            "key" => self.key(args),
            "scroll" => self.scroll(args),
            "drag" => self.drag(args),
            "windows" => self.windows(),
            "focus" => self.focus(args),
            "open" => self.open(args),
            "read" => self.read(args),
            "see" | "screenshot" => self.see(args),
            "do" => self.batch(args),
            "wait" => {
                let s = args["seconds"].as_f64().unwrap_or(1.5).clamp(0.1, 20.0);
                sleep(Duration::from_secs_f64(s));
                Ok(text(self.observe(false, false)?))
            }
            _ => Err(format!("unknown tool {name}")),
        }
    }
}

/// For demos: BELLYFLOP_SNAP_DIR saves a picture of the screen with the overlay at each aim.
pub fn demo_shot(tag: &str) {
    let Ok(dir) = std::env::var("BELLYFLOP_SNAP_DIR") else { return };
    sleep(Duration::from_millis(110));
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst) + 1;
    if let Ok((png, _, _)) = win::capture(win::monitor_of(input::cursor()), 1800) {
        let safe: String = tag.chars().filter(|c| c.is_alphanumeric() || *c == ' ').take(40).collect::<String>().trim().replace(' ', "-");
        let _ = std::fs::write(format!("{dir}/{n:02}-{safe}.png"), png);
    }
}

/// The words the agent reads, for the computer it runs on: on the mac, cmd shortcuts, Spotlight, macOS.
fn here(s: &str) -> String {
    if !cfg!(target_os = "macos") { return s.to_string() }
    s.replace("this Windows computer", "this Mac").replace("Windows UI Automation", "macOS Accessibility").replace("from Windows itself", "from macOS itself (Accessibility)").replace("Windows itself", "macOS itself")
        .replace("so Windows lists almost nothing", "so macOS lists almost nothing").replace("Windows did not let me", "macOS did not let me").replace("Windows often keeps", "macOS often keeps")
        .replace("ctrl+shift+t", "cmd+shift+t").replace("ctrl+s", "cmd+s").replace("ctrl+l", "cmd+l").replace("ctrl+c", "cmd+c").replace("ctrl+v", "cmd+v").replace("ctrl+a", "cmd+a").replace("ctrl+z", "cmd+z")
        .replace("alt+f4", "cmd+q").replace("win+r", "cmd+space").replace("ms-settings:", "x-apple.systempreferences:").replace("searched in Start", "searched with Spotlight").replace("in Start", "in Spotlight")
}
fn text(s: String) -> Value { json!({ "content": [{ "type": "text", "text": s }] }) }

fn tools() -> Value {
    let id = json!({ "type": "integer", "description": "Element number from the list" });
    json!([
        { "name": "look", "description": "Read the window in front as a numbered list of elements. Call this first, and whenever you are unsure what is on screen. In a browser only the page and the address bar are listed; all: true adds tabs, bookmarks and toolbar buttons. find: 'words' lists only what matches them anywhere in the window, also further down a page or a long list; click one and Bellyflop scrolls to it.",
          "inputSchema": { "type": "object", "properties": { "all": { "type": "boolean" }, "find": { "type": "string", "description": "Words of the element you are looking for, e.g. 'Pricing' or 'Save'" }, "window": { "type": "string", "description": "Optional: bring this window to the front first (w2, or part of its title)" } } } },
        { "name": "click", "description": "Click an element by its number. Answers with what changed. x and y are only for spots in the last screenshot.",
          "inputSchema": { "type": "object", "properties": { "id": id, "button": { "type": "string", "enum": ["left", "right", "middle"] }, "double": { "type": "boolean" }, "x": { "type": "number" }, "y": { "type": "number" } } } },
        { "name": "type", "description": "Type text. With id, clicks that field first. clear replaces what is in it; enter presses Enter after. Without id the text goes to the window in front; in apps that type into the panel under the mouse (Blender), give x and y from the last screenshot.",
          "inputSchema": { "type": "object", "properties": { "text": { "type": "string" }, "id": id, "x": { "type": "number" }, "y": { "type": "number" }, "clear": { "type": "boolean" }, "enter": { "type": "boolean" } }, "required": ["text"] } },
        { "name": "key", "description": "Press a key or shortcut: enter, esc, tab, ctrl+s, ctrl+shift+t, alt+f4, win+r, down, f5. repeat presses it several times. In apps where a shortcut goes to the panel under the mouse (Blender, games, some editors), give x and y from the last screenshot to press it over that panel.",
          "inputSchema": { "type": "object", "properties": { "keys": { "type": "string" }, "repeat": { "type": "integer" }, "x": { "type": "number" }, "y": { "type": "number" } }, "required": ["keys"] } },
        { "name": "scroll", "description": "Scroll inside an element (or the window in front).",
          "inputSchema": { "type": "object", "properties": { "id": id, "direction": { "type": "string", "enum": ["up", "down", "left", "right"] }, "amount": { "type": "integer", "description": "Wheel notches, default 5" } }, "required": ["direction"] } },
        { "name": "drag", "description": "Drag one element onto another.",
          "inputSchema": { "type": "object", "properties": { "from": id, "to": id }, "required": ["from", "to"] } },
        { "name": "windows", "description": "List open windows with w-numbers.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "focus", "description": "Bring a window to the front and read it.",
          "inputSchema": { "type": "object", "properties": { "window": { "type": "string", "description": "w2 from windows, or part of the title or program name" } }, "required": ["window"] } },
        { "name": "open", "description": "Open a program, file, folder or URL (notepad, calc, ms-settings:, https://…, C:\\path). Unknown names are searched in Start. Answers with the new window's list.",
          "inputSchema": { "type": "object", "properties": { "app": { "type": "string" } }, "required": ["app"] } },
        { "name": "read", "description": "Full text of an element: a document, a long field, or everything inside a container.",
          "inputSchema": { "type": "object", "properties": { "id": id, "max_chars": { "type": "integer" } }, "required": ["id"] } },
        { "name": "see", "description": "Look at the screen when the list lacks what you need (a canvas, a video, an image, unlabeled icons). Ask a precise question. When the user chose an image model in Dispatch, that model looks and you get its text answer with x,y spots to click; otherwise you get the picture. With id, only that element (much cheaper). screen=true for all monitors.",
          "inputSchema": { "type": "object", "properties": { "question": { "type": "string", "description": "What you need to know, e.g. 'Where is the play button?'" }, "id": id, "screen": { "type": "boolean" } }, "required": ["question"] } },
        { "name": "task", "description": "Hand a whole computer job to Bellyflop's helper agent (a cheaper model the user chose) and get its short report. Describe the goal and what to report back. Only works when the user set Bellyflop to use a helper; otherwise do the steps yourself.",
          "inputSchema": { "type": "object", "properties": { "task": { "type": "string", "description": "The whole job, e.g. 'Open Notepad in a new tab, type the poem below, save it as poem.txt on the Desktop, report the path.'" } }, "required": ["task"] } },
        { "name": "do", "description": "Run several steps in one call when you already know them, e.g. click a field, type, press enter. Much faster than one call per step. Each step is {\"tool\": click|type|key|scroll|drag|focus|open|wait, ...that tool's own fields}. Ids come from the list you last read. Stops at the first step that fails; answers once with what changed.",
          "inputSchema": { "type": "object", "properties": { "steps": { "type": "array", "items": { "type": "object", "properties": { "tool": { "type": "string", "enum": ["click", "type", "key", "scroll", "drag", "focus", "open", "wait"] } }, "required": ["tool"] } } }, "required": ["steps"] } },
        { "name": "wait", "description": "Wait for something to load, then answer with what changed.",
          "inputSchema": { "type": "object", "properties": { "seconds": { "type": "number" } } } }
    ])
}

fn serve() {
    overlay::start();
    let mut agent = match Agent::new() { Ok(a) => a, Err(e) => { eprintln!("bellyflop: cannot start UI Automation: {e}"); std::process::exit(1); } };
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() { continue; }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = msg.get("id").cloned() else { continue }; // notifications
        let method = msg["method"].as_str().unwrap_or("");
        let reply = match method {
            "initialize" => json!({ "jsonrpc": "2.0", "id": id, "result": {
                "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "bellyflop", "version": VERSION },
                "instructions": here(INSTRUCTIONS) + if cfg!(target_os = "macos") { "\nOn this Mac, app shortcuts use cmd (cmd+s, cmd+w, cmd+q, cmd+tab); ctrl is Control and alt is Option." } else { "" } } }),
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => {
                // the helper agent's own Bellyflop does the steps itself and never sees task
                let mut list: Value = serde_json::from_str(&here(&tools().to_string())).unwrap_or_else(|_| tools());
                if settings::inner() { if let Some(a) = list.as_array_mut() { a.retain(|t| t["name"] != "task"); } }
                json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": list } })
            }
            "tools/call" => {
                let name = msg["params"]["name"].as_str().unwrap_or("");
                let args = msg["params"]["arguments"].clone();
                let t = Instant::now();
                // Who drives is a live setting: in helper mode the steps go through task, otherwise task is refused.
                let helper = settings::get().helper;
                let routed = if name == "task" {
                    if !helper { Some(Err("Bellyflop is set to let you do the steps yourself: call look and go on step by step.".to_string())) }
                    else { Some(settings::task(args["task"].as_str().unwrap_or("")).map(|t| text(t))) }
                } else if helper {
                    Some(Err("The user set Bellyflop to hand computer work to its helper agent: call task once with the whole job instead of doing the steps.".to_string()))
                } else { None };
                let result = match routed.unwrap_or_else(|| agent.call(name, if args.is_null() { &Value::Null } else { &args })) {
                    Ok(v) => v,
                    Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
                };
                let result = live(result);
                let chars: usize = result["content"].as_array().map(|a| a.iter().map(|c| c["text"].as_str().map(|s| s.len()).unwrap_or(0)).sum()).unwrap_or(0);
                let image = result["content"].as_array().map(|a| a.iter().any(|c| c["type"] == "image")).unwrap_or(false);
                eprintln!("bellyflop: {name} {}ms ~{} tokens{}", t.elapsed().as_millis(), chars / 4, if image { " + image" } else { "" });
                json!({ "jsonrpc": "2.0", "id": id, "result": result })
            }
            _ => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("method not found: {method}") } }),
        };
        let _ = writeln!(out, "{reply}");
        let _ = out.flush();
    }
}

/// Live mode: what the user said while the agent worked rides along with this step's answer.
fn live(mut result: Value) -> Value {
    let Some(said) = settings::inbox() else { return result };
    if said.lines().any(|l| l.trim() == "[stop]") {
        overlay::status("Stopped: you said stop.");
        return json!({ "content": [{ "type": "text", "text": "STOPPED: the user said stop. Do nothing more on the computer; report in one line what you did." }], "isError": true });
    }
    let note = format!("\n\nThe user just said, live while you work: \"{}\". Take it into the job now without stopping or asking: add it to what you are doing, or change course if it replaces the job.", said.replace('\n', " / "));
    if let Some(c) = result["content"].as_array_mut() { c.push(json!({ "type": "text", "text": note })); }
    result
}

#[cfg(target_os = "macos")]
fn init() { mac::init(); input::now_ms(); }
#[cfg(windows)]
fn init() {
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        windows::Win32::Media::timeBeginPeriod(1);
    }
    input::now_ms();
}

fn main() {
    // on the mac the on-screen layers live on the main thread, so the work runs beside the app's run loop
    #[cfg(target_os = "macos")] mac::with_app(run);
    #[cfg(windows)] run();
}

fn run() {
    init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("mcp") | None => serve(),
        Some("look") => {
            let delay = args.get(1).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
            sleep(Duration::from_secs_f64(delay));
            let mut a = Agent::new().unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            let t = Instant::now();
            match a.observe(true, false) {
                Ok(s) => { println!("{s}"); eprintln!("({} ms, {} chars, ~{} tokens)", t.elapsed().as_millis(), s.len(), s.len() / 4); }
                Err(e) => { eprintln!("{e}"); std::process::exit(1); }
            }
        }
        // Training data for screen element detectors (the goggles repo): the window in front as a picture plus a box
        // for every clickable thing Windows reports in it, appended to <dir>/boxes.jsonl.
        Some("dump") => {
            let dir = std::path::PathBuf::from(args.get(1).cloned().unwrap_or_else(|| ".".into()));
            let _ = std::fs::create_dir_all(dir.join("images"));
            let mut a = Agent::new().unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            if let Err(e) = a.observe(true, false) { eprintln!("{e}"); std::process::exit(1); }
            let fg = win::rect(win::foreground());
            let snap = a.last.take().unwrap();
            let mut items = Vec::new();
            for n in &snap.nodes {
                if n.ocr { continue; } // read from the picture: a model must not learn from its own answers
                let r = n.rect;
                let (x0, y0, x1, y1) = (r.left.max(fg.left), r.top.max(fg.top), r.right.min(fg.right), r.bottom.min(fg.bottom));
                let (w, h) = (x1 - x0, y1 - y0);
                if w < 6 || h < 6 || w > (fg.right - fg.left) * 9 / 10 || h > (fg.bottom - fg.top) * 6 / 10 { continue; }
                let kind = n.line.split_whitespace().next().unwrap_or("");
                let named = n.line.contains('"');
                let cls = match kind {
                    "button" | "splitbutton" | "menuitem" | "tab" | "item" | "treeitem" => if (w <= 48 && h <= 48) || !named { "icon" } else { "button" },
                    "link" => "link",
                    "edit" | "combobox" | "spinner" => "input",
                    "checkbox" | "radio" => "toggle",
                    _ => continue,
                };
                let c = POINT { x: (x0 + x1) / 2, y: (y0 + y1) / 2 };
                if !matches!(a.uia.hits(n, c), Ok(None) | Err(_)) { continue; }
                items.push(serde_json::json!({ "cls": cls, "box": [x0 - fg.left, y0 - fg.top, w, h] }));
            }
            if items.len() < 4 { eprintln!("only {} clickable things, skipped", items.len()); return; }
            let (png, w, h) = win::capture(fg, 4096).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            let name = format!("win-{}.png", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis());
            std::fs::write(dir.join("images").join(&name), png).ok();
            let row = serde_json::json!({ "image": name, "width": w, "height": h, "app": snap.header, "items": items });
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("boxes.jsonl")).unwrap();
            writeln!(f, "{row}").ok();
            println!("{} clickable things -> {name}", items.len());
        }
        // What goggles finds in a PNG, as JSON (for checking it against the goggles repo's own scores).
        Some("goggles") => {
            let mode = match args.get(2).map(|s| s.as_str()) { Some("cpu") => settings::Goggles::Cpu, Some("gpu") => settings::Goggles::Gpu, _ => settings::Goggles::Auto };
            let mut finder = goggles::Finder::default();
            for file in args.get(1).map(|s| s.split(';')).into_iter().flatten() {
                let img = match image::open(file) { Ok(i) => i.to_rgba8(), Err(e) => { eprintln!("{file}: {e}"); std::process::exit(1) } };
                let (w, h) = img.dimensions();
                let mut px = img.into_raw();
                for p in px.chunks_exact_mut(4) { p.swap(0, 2); }
                let t = Instant::now();
                match finder.find(&px, w, h, mode) {
                    Ok(f) => {
                        let ms = t.elapsed().as_millis();
                        let boxes: Vec<Value> = f.iter().map(|b| json!([goggles::KINDS[b.kind], b.score, b.l, b.t, b.r, b.b])).collect();
                        println!("{}", json!({ "image": file, "ms": ms, "gpu": finder.on_gpu(), "boxes": boxes }));
                    }
                    Err(e) => { eprintln!("goggles: {e}"); std::process::exit(1); }
                }
            }
        }
        // Push to talk for Dispatch's live mode: prints "down" and "up" as the key (a virtual-key code) is held and let go.
        Some("hold") => {
            let vk = args.get(1).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0xA3);
            let mut was = false;
            let mut out = std::io::stdout();
            loop {
                let down = input::held(vk);
                if down != was { was = down; if writeln!(out, "{}", if down { "down" } else { "up" }).and_then(|_| out.flush()).is_err() { break; } }
                sleep(Duration::from_millis(15));
            }
        }
        // Renders the on-screen layers through a short scripted job into BELLYFLOP_OVERLAY_DUMP (for checking the design).
        Some("overlay-demo") => {
            let dir = std::env::var("BELLYFLOP_OVERLAY_DUMP").unwrap_or_default(); // without it the layers show on screen
            let snap = |tag: &str| { for n in ["chip", "frame", "label", "ring"] { let _ = std::fs::copy(format!("{dir}/{n}.png"), format!("{dir}/{tag}-{n}.png")); let _ = std::fs::remove_file(format!("{dir}/{n}.png")); } };
            overlay::start();
            settings::claim_screen();
            overlay::ACTING.store(true, Ordering::SeqCst);
            overlay::status("Clicking \u{201c}Kerem\u{201d} in PeachCord");
            overlay::target(RECT { left: 600, top: 400, right: 860, bottom: 444 }, "Kerem");
            sleep(Duration::from_millis(900)); snap("1-act");
            overlay::ring(POINT { x: 730, y: 422 }); sleep(Duration::from_millis(120)); snap("2-click");
            overlay::ACTING.store(false, Ordering::SeqCst); overlay::clear_target();
            sleep(Duration::from_millis(1600)); snap("3-think");
            overlay::stopped(); sleep(Duration::from_millis(600)); snap("4-stopped");
        }
        Some("--version") | Some("-V") => println!("bellyflop {VERSION}"),
        _ => {
            println!("bellyflop {VERSION}\n\nUsage:\n  bellyflop mcp        run as an MCP server on stdin/stdout\n  bellyflop look [s]   print the window in front as text (after s seconds)");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_come_from_the_quoted_name() {
        assert_eq!(label_of("button \"Save\" focused"), "Save");
        assert_eq!(label_of("edit #searchBox"), "edit");
    }

    #[cfg(windows)]
    #[test]
    fn shortcuts_parse_to_virtual_keys() {
        assert_eq!(input::parse_combo("ctrl+s").unwrap(), vec![0x11, 0x53]);
        assert_eq!(input::parse_combo("Alt+F4").unwrap(), vec![0x12, 0x73]);
        assert_eq!(input::parse_combo("win+r").unwrap(), vec![0x5B, 0x52]);
        assert_eq!(input::parse_combo("enter").unwrap(), vec![0x0D]);
        assert!(input::parse_combo("ctrl+nosuchkey").is_err());
    }

    #[test]
    fn short_cuts_long_text() {
        assert_eq!(short("abcdef", 3), "abc…");
        assert_eq!(short("abc", 3), "abc");
    }
}
