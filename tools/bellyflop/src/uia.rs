//! Reads the screen as text: the UI Automation tree of the foreground window, turned into
//! a short numbered list, plus the difference between two reads.

use std::collections::HashMap;
use std::fmt::Write as _;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, SAFEARRAY};
use windows::Win32::System::Ole::{SafeArrayAccessData, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData};
use windows::Win32::System::Variant::{VARIANT, VariantClear};
use windows::Win32::UI::Accessibility::*;

pub type Res<T> = Result<T, String>;

fn e<E: std::fmt::Display>(x: E) -> String { x.to_string() }

/// One element we show to the model.
#[derive(Clone)]
pub struct Node {
    pub id: u32,
    pub line: String,
    pub depth: usize,
    pub rect: RECT,
    pub elem: IUIAutomationElement,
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
    pub auto: IUIAutomation,
    cache: IUIAutomationCacheRequest,
    ids: HashMap<Vec<i32>, u32>,
    next: u32,
    /// look with find: list only what matches these words (lower case), on screen or not
    pub find: Option<String>,
    /// Browser mode: list only the page (the document), not tabs, bookmarks and toolbar buttons.
    pub browser: bool,
    in_doc: bool,
    /// walking the browser's main window (not a small bubble such as a translate prompt)
    main: bool,
    hidden: usize,
    below: Vec<String>,
    below_n: usize,
    /// host of the page in front, so links on the same site show only their path
    page_host: String,
    ad_seen: bool,
    ads: usize,
}

const VT_I4: u16 = 3;
const VT_BOOL: u16 = 11;
const VT_BSTR: u16 = 8;
const VT_R8: u16 = 5;
const VT_ARRAY: u16 = 0x2000;

enum Var { None, I(i32), B(bool), S(String), D(f64), Ints(Vec<i32>) }

unsafe fn take(mut v: VARIANT) -> Var {
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        let out = match inner.vt.0 {
            VT_I4 => Var::I(inner.Anonymous.lVal),
            VT_BOOL => Var::B(inner.Anonymous.boolVal.0 != 0),
            VT_BSTR => Var::S(String::from_utf16_lossy(&inner.Anonymous.bstrVal)),
            VT_R8 => Var::D(inner.Anonymous.dblVal),
            x if x == VT_ARRAY | VT_I4 => Var::Ints(ints(inner.Anonymous.parray)),
            _ => Var::None,
        };
        let _ = VariantClear(&mut v);
        out
    }
}

unsafe fn ints(p: *mut SAFEARRAY) -> Vec<i32> {
    unsafe {
        if p.is_null() { return vec![]; }
        let (Ok(lo), Ok(hi)) = (SafeArrayGetLBound(p, 1), SafeArrayGetUBound(p, 1)) else { return vec![] };
        let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
        if SafeArrayAccessData(p, &mut data).is_err() || data.is_null() { return vec![]; }
        let n = (hi - lo + 1).max(0) as usize;
        let v = std::slice::from_raw_parts(data as *const i32, n).to_vec();
        let _ = SafeArrayUnaccessData(p);
        v
    }
}

