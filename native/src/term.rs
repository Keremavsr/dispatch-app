//! A terminal: alacritty's emulator keeps the screen, GPUI draws it. One per agent or shell, fed by the core's output.
use crate::{model::{Feed, Store}, theme::{Theme, t}};
use alacritty_terminal::{Term, event::{Event as TermEvent, EventListener}, grid::{Dimensions, Scroll}, index::{Column, Line, Point as TPoint, Side}, selection::{Selection, SelectionType}, term::{Config, TermMode, cell::Flags}, vte::ansi::{Color as Ansi, NamedColor, Processor}};
use gpui_kit::{prelude::FluentBuilder as _, *};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// Programs ask the terminal things (where is the cursor, what are you); the answers wait here to be sent back.
#[derive(Clone, Default)] struct Replies(Arc<Mutex<Vec<String>>>);
impl EventListener for Replies { fn send_event(&self, e: TermEvent) { if let TermEvent::PtyWrite(s) = e { self.0.lock().unwrap().push(s); } } }

#[derive(Clone, Copy, PartialEq)]
struct Dim { cols: usize, rows: usize }
impl Dimensions for Dim { fn total_lines(&self) -> usize { self.rows } fn screen_lines(&self) -> usize { self.rows } fn columns(&self) -> usize { self.cols } }

pub struct TerminalView { name: String, store: Entity<Store>, term: Term<Replies>, replies: Replies, area: Bounds<Pixels>, cell: Size<Pixels>, drag: bool, held: bool, parser: Processor, dim: Dim, focus: FocusHandle, scroll: f32, small: bool, pane: bool, wanted: Dim, sized: bool, due: bool, rows: Vec<Option<Row>>, _sub: Subscription }

