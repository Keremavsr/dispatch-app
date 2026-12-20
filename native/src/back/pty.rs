//! A program in a terminal of its own (Windows' pseudo console, a Unix pty on macOS): agents, shells, custom tools, ssh with a password. Started the way
//! node-pty did it, with no flags: other settings change how typed keys reach the program.

/// file and args, or line: what comes after the file, word for word (cmd reads its line its own way).
#[derive(Default, Clone)]
pub struct Start { pub file: String, pub args: Vec<String>, pub line: Option<String>, pub cwd: String, pub env: Vec<(String, String)>, pub without: Vec<String>, pub cols: u16, pub rows: u16 }
pub enum Said { Text(String), Exit(i64) }

/// One command line from a program and its arguments, quoted as node-pty quotes.
pub fn line_of(file: &str, args: &[String]) -> String {
    let mut out = String::new();
    for (i, a) in std::iter::once(file).chain(args.iter().map(String::as_str)).enumerate() {
        if i > 0 { out.push(' '); } let quote = a.is_empty() || (a.contains([' ', '\t']) && super::js::len(a) > 1 && !(a.starts_with('"') && a.ends_with('"'))); if quote { out.push('"'); } let mut slashes = 0;
        for c in a.chars() { match c { '\\' => slashes += 1, '"' => { out.push_str(&"\\".repeat(slashes * 2 + 1)); out.push('"'); slashes = 0; } c => { out.push_str(&"\\".repeat(slashes)); slashes = 0; out.push(c); } } }
        out.push_str(&"\\".repeat(if quote { slashes * 2 } else { slashes })); if quote { out.push('"'); }
    } out
}
#[cfg_attr(windows, path = "pty_win.rs")]
#[cfg_attr(not(windows), path = "pty_unix.rs")]
mod sys;
pub use sys::*;
