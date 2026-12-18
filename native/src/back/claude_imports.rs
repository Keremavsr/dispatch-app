//! Claude Code's @imports in CLAUDE.md files. An import is "@<path>" at the start of a line or after a space, outside code fences; a
//! space inside the path is written "\ ". The path is ~/..., absolute, or relative to its file (then it must end in .md).
use super::js;
use regex::Regex;
use std::sync::LazyLock;
/// at and len are bytes of the text, "@" included.
pub struct Import { pub at: usize, pub len: usize, pub raw: String, pub file: String }
pub fn imports(text: &str, file: &str, home: &str) -> Vec<Import> {
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|[\s\x{FEFF}])@((?:\\ |[^\s\x{FEFF}`])+)").unwrap()); let (mut out, mut fence, mut at) = (vec![], false, 0);
    for line in text.split_inclusive('\n') {
        let t = line.trim_start_matches(js::space); if t.starts_with("```") || t.starts_with("~~~") { fence = !fence; } else if !fence { for m in TOKEN.captures_iter(line) {
            let raw = m[2].trim_end_matches([')', ',', '.', ';']); let p = raw.replace("\\ ", " "); let b = p.as_bytes(); let slash = |i: usize| b.get(i).is_some_and(|c| matches!(c, b'/' | b'\\')); let mine = b.first() == Some(&b'~') && slash(1); let drive = b.first().is_some_and(u8::is_ascii_alphabetic) && b.get(1) == Some(&b':') && slash(2);
            if !mine && !drive && !slash(0) && !p.to_lowercase().ends_with(".md") { continue } let to = if mine { js::join(home, &p[2..]) } else if js::is_absolute(&p) { p.clone() } else { js::resolve(&js::dirname(file), &p) };
            out.push(Import { at: at + m.get(2).unwrap().start() - 1, len: raw.len() + 1, raw: raw.into(), file: to });
        } } at += line.len();
    } out
}
pub fn format(p: &str) -> String { format!("@{}", p.replace('\\', "/").replace(' ', "\\ ")) }
/// Replaces the imports `to` gives a new absolute path for; the rest stays byte for byte.
pub fn rewrite(text: &str, file: &str, home: &str, to: impl Fn(&str) -> Option<String>) -> String { let (mut out, mut at) = (String::new(), 0); for i in imports(text, file, home) { if let Some(n) = to(&i.file).filter(|n| !n.is_empty()) { out += &text[at..i.at]; out += &format(&n); at = i.at + i.len; } } out + &text[at..] }