impl TerminalView {
    pub fn new(name: String, store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let dim = Dim { cols: 100, rows: 30 };
        let sub = cx.subscribe(&store, |s: &mut Self, _, e: &Feed, cx| match e { Feed::Terminal(n, d) if *n == s.name => { s.feed(d.as_bytes()); let r = std::mem::take(&mut *s.replies.0.lock().unwrap()); for r in r { s.send(r, cx); } s.soon(cx); } Feed::Restarted(n) if *n == s.name => s.reload(cx), _ => {} });
        let replies = Replies::default();
        let mut s = Self { name, store, term: screen(&dim, &replies), replies, area: Bounds::default(), cell: size(px(7.8), px(19.)), drag: false, held: false, parser: Processor::new(), dim, focus: cx.focus_handle(), scroll: 0., small: false, pane: false, wanted: dim, sized: false, due: false, rows: vec![], _sub: sub };
        s.reload(cx); s.redraw(cx); s
    }
    /// A small monitor: shows the program, takes no keys.
    pub fn mini(name: String, store: Entity<Store>, cx: &mut Context<Self>) -> Self { let mut s = Self::new(name, store, cx); s.small = true; s }
    /// One that lies in the panel under the editor, close to its edges.
    pub fn pane(name: String, store: Entity<Store>, cx: &mut Context<Self>) -> Self { let mut s = Self::new(name, store, cx); s.pane = true; s }
    pub fn focused(&self, window: &Window) -> bool { self.focus.is_focused(window) }
    /// This view is on screen now, so the program gets its size.
    pub fn claim(&self, cx: &mut Context<Self>) { self.redraw(cx); }
    pub fn focus(&self, window: &mut Window, cx: &mut App) { window.focus(&self.focus, cx); }
    /// A view that opens on a running program: one column wider and back, so a full-screen program draws itself for this size.
    fn redraw(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| for wide in [1, 0] { cx.background_executor().timer(std::time::Duration::from_millis(if wide == 1 { 400 } else { 150 })).await; let _ = this.update(cx, |s, cx| s.tell_size(wide, cx)); }).detach();
    }
    fn tell_size(&self, wider: usize, cx: &mut Context<Self>) { let (name, d) = (self.name.clone(), self.dim); if wider == 0 { let n = name.clone(); self.store.update(cx, |s, _| { s.dims.insert(n, (d.cols, d.rows)); }); } if let Some(core) = self.store.read(cx).core.clone() { cx.background_spawn(async move { let _ = core.send("resize", json!([name, d.cols + wider, d.rows])); }).detach(); } }
    fn feed(&mut self, data: &[u8]) { self.parser.advance(&mut self.term, &line_ends(data)); }
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(core) = self.store.read(cx).core.clone() else { return }; let name = self.name.clone();
        let job = cx.background_spawn(async move { core.invoke("output", json!([name])) });
        cx.spawn(async move |this, cx| { if let Ok(Value::String(out)) = job.await { let _ = this.update(cx, |s, cx| { s.term = screen(&s.dim, &s.replies); s.parser = Processor::new(); s.feed(out.as_bytes()); s.replies.0.lock().unwrap().clear(); cx.notify(); }); } }).detach();
    }
    /// Output comes in many small pieces; the picture follows sixty times a second, not once per piece.
    fn soon(&mut self, cx: &mut Context<Self>) { if std::mem::replace(&mut self.due, true) { return } cx.spawn(async move |this, cx| { cx.background_executor().timer(std::time::Duration::from_millis(15)).await; let _ = this.update(cx, |s, cx| { s.due = false; cx.notify(); }); }).detach(); }
    /// The place got another size. While a panel slides it does so in every frame, and each new size makes the program draw
    /// its whole screen again; so only the size it stays at counts. The very first one counts at once.
    fn want(&mut self, dim: Dim, cx: &mut Context<Self>) {
        if dim == self.wanted && self.sized { return } self.wanted = dim; if !std::mem::replace(&mut self.sized, true) { self.fit(dim, cx); return }
        cx.spawn(async move |this, cx| { cx.background_executor().timer(std::time::Duration::from_millis(110)).await; let _ = this.update(cx, |s, cx| if s.wanted == dim { s.fit(dim, cx) }); }).detach();
    }
    fn fit(&mut self, dim: Dim, cx: &mut Context<Self>) {
        if dim == self.dim || dim.cols < 10 || dim.rows < 2 { return }
        self.dim = dim; self.term.resize(dim); self.tell_size(0, cx);
        cx.notify();
    }
    fn write(&mut self, data: String, cx: &mut Context<Self>) {
        self.term.scroll_display(Scroll::Bottom); self.term.selection = None; self.send(data, cx); cx.notify();
    }
    fn send(&self, data: String, cx: &mut Context<Self>) {
        let name = self.name.clone();
        // One thread takes the keys in the order they were pressed; a task for each could overtake the one before it.
        static KEYS: std::sync::LazyLock<std::sync::mpsc::Sender<(crate::core::Core, Value)>> = std::sync::LazyLock::new(|| { let (tx, rx) = std::sync::mpsc::channel::<(crate::core::Core, Value)>(); std::thread::spawn(move || while let Ok((core, v)) = rx.recv() { let _ = core.send("input", v); }); tx });
        if let Some(core) = self.store.read(cx).core.clone() { let _ = KEYS.send((core, json!([name, data]))); }
    }
    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        // The mac way too: Cmd+C copies, Cmd+V pastes; Ctrl stays the terminal's own.
        if cfg!(target_os = "macos") && k.modifiers.platform && !k.modifiers.alt { match k.key.as_str() { "v" => { self.paste_clipboard(cx); cx.stop_propagation(); return } "c" => { self.copy(cx); cx.stop_propagation(); return } _ => return } }
        // Like Windows Terminal: Ctrl+C copies when text is selected and interrupts otherwise; Ctrl+Shift+C always copies.
        if k.modifiers.control && !k.modifiers.alt { match k.key.as_str() { "v" => { self.paste_clipboard(cx); cx.stop_propagation(); return } "c" if k.modifiers.shift || self.selected().is_some() => { self.copy(cx); cx.stop_propagation(); return } _ => {} } }
        if let Some(d) = bytes_for(&k.key, k.key_char.as_deref(), k.modifiers.control, k.modifiers.alt, k.modifiers.shift, self.term.mode().contains(TermMode::APP_CURSOR)) { self.write(d, cx); cx.stop_propagation(); }
    }
    fn selected(&self) -> Option<String> { self.term.selection_to_string().filter(|s| !s.is_empty()) }
    fn copy(&mut self, cx: &mut Context<Self>) -> bool { let Some(s) = self.selected() else { return false }; cx.write_to_clipboard(ClipboardItem::new_string(s)); self.term.selection = None; cx.notify(); true }
    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return }; let text = text.replace("\r\n", "\n").replace('\n', "\r");
        self.write(if self.term.mode().contains(TermMode::BRACKETED_PASTE) { format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")) } else { text }, cx);
    }
    /// The cell under the pointer (row on screen, column, which half of it).
    fn cell_at(&self, p: Point<Pixels>) -> (usize, usize, Side) {
        let (x, y) = (((p.x - self.area.origin.x) / self.cell.width).max(0.), ((p.y - self.area.origin.y) / self.cell.height).max(0.));
        ((y as usize).min(self.dim.rows - 1), (x as usize).min(self.dim.cols - 1), if x.fract() > 0.5 { Side::Right } else { Side::Left })
    }
    /// Tells a program that asked for the mouse what happened to it. Shift keeps the mouse for selecting text.
    fn report(&self, button: u8, p: Point<Pixels>, down: bool, m: &Modifiers, cx: &mut Context<Self>) -> bool {
        if m.shift || !self.term.mode().intersects(TermMode::MOUSE_MODE) { return false }
        let (row, col, _) = self.cell_at(p); let b = button + if m.alt { 8 } else { 0 } + if m.control { 16 } else { 0 };
        if let Some(s) = mouse_bytes(b, row, col, down, self.term.mode().contains(TermMode::SGR_MOUSE)) { self.send(s, cx); } true
    }
    fn down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx); if self.report(0, e.position, true, &e.modifiers, cx) { self.held = true; return }
        let (row, col, side) = self.cell_at(e.position); let at = TPoint::new(Line(row as i32 - self.term.grid().display_offset() as i32), Column(col));
        self.term.selection = Some(Selection::new(match e.click_count { 2 => SelectionType::Semantic, 3.. => SelectionType::Lines, _ => SelectionType::Simple }, at, side)); self.drag = true; cx.notify();
    }
    fn moved(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.held { if self.term.mode().intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) { self.report(32, e.position, true, &e.modifiers, cx); } return }
        if !self.drag { return } if e.pressed_button != Some(MouseButton::Left) { self.drag = false; return }
        if e.position.y < self.area.top() { self.term.scroll_display(Scroll::Delta(1)); } else if e.position.y > self.area.bottom() { self.term.scroll_display(Scroll::Delta(-1)); }
        let (row, col, side) = self.cell_at(e.position); let at = TPoint::new(Line(row as i32 - self.term.grid().display_offset() as i32), Column(col)); if let Some(s) = &mut self.term.selection { s.update(at, side); } cx.notify();
    }
    fn up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) { if std::mem::take(&mut self.held) { self.report(0, e.position, false, &e.modifiers, cx); } self.drag = false; }
    fn wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        // The window's smooth wheel hands on each wheel line as 33 pixels (motion::smooth_wheel); measured in cell heights that was twice
        // the lines a terminal scrolls, so pixels count as those lines here and a notch moves the usual three.
        self.scroll += match e.delta { ScrollDelta::Lines(l) => l.y, ScrollDelta::Pixels(p) => f32::from(p.y) / 33. }; let n = self.scroll.trunc() as i32; if n == 0 { return } self.scroll -= n as f32; let mode = *self.term.mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !e.modifiers.shift { for _ in 0..n.abs().min(8) { self.report(if n > 0 { 64 } else { 65 }, e.position, true, &e.modifiers, cx); } }
        else if mode.contains(TermMode::ALT_SCREEN) { if let Some(k) = bytes_for(if n > 0 { "up" } else { "down" }, None, false, false, false, mode.contains(TermMode::APP_CURSOR)) { self.send(k.repeat(n.unsigned_abs().min(8) as usize), cx); } }
        else { self.term.scroll_display(Scroll::Delta(n)); cx.notify(); }
    }
}
/// Dead keys, the emoji panel and input methods hand over finished text here.
impl EntityInputHandler for TerminalView {
    fn text_for_range(&mut self, _: std::ops::Range<usize>, _: &mut Option<std::ops::Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> { None }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> { Some(UTF16Selection { range: 0..0, reversed: false }) }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> { None }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) { if !text.is_empty() { self.write(text.into(), cx); } }
    fn replace_and_mark_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, _: &str, _: Option<std::ops::Range<usize>>, _: &mut Window, _: &mut Context<Self>) {}
    fn bounds_for_range(&mut self, _: std::ops::Range<usize>, b: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> { let p = self.term.grid().cursor.point; Some(Bounds::new(point(b.origin.x + self.cell.width * p.column.0 as f32, b.origin.y + self.cell.height * p.line.0.max(0) as f32), self.cell)) }
    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> { None }
}
fn screen(dim: &Dim, replies: &Replies) -> Term<Replies> { Term::new(Config { scrolling_history: 5000, ..Default::default() }, dim, replies.clone()) }
/// A bare line feed also returns to the first column, as in the old app.
fn line_ends(data: &[u8]) -> Vec<u8> { let mut out = Vec::with_capacity(data.len() + 16); for &b in data { if b == b'\n' { out.push(b'\r'); } out.push(b); } out }
fn mouse_bytes(b: u8, row: usize, col: usize, down: bool, sgr: bool) -> Option<String> {
    if sgr { return Some(format!("\x1b[<{b};{};{}{}", col + 1, row + 1, if down { 'M' } else { 'm' })) }
    let b = if down { b } else { 3 }; let c = |n: usize| char::from_u32(n as u32 + 33).filter(|c| c.is_ascii()); Some(format!("\x1b[M{}{}{}", (b + 32) as char, c(col)?, c(row)?))
}

