//! A block in a project's CLAUDE.md and AGENTS.md that points agents outside Dispatch at the memory vault. Only the text between
//! the two marks is ours; everything around it stays byte for byte.
use super::js::{read_text, trim};
use regex::{NoExpand, Regex};
use std::{fs, io, path::Path, sync::LazyLock};
const START: &str = "<!-- dispatch-vault:start -->"; const END: &str = "<!-- dispatch-vault:end -->";
pub const FILES: [&str; 2] = ["CLAUDE.md", "AGENTS.md"];
static INNER: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?s){START}.*?{END}")).unwrap());
static WHOLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?s)(\r?\n)\r?\n{START}.*?{END}(\r?\n)?|^{START}.*?{END}(\r?\n)?")).unwrap());
pub fn block(root: &str, project: &str, companion: &str) -> String {
    let v = root.replace('\\', "/"); let p = format!("projeler/{project}"); [START.into(), "## Memory vault (managed by Dispatch)".into(), format!("This project's memory lives in one Markdown vault: {v}"), format!("- Main notes, read first: {v}/{companion}/Core.md, Kurallar.md, Last-Session.md, Threads.md"), format!("- This project: {v}/{p}/ (Core.md, Kurallar.md, Kararlar.md, Olgular.md, Threads.md, Last-Session.md)"),
        format!("- Lessons and patterns from every project: {v}/knowledge/dersler/ and {v}/knowledge/kaliplar/"), "- A rule tagged [kapsam: x] applies only in project x.".into(), "Write decisions, rules and the session card to these files, not to a memory of your own. Never write passwords, tokens or keys.".into(), "Dispatch rewrites only the text between these markers.".into(), END.into()].join("\n")
}
/// The text with the block in it; None for a missing file.
pub fn with_block(cur: Option<&str>, text: &str) -> String {
    let eol = if cur.is_some_and(|c| c.contains("\r\n")) { "\r\n" } else { "\n" }; let b = text.replace('\n', eol); let Some(c) = cur.filter(|c| !trim(c).is_empty()) else { return b + eol }; if INNER.is_match(c) { return INNER.replace(c, NoExpand(&b)).into_owned() }
    let mut s = c; while let Some(x) = s.strip_suffix('\n') { s = x.strip_suffix('\r').unwrap_or(x); } format!("{s}{eol}{eol}{b}{eol}")
}
/// True when the file changed.
pub fn write_block(file: &Path, text: &str) -> io::Result<bool> { let cur = read_text(file); let next = with_block(cur.as_deref(), text); if cur.as_deref() == Some(&next) { return Ok(false) } fs::write(file, next)?; Ok(true) }
/// Takes the block and the empty line before it out; a file that only held the block goes away.
pub fn remove_block(file: &Path) -> io::Result<bool> { let Some(cur) = read_text(file).filter(|c| INNER.is_match(c)) else { return Ok(false) }; let next = if WHOLE.is_match(&cur) { WHOLE.replace(&cur, "$1") } else { INNER.replace(&cur, "") }; if trim(&next).is_empty() { fs::remove_file(file)?; } else { fs::write(file, next.as_bytes())?; } Ok(true) }
/// With a vault the block is written, without one it is taken out. The files that changed.
pub fn sync(ws: &Path, vault: Option<(&str, &str, &str)>) -> io::Result<Vec<&'static str>> { let mut out = vec![]; for f in FILES { let p = ws.join(f); if match vault { Some((r, n, c)) => write_block(&p, &block(r, n, c))?, None => remove_block(&p)? } { out.push(f); } } Ok(out) }
