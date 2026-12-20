//! Reads the screen as text on the mac: the Accessibility tree of the window in front, turned into the same short
//! numbered list as on Windows, plus the difference between two reads. Accessibility roles are mapped to the control
//! kinds the Windows side uses, so listing, folding, adverts and diffs behave the same.

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::mac::{Ax, V};
use crate::plat::{HWND, POINT, RECT};

pub type Res<T> = Result<T, String>;

/// One element we show to the model.
#[derive(Clone)]
pub struct Node {
    pub id: u32,
    pub line: String,
    pub depth: usize,
    pub rect: RECT,
    pub elem: Ax,
    pub key: Vec<i32>,
    /// read from the window's picture (OCR), not from UI Automation: rect is fixed, elem is the window
    pub ocr: bool,
}

impl Node {
    /// found by goggles, with no words on it
    fn bare(&self) -> bool { self.key.first() == Some(&-8) && self.line.ends_with("(no label)") }
}

#[derive(Clone)]
pub struct Snapshot {
    pub hwnd: isize,
    pub header: String,
    pub nodes: Vec<Node>,
    pub notes: Vec<String>,
    /// the window draws its own interface; its text items come from OCR
    pub drawn: bool,
}

impl Snapshot {
    pub fn get(&self, id: u32) -> Option<&Node> { self.nodes.iter().find(|n| n.id == id) }

    pub fn render(&self) -> String {
        let mut s = String::new();
        s.push_str(&self.header);
        s.push('\n');
        let corner = crate::win::rect(HWND(self.hwnd as _));
        let mut nodes = self.nodes.iter().peekable();
        while let Some(n) = nodes.next() {
            // icons without a name, found by goggles: one line for a run of them, with where each one is
            if n.bare() {
                let spot = |n: &Node| format!("[{}] {},{}", n.id, (n.rect.left + n.rect.right) / 2 - corner.left, (n.rect.top + n.rect.bottom) / 2 - corner.top);
                let _ = write!(s, "{}: {}", n.line, spot(n));
                let mut run = 1;
                while run < 12 && let Some(m) = nodes.next_if(|m| m.bare() && m.line == n.line) { let _ = write!(s, "  {}", spot(m)); run += 1; }
                s.push('\n');
                continue;
            }
            let _ = writeln!(s, "{}[{}] {}", " ".repeat(n.depth.min(8)), n.id, n.line);
        }
        for note in &self.notes { let _ = writeln!(s, "{note}"); }
        if self.nodes.is_empty() {
            s.push_str("(This window exposes no readable elements. Use screenshot to see it.)\n");
        }
        s
    }
}

pub struct Uia {
    ids: HashMap<Vec<i32>, u32>,
    next: u32,
    /// look with find: list only what matches these words (lower case), on screen or not
    pub find: Option<String>,
    /// Browser mode: list only the page (the document), not tabs, bookmarks and toolbar buttons.
    pub browser: bool,
    in_doc: bool,
    main: bool,
    hidden: usize,
    below: Vec<String>,
    below_n: usize,
    page_host: String,
    ad_seen: bool,
    ads: usize,
    /// the window being read, so what lies outside it counts as off screen
    clip: RECT,
}

/// What one element says about itself, read in one round trip.
struct Props { ct: i32, name: String, value: String, rect: RECT, enabled: bool, focused: bool, password: bool, toggle: Option<i32>, expanded: Option<bool>, selected: bool, ident: String, url: String, kids: Vec<Ax> }
const ATTRS: [&str; 16] = ["AXRole", "AXSubrole", "AXTitle", "AXDescription", "AXValue", "AXPosition", "AXSize", "AXEnabled", "AXFocused", "AXIdentifier", "AXChildren", "AXSelected", "AXExpanded", "AXPlaceholderValue", "AXURL", "AXRoleDescription"];