/// What a key sends to the program in the terminal.
pub fn bytes_for(key: &str, ch: Option<&str>, ctrl: bool, alt: bool, shift: bool, app: bool) -> Option<String> {
    let arrow = |c: char| if ctrl { format!("\x1b[1;5{c}") } else if app { format!("\x1bO{c}") } else { format!("\x1b[{c}") };
    Some(match key {
        "enter" => if shift { "\n".into() } else { "\r".into() }, "backspace" => if ctrl { "\x17".into() } else { "\x7f".into() }, "tab" => if shift { "\x1b[Z".into() } else { "\t".into() }, "escape" => "\x1b".into(),
        "up" => arrow('A'), "down" => arrow('B'), "right" => arrow('C'), "left" => arrow('D'), "home" => "\x1b[H".into(), "end" => "\x1b[F".into(), "delete" => "\x1b[3~".into(), "pageup" => "\x1b[5~".into(), "pagedown" => "\x1b[6~".into(),
        // AltGr arrives as Ctrl+Alt with a character (Turkish layouts need it for @ # { [): type that character.
        k if ctrl && !alt && k.len() == 1 && k.as_bytes()[0].is_ascii_lowercase() => ((k.as_bytes()[0] - b'a' + 1) as char).to_string(),
        _ => { let c = ch?; if ctrl && !alt { return None } if alt && !ctrl { format!("\x1b{c}") } else { c.into() } }
    })
}

