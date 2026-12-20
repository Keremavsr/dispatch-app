//! Small habits of the old core that its files and answers depend on: how JavaScript trims, cuts, joins paths, sorts and writes dates.
use serde_json::{Map, Value};
use std::{cmp::Ordering, fs, path::{Path, PathBuf}};
pub fn now() -> i64 { jiff::Timestamp::now().as_millisecond() }
/// 2027-01-05T08:15:00.000Z
pub fn iso(ms: i64) -> String { jiff::Timestamp::from_millisecond(ms).map(|t| t.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()).unwrap_or_default() }
pub fn from_iso(s: &str) -> Option<i64> { s.parse::<jiff::Timestamp>().ok().map(|t| t.as_millisecond()) }
pub fn len(s: &str) -> usize { s.encode_utf16().count() }
/// The first n characters as JavaScript counts them; half a character is never kept.
pub fn cut(s: &str, n: usize) -> String { let mut left = n; s.chars().take_while(|c| { let l = c.len_utf16(); if l > left { left = 0; return false } left -= l; true }).collect() }
pub fn space(c: char) -> bool { c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}') }
pub fn trim(s: &str) -> &str { s.trim_matches(space) }
pub fn filled(v: &Value) -> bool { match v { Value::String(s) => !trim(s).is_empty(), Value::Null | Value::Bool(false) => false, _ => true } }
/// What `if (v)` says.
pub fn truthy(v: &Value) -> bool { match v { Value::Null => false, Value::Bool(b) => *b, Value::Number(n) => n.as_f64() != Some(0.), Value::String(s) => !s.is_empty(), _ => true } }
/// `${v}`, also for something that is not there.
pub fn lit(v: Option<&Value>) -> String {
    match v { None => "undefined".into(), Some(Value::String(s)) => s.clone(), Some(Value::Array(a)) => a.iter().map(|x| if x.is_null() { String::new() } else { lit(Some(x)) }).collect::<Vec<_>>().join(","), Some(Value::Object(_)) => "[object Object]".into(), Some(v) => v.to_string() }
}
/// `String(v || '')`
pub fn text(v: &Value) -> String { if truthy(v) { lit(Some(v)) } else { String::new() } }
/// `a || b` for two fields.
pub fn or<'a>(a: &'a Value, b: &'a Value) -> &'a Value { if truthy(a) { a } else { b } }
/// Sets a field, or leaves it out when there is nothing: JSON never holds undefined.
pub fn put(m: &mut Map<String, Value>, k: &str, v: Option<Value>) { match v { Some(v) => { m.insert(k.into(), v); } None => { m.shift_remove(k); } } }

pub fn read_text(f: &Path) -> Option<String> { fs::read(f).ok().map(|b| String::from_utf8_lossy(&b).into_owned()) }
pub fn read_json(f: &Path) -> Option<Value> { serde_json::from_slice(&fs::read(f).ok()?).ok() }
/// Written beside and moved over: a crash never leaves half a file.
pub fn write_json(f: &Path, v: &Value) -> anyhow::Result<()> { write_over(f, serde_json::to_string_pretty(v)?.as_bytes()) }
pub fn write_over(f: &Path, b: &[u8]) -> anyhow::Result<()> {
    if let Some(d) = f.parent() { fs::create_dir_all(d)?; } let mut part = f.as_os_str().to_owned(); part.push(format!(".{}.{}.tmp", std::process::id(), hex(3))); fs::write(&part, b)?;
    // Another program (a virus scanner, the old core) may hold the file for a moment.
    let mut last = Ok(()); for i in 0..10 { last = fs::rename(&part, f); if last.is_ok() { return Ok(()) } std::thread::sleep(std::time::Duration::from_millis(5 * (i + 1))); } let _ = fs::remove_file(&part); Ok(last?)
}
/// The names in a folder that end so, in the order Windows gives them.
pub fn names(dir: &Path, end: &str) -> Option<Vec<String>> { Some(fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(end)).collect()) }
#[cfg(not(windows))]
pub fn random(n: usize) -> Vec<u8> { let mut b = vec![0u8; n]; unsafe { libc::arc4random_buf(b.as_mut_ptr().cast(), n) }; b }
#[cfg(windows)]
pub fn random(n: usize) -> Vec<u8> { let mut b = vec![0u8; n]; let _ = unsafe { windows::Win32::Security::Cryptography::BCryptGenRandom(None, &mut b, windows::Win32::Security::Cryptography::BCRYPT_USE_SYSTEM_PREFERRED_RNG) }; b }
pub fn hex(bytes: usize) -> String { random(bytes).iter().map(|x| format!("{x:02x}")).collect() }