/// Accessibility role (and subrole) to the control kind numbers of the Windows side.
fn ct_of(role: &str, sub: &str) -> i32 {
    match (role, sub) {
        (_, "AXTabButton") => 50019, (_, "AXSecureTextField") => 50004, (_, "AXOutlineRow") => 50024, (_, "AXSwitch" | "AXToggle") => 50002,
        ("AXButton" | "AXColorWell" | "AXDisclosureTriangle", _) => 50000, ("AXMenuButton", _) => 50031, ("AXCheckBox", _) => 50002, ("AXComboBox" | "AXPopUpButton", _) => 50003,
        ("AXTextField" | "AXTextArea" | "AXSearchField" | "AXDateField" | "AXTimeField", _) => 50004, ("AXLink", _) => 50005, ("AXImage", _) => 50006, ("AXCell", _) => 50007,
        ("AXList", _) => 50008, ("AXMenu", _) => 50009, ("AXMenuBar", _) => 50010, ("AXMenuItem" | "AXMenuBarItem", _) => 50011, ("AXProgressIndicator" | "AXBusyIndicator", _) => 50012,
        ("AXRadioButton", _) => 50013, ("AXScrollBar", _) => 50014, ("AXSlider" | "AXLevelIndicator", _) => 50015, ("AXIncrementor" | "AXStepper", _) => 50016, ("AXTabGroup", _) => 50018,
        ("AXStaticText" | "AXHeading", _) => 50020, ("AXToolbar", _) => 50021, ("AXHelpTag", _) => 50022, ("AXOutline" | "AXBrowser", _) => 50023, ("AXRow", _) => 50029,
        ("AXGroup" | "AXRadioGroup", _) => 50026, ("AXValueIndicator", _) => 50027, ("AXGrid", _) => 50028, ("AXWebArea", _) => 50030,
        ("AXWindow" | "AXSheet" | "AXDrawer" | "AXPopover" | "AXDialog", _) => 50032, ("AXScrollArea" | "AXSplitGroup" | "AXLayoutArea" | "AXApplication", _) => 50033,
        ("AXColumn", _) => 50035, ("AXTable", _) => 50036, ("AXSplitter", _) => 50038, _ => 50025,
    }
}
fn props(el: &Ax) -> Props {
    let v = el.many(&ATTRS);
    let (role, sub) = (v[0].s(), v[1].s()); let ct = ct_of(&role, &sub);
    let rect = match (&v[5], &v[6]) { (V::P(p), V::Z(z)) => RECT { left: p.x.round() as i32, top: p.y.round() as i32, right: (p.x + z.width).round() as i32, bottom: (p.y + z.height).round() as i32 }, _ => RECT::default() };
    let (title, desc, raw) = (clean(&v[2].s(), 90), clean(&v[3].s(), 90), v[4].clone());
    // a label's words are its value on the mac; a field's name may be only its placeholder
    let (name, value) = match ct {
        50020 => (if title.is_empty() { clean(&raw.s(), 90) } else { title }, String::new()),
        50002 | 50013 | 50019 | 50015 | 50014 | 50012 | 50016 => (if title.is_empty() { desc } else { title }, if matches!(ct, 50015 | 50012 | 50016) { raw.s() } else { String::new() }),
        _ => (if !title.is_empty() { title } else if !desc.is_empty() { desc } else { clean(&v[13].s(), 90) }, raw.s()),
    };
    let toggle = if matches!(ct, 50002) { match &raw { V::N(n) => Some(*n as i32), V::B(b) => Some(i32::from(*b)), _ => None } } else { None };
    let selected = v[11].b() == Some(true) || (matches!(ct, 50013 | 50019) && raw.b() == Some(true));
    Props { ct, name, value, rect, enabled: v[7].b().unwrap_or(true), focused: v[8].b() == Some(true), password: sub == "AXSecureTextField", toggle, expanded: v[12].b(), selected, ident: v[9].s(), url: v[14].s(), kids: match &v[10] { V::L(l) => l.iter().map(|k| k.ax()).collect(), _ => vec![] } }
}

