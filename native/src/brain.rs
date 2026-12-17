//! The second brain's plain logic: notes, the filters of the list, where a [[link]] leads, and the map's layout. Nothing here draws.
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Default, Debug)]
pub struct Note { pub path: String, pub title: String, pub kind: String, pub summary: String, pub project: String, pub pinned: bool, pub visibility: String, pub updated: String, pub archived: bool, pub hidden: bool, pub sha: String }
impl Note {
    pub fn read(v: &Value) -> Self { let g = |k: &str| v[k].as_str().unwrap_or("").to_string(); let b = |k: &str| v[k] == Value::Bool(true); Self { path: g("path"), title: g("title"), kind: g("kind"), summary: g("summary"), project: g("project"), pinned: b("pinned"), visibility: g("visibility"), updated: g("updated"), archived: b("archived"), hidden: b("hidden"), sha: g("sha256") } }
    pub fn lesson(&self) -> bool { lesson(&self.kind, &self.path) }
    /// The group a note is drawn in: its project, or its top folder.
    pub fn group(&self) -> String {
        if self.archived { return "Arsiv".into() } let parts: Vec<&str> = self.path.split('/').collect();
        if parts.len() > 2 && parts[0].eq_ignore_ascii_case("projeler") { parts[1].into() } else if parts.len() > 1 { parts[0].into() } else { "/".into() }
    }
}
pub fn lesson(kind: &str, path: &str) -> bool { matches!(fold(kind).as_str(), "lesson" | "pattern" | "ders" | "kalip") || { let p = path.to_lowercase(); p.starts_with("knowledge/dersler/") || p.starts_with("knowledge/kaliplar/") } }
pub fn fold(s: &str) -> String { s.chars().map(|c| match c { 'ı' | 'İ' => 'i', 'ş' | 'Ş' => 's', 'ğ' | 'Ğ' => 'g', 'ü' | 'Ü' => 'u', 'ö' | 'Ö' => 'o', 'ç' | 'Ç' => 'c', c => c }).collect::<String>().to_lowercase() }

/// Which note a [[link]] written in `from` means: the exact path, one next to the note, a unique ending, a file name or a title.
pub fn resolve(notes: &[Note], raw: &str, from: &str) -> Option<String> {
    let t = raw.trim_start_matches("[[").trim_end_matches("]]"); let t = t.split('|').next()?.split('#').next()?.trim().replace('\\', "/"); let t = t.strip_prefix("./").or(t.strip_prefix('/')).unwrap_or(&t); if t.is_empty() { return None }
    let by = |p: &str| { let p = p.to_lowercase(); notes.iter().find(|n| { let x = n.path.to_lowercase(); x == p || x == format!("{p}.md") }).map(|n| n.path.clone()) };
    if let Some(p) = by(t) { return Some(p) }
    if t.contains('/') {
        let mut rel: Vec<&str> = vec![]; let here: Vec<&str> = from.split('/').collect(); for s in here[..here.len() - 1].iter().copied().chain(t.split('/')) { if s == ".." { rel.pop(); } else if !s.is_empty() && s != "." { rel.push(s); } }
        if let Some(p) = by(&rel.join("/")) { return Some(p) }
        let end = format!("/{}", t.to_lowercase()); let tail: Vec<_> = notes.iter().filter(|n| { let x = n.path.to_lowercase(); x.ends_with(&end) || x.ends_with(&format!("{end}.md")) }).collect(); if tail.len() == 1 { return Some(tail[0].path.clone()) }
    }
    let stem = |p: &str| { let f = fold(p.rsplit('/').next().unwrap_or(p)); f.strip_suffix(".md").map(String::from).unwrap_or(f) }; let base = stem(t);
    let only = |l: Vec<&Note>| if l.len() == 1 { Some(l[0].path.clone()) } else { None };
    only(notes.iter().filter(|n| stem(&n.path) == base).collect()).or_else(|| only(notes.iter().filter(|n| !n.title.is_empty() && fold(&n.title) == fold(t)).collect()))
}
/// [[links]] become ordinary links the page can catch, and the notes' own hidden comments go away.
pub fn readable(body: &str) -> String {
    let mut out = String::new(); let mut rest = body; let mut inside = false;
    while let Some(i) = rest.find(if inside { "-->" } else { "<!--" }) {
        if inside { rest = &rest[i + 3..]; rest = rest.trim_start_matches([' ', '\t']); rest = rest.strip_prefix("\r\n").or(rest.strip_prefix('\n')).unwrap_or(rest); inside = false; }
        else { let line = rest[..i].rfind('\n').map(|n| n + 1).unwrap_or(0); if rest[line..i].trim().is_empty() && rest[i..].contains("-->") { out += &rest[..line]; rest = &rest[i + 4..]; inside = true; } else { out += &rest[..i + 4]; rest = &rest[i + 4..]; } }
    }
    out += rest; let text = std::mem::take(&mut out); let mut rest = text.as_str(); let mut code = false;
    while let Some(i) = rest.find("[[") {
        code ^= rest[..i].matches("```").count() % 2 == 1; out += &rest[..i]; let after = &rest[i + 2..];
        match after.find("]]").filter(|e| !code && !after[..*e].contains('\n') && *e > 0) { Some(e) => { let inner = &after[..e]; let (to, name) = inner.split_once('|').unwrap_or((inner, inner)); out += &format!("[{}](wiki:{})", name.trim(), hexed(to.trim())); rest = &after[e + 2..]; } None => { out += "[["; rest = after; } }
    }
    out + rest
}
fn hexed(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"/._-".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }
pub fn unhexed(s: &str) -> String { let b = s.as_bytes(); let mut out = vec![]; let mut i = 0; while i < b.len() { if b[i] == b'%' && let Some(n) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) { out.push(n); i += 3; } else { out.push(b[i]); i += 1; } } String::from_utf8_lossy(&out).into_owned() }

