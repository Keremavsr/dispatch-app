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
pub struct Node {
    pub id: u32,
    pub line: String,
    pub depth: usize,
    pub rect: RECT,
    pub elem: IUIAutomationElement,
    pub key: Vec<i32>,
}

pub struct Snapshot {
    pub hwnd: isize,
    pub header: String,
    pub nodes: Vec<Node>,
    pub notes: Vec<String>,
}

impl Snapshot {
    pub fn get(&self, id: u32) -> Option<&Node> { self.nodes.iter().find(|n| n.id == id) }

    pub fn render(&self) -> String {
        let mut s = String::new();
        s.push_str(&self.header);
        s.push('\n');
        for n in &self.nodes {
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
            Ok(Uia { auto, cache, ids: HashMap::new(), next: 1 })
        }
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
        let mut snap = Snapshot { hwnd: roots.first().map(|h| h.0 as isize).unwrap_or(0), header, nodes: vec![], notes: vec![] };
        for (i, h) in roots.iter().enumerate() {
            let root = match unsafe { self.auto.ElementFromHandleBuildCache(*h, &self.cache) } {
                Ok(r) => r,
                Err(err) => { if i == 0 { return Err(format!("could not read the window: {err}")); } continue; }
            };
            if i > 0 { snap.notes.push(String::new()); }
            let mut seen = 0usize;
            self.walk(&root, 0, "", &mut snap, &mut seen, i > 0);
        }
        if snap.nodes.len() >= LINE_CAP {
            snap.notes.push(format!("(list cut at {LINE_CAP} lines; focus a smaller area or scroll)"));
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

        let mut printed = false;
        let mut my_name = parent_name.to_string();
        if visible {
            if let Some(line) = self.describe(el, ct, &name, parent_name, popup && depth == 0) {
                let key = match cached(el, UIA_RuntimeIdPropertyId) {
                    Var::Ints(v) if !v.is_empty() => v,
                    _ => vec![-1, ct, snap.nodes.len() as i32, name.len() as i32],
                };
                let id = self.id_for(&key);
                snap.nodes.push(Node { id, line, depth, rect, elem: el.clone(), key });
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
                if items > LIST_CAP {
                    let koff = unsafe { k.CachedIsOffscreen() }.map(|b| b.as_bool()).unwrap_or(false);
                    if !koff { folded += 1; }
                    continue;
                }
            }
            self.walk(&k, depth + usize::from(printed), &my_name, snap, seen, popup);
        }
        if !cells.is_empty() {
            if let Some(last) = snap.nodes.get_mut(my_idx) {
                last.line.push_str(" | ");
                last.line.push_str(&cells.join(" | "));
            }
        }
        if folded > 0 {
            snap.notes.push(format!("{}… {folded} more items in this list (scroll to see them)", " ".repeat((depth + 1).min(8))));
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
        } else if ct == 50012 || ct == 50006 {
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
            if password { s.push_str(" =\"•••\""); } else { let _ = write!(s, " =\"{}\"", clean(&value, 120)); }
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