fn cached(el: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> Var {
    unsafe { el.GetCachedPropertyValueEx(id, true).map(|v| take(v)).unwrap_or(Var::None) }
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
        unsafe {
            let auto: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
                .map_err(e)?;
            let cache = auto.CreateCacheRequest().map_err(e)?;
            for p in [
                UIA_RuntimeIdPropertyId, UIA_NamePropertyId, UIA_ControlTypePropertyId, UIA_BoundingRectanglePropertyId,
                UIA_IsOffscreenPropertyId, UIA_IsEnabledPropertyId, UIA_HasKeyboardFocusPropertyId, UIA_AutomationIdPropertyId,
                UIA_ValueValuePropertyId, UIA_ToggleToggleStatePropertyId, UIA_ExpandCollapseExpandCollapseStatePropertyId,
                UIA_SelectionItemIsSelectedPropertyId, UIA_IsPasswordPropertyId, UIA_ProcessIdPropertyId, UIA_ClassNamePropertyId,
                UIA_IsKeyboardFocusablePropertyId,
            ] {
                cache.AddProperty(p).map_err(e)?;
            }
            cache.SetTreeScope(TreeScope_Subtree).map_err(e)?;
            cache.SetTreeFilter(&auto.ControlViewCondition().map_err(e)?).map_err(e)?;
            Ok(Uia { auto, cache, ids: HashMap::new(), next: 1, find: None, browser: false, in_doc: false, main: false, hidden: 0, below: vec![], below_n: 0, page_host: String::new(), ad_seen: false, ads: 0 })
        }
    }

    /// Adds text read from the window's picture to a window that lists almost nothing (Blender, games, canvases).
    pub fn add_text(&mut self, snap: &mut Snapshot, items: Vec<(String, RECT)>) {
        snap.drawn = true;
        if items.is_empty() { return; }
        let Ok(root) = (unsafe { self.auto.ElementFromHandle(HWND(snap.hwnd as _)) }) else { return };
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
        let Ok(root) = (unsafe { self.auto.ElementFromHandle(HWND(snap.hwnd as _)) }) else { return };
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

    /// Reads the given top-level windows (the first is the main one) into a snapshot.
    pub fn snapshot(&mut self, roots: &[HWND], header: String) -> Res<Snapshot> {
        let mut snap = Snapshot { hwnd: roots.first().map(|h| h.0 as isize).unwrap_or(0), header, nodes: vec![], notes: vec![], drawn: false };
        self.in_doc = false; self.hidden = 0; self.below.clear(); self.below_n = 0; self.page_host.clear(); self.ad_seen = false; self.ads = 0;
        for (i, h) in roots.iter().enumerate() {
            // Some apps (WhatsApp, other WebView2 windows) now and then answer the whole-tree read with a malformed
            // reply. Try once more; if the main window still cannot be listed, read its text from its picture instead.
            let read = || unsafe { self.auto.ElementFromHandleBuildCache(*h, &self.cache) };
            let root = match read().or_else(|_| { std::thread::sleep(std::time::Duration::from_millis(150)); read() }) {
                Ok(r) => r,
                Err(err) => {
                    if i == 0 { crate::settings::log(&format!("uia read failed, using the picture: {err}")); snap.notes.push("(Windows could not list this window's controls; its text was read from its picture)".into()); }
                    continue;
                }
            };
            if i > 0 { snap.notes.push(String::new()); }
            let big = |h: HWND| { let r = crate::win::rect(h); (r.right - r.left) as i64 * (r.bottom - r.top) as i64 };
            let largest = roots.iter().map(|h| big(*h)).max().unwrap_or(0);
            self.main = big(*h) * 2 >= largest;
            let mut seen = 0usize;
            self.walk(&root, 0, "", &mut snap, &mut seen, i > 0);
        }
        if snap.nodes.len() >= LINE_CAP {
            snap.notes.push(format!("(list cut at {LINE_CAP} lines; focus a smaller area or scroll)"));
        }
        if self.browser {
            if self.below_n > 0 {
                snap.notes.push(format!("(off screen on this page: {} more things to click or fill, e.g. {}. look with find: \"their words\" gives their numbers; clicking one scrolls to it.)", self.below_n, self.below.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ")));
            }
            if self.ads > 0 {
                snap.notes.push(format!("({} ads hidden)", self.ads));
            }
            if self.hidden > 0 {
                snap.notes.push(format!("(browser: only the page and the address bar are listed; {} tab, bookmark and toolbar buttons are hidden. look with all: true lists them.)", self.hidden));
            }
        }
        Ok(snap)
    }

    fn walk(&mut self, el: &IUIAutomationElement, depth: usize, parent_name: &str, snap: &mut Snapshot, seen: &mut usize, popup: bool) {
        if snap.nodes.len() >= LINE_CAP { return; }
        *seen += 1;
        let ct = unsafe { el.CachedControlType() }.map(|c| c.0).unwrap_or(0);
        let name = unsafe { el.CachedName() }.map(|b| clean(&String::from_utf16_lossy(&b), 90)).unwrap_or_default();
        let rect = unsafe { el.CachedBoundingRectangle() }.unwrap_or_default();
        let off = unsafe { el.CachedIsOffscreen() }.map(|b| b.as_bool()).unwrap_or(false);
        let visible = !off && rect.right > rect.left && rect.bottom > rect.top;
        let was_in_doc = self.in_doc;
        let nested_doc = self.browser && ct == 50030 && was_in_doc;
        let doc_start = snap.nodes.len();
        let ad_before = self.ad_seen;
        if nested_doc { self.ad_seen = false; }
        if self.browser && ct == 50030 && !was_in_doc && self.page_host.is_empty() {
            if let Var::S(u) = cached(el, UIA_ValueValuePropertyId) { self.page_host = host_of(&u).to_string(); }
        }
        if self.browser && ct == 50030 { self.in_doc = true; }
        // an advert: a link to an ad server, or a frame or link named "Advertisement" in any common language
        let is_ad = self.browser && was_in_doc && (ad_word(&name) || (ct == 50005 && matches!(cached(el, UIA_ValueValuePropertyId), Var::S(ref u) if ad_host(host_of(u)))));
        if is_ad { self.ad_seen = true; }
        let visible = visible && !is_ad;
        if self.browser && self.in_doc && off && interactive(ct) && ct != 50030 && !name.is_empty() {
            self.below_n += 1;
            if self.below.len() < 6 && !self.below.contains(&name) { self.below.push(clean(&name, 40)); }
        }
        // outside the page a browser is tabs, bookmarks and toolbar buttons: keep only the address bar
        let skip = self.browser && self.main && !self.in_doc && visible && interactive(ct) && ct != 50004;
        if skip { self.hidden += 1; }
        let visible = visible && !skip;
        // find: what matches the words anywhere in the window, on screen or not (further down a page, deep in a list)
        let (visible, found_off) = match &self.find {
            Some(q) if snap.nodes.len() < FIND_CAP => {
                let has_box = rect.right > rect.left && rect.bottom > rect.top;
                let mut hay = name.to_lowercase();
                if !matches!(ct, 50005 | 50030) { if let Var::S(v) = cached(el, UIA_ValueValuePropertyId) { hay.push(' '); hay.push_str(&v.to_lowercase()); } }
                let hit = !is_ad && !skip && has_box && hay.contains(q.as_str()) && (interactive(ct) || ct == 50020);
                (hit, hit && off)
            }
            Some(_) => (false, false),
            None => (visible, false),
        };

        let mut printed = false;
        let mut my_name = parent_name.to_string();
        if visible {
            if let Some(mut line) = self.describe(el, ct, &name, parent_name, popup && depth == 0) {
                if found_off { line.push_str(" (off screen: click scrolls to it)"); }
                let depth = if self.find.is_some() { 0 } else { depth };
                let key = match cached(el, UIA_RuntimeIdPropertyId) {
                    Var::Ints(v) if !v.is_empty() => v,
                    _ => vec![-1, ct, snap.nodes.len() as i32, name.len() as i32],
                };
                let id = self.id_for(&key);
                snap.nodes.push(Node { id, line, depth, rect, elem: el.clone(), key, ocr: false });
                printed = true;
                if !name.is_empty() { my_name = name.clone(); }
            }
        }

        let kids = match unsafe { el.GetCachedChildren() } { Ok(k) => k, Err(_) => return };
        let n = unsafe { kids.Length() }.unwrap_or(0);
        let mut items = 0usize;
        let mut folded = 0usize;
        let row = printed && matches!(ct, 50007 | 50029 | 50024);
        let my_idx = snap.nodes.len().saturating_sub(1);
        let mut cells: Vec<String> = vec![];
        for i in 0..n {
            let Ok(k) = (unsafe { kids.GetElement(i) }) else { continue };
            let kct = unsafe { k.CachedControlType() }.map(|c| c.0).unwrap_or(0);
            if row && matches!(kct, 50004 | 50020) {
                // columns of a row (date, type, size) read better on the row's own line
                let v = match cached(&k, UIA_ValueValuePropertyId) { Var::S(s) if !s.trim().is_empty() => s, _ => unsafe { k.CachedName() }.map(|b| String::from_utf16_lossy(&b)).unwrap_or_default() };
                let v = clean(&v, 60);
                if !v.is_empty() && v != name && cells.len() < 5 && !cells.contains(&v) { cells.push(v); }
                continue;
            }
            if matches!(kct, 50007 | 50024 | 50029) {
                items += 1;
                if items > LIST_CAP && self.find.is_none() {
                    let koff = unsafe { k.CachedIsOffscreen() }.map(|b| b.as_bool()).unwrap_or(false);
                    if !koff { folded += 1; }
                    continue;
                }
            }
            self.walk(&k, depth + usize::from(printed), &my_name, snap, seen, popup);
        }
        self.in_doc = was_in_doc;
        if nested_doc {
            // a frame inside the page: drop it when it is an advert or has nothing to click
            let useful = snap.nodes[doc_start..].iter().any(|n| !matches!(n.line.split(' ').next().unwrap_or(""), "document" | "text" | "image" | "group" | "pane"));
            if self.ad_seen || !useful {
                if self.ad_seen { self.ads += 1; }
                snap.nodes.truncate(doc_start);
                self.ad_seen = ad_before;
                return;
            }
            self.ad_seen = ad_before;
        }
        if !cells.is_empty() {
            if let Some(last) = snap.nodes.get_mut(my_idx) {
                last.line.push_str(" | ");
                last.line.push_str(&cells.join(" | "));
            }
        }
        if folded > 0 {
            snap.notes.push(format!("{}… {folded} more items in this list (look with find: \"words\" to reach one, or scroll)", " ".repeat((depth + 1).min(8))));
        }
    }

    fn describe(&self, el: &IUIAutomationElement, ct: i32, name: &str, parent_name: &str, top: bool) -> Option<String> {
        let enabled = unsafe { el.CachedIsEnabled() }.map(|b| b.as_bool()).unwrap_or(true);
        let focused = unsafe { el.CachedHasKeyboardFocus() }.map(|b| b.as_bool()).unwrap_or(false);
        let focusable = unsafe { el.CachedIsKeyboardFocusable() }.map(|b| b.as_bool()).unwrap_or(false);
        let password = matches!(cached(el, UIA_IsPasswordPropertyId), Var::B(true));
        let value = match cached(el, UIA_ValueValuePropertyId) { Var::S(s) => s, _ => String::new() };

        let show = if interactive(ct) {
            true
        } else if ct == 50020 {
            // a label, unless it only repeats its parent
            !name.is_empty() && !parent_name.contains(name)
        } else if container(ct) {
            !name.is_empty() || top
        } else if ct == 50006 {
            // a picture inside a link or button that already says the same thing
            !name.is_empty() && !parent_name.contains(name)
        } else if ct == 50012 {
            !name.is_empty() && name != parent_name
        } else if ct == 50025 || ct == 50034 {
            !name.is_empty() && (focusable || name != parent_name)
        } else {
            false
        };
        if !show { return None; }

        let mut s = String::from(kind(ct));
        if !name.is_empty() {
            let _ = write!(s, " \"{name}\"");
        } else {
            let aid = unsafe { el.CachedAutomationId() }.map(|b| String::from_utf16_lossy(&b)).unwrap_or_default();
            if !aid.is_empty() && aid.len() < 40 && !aid.chars().all(|c| c.is_ascii_digit()) {
                let _ = write!(s, " #{aid}");
            } else if interactive(ct) && !matches!(ct, 50004 | 50030 | 50007 | 50029) {
                s.push_str(" (no label)");
            }
        }
        if !value.is_empty() && value != name {
            if password { s.push_str(" =\"•••\""); }
            else if value.starts_with("http://") || value.starts_with("https://") {
                let u = short_url(&value, &self.page_host);
                if !u.is_empty() { let _ = write!(s, " =\"{}\"", clean(&u, 70)); }
            } else { let _ = write!(s, " =\"{}\"", clean(&value, 120)); }
        }
        match cached(el, UIA_ToggleToggleStatePropertyId) {
            Var::I(0) => s.push_str(" unchecked"),
            Var::I(1) => s.push_str(" checked"),
            Var::I(2) => s.push_str(" mixed"),
            _ => {}
        }
        if !matches!(ct, 50011 | 50005) {
            match cached(el, UIA_ExpandCollapseExpandCollapseStatePropertyId) {
                Var::I(0) => s.push_str(" collapsed"),
                Var::I(1) | Var::I(2) => s.push_str(" expanded"),
                _ => {}
            }
        } else if let Var::I(0) = cached(el, UIA_ExpandCollapseExpandCollapseStatePropertyId) {
            s.push_str(" ▸");
        }
        if let Var::B(true) = cached(el, UIA_SelectionItemIsSelectedPropertyId) { s.push_str(" selected"); }
        if !enabled { s.push_str(" disabled"); }
        if focused { s.push_str(" focused"); }
        Some(s)
    }

    /// Fresh rectangle of an element, or None when it is gone.
    pub fn offscreen(&self, el: &IUIAutomationElement) -> bool {
        unsafe { el.CurrentIsOffscreen() }.map(|b| b.as_bool()).unwrap_or(false)
    }

    /// Asks the app to scroll the element into view (web pages, lists, trees). False when it cannot.
    pub fn scroll_into_view(&self, el: &IUIAutomationElement) -> bool {
        unsafe { el.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId) }.ok().map(|p| unsafe { p.ScrollIntoView() }.is_ok()).unwrap_or(false)
    }

    pub fn current_rect(&self, el: &IUIAutomationElement) -> Option<RECT> {
        unsafe { el.CurrentBoundingRectangle() }.ok().filter(|r| r.right > r.left && r.bottom > r.top)
    }

    /// True when the element at `pt` is `target`, inside it, or contains it.
    pub fn hits(&self, target: &Node, pt: POINT) -> Res<Option<String>> {
        let hit = unsafe { self.auto.ElementFromPoint(pt) }.map_err(e)?;
        let walker = unsafe { self.auto.ControlViewWalker() }.map_err(e)?;
        let same = |a: &IUIAutomationElement, b: &IUIAutomationElement| unsafe { self.auto.CompareElements(a, b) }.map(|x| x.as_bool()).unwrap_or(false);
        // hit inside target?
        let mut cur = Some(hit.clone());
        for _ in 0..8 {
            let Some(c) = cur else { break };
            if same(&c, &target.elem) { return Ok(None); }
            cur = unsafe { walker.GetParentElement(&c) }.ok();
        }
        // target inside hit (providers that hit-test coarsely)?
        let mut cur = Some(target.elem.clone());
        for _ in 0..3 {
            let Some(c) = cur else { break };
            cur = unsafe { walker.GetParentElement(&c) }.ok();
            if let Some(p) = &cur { if same(p, &hit) { return Ok(None); } }
        }
        let n = unsafe { hit.CurrentName() }.map(|b| String::from_utf16_lossy(&b)).unwrap_or_default();
        let ct = unsafe { hit.CurrentControlType() }.map(|c| c.0).unwrap_or(0);
        // Not a real cover: one of Bellyflop's own layers, or a nameless pane of the same app (Electron apps such as
        // Discord-like chats answer the hit test with their page host before they build the full tree).
        let pid = |el: &IUIAutomationElement| unsafe { el.CurrentProcessId() }.unwrap_or(0);
        let (hp, tp) = (pid(&hit), pid(&target.elem));
        if hp as u32 == std::process::id() { return Ok(None); }
        if hp == tp && n.trim().is_empty() && kind(ct) == "pane" { return Ok(None); }
        // A web page answers the hit test with its own document while it lays out (sticky menus, lazy pictures).
        if hp == tp && ct == 50030 { return Ok(None); }
        Ok(Some(format!("{} \"{}\"", kind(ct), clean(&n, 60))))
    }

    /// Full text of an element: document text, value or name.
    pub fn read(&self, el: &IUIAutomationElement, max: usize) -> String {
        unsafe {
            if let Ok(tp) = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
                if let Ok(r) = tp.DocumentRange() {
                    if let Ok(t) = r.GetText(max as i32) { let t = String::from_utf16_lossy(&t); if !t.is_empty() { return t; } }
                }
            }
            if let Ok(vp) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
                if let Ok(v) = vp.CurrentValue() { let v = String::from_utf16_lossy(&v); if !v.is_empty() { return v.chars().take(max).collect(); } }
            }
            // last resort: names of everything inside
            let mut out = String::new();
            if let Ok(c) = el.CurrentName() { out.push_str(&String::from_utf16_lossy(&c)); }
            if let Ok(all) = el.FindAll(TreeScope_Descendants, &self.auto.CreateTrueCondition().unwrap()) {
                let n = all.Length().unwrap_or(0).min(2000);
                for i in 0..n {
                    if let Ok(k) = all.GetElement(i) {
                        if let Ok(nm) = k.CurrentName() { let nm = String::from_utf16_lossy(&nm); if !nm.trim().is_empty() { out.push('\n'); out.push_str(&nm); } }
                    }
                    if out.len() > max { break; }
                }
            }
            out.chars().take(max).collect()
        }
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
    pub fn value(&self, el: &IUIAutomationElement) -> Option<String> {
        unsafe { el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok()?.CurrentValue().ok().map(|b| String::from_utf16_lossy(&b)) }
    }

    /// Writes a field's value directly. False when the field does not allow it.
    pub fn set_value(&self, el: &IUIAutomationElement, v: &str) -> bool {
        unsafe {
            let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) else { return false };
            if p.CurrentIsReadOnly().map(|b| b.as_bool()).unwrap_or(true) { return false; }
            p.SetValue(&windows::core::BSTR::from(v)).is_ok()
        }
    }

    pub fn _iface(&self) -> &IUIAutomation { &self.auto }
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