pub fn uuid() -> String { let mut b = random(16); b[6] = b[6] & 0x0f | 0x40; b[8] = b[8] & 0x3f | 0x80; let h: String = b.iter().map(|x| format!("{x:02x}")).collect(); format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]) }

/// The last n letters.
pub fn last(s: &str, n: usize) -> &str { let mut left = n; let at = s.char_indices().rev().take_while(|(_, c)| { let l = c.len_utf16(); if l > left { left = 0; return false } left -= l; true }).last().map_or(s.len(), |c| c.0); &s[at..] }

/// C:\ or \\server\share\ in front, and whether what follows starts at the top.
fn root(p: &str) -> (String, bool, &str) {
    let b = p.as_bytes(); let sep = |i: usize| b.get(i).is_some_and(|c| matches!(c, b'/' | b'\\'));
    if b.len() > 1 && b[0].is_ascii_alphabetic() && b[1] == b':' { return (p[..2].into(), sep(2), &p[2..]) }
    if cfg!(windows) && sep(0) && sep(1) && !sep(2) { let mut s = p[2..].splitn(3, ['/', '\\']); if let (Some(h), Some(n)) = (s.next().filter(|x| !x.is_empty()), s.next().filter(|x| !x.is_empty())) { return (format!("\\\\{h}\\{n}"), true, &p[2 + h.len() + 1 + n.len()..]) } }
    (String::new(), sep(0), p)
}
pub fn is_absolute(p: &str) -> bool { root(p).1 }
fn squash(rest: &str, top: bool) -> String { let mut o: Vec<&str> = vec![]; for s in rest.split(['/', '\\']) { match s { "" | "." => {} ".." => if o.last().is_some_and(|l| *l != "..") { o.pop(); } else if !top { o.push(s); }, s => o.push(s) } } o.join(&SEP.to_string()) }
/// The separator this computer writes. Both are read everywhere, so paths written with \ in the source work on macOS too.
pub const SEP: char = if cfg!(windows) { '\\' } else { '/' };
/// path.join: tidied, and a separator at the end stays.
pub fn join(a: &str, b: &str) -> String {
    let all = if a.is_empty() { b.to_string() } else if b.is_empty() { a.to_string() } else { format!("{a}{SEP}{b}") }; if all.is_empty() { return ".".into() }
    let (r, top, rest) = root(&all); let mut s = squash(rest, top); if s.is_empty() && !top { s.push('.'); } else if !s.is_empty() && all.ends_with(['/', '\\']) { s.push(SEP); } format!("{r}{}{s}", if top { SEP.to_string() } else { String::new() })
}
/// path.resolve: against a folder, never asking the disk.
pub fn resolve(base: &str, p: &str) -> String {
    let (r, top, rest) = root(p); let full = if top && !r.is_empty() { return finish(&r, rest) } else if top { let b = resolve_base(base); return finish(&root(&b).0, rest) } else { let b = resolve_base(base); let (br, _, brest) = root(&b); if !r.is_empty() && !r.eq_ignore_ascii_case(&br) { return finish(&r, rest) } (br, format!("{brest}{SEP}{rest}")) }; finish(&full.0, &full.1)
}
/// Outside Windows a path has no drive in front: one that starts at the top is already whole (asking on would never end).
fn resolve_base(b: &str) -> String { let (r, top, _) = root(b); if top && (!r.is_empty() || !cfg!(windows)) { return b.into() } let cwd = std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(); if b.is_empty() { cwd } else { resolve(&cwd, b) } }
fn finish(r: &str, rest: &str) -> String { format!("{r}{SEP}{}", squash(rest, true)) }
pub fn full(p: &str) -> String { resolve("", p) }
/// The last part of a path, as path.basename (either slash).
pub fn basename(p: &str) -> String { p.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("").to_string() }
pub fn dirname(p: &str) -> String { Path::new(p).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_else(|| p.into()) }
/// .png, in small letters, or nothing.
pub fn ext(p: &str) -> String { Path::new(p).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default() }
/// The file as Windows really knows it, links followed, without the \\?\ in front.
pub fn real(p: &str) -> Option<String> { let s = fs::canonicalize(full(p)).ok()?.to_string_lossy().into_owned(); Some(match s.strip_prefix(r"\\?\UNC\") { Some(u) => format!(r"\\{u}"), None => s.strip_prefix(r"\\?\").unwrap_or(&s).into() }) }
/// Whether a file lies in a folder; the folder itself does not count.
pub fn inside(dir: &str, file: &str) -> bool { let (d, f) = (dir.to_lowercase(), file.to_lowercase()); f.starts_with(&if d.ends_with(SEP) { d } else { format!("{d}{SEP}") }) }
/// ~, where tests put their own.
pub fn home() -> PathBuf { std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default() }
pub fn dispatch_home() -> PathBuf { std::env::var_os("DISPATCH_HOME").filter(|h| !h.is_empty()).map(PathBuf::from).unwrap_or_else(home).join(".dispatch") }
/// The folder of the files that come with Dispatch: resources next to the program (Windows), Contents/Resources in the mac bundle.
pub fn resources() -> Option<PathBuf> { let d = std::env::current_exe().ok()?.parent()?.to_path_buf(); Some(if cfg!(target_os = "macos") { d.parent()?.join("Resources") } else { d.join("resources") }) }
/// A file that comes with Dispatch: assets among its resources when installed, native/assets in the source.
pub fn shipped(name: &str) -> PathBuf { resources().map(|r| r.join("assets").join(name)).filter(|p| p.exists()).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join(name)) }
/// A program's file name: with .exe on Windows.
pub fn exe(name: &str) -> String { if cfg!(windows) { format!("{name}.exe") } else { name.into() } }

/// How a program is started without a console window of its own. macOS opens none; "detached" (0x8) becomes a process group of its own.
#[cfg(windows)] pub use std::os::windows::process::CommandExt as Quiet;
#[cfg(not(windows))] pub trait Quiet { fn creation_flags(&mut self, flags: u32) -> &mut Self; }
#[cfg(not(windows))] impl Quiet for std::process::Command { fn creation_flags(&mut self, flags: u32) -> &mut Self { if flags & 0x8 != 0 { std::os::unix::process::CommandExt::process_group(self, 0); } self } }

/// Ends a process and everything it started (taskkill /T on Windows).
#[cfg(windows)]
pub fn kill_tree(root: u32) { let _ = std::process::Command::new("taskkill").args(["/PID", &root.to_string(), "/T", "/F"]).creation_flags(0x0800_0000).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status(); }
/// Ends a process and everything it started: its children, theirs, and whoever shares its session (a terminal).
#[cfg(not(windows))]
pub fn kill_tree(root: u32) {
    let root = root as i32; if root <= 1 { return }
    let mut all = vec![0i32; 16384]; let n = unsafe { libc::proc_listallpids(all.as_mut_ptr().cast(), (all.len() * 4) as i32) }.max(0) as usize; all.truncate(n);
    let parents: Vec<(i32, i32)> = all.iter().filter_map(|&p| { let mut i: libc::proc_bsdinfo = unsafe { std::mem::zeroed() }; let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32; (unsafe { libc::proc_pidinfo(p, libc::PROC_PIDTBSDINFO, 0, (&raw mut i).cast(), size) } == size).then(|| (p, i.pbi_ppid as i32)) }).collect();
    let mut tree = vec![root]; let mut i = 0; while i < tree.len() { let at = tree[i]; for &(p, up) in &parents { if up == at && !tree.contains(&p) { tree.push(p); } } i += 1; }
    for &(p, _) in &parents { if unsafe { libc::getsid(p) } == root && !tree.contains(&p) { tree.push(p); } }
    for p in tree { if p != std::process::id() as i32 { unsafe { libc::kill(p, libc::SIGKILL) }; } }
}

/// An app opened from Finder gets none of the shell's variables, above all not its PATH, so CLIs would not be found. They are asked from
/// the login shell once. Call first thing in main, before any thread starts.
#[cfg(target_os = "macos")]
pub fn mac_env() {
    use std::{io::Read as _, os::unix::process::CommandExt as _, process::{Command, Stdio}};
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into()); const MARK: &str = "__dispatch_env__";
    let mut c = Command::new(&shell); c.args(["-lic", &format!("printf '{MARK}\\0'; /usr/bin/env -0; printf '{MARK}'")]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    // A session of its own: an interactive shell must not grab the terminal we may have been started from.
    unsafe { c.pre_exec(|| { libc::setsid(); Ok(()) }) };
    let mut out = String::new();
    if let Ok(mut child) = c.spawn() {
        let mut pipe = child.stdout.take().unwrap(); let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let mut got = vec![]; let mut b = [0u8; 4096]; while let Ok(n) = pipe.read(&mut b) { if n == 0 { break } got.extend(&b[..n]); if String::from_utf8_lossy(&got).matches(MARK).count() >= 2 { break } } let _ = tx.send(String::from_utf8_lossy(&got).into_owned()); });
        out = rx.recv_timeout(std::time::Duration::from_secs(8)).unwrap_or_default(); let _ = child.kill(); let _ = child.wait();
    }
    for (k, v) in out.split(MARK).nth(1).unwrap_or("").split('\0').filter_map(|l| l.split_once('=')) {
        if k == "PATH" || (std::env::var_os(k).is_none() && !["_", "SHLVL", "PWD", "OLDPWD", "TERM"].contains(&k)) { unsafe { std::env::set_var(k, v) }; }
    }
    // The usual places too, in case the shell did not answer.
    let mut path: Vec<String> = std::env::var("PATH").unwrap_or_default().split(':').filter(|d| !d.is_empty()).map(String::from).collect();
    for d in [home().join(".local/bin").to_string_lossy().into_owned(), "/opt/homebrew/bin".into(), "/usr/local/bin".into()] { if !path.contains(&d) { path.push(d); } }
    unsafe { std::env::set_var("PATH", path.join(":")) };
    if ["LANG", "LC_ALL", "LC_CTYPE"].iter().all(|k| std::env::var_os(k).is_none()) { unsafe { std::env::set_var("LANG", "en_US.UTF-8") }; }
}