fn kind(ct: i32) -> &'static str {
    match ct {
        50000 => "button", 50001 => "calendar", 50002 => "checkbox", 50003 => "combobox", 50004 => "edit",
        50005 => "link", 50006 => "image", 50007 => "item", 50008 => "list", 50009 => "menu",
        50010 => "menubar", 50011 => "menuitem", 50012 => "progress", 50013 => "radio", 50014 => "scrollbar",
        50015 => "slider", 50016 => "spinner", 50017 => "statusbar", 50018 => "tabs", 50019 => "tab",
        50020 => "text", 50021 => "toolbar", 50022 => "tooltip", 50023 => "tree", 50024 => "treeitem",
        50025 => "custom", 50026 => "group", 50027 => "thumb", 50028 => "grid", 50029 => "row",
        50030 => "document", 50031 => "splitbutton", 50032 => "window", 50033 => "pane", 50034 => "header",
        50035 => "column", 50036 => "table", 50037 => "titlebar", 50038 => "separator", 50040 => "appbar",
        _ => "element",
    }
}

/// Things you act on.
fn interactive(ct: i32) -> bool {
    matches!(ct, 50000 | 50002 | 50003 | 50004 | 50005 | 50007 | 50011 | 50013 | 50015 | 50016 | 50019 | 50024 | 50029 | 50030 | 50031 | 50035 | 50001)
}

/// Containers worth a line when they have a name: they tell the model where things are.
fn container(ct: i32) -> bool {
    matches!(ct, 50008 | 50009 | 50010 | 50017 | 50018 | 50021 | 50023 | 50026 | 50028 | 50032 | 50033 | 50036 | 50040)
}

/// Items in long lists we fold after this many.
const LIST_CAP: usize = 40;
const LINE_CAP: usize = 450;
/// look with find answers with at most this many matches
const FIND_CAP: usize = 40;

/// "https://www.site.com/a/b?x=1" -> "site.com"
fn host_of(u: &str) -> &str {
    let rest = u.split("://").nth(1).unwrap_or("");
    let h = rest.split(['/', '?', '#']).next().unwrap_or("");
    h.strip_prefix("www.").unwrap_or(h)
}

/// A link's address, short: the path on the page's own site, the site and path elsewhere, nothing for ad servers.
fn short_url(u: &str, page: &str) -> String {
    let h = host_of(u);
    if ad_host(h) { return String::new(); }
    let rest = u.split("://").nth(1).unwrap_or("");
    let path = rest.find('/').map(|i| &rest[i..]).unwrap_or("/");
    let path = path.split('#').next().unwrap_or(path);
    // long tracking queries say nothing to the agent; short ones (search?q=…) are kept
    let path = match path.split_once('?') { Some((p, q)) if q.len() > 40 => p, _ => path };
    if !page.is_empty() && (h == page || h.ends_with(&format!(".{page}"))) { path.to_string() } else { format!("{h}{}", if path == "/" { "" } else { path }) }
}

fn ad_host(h: &str) -> bool {
    const ADS: [&str; 22] = ["doubleclick.net", "googlesyndication.com", "googleadservices.com", "adnxs.com", "criteo.com", "criteo.net", "taboola.com",
        "outbrain.com", "amazon-adsystem.com", "adform.net", "smartadserver.com", "teads.tv", "rubiconproject.com", "pubmatic.com", "openx.net",
        "adsrvr.org", "moatads.com", "2mdn.net", "yieldlove.com", "geoedge.be", "media.net", "adservice.google.com"];
    ADS.iter().any(|a| h == *a || h.ends_with(&format!(".{a}")))
}

fn ad_word(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    matches!(n.as_str(), "advertisement" | "advertisements" | "ad" | "ads" | "sponsored" | "reklam" | "reklamlar" | "sponsorlu" | "anzeige" | "werbung"
        | "publicité" | "publicite" | "publicidad" | "pubblicità" | "publicidade" | "advertentie" | "reklama" | "реклама" | "广告" | "広告" | "광고" | "إعلان")
}