#[derive(Clone, Default)]
pub struct Filter { pub folder: String, pub kind: String, pub project: String, pub query: String, pub archived: bool, pub hidden: bool, pub ranked: Vec<String> }
/// The notes that pass, pinned first and then newest; the search's own order wins when there is one.
pub fn filter(notes: &[Note], f: &Filter) -> Vec<usize> {
    let q = fold(f.query.trim()); let rank: HashMap<&str, usize> = f.ranked.iter().enumerate().map(|(i, p)| (p.as_str(), i)).collect();
    let mut l: Vec<usize> = (0..notes.len()).filter(|i| { let n = &notes[*i];
        (f.folder.is_empty() || n.path == f.folder || n.path.starts_with(&format!("{}/", f.folder))) && (f.archived || !n.archived || f.folder.to_lowercase().starts_with("arsiv")) && (f.hidden || !n.hidden)
            && (f.kind.is_empty() || fold(if f.kind == "-" { "" } else { &f.kind }) == fold(&n.kind)) && (f.project.is_empty() || fold(&f.project) == fold(&n.project))
            && (q.is_empty() || rank.contains_key(n.path.as_str()) || fold(&format!("{} {} {} {}", n.title, n.path, n.summary, n.kind)).contains(&q)) }).collect();
    l.sort_by(|a, b| { let (a, b) = (&notes[*a], &notes[*b]); let at = |n: &Note| rank.get(n.path.as_str()).copied().unwrap_or(usize::MAX); at(a).cmp(&at(b)).then(b.pinned.cmp(&a.pinned)).then_with(|| b.updated.cmp(&a.updated)).then_with(|| a.path.cmp(&b.path)) }); l
}
/// Kinds in use, most common first; a note without one counts under "-".
pub fn kinds(notes: &[Note]) -> Vec<(String, usize)> { let mut m: HashMap<&str, usize> = HashMap::new(); for n in notes { *m.entry(if n.kind.is_empty() { "-" } else { &n.kind }).or_default() += 1; } let mut v: Vec<_> = m.into_iter().map(|(k, n)| (k.to_string(), n)).collect(); v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0))); v }
pub fn groups(notes: &[Note]) -> Vec<String> { let mut v: Vec<String> = notes.iter().map(Note::group).collect::<HashSet<_>>().into_iter().collect(); v.sort_by_key(|g| fold(g)); v }