/// a.localeCompare(b): the words of this computer's language in their right order.
pub fn compare(a: &str, b: &str) -> Ordering { collate(a, b, false) }
/// With { sensitivity: 'base', numeric: true }: capitals and accents do not count, 2 comes before 10.
pub fn compare_names(a: &str, b: &str) -> Ordering { collate(a, b, true) }
#[cfg(not(windows))]
fn collate(a: &str, b: &str, names: bool) -> Ordering {
    use objc2_foundation::{NSLocale, NSRange, NSString, NSStringCompareOptions as O};
    let (x, y) = (NSString::from_str(a), NSString::from_str(b)); let how = if names { O::CaseInsensitiveSearch | O::DiacriticInsensitiveSearch | O::NumericSearch } else { O(0) };
    let l = NSLocale::currentLocale(); unsafe { x.compare_options_range_locale(&y, how, NSRange::new(0, x.length()), Some(&l)) }.cmp(&objc2_foundation::NSComparisonResult::Same)
}
#[cfg(not(windows))]
pub fn locale() -> String { objc2_foundation::NSLocale::preferredLanguages().firstObject().map(|l| l.to_string()).unwrap_or_else(|| "en-US".into()) }
#[cfg(windows)]
fn collate(a: &str, b: &str, names: bool) -> Ordering {
    use windows::Win32::Globalization::*; thread_local! { static C: [*mut UCollator; 2] = [open(false), open(true)]; }
    fn open(names: bool) -> *mut UCollator { unsafe { let mut e = UErrorCode(0); let l = std::ffi::CString::new(locale()).unwrap_or_default(); let c = ucol_open(windows::core::PCSTR(l.as_ptr().cast()), &mut e); if names && !c.is_null() { ucol_setAttribute(c, UCOL_STRENGTH, UCOL_PRIMARY, &mut e); ucol_setAttribute(c, UCOL_NUMERIC_COLLATION, UCOL_ON, &mut e); } c } }
    let c = C.with(|c| c[names as usize]); if c.is_null() { return a.cmp(b) } let (x, y): (Vec<u16>, Vec<u16>) = (a.encode_utf16().collect(), b.encode_utf16().collect());
    unsafe { ucol_strcoll(c, x.as_ptr(), x.len() as i32, y.as_ptr(), y.len() as i32) }.0.cmp(&0)
}
#[cfg(windows)]
pub fn locale() -> String { let mut n = [0u16; 85]; let l = unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(&mut n) }.max(1) as usize; String::from_utf16_lossy(&n[..l - 1]) }
/// Date and time the way this computer writes them.
pub fn local_string(ms: i64) -> String {
    let Ok(t) = jiff::Timestamp::from_millisecond(ms) else { return "Invalid Date".into() }; let z = t.to_zoned(jiff::tz::TimeZone::system()); let name = locale();
    let f = match name.split('-').next().unwrap_or("") { "tr" => "%d.%m.%Y %H:%M:%S", "de" => "%-d.%-m.%Y, %H:%M:%S", "fr" => "%d/%m/%Y %H:%M:%S", _ if name == "en-GB" => "%d/%m/%Y, %H:%M:%S", _ => "%-m/%-d/%Y, %-I:%M:%S %p" }; z.strftime(f).to_string()
}
/// s.slice(-n) in UTF-16 units: the last n.
pub fn cut_end(s: &str, n: usize) -> String { let u: Vec<u16> = s.encode_utf16().collect(); String::from_utf16_lossy(&u[u.len().saturating_sub(n)..]) }