fn clean(s: &str, max: usize) -> String {
    let s: String = s.chars().filter(|c| !matches!(*c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')).collect();
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > max { format!("{}…", one.chars().take(max).collect::<String>()) } else { one }
}

impl Uia {
    pub fn new() -> Res<Self> {
        if let Some(e) = crate::mac::need_access() { return Err(e) }
        Ok(Uia { ids: HashMap::new(), next: 1, find: None, browser: false, in_doc: false, main: false, hidden: 0, below: vec![], below_n: 0, page_host: String::new(), ad_seen: false, ads: 0, clip: RECT::default() })
    }

    /// Adds text read from the window's picture to a window that lists almost nothing (Blender, games, canvases).
    pub fn add_text(&mut self, snap: &mut Snapshot, items: Vec<(String, RECT)>) {
        snap.drawn = true;
        if items.is_empty() { return; }
        let Some(root) = crate::win::ax_window(HWND(snap.hwnd as _)) else { return };
        let mut used: std::collections::HashSet<u32> = snap.nodes.iter().map(|n| n.id).collect();
        for (t, r) in items {
            let t = clean(&t, 60);
            // the same text at about the same place keeps its number between reads
            let mut h: i32 = 0;
            for b in t.bytes() { h = h.wrapping_mul(31).wrapping_add(b as i32); }
            let mut key = vec![-7, h, r.left / 24, r.top / 12];
            let mut id = self.id_for(&key);
            while used.contains(&id) { key.push(1); id = self.id_for(&key); }
            used.insert(id);
            snap.nodes.push(Node { id, line: format!("ocr \"{t}\""), depth: 0, rect: r, elem: root.clone(), key, ocr: true });
        }
    }

    /// Adds what goggles found in a window that draws itself: controls with the words on them, and the text that is on
    /// none. `old` is the last list of the same window: a control seen there keeps its number, and stays listed while
    /// the model is a little less sure of it.
    pub fn add_controls(&mut self, snap: &mut Snapshot, old: Option<&Snapshot>, controls: Vec<crate::goggles::Control>, texts: Vec<(String, RECT)>) {
        let area = |r: &RECT| (r.right - r.left).max(0) as i64 * (r.bottom - r.top).max(0) as i64;
        let same = |a: &RECT, b: &RECT| {
            let i = area(&RECT { left: a.left.max(b.left), top: a.top.max(b.top), right: a.right.min(b.right), bottom: a.bottom.min(b.bottom) });
            i * 2 > area(a) + area(b) - i
        };
        let from = snap.nodes.len();
        self.add_text(snap, texts);
        let Some(root) = crate::win::ax_window(HWND(snap.hwnd as _)) else { return };
        let mut used: std::collections::HashSet<u32> = snap.nodes.iter().map(|n| n.id).collect();
        let before: Vec<&Node> = old.map(|o| o.nodes.iter().filter(|n| n.key.first() == Some(&-8)).collect()).unwrap_or_default();
        for c in controls {
            // Windows listed this one itself (a title bar button)
            if snap.nodes[..from].iter().any(|n| same(&n.rect, &c.rect)) { continue; }
            let was = before.iter().find(|n| !used.contains(&n.id) && same(&n.rect, &c.rect));
            if c.score < crate::goggles::SURE && was.is_none() { continue; }
            let (id, key) = match was {
                Some(n) => (n.id, n.key.clone()),
                None => {
                    let mut key = vec![-8, c.rect.left / 8, c.rect.top / 8];
                    let mut id = self.id_for(&key);
                    while used.contains(&id) { key.push(1); id = self.id_for(&key); }
                    (id, key)
                }
            };
            used.insert(id);
            let name = clean(&c.name, 60);
            let line = if name.is_empty() { format!("{} (no label)", c.kind) } else { format!("{} \"{name}\"", c.kind) };
            // the kind can waver between two reads (button, link) while the control is the same
            let line = match was { Some(n) if n.line.split_once(' ').map(|x| x.1) == line.split_once(' ').map(|x| x.1) => n.line.clone(), _ => line };
            snap.nodes.push(Node { id, line, depth: 0, rect: c.rect, elem: root.clone(), key, ocr: true });
        }
        // top to bottom, left to right, as a person would read it
        snap.nodes[from..].sort_by_key(|n| ((n.rect.top + n.rect.bottom) / 2 / 16, n.rect.left));
    }

    fn id_for(&mut self, key: &[i32]) -> u32 {
        if let Some(i) = self.ids.get(key) { return *i; }
        let i = self.next;
        self.next += 1;
        self.ids.insert(key.to_vec(), i);
        i
    }

    /// Reads the given windows (the first is the main one) into a snapshot; an open menu of the app comes first, its menu bar last.
    pub fn snapshot(&mut self, roots: &[HWND], header: String) -> Res<Snapshot> {
        if let Some(e) = crate::mac::need_access() { return Err(e) }
        let mut snap = Snapshot { hwnd: roots.first().map(|h| h.0 as isize).unwrap_or(0), header, nodes: vec![], notes: vec![], drawn: false };
        self.in_doc = false; self.hidden = 0; self.below.clear(); self.below_n = 0; self.page_host.clear(); self.ad_seen = false; self.ads = 0;
        let Some(first) = roots.first().copied() else { return Ok(snap) };
        let Some(app) = crate::win::ax_app(first) else { return Err("could not read the window: its app is gone".into()) };
        // Chromium and Electron build their tree only for a reader that asks for it
        app.set_bool("AXManualAccessibility", true); app.set_bool("AXEnhancedUserInterface", true);
        let Some(win) = crate::win::ax_window(first) else { return Err("could not read the window (no Accessibility element for it)".into()) };
        let vs = crate::win::virtual_screen(); let wr = crate::win::rect(first);
        self.clip = RECT { left: wr.left.max(vs.left), top: wr.top.max(vs.top), right: wr.right.min(vs.right), bottom: wr.bottom.min(vs.bottom) };
        // an open menu (a context menu, or one from the menu bar) lies over everything: read it first
        let mut menu = app.el("AXFocusedUIElement").filter(|f| matches!(f.get("AXRole").s().as_str(), "AXMenuItem" | "AXMenu"));
        for _ in 0..6 { match &menu { Some(m) if m.get("AXRole").s() != "AXMenu" => menu = m.el("AXParent"), _ => break } }
        if let Some(m) = menu { let keep = self.clip; self.clip = crate::win::virtual_screen(); self.main = false; let mut seen = 0; self.walk(&m, 0, "", &mut snap, &mut seen, true); self.clip = keep; snap.notes.push(String::new()); }
        self.main = true; let mut seen = 0usize; self.walk(&win, 0, "", &mut snap, &mut seen, false);
        // the app's menu bar: its top items, to open with a click (cmd shortcuts are faster when known)
        if self.find.is_none() && let Some(bar) = app.el("AXMenuBar") {
            let items: Vec<String> = bar.kids().iter().skip(1).map(|k| clean(&k.get("AXTitle").s(), 30)).filter(|t| !t.is_empty()).collect();
            if !items.is_empty() { snap.notes.push(format!("(menu bar: {}. Open one with click on its name in look with find, or use its cmd shortcut.)", items.join(", "))); }
        }
        if snap.nodes.len() >= LINE_CAP { snap.notes.push(format!("(list cut at {LINE_CAP} lines; focus a smaller area or scroll)")); }
        if self.browser {
            if self.below_n > 0 { snap.notes.push(format!("(off screen on this page: {} more things to click or fill, e.g. {}. look with find: \"their words\" gives their numbers; clicking one scrolls to it.)", self.below_n, self.below.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", "))); }
            if self.ads > 0 { snap.notes.push(format!("({} ads hidden)", self.ads)); }
            if self.hidden > 0 { snap.notes.push(format!("(browser: only the page and the address bar are listed; {} tab, bookmark and toolbar buttons are hidden. look with all: true lists them.)", self.hidden)); }
        }
        Ok(snap)
    }

    fn walk(&mut self, el: &Ax, depth: usize, parent_name: &str, snap: &mut Snapshot, seen: &mut usize, popup: bool) {
        if snap.nodes.len() >= LINE_CAP || *seen > 6000 || depth > 60 { return; }
        *seen += 1;
        let p = props(el); let (ct, name, rect) = (p.ct, p.name.clone(), p.rect);
        let c = self.clip; let off = rect.right <= c.left || rect.left >= c.right || rect.bottom <= c.top || rect.top >= c.bottom;
        let visible = !off && rect.right > rect.left && rect.bottom > rect.top;
        let was_in_doc = self.in_doc;
        let nested_doc = self.browser && ct == 50030 && was_in_doc;
        let doc_start = snap.nodes.len();
        let ad_before = self.ad_seen;
        if nested_doc { self.ad_seen = false; }
        if self.browser && ct == 50030 && !was_in_doc && self.page_host.is_empty() { self.page_host = host_of(&p.url).to_string(); }
        if self.browser && ct == 50030 { self.in_doc = true; }
        let is_ad = self.browser && was_in_doc && (ad_word(&name) || (ct == 50005 && ad_host(host_of(&p.url))));
        if is_ad { self.ad_seen = true; }
        let visible = visible && !is_ad;
        if self.browser && self.in_doc && off && interactive(ct) && ct != 50030 && !name.is_empty() {
            self.below_n += 1;
            if self.below.len() < 6 && !self.below.contains(&name) { self.below.push(clean(&name, 40)); }
        }
        let skip = self.browser && self.main && !self.in_doc && visible && interactive(ct) && ct != 50004;
        if skip { self.hidden += 1; }
        let visible = visible && !skip;
        let (visible, found_off) = match &self.find {
            Some(q) if snap.nodes.len() < FIND_CAP => {
                let has_box = rect.right > rect.left && rect.bottom > rect.top;
                let mut hay = name.to_lowercase();
                if !matches!(ct, 50005 | 50030) && !p.value.is_empty() { hay.push(' '); hay.push_str(&p.value.to_lowercase()); }
                let hit = !is_ad && !skip && has_box && hay.contains(q.as_str()) && (interactive(ct) || ct == 50020);
                (hit, hit && off)
            }
            Some(_) => (false, false),
            None => (visible, false),
        };
        let mut printed = false;
        let mut my_name = parent_name.to_string();
        if visible && let Some(mut line) = self.describe(&p, parent_name, popup && depth == 0) {
            if found_off { line.push_str(" (off screen: click scrolls to it)"); }
            let depth = if self.find.is_some() { 0 } else { depth };
            let key = vec![-2, el.hash(), ct];
            let id = self.id_for(&key);
            snap.nodes.push(Node { id, line, depth, rect, elem: el.clone(), key, ocr: false });
            printed = true;
            if !name.is_empty() { my_name = name.clone(); }
        }
        let mut items = 0usize; let mut folded = 0usize;
        let row = printed && matches!(ct, 50007 | 50029 | 50024);
        let my_idx = snap.nodes.len().saturating_sub(1);
        let mut cells: Vec<String> = vec![];
        for k in &p.kids {
            if row {
                // the columns of a row (date, kind, size) read better on the row's own line
                let kp = k.many(&["AXRole", "AXTitle", "AXValue"]); let kr = kp[0].s();
                if matches!(kr.as_str(), "AXStaticText" | "AXTextField" | "AXCell") {
                    let mut v = clean(&kp[2].s(), 60); if v.is_empty() { v = clean(&kp[1].s(), 60); }
                    if v.is_empty() && kr == "AXCell" { if let Some(t) = k.kids().first() { v = clean(&t.get("AXValue").s(), 60); } }
                    if !v.is_empty() && v != name && cells.len() < 5 && !cells.contains(&v) { cells.push(v); }
                    if kr != "AXCell" || !cells.is_empty() { continue; }
                }
            }
            let kr = k.get("AXRole").s();
            if matches!(kr.as_str(), "AXRow" | "AXCell") {
                items += 1;
                if items > LIST_CAP && self.find.is_none() {
                    if let Some(r) = k.frame() { if !(r.right <= c.left || r.left >= c.right || r.bottom <= c.top || r.top >= c.bottom) { folded += 1; } }
                    continue;
                }
            }
            self.walk(k, depth + usize::from(printed), &my_name, snap, seen, popup);
        }
        self.in_doc = was_in_doc;
        if nested_doc {
            let useful = snap.nodes[doc_start..].iter().any(|n| !matches!(n.line.split(' ').next().unwrap_or(""), "document" | "text" | "image" | "group" | "pane"));
            if self.ad_seen || !useful {
                if self.ad_seen { self.ads += 1; }
                snap.nodes.truncate(doc_start);
                self.ad_seen = ad_before;
                return;
            }
            self.ad_seen = ad_before;
        }
        if !cells.is_empty() && let Some(last) = snap.nodes.get_mut(my_idx) { last.line.push_str(" | "); last.line.push_str(&cells.join(" | ")); }
        if folded > 0 { snap.notes.push(format!("{}… {folded} more items in this list (look with find: \"words\" to reach one, or scroll)", " ".repeat((depth + 1).min(8)))); }
    }

    fn describe(&self, p: &Props, parent_name: &str, top: bool) -> Option<String> {
        let (ct, name) = (p.ct, p.name.as_str());
        let show = if interactive(ct) { true }
            else if ct == 50020 { !name.is_empty() && !parent_name.contains(name) }
            else if container(ct) { !name.is_empty() || top }
            else if ct == 50006 { !name.is_empty() && !parent_name.contains(name) }
            else if ct == 50012 { !name.is_empty() && name != parent_name }
            else if ct == 50025 || ct == 50034 { !name.is_empty() && name != parent_name }
            else { false };
        if !show { return None; }
        let mut s = String::from(kind(ct));
        if !name.is_empty() { let _ = write!(s, " \"{name}\""); }
        else if !p.ident.is_empty() && p.ident.len() < 40 && !p.ident.starts_with('_') && !p.ident.chars().all(|c| c.is_ascii_digit()) { let _ = write!(s, " #{}", p.ident); }
        else if interactive(ct) && !matches!(ct, 50004 | 50030 | 50007 | 50029) { s.push_str(" (no label)"); }
        let value = if ct == 50005 { p.url.clone() } else { p.value.clone() };
        if !value.is_empty() && value != name {
            if p.password { s.push_str(" =\"•••\""); }
            else if value.starts_with("http://") || value.starts_with("https://") { let u = short_url(&value, &self.page_host); if !u.is_empty() { let _ = write!(s, " =\"{}\"", clean(&u, 70)); } }
            else { let _ = write!(s, " =\"{}\"", clean(&value, 120)); }
        }
        match p.toggle { Some(0) => s.push_str(" unchecked"), Some(1) => s.push_str(" checked"), Some(2) => s.push_str(" mixed"), _ => {} }
        match p.expanded { Some(false) if !matches!(ct, 50011 | 50005) => s.push_str(" collapsed"), Some(true) if !matches!(ct, 50011 | 50005) => s.push_str(" expanded"), _ => {} }
        if p.selected { s.push_str(" selected"); }
        if !p.enabled { s.push_str(" disabled"); }
        if p.focused { s.push_str(" focused"); }
        Some(s)
    }

    /// True when the element lies outside its window (scrolled away).
    pub fn offscreen(&self, el: &Ax) -> bool {
        let (Some(r), Some(w)) = (el.frame(), el.el("AXWindow").and_then(|w| w.frame())) else { return false };
        r.right <= w.left || r.left >= w.right || r.bottom <= w.top || r.top >= w.bottom
    }
    /// Asks the app to scroll the element into view. False when it cannot.
    pub fn scroll_into_view(&self, el: &Ax) -> bool { el.act("AXScrollToVisible") }
    pub fn current_rect(&self, el: &Ax) -> Option<RECT> { el.frame().filter(|r| r.right > r.left && r.bottom > r.top) }

    /// None when the element at `pt` is `target`, inside it, or contains it; else what covers it.
    pub fn hits(&self, target: &Node, pt: POINT) -> Res<Option<String>> {
        let Some(hit) = Ax::system().at(pt.x as f32, pt.y as f32) else { return Ok(None) };
        let mut cur = Some(hit.clone());
        for _ in 0..8 { let Some(c) = cur else { break }; if c == target.elem { return Ok(None); } cur = c.el("AXParent"); }
        let mut cur = Some(target.elem.clone());
        for _ in 0..3 { let Some(c) = cur else { break }; cur = c.el("AXParent"); if let Some(p) = &cur && *p == hit { return Ok(None); } }
        let hp = props(&hit); let (a, b) = (hit.pid(), target.elem.pid());
        if a as u32 == std::process::id() { return Ok(None); }
        if a == b && hp.name.trim().is_empty() && matches!(hp.ct, 50033 | 50026 | 50025) { return Ok(None); }
        if a == b && hp.ct == 50030 { return Ok(None); }
        Ok(Some(format!("{} \"{}\"", kind(hp.ct), clean(&hp.name, 60))))
    }

    /// Full text of an element: its value, or the words of everything inside it.
    pub fn read(&self, el: &Ax, max: usize) -> String {
        let v = el.get("AXValue").s(); if !v.is_empty() && el.get("AXRole").s() != "AXWebArea" { return v.chars().take(max).collect(); }
        let mut out = String::new(); let mut n = 0usize;
        fn go(e: &Ax, out: &mut String, n: &mut usize, max: usize) {
            if out.len() > max || *n > 4000 { return } *n += 1;
            let p = e.many(&["AXRole", "AXTitle", "AXValue", "AXDescription", "AXChildren"]);
            let words = match p[0].s().as_str() { "AXStaticText" | "AXTextField" | "AXTextArea" => p[2].s(), _ => { let t = p[1].s(); if t.is_empty() { p[3].s() } else { t } } };
            if !words.trim().is_empty() { if !out.is_empty() { out.push('\n'); } out.push_str(words.trim()); }
            if let V::L(l) = &p[4] { for k in l { go(&k.ax(), out, n, max); } }
        }
        go(el, &mut out, &mut n, max); out.chars().take(max).collect()
    }

    /// Makes two reads of the same element share an id when a provider hands out new
    /// runtime ids for unchanged elements.
    pub fn rematch(&mut self, old: &Snapshot, new: &mut Snapshot) {
        let old_ids: std::collections::HashSet<u32> = old.nodes.iter().map(|n| n.id).collect();
        let new_ids: std::collections::HashSet<u32> = new.nodes.iter().map(|n| n.id).collect();
        let mut gone: HashMap<String, Vec<u32>> = HashMap::new();
        for n in old.nodes.iter().filter(|n| !new_ids.contains(&n.id)) {
            gone.entry(n.line.clone()).or_default().push(n.id);
        }
        for n in new.nodes.iter_mut().filter(|n| !old_ids.contains(&n.id)) {
            if let Some(v) = gone.get_mut(&n.line) {
                if !v.is_empty() {
                    let oid = v.remove(0);
                    n.id = oid;
                    self.ids.insert(n.key.clone(), oid);
                }
            }
        }
    }

    /// Current value of a field, when it has one.
    pub fn value(&self, el: &Ax) -> Option<String> { match el.get("AXValue") { V::S(s) => Some(s), V::N(n) => Some(n.to_string()), _ => None } }
    /// Writes a field's value directly. False when the field does not allow it.
    pub fn set_value(&self, el: &Ax, v: &str) -> bool { el.settable("AXValue") && el.set_str("AXValue", v) }
}

/// What changed between two reads of the same window, as short lines.
pub fn diff(old: &Snapshot, new: &Snapshot) -> Option<String> {
    let om: HashMap<u32, &Node> = old.nodes.iter().map(|n| (n.id, n)).collect();
    let nm: HashMap<u32, &Node> = new.nodes.iter().map(|n| (n.id, n)).collect();
    let mut out = String::new();
    let mut count = 0usize;
    for n in &new.nodes {
        match om.get(&n.id) {
            None => { let _ = writeln!(out, "+ [{}] {}", n.id, n.line); count += 1; }
            Some(o) if o.line != n.line => { let _ = writeln!(out, "~ [{}] {}", n.id, n.line); count += 1; }
            _ => {}
        }
    }
    let removed: Vec<&Node> = old.nodes.iter().filter(|n| !nm.contains_key(&n.id)).collect();
    if removed.len() > 12 {
        let _ = writeln!(out, "- {} elements are gone", removed.len());
        count += removed.len();
    } else {
        for n in removed { let _ = writeln!(out, "- [{}] {}", n.id, n.line); count += 1; }
    }
    // when most of the window changed, the whole list is easier to read
    if count > 25 && count * 2 > new.nodes.len() { return None; }
    if out.is_empty() { out.push_str("(no visible change)\n"); }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_drops_invisible_marks_and_folds_space() {
        assert_eq!(clean("\u{200e}11/\u{200e}22/2026  \n 5:06 PM", 90), "11/22/2026 5:06 PM");
        assert_eq!(clean("abcdef", 4), "abcd…");
    }

    #[test]
    fn control_kinds_have_short_names() {
        assert_eq!(kind(50000), "button");
        assert_eq!(kind(50004), "edit");
        assert!(interactive(50011) && !interactive(50020));
    }
}