fn color(c: Ansi, th: &Theme, fg: bool) -> Hsla {
    match c {
        Ansi::Spec(c) => rgb(((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32).into(),
        Ansi::Indexed(i) => match i { 0..=15 => th.ansi[i as usize], 16..=231 => { let n = i as u32 - 16; let v = |x: u32| if x == 0 { 0 } else { 55 + x * 40 }; rgb((v(n / 36) << 16) | (v(n / 6 % 6) << 8) | v(n % 6)).into() } _ => { let g = 8 + (i as u32 - 232) * 10; rgb((g << 16) | (g << 8) | g).into() } },
        Ansi::Named(n) => match n { NamedColor::Foreground | NamedColor::BrightForeground => th.term_fg, NamedColor::Background => th.term_bg, NamedColor::Cursor => th.term_cursor, NamedColor::DimForeground => th.text_2, n if (n as usize) < 16 => th.ansi[n as usize], _ => if fg { th.term_fg } else { th.term_bg } },
    }
}
/// Bold text in one of the eight basic colours uses the bright one, as in the old app (Git Bash and many prompts count on it).
fn bright(c: Ansi) -> Ansi { match c { Ansi::Named(n) if (n as usize) < 8 => Ansi::Indexed(n as u8 + 8), Ansi::Indexed(i) if i < 8 => Ansi::Indexed(i + 8), c => c } }
/// A colour as a number, to see quickly whether a line changed.
fn tint(c: Ansi) -> u32 { match c { Ansi::Named(n) => n as u32, Ansi::Indexed(i) => 1 << 25 | i as u32, Ansi::Spec(c) => 1 << 26 | (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32 } }
/// A line as it was last drawn: what it said, its letters and what lies behind them.
struct Row { key: u64, line: Option<ShapedLine>, back: Vec<(usize, usize, Hsla)> }
struct Cells { lines: Vec<(usize, ShapedLine)>, back: Vec<(usize, usize, usize, Hsla)>, cursor: Option<(usize, usize)> }

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = t(cx); let small = self.small; let (size, line_h) = if small { (px(11.), px(16.)) } else { (px(13.), px(19.)) }; let me = cx.entity(); let focused = self.focus.is_focused(window);
        let mono = font(th.fonts.mono.clone()); let id = window.text_system().resolve_font(&mono); let cell_w = window.text_system().advance(id, size, 'm').map(|a| a.width).unwrap_or(px(7.8));
        let paint_me = me.clone(); let input_focus = self.focus.clone(); let th2 = th.clone();
        div().id("terminal").track_focus(&self.focus).key_context("Terminal").size_full().when(!small, |d| d.bg(th.term_bg).map(|d| if self.pane { d.pt(px(6.)).pb(px(6.)).pl(px(10.)) } else { d.p(px(14.)) }).cursor_text()
            .on_key_down(cx.listener(Self::key)).on_mouse_down(MouseButton::Left, cx.listener(Self::down)).on_mouse_move(cx.listener(Self::moved)).on_mouse_up(MouseButton::Left, cx.listener(Self::up)).on_mouse_up_out(MouseButton::Left, cx.listener(Self::up))
            .on_mouse_down(MouseButton::Right, cx.listener(|s, _, w, cx| { w.focus(&s.focus, cx); if !s.copy(cx) { s.paste_clipboard(cx); } }))
            .on_scroll(cx.listener(Self::wheel)))
            .child(canvas(move |b, window, cx| {
                let dim = Dim { cols: (b.size.width / cell_w).floor() as usize, rows: (b.size.height / line_h).floor() as usize };
                paint_me.update(cx, |s, _| { s.area = b; s.cell = gpui_kit::size(cell_w, line_h); }); let s = paint_me.read(cx); if dim != s.wanted || !s.sized { let m = paint_me.clone(); window.defer(cx, move |_, cx| m.update(cx, |s, cx| s.want(dim, cx))); }
                let s = paint_me.read(cx); let off = s.term.grid().display_offset() as i32; let sel = s.term.selection.as_ref().and_then(|x| x.to_range(&s.term)); let mut out = Cells { lines: vec![], back: vec![], cursor: None }; let look = (f32::from(cell_w).to_bits(), f32::from(size).to_bits()); let mut fresh: Vec<(usize, Row)> = vec![];
                for row in 0..s.dim.rows {
                    let line = Line(row as i32 - off); let cells = &s.term.grid()[line];
                    // A line that says the same as before is taken as it was.
                    let key = { use std::hash::{Hash, Hasher}; let mut h = std::collections::hash_map::DefaultHasher::new(); (look, s.dim.cols).hash(&mut h); for col in 0..s.dim.cols { let c = &cells[Column(col)]; (c.c, c.flags.bits(), tint(c.fg), tint(c.bg)).hash(&mut h); if let Some(r) = &sel { r.contains(TPoint::new(line, Column(col))).hash(&mut h); } } h.finish() };
                    if let Some(Some(r)) = s.rows.get(row) && r.key == key { out.back.extend(r.back.iter().map(|b| (row, b.0, b.1, b.2))); if let Some(l) = &r.line { out.lines.push((row, l.clone())); } continue }
                    let mut text = String::new(); let mut runs: Vec<TextRun> = vec![]; let mut faces: Vec<Flags> = vec![]; let mut back: Vec<(usize, usize, Hsla)> = vec![]; let face = Flags::BOLD | Flags::ITALIC | Flags::ALL_UNDERLINES | Flags::STRIKEOUT;
                    for col in 0..s.dim.cols {
                        let c = &cells[Column(col)]; if c.flags.contains(Flags::WIDE_CHAR_SPACER) { continue }
                        let (mut fg, mut bg) = (color(if c.flags.contains(Flags::BOLD) { bright(c.fg) } else { c.fg }, &th2, true), color(c.bg, &th2, false)); if c.flags.contains(Flags::INVERSE) { std::mem::swap(&mut fg, &mut bg); } if c.flags.contains(Flags::DIM) { fg = fg.opacity(0.65); }
                        if sel.is_some_and(|r| r.contains(TPoint::new(line, Column(col)))) { bg = th2.term_selection; }
                        if bg != th2.term_bg { match back.last_mut() { Some(l) if l.1 == col && l.2 == bg => l.1 = col + 1, _ => back.push((col, col + 1, bg)) } }
                        let ch = if c.c == '\0' || c.flags.contains(Flags::HIDDEN) { ' ' } else { c.c }; text.push(ch); let len = ch.len_utf8(); let how = c.flags & face;
                        if let (Some(r), Some(f)) = (runs.last_mut(), faces.last()) && *f == how && (r.color == fg || (ch == ' ' && how.is_empty())) { r.len += len; continue }
                        let mut f = mono.clone(); if c.flags.contains(Flags::BOLD) { f.weight = FontWeight::MEDIUM; } if c.flags.contains(Flags::ITALIC) { f.style = FontStyle::Italic; }
                        let underline = c.flags.intersects(Flags::ALL_UNDERLINES).then(|| UnderlineStyle { thickness: px(1.), color: Some(fg), wavy: c.flags.contains(Flags::UNDERCURL) }); let strikethrough = c.flags.contains(Flags::STRIKEOUT).then(|| StrikethroughStyle { thickness: px(1.), color: Some(fg) });
                        runs.push(TextRun { len, font: f, color: fg, background_color: None, underline, strikethrough }); faces.push(how);
                    }
                    let shaped = (!text.trim().is_empty()).then(|| window.text_system().shape_line(text.into(), size, &runs, Some(cell_w)));
                    out.back.extend(back.iter().map(|b| (row, b.0, b.1, b.2))); if let Some(l) = &shaped { out.lines.push((row, l.clone())); } fresh.push((row, Row { key, line: shaped, back }));
                }
                let p = s.term.grid().cursor.point; let r = p.line.0 + off; if r >= 0 && (r as usize) < s.dim.rows && s.term.mode().contains(TermMode::SHOW_CURSOR) { out.cursor = Some((r as usize, p.column.0)); }
                if !fresh.is_empty() { paint_me.update(cx, |s, _| { let n = s.dim.rows; s.rows.resize_with(n, || None); for (i, r) in fresh { s.rows[i] = Some(r); } }); }
                out
            }, move |b, cells, window, cx| {
                if !small { window.handle_input(&input_focus, ElementInputHandler::new(b, me.clone()), cx); }
                let at = |row: usize, col: usize| point(b.origin.x + cell_w * col as f32, b.origin.y + line_h * row as f32);
                for (row, from, to, c) in cells.back { window.paint_quad(fill(Bounds::new(at(row, from), gpui_kit::size(cell_w * (to - from) as f32, line_h)), c)); }
                if let Some((r, c)) = cells.cursor.filter(|_| !small) { let q = Bounds::new(at(r, c), gpui_kit::size(if focused { cell_w } else { px(1.5) }, line_h)); window.paint_quad(fill(q, th.term_cursor.opacity(if focused { 0.55 } else { 0.8 }))); }
                for (row, l) in cells.lines { let _ = l.paint(at(row, 0), line_h, TextAlign::Left, None, window, cx); }
            }).size_full())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn bare_line_feeds_start_a_new_line() { assert_eq!(line_ends(b"a\nb"), b"a\r\nb"); }
    #[::core::prelude::v1::test] fn programs_get_their_answers_and_text_can_be_selected() {
        let r = Replies::default(); let dim = Dim { cols: 40, rows: 5 }; let mut term = screen(&dim, &r); let mut p: Processor = Processor::new();
        p.advance(&mut term, &line_ends("merhaba dünya\nikinci\x1b[6n".as_bytes())); assert_eq!(r.0.lock().unwrap().as_slice(), ["\x1b[2;7R"]);
        let mut s = Selection::new(SelectionType::Simple, TPoint::new(Line(0), Column(8)), Side::Left); s.update(TPoint::new(Line(0), Column(12)), Side::Right); term.selection = Some(s); assert_eq!(term.selection_to_string().as_deref(), Some("dünya"));
    }
    #[::core::prelude::v1::test] fn the_mouse_is_reported() { assert_eq!(mouse_bytes(0, 2, 4, true, true).as_deref(), Some("\x1b[<0;5;3M")); assert_eq!(mouse_bytes(0, 0, 0, false, false).as_deref(), Some("\x1b[M#!!")); assert_eq!(mouse_bytes(0, 0, 300, true, false), None); }
    #[::core::prelude::v1::test] fn keys_become_terminal_bytes() {
        assert_eq!(bytes_for("enter", None, false, false, false, false).as_deref(), Some("\r"));
        assert_eq!(bytes_for("c", Some("c"), true, false, false, false).as_deref(), Some("\x03"));
        assert_eq!(bytes_for("up", None, false, false, false, true).as_deref(), Some("\x1bOA"));
        assert_eq!(bytes_for("q", Some("@"), true, true, false, false).as_deref(), Some("@"), "AltGr+Q on a Turkish keyboard");
        assert_eq!(bytes_for("ş", Some("ş"), false, false, false, false).as_deref(), Some("ş"));
    }
}