#[derive(Clone, Debug)] pub struct Dot { pub id: String, pub label: String, pub group: String, pub hub: bool, pub x: f32, pub y: f32, vx: f32, vy: f32, pub r: f32, pub pinned: bool, pub lesson: bool, pub archived: bool, pub hidden: bool, pub fixed: bool }
#[derive(Clone, Copy, Debug)] pub struct Link { pub a: usize, pub b: usize, pub hub: bool }
#[derive(Clone, Default)] pub struct Graph { pub dots: Vec<Dot>, pub links: Vec<Link>, pub groups: usize }
/// The same text always gives the same place, so a vault looks the same every time.
fn seed(s: &str) -> f32 { let mut h = 2166136261u32; for c in s.encode_utf16() { h ^= c as u32; h = h.wrapping_mul(16777619); } (h % 100000) as f32 / 100000. }
impl Graph {
    pub fn new(notes: &[Note], edges: &[(String, String)], group: &str, archived: bool) -> Self {
        let shown: Vec<&Note> = notes.iter().filter(|n| (archived || !n.archived) && (group.is_empty() || n.group() == group)).collect(); let mut names: Vec<String> = shown.iter().map(|n| n.group()).collect::<HashSet<_>>().into_iter().collect(); names.sort_by_key(|g| fold(g));
        let (mut dots, mut links, mut at) = (vec![], vec![], HashMap::new()); let wide = if names.len() > 1 { 260. + names.len() as f32 * 8. } else { 0. };
        for (i, g) in names.iter().enumerate() { let a = i as f32 / names.len() as f32 * std::f32::consts::TAU; at.insert(format!("hub:{g}"), dots.len()); dots.push(Dot { id: format!("hub:{g}"), label: g.clone(), group: g.clone(), hub: true, x: a.cos() * wide, y: a.sin() * wide, vx: 0., vy: 0., r: 9., pinned: false, lesson: false, archived: g == "Arsiv", hidden: false, fixed: false }); }
        for n in &shown { let hub = at[&format!("hub:{}", n.group())]; let (a, d) = (seed(&n.path) * std::f32::consts::TAU, 30. + seed(&format!("{}#", n.path)) * 70.); at.insert(n.path.clone(), dots.len()); links.push(Link { a: hub, b: dots.len(), hub: true });
            dots.push(Dot { id: n.path.clone(), label: n.title.clone(), group: n.group(), hub: false, x: dots[hub].x + a.cos() * d, y: dots[hub].y + a.sin() * d, vx: 0., vy: 0., r: if n.pinned { 6. } else if n.lesson() { 5.5 } else { 4. }, pinned: n.pinned, lesson: n.lesson(), archived: n.archived, hidden: n.hidden, fixed: false }); }
        for (from, to) in edges { if let (Some(&a), Some(&b)) = (at.get(from), at.get(to)) && a != b { links.push(Link { a, b, hub: false }); } }
        let mut g = Self { dots, links, groups: names.len() }; for i in 0..300 { g.tick(1. - i as f32 / 300. * 0.9); } g
    }
    /// One step: near dots push each other away, links pull, everything leans to the middle.
    pub fn tick(&mut self, alpha: f32) {
        const CELL: f32 = 80.; let cell = |d: &Dot| ((d.x / CELL).floor() as i32, (d.y / CELL).floor() as i32); let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new(); for (i, d) in self.dots.iter().enumerate() { grid.entry(cell(d)).or_default().push(i); }
        for i in 0..self.dots.len() { let (cx, cy) = cell(&self.dots[i]); for dx in -1..=1 { for dy in -1..=1 { for &j in grid.get(&(cx + dx, cy + dy)).map(|v| v.as_slice()).unwrap_or(&[]) {
            if j <= i { continue } let (n, m) = (&self.dots[i], &self.dots[j]); let (mut x, mut y) = (n.x - m.x, n.y - m.y); let mut d2 = x * x + y * y; if d2 > CELL * CELL { continue }
            if d2 < 0.01 { x = seed(&format!("{}{}", n.id, m.id)) - 0.5; y = seed(&format!("{}{}", m.id, n.id)) - 0.5; d2 = x * x + y * y + 0.01; }
            let s = if n.hub || m.hub { 2400. } else { 900. } * alpha / d2; let n = &mut self.dots[i]; n.vx += x * s; n.vy += y * s; let m = &mut self.dots[j]; m.vx -= x * s; m.vy -= y * s;
        } } } }
        let want = 46. + ((self.dots.len() as f32).sqrt() * 2.).min(80.);
        for l in &self.links { let (a, b) = (&self.dots[l.a], &self.dots[l.b]); let (x, y) = (b.x - a.x, b.y - a.y); let d = (x * x + y * y).sqrt().max(0.001); let f = (d - if l.hub { want } else { 90. }) * if l.hub { 0.06 } else { 0.03 } * alpha / d; let w = |d: &Dot| if d.hub { 0.2 } else { 1. }; let (wa, wb) = (w(a), w(b)); let a = &mut self.dots[l.a]; a.vx += x * f * wa; a.vy += y * f * wa; let b = &mut self.dots[l.b]; b.vx -= x * f * wb; b.vy -= y * f * wb; }
        for n in &mut self.dots { if n.fixed { n.vx = 0.; n.vy = 0.; continue } n.vx = (n.vx - n.x * 0.004 * alpha) * 0.6; n.vy = (n.vy - n.y * 0.004 * alpha) * 0.6; let v = (n.vx * n.vx + n.vy * n.vy).sqrt(); if v > 40. { n.vx *= 40. / v; n.vy *= 40. / v; } n.x += n.vx; n.y += n.vy; }
    }
    /// Left, top, width and height of everything.
    pub fn bounds(&self) -> (f32, f32, f32, f32) { if self.dots.is_empty() { return (-100., -100., 200., 200.) } let f = |m: fn(f32, f32) -> f32, v: fn(&Dot) -> f32| self.dots.iter().map(v).reduce(m).unwrap(); let (x0, y0, x1, y1) = (f(f32::min, |d| d.x), f(f32::min, |d| d.y), f(f32::max, |d| d.x), f(f32::max, |d| d.y)); (x0, y0, (x1 - x0).max(1.), (y1 - y0).max(1.)) }
    pub fn at(&self, x: f32, y: f32, slack: f32) -> Option<usize> { self.dots.iter().enumerate().map(|(i, d)| (i, (d.x - x).hypot(d.y - y), d.r)).filter(|(_, d, r)| *d <= r + slack).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, ..)| i) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn note(path: &str, title: &str) -> Note { Note { path: path.into(), title: title.into(), ..Default::default() } }
    #[test] fn links_find_their_note() {
        let l = [note("Ana/plan.md", "Plan"), note("projeler/a/ozet.md", "Özet"), note("projeler/b/kararlar/ses.md", "Ses")];
        for (raw, from, to) in [("Ana/plan", "", Some("Ana/plan.md")), ("[[plan]]", "", Some("Ana/plan.md")), ("../a/ozet.md", "projeler/b/x.md", Some("projeler/a/ozet.md")), ("kararlar/ses", "", Some("projeler/b/kararlar/ses.md")), ("özet", "", Some("projeler/a/ozet.md")), ("yok", "", None)] { assert_eq!(resolve(&l, raw, from).as_deref(), to, "{raw}"); }
    }
    #[test] fn wiki_links_become_links_and_comments_go() {
        assert_eq!(readable("a\n<!-- x -->\nb [[Ana/iki söz|iki]] c"), "a\nb [iki](wiki:Ana/iki%20s%C3%B6z) c"); assert_eq!(unhexed("Ana/iki%20s%C3%B6z"), "Ana/iki söz"); assert_eq!(readable("```\n[[x]]\n```"), "```\n[[x]]\n```"); assert_eq!(readable("open [[ end"), "open [[ end"); assert_eq!(readable("a <!-- b"), "a <!-- b");
    }
    #[test] fn pinned_come_first_and_archive_stays_away() {
        let mut l = vec![note("a/1.md", "bir"), note("a/2.md", "iki"), note("Arsiv/3.md", "üç")]; l[0].updated = "2026-02-01".into(); l[1].pinned = true; l[2].archived = true; let f = Filter { hidden: true, ..Default::default() };
        assert_eq!(filter(&l, &f), [1, 0]); assert_eq!(filter(&l, &Filter { folder: "Arsiv".into(), ..f.clone() }), [2]); assert_eq!(filter(&l, &Filter { query: "UC".into(), archived: true, ..f }), [2]); assert_eq!(l[2].group(), "Arsiv"); assert_eq!(note("projeler/x/y.md", "").group(), "x");
    }
    #[test] fn the_map_settles_and_is_the_same_every_time() {
        let l: Vec<Note> = (0..120).map(|i| note(&format!("projeler/p{}/n{i}.md", i % 5), "n")).collect(); let e = vec![("projeler/p0/n0.md".to_string(), "projeler/p1/n1.md".to_string())]; let g = Graph::new(&l, &e, "", false);
        assert_eq!((g.dots.len(), g.links.len(), g.groups), (125, 121, 5)); assert!(g.dots.iter().all(|d| d.x.is_finite() && d.x.abs() < 2000.)); let h = Graph::new(&l, &e, "", false); assert!(g.dots.iter().zip(&h.dots).all(|(a, b)| a.x == b.x)); let d = &g.dots[7]; assert_eq!(g.at(d.x, d.y, 0.), Some(7)); assert_eq!(Graph::new(&l, &e, "p1", false).groups, 1);
    }
}