/// JSON.stringify(v, null, 2).
pub fn json_pretty(v: &serde_json::Value) -> String { serde_json::to_string_pretty(v).unwrap_or_default() }
/// decodeURIComponent: None on a broken escape.
pub fn decode_uri(s: &str) -> Option<String> {
    let b = s.as_bytes(); let mut out = Vec::with_capacity(b.len()); let mut i = 0;
    while i < b.len() { if b[i] == b'%' { let h = s.get(i + 1..i + 3)?; out.push(u8::from_str_radix(h, 16).ok()?); i += 3; } else { out.push(b[i]); i += 1; } }
    String::from_utf8(out).ok()
}
/// path.posix.normalize for relative paths: "." and ".." are folded.
pub fn posix_normalize(p: &str) -> String {
    let mut out: Vec<&str> = vec![]; for seg in p.split('/') { match seg { "" | "." => {} ".." => { if out.last().is_some_and(|l| *l != "..") { out.pop(); } else { out.push(".."); } } x => out.push(x) } }
    if out.is_empty() { ".".into() } else { out.join("/") }
}
/// encodeURIComponent.
pub fn encode_uri(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }

/// A folder that points at another: a junction on Windows (no admin rights needed), a symlink elsewhere.
pub fn link_dir(target: &Path, link: &Path) -> std::io::Result<()> { #[cfg(windows)] { junction::create(target, link) } #[cfg(not(windows))] { std::os::unix::fs::symlink(target, link) } }
pub fn link_target(link: &Path) -> std::io::Result<PathBuf> { #[cfg(windows)] { fs::read_link(link).or_else(|_| junction::get_target(link)) } #[cfg(not(windows))] { fs::read_link(link) } }

#[cfg(all(test, not(windows)))]
mod tests {
    // A path without a drive sent resolve and resolve_base into each other until the stack ran out: the app closed as soon as a project's file was asked for.
    #[test]
    fn resolves_against_a_folder_without_a_drive() {
        assert_eq!(super::resolve("/a/b", "c/../d.txt"), "/a/b/d.txt");
        assert_eq!(super::resolve("/a/b", "/x/y"), "/x/y");
        assert_eq!(super::resolve("/a/b", "../../../x"), "/x");
        assert_eq!(super::resolve("/a/b", ""), "/a/b");
        let cwd = std::env::current_dir().unwrap().to_string_lossy().into_owned();
        assert_eq!(super::resolve("sub", "f"), format!("{cwd}/sub/f")); assert_eq!(super::full("f"), format!("{cwd}/f"));
    }
    #[test]
    fn relative_paths_use_this_computers_separator() {
        use crate::back::{engine_ipc3::pathdiff, files, lsp_servers, vault_capture};
        for f in [pathdiff, lsp_servers::relative, vault_capture::relative] { assert_eq!(f("/a/b", "/a/b/c/d"), "c/d"); assert_eq!(f("/a/b", "/a/c"), "../c"); assert_eq!(f("/a/b", "/a/b"), ""); }
        assert_eq!(files::resolve(std::path::Path::new("/a/b"), "c/d").unwrap(), std::path::Path::new("/a/b/c/d")); assert!(files::resolve(std::path::Path::new("/a/b"), "../x").is_err());
    }
}
