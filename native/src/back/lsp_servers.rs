//! The language servers the editor can start: where each is found, how it is installed once when it is missing, and the folder it works in.
//! C and C++ also need the compiler's include folders and flags; those come from the project itself (PlatformIO, compile_commands.json).
use super::{js::{self, join as j, read_json, read_text, text, trim}, net, small::WS};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Map, Value, json};
use crate::back::js::Quiet as _;
use std::{collections::HashSet, fs, io::Read as _, path::Path, process::{Command, Stdio}, sync::LazyLock, time::{Duration, Instant}};

macro_rules! re { ($p:expr) => {{ static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).unwrap()); &*R }}; }
/// One pinned release, so every computer gets the same tested server.
const CLANGD: &str = "23.1.0";
const TSLS: &str = "typescript-language-server@5.1.3"; const TS: &str = "typescript@5.9.3";
pub const CLANGD_RELEASES: &str = "https://github.com/clangd/clangd/releases/download";
/// What a server needs to be started with: the program, its arguments, settings for the editor, and (C and C++) the project settings in use.
pub struct Launch { pub file: String, pub args: Vec<String>, pub options: Option<Value>, pub choice: Option<String> }
/// C and C++ suggestions are switched off for this project.
#[derive(Debug)] pub struct Off;
impl std::fmt::Display for Off { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("Suggestions are off for this project.") } }
impl std::error::Error for Off {}
pub type Say<'a> = &'a dyn Fn(&str);

pub fn home() -> String { std::env::var("DISPATCH_TEST_LSP").ok().filter(|h| !h.is_empty()).unwrap_or_else(|| j(&std::env::var("DISPATCH_TEST_HOME").ok().filter(|h| !h.is_empty()).unwrap_or_else(|| js::home().to_string_lossy().into_owned()), ".dispatch")) }
/// A program's output; when it fails, the last words it said about it.
fn run(file: &str, args: &[String], cwd: Option<&str>, secs: u64, env: &[(&str, &str)]) -> Result<String> {
    let mut c = Command::new(file); c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(0x0800_0000).envs(env.iter().copied()); if let Some(d) = cwd { c.current_dir(d); }
    let mut p = c.spawn().map_err(|e| anyhow!("{}", if e.kind() == std::io::ErrorKind::NotFound { format!("spawn {file} ENOENT") } else { e.to_string() }))?; let pipe = |mut r: Box<dyn std::io::Read + Send>| std::thread::spawn(move || { let mut b = vec![]; let _ = r.read_to_end(&mut b); b });
    let (o, e) = (pipe(Box::new(p.stdout.take().unwrap())), pipe(Box::new(p.stderr.take().unwrap()))); let end = Instant::now() + Duration::from_secs(secs); let mut ok = None;
    while ok.is_none() { match p.try_wait()? { Some(s) => ok = Some(s.success()), None if Instant::now() > end => { let _ = p.kill(); let _ = p.wait(); ok = Some(false); } None => std::thread::sleep(Duration::from_millis(10)) } }
    let (out, err) = (String::from_utf8_lossy(&o.join().unwrap_or_default()).into_owned(), String::from_utf8_lossy(&e.join().unwrap_or_default()).into_owned());
    if ok == Some(true) { return Ok(trim(&out).into()) } let said = if err.is_empty() { format!("Command failed: {file} {}", args.join(" ")) } else { err };
    let l: Vec<&str> = trim(&said).split('\n').collect(); bail!("{}", js::cut(&l[l.len().saturating_sub(3)..].join(" "), 400))
}
fn sh(file: &str, args: &[&str]) -> Result<String> { run(file, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>(), None, 600, &[]) }
/// Where a program is: this folder, then PATH, with the endings Windows runs (.exe, .cmd ...). Done here and not by where.exe, which prints in
/// the console's code page and so breaks a folder with letters like ğ or ş in its name.
fn which(name: &str) -> Option<String> {
    // the mac runs a file by its plain name
    let exts: Vec<String> = if !cfg!(windows) { vec![String::new()] } else { std::env::var("PATHEXT").ok().filter(|e| !e.is_empty()).unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into()).split(';').filter(|e| !e.is_empty()).map(String::from).collect() };
    let known = Path::new(name).extension().is_some_and(|e| exts.iter().any(|x| x.eq_ignore_ascii_case(&format!(".{}", e.to_string_lossy())))); let names: Vec<String> = known.then(|| name.to_string()).into_iter().chain(exts.iter().map(|e| format!("{name}{e}"))).collect();
    let mut dirs = vec![std::env::current_dir().ok()?]; dirs.extend(std::env::split_paths(&std::env::var_os("PATH")?));
    dirs.iter().find_map(|d| names.iter().find_map(|n| fs::read_dir(d).ok()?.flatten().find(|e| (if cfg!(windows) { e.file_name().to_string_lossy().eq_ignore_ascii_case(n) } else { e.file_name().to_string_lossy() == n.as_str() }) && e.path().is_file()).map(|e| e.path().to_string_lossy().into_owned())))
}
fn exists(f: &str) -> bool { Path::new(f).exists() }
fn find_file(dir: &str, name: &str) -> Option<String> {
    let list: Vec<(String, fs::FileType)> = fs::read_dir(dir).ok()?.flatten().filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), e.file_type().ok()?))).collect();
    list.iter().find(|(n, t)| t.is_file() && n == name).map(|(n, _)| j(dir, n)).or_else(|| list.iter().filter(|(_, t)| t.is_dir()).find_map(|(n, _)| find_file(&j(dir, n), name)))
}
fn tar_exe() -> String { if !cfg!(windows) { return "/usr/bin/tar".into() } j(&std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()), "System32\\tar.exe") }

fn gopls(say: Say) -> Result<Launch> {
    let serve = |f: String| Launch { file: f, args: vec!["serve".into()], options: None, choice: None }; if let Some(f) = which("gopls") { return Ok(serve(f)) }
    let go = which("go").ok_or_else(|| anyhow!("Go is not installed."))?; let path = sh(&go, &["env", "GOPATH"])?; let bin = j(&j(path.split(if cfg!(windows) { ';' } else { ':' }).next().unwrap_or(""), "bin"), &js::exe("gopls"));
    if !exists(&bin) { say("Installing gopls…"); sh(&go, &["install", "golang.org/x/tools/gopls@latest"])?; } if !exists(&bin) { bail!("Could not install gopls.") } Ok(serve(bin))
}
fn rust(say: Say) -> Result<Launch> {
    let plain = |f: String| Launch { file: f, args: vec![], options: None, choice: None }; let found = which("rust-analyzer");
    // rustup leaves a stub on PATH that only works once its component is there.
    if let Some(f) = found && run(&f, &["--version".into()], None, 20, &[]).is_ok() { return Ok(plain(f)) }
    let rustup = which("rustup").ok_or_else(|| anyhow!("Rust (rustup) is not installed."))?; say("Installing rust-analyzer…"); sh(&rustup, &["component", "add", "rust-analyzer"])?; Ok(plain(sh(&rustup, &["which", "rust-analyzer"])?))
}
/// The released clangd for this computer, downloaded once into ~/.dispatch/lsp. `releases`: where the downloads are (GitHub).
pub fn clangd_path(say: Say, releases: &str) -> Result<String> {
    if let Some(f) = which("clangd") { return Ok(f) } let dir = j(&j(&home(), "lsp"), &format!("clangd-{CLANGD}")); if let Some(h) = find_file(&dir, &js::exe("clangd")) { return Ok(h) }
    // the mac: Xcode's own clangd, when the command line tools are there
    if cfg!(target_os = "macos") && let Ok(f) = sh("/usr/bin/xcrun", &["--find", "clangd"]) && exists(f.trim()) { return Ok(f.trim().into()) }
    if !cfg!(target_arch = "x86_64") && !cfg!(target_os = "macos") { bail!("Install clangd: there is no ready build for this computer.") } say("Downloading clangd…");
    let res = net::get(&format!("{releases}/{CLANGD}/clangd-{}-{CLANGD}.zip", if cfg!(windows) { "windows" } else { "mac" }), &[], Duration::from_secs(600))?; if !res.ok() { bail!("Could not download clangd ({}).", res.status) }
    let work = std::env::temp_dir().join(format!("dispatch-clangd-{}", js::hex(4))); fs::create_dir_all(&work)?; let work = work.to_string_lossy().into_owned();
    let unpack = || -> Result<()> { let zip = j(&work, "clangd.zip"); fs::write(&zip, &res.body)?; fs::create_dir_all(js::dirname(&dir))?; let out = j(&work, "out"); fs::create_dir_all(&out)?; sh(&tar_exe(), &["-xf", &zip, "-C", &out])?; copy_all(Path::new(&out), Path::new(&dir)) };
    let r = unpack(); let _ = fs::remove_dir_all(&work); r?;
    #[cfg(unix)] if let Some(f) = find_file(&dir, "clangd") { use std::os::unix::fs::PermissionsExt as _; let _ = fs::set_permissions(&f, fs::Permissions::from_mode(0o755)); let _ = std::process::Command::new("/usr/bin/xattr").args(["-dr", "com.apple.quarantine", &dir]).status(); }
    find_file(&dir, &js::exe("clangd")).ok_or_else(|| anyhow!("The clangd download had no program in it."))
}
fn copy_all(from: &Path, to: &Path) -> Result<()> { fs::create_dir_all(to)?; for e in fs::read_dir(from)?.flatten() { if e.file_type()?.is_dir() { copy_all(&e.path(), &to.join(e.file_name()))?; } else { fs::copy(e.path(), to.join(e.file_name()))?; } } Ok(()) }
fn typescript(say: Say) -> Result<Launch> {
    let node = which("node").ok_or_else(|| anyhow!("Node.js is not installed."))?; let dir = j(&j(&home(), "lsp"), "typescript"); let cli = j(&j(&j(&j(&dir, "node_modules"), "typescript-language-server"), "lib"), "cli.mjs");
    if !exists(&cli) {
        say("Installing the TypeScript server…"); fs::create_dir_all(&dir)?; let npm_cli = j(&j(&j(&j(&js::dirname(&node), "node_modules"), "npm"), "bin"), "npm-cli.js");
        let args: Vec<String> = ["install", "--no-audit", "--no-fund", "--ignore-scripts", "--prefix", &dir, TSLS, TS].map(String::from).into();
        if exists(&npm_cli) { run(&node, &[vec![npm_cli], args].concat(), None, 600, &[])?; } else { run(if cfg!(windows) { "npm.cmd" } else { "npm" }, &args, None, 600, &[])?; }
    }
    if !exists(&cli) { bail!("Could not install the TypeScript server.") }
    Ok(Launch { file: node, args: vec![cli, "--stdio".into()], options: Some(json!({ "tsserver": { "fallbackPath": j(&j(&j(&dir, "node_modules"), "typescript"), "lib") } })), choice: None })
}
fn csharp(say: Say) -> Result<Launch> {
    let plain = |f: String| Launch { file: f, args: vec![], options: None, choice: None }; if let Some(f) = which("csharp-ls") { return Ok(plain(f)) }
    let dotnet = which("dotnet").ok_or_else(|| anyhow!("The .NET SDK is not installed."))?; let dir = j(&j(&home(), "lsp"), "csharp"); let bin = j(&dir, &js::exe("csharp-ls"));
    if !exists(&bin) {
        let major = sh(&dotnet, &["--list-sdks"])?.split('\n').map(|l| { let t = l.trim_start_matches(js::space); let d: String = t.chars().take_while(char::is_ascii_digit).collect(); d.parse::<u64>().unwrap_or(0) }).max().unwrap_or(0).max(0); if major < 8 { bail!("C# suggestions need the .NET 8 SDK or newer.") }
        say("Installing the C# server…");
        // Each version is built for one .NET.
        let tries: &[Option<&str>] = if major >= 10 { &[None, Some("0.20.0"), Some("0.16.0")] } else if major == 9 { &[Some("0.20.0"), Some("0.18.0"), Some("0.16.0")] } else { &[Some("0.15.0"), Some("0.14.0")] }; let mut last = None;
        for v in tries { let mut a: Vec<String> = ["tool", "install", "csharp-ls", "--tool-path", &dir].map(String::from).into(); if let Some(v) = v { a.extend(["--version".into(), v.to_string()]); }
            match run(&dotnet, &a, None, 600, &[]).and_then(|_| run(&bin, &["--version".into()], None, 30, &[])) { Ok(_) => { last = None; break } Err(e) => { last = Some(e); let _ = fs::remove_dir_all(&dir); } } }
        if let Some(e) = last { bail!("Could not install the C# server: {e}") }
    } Ok(plain(bin))
}

/// path.relative: '' for the same place, '..\x' above it, the target itself on another drive.
pub fn relative(from: &str, to: &str) -> String {
    let (f, t) = (js::full(from), js::full(to)); let parts = |p: &str| p.split(js::SEP).filter(|s| !s.is_empty()).map(String::from).collect::<Vec<_>>(); let (fp, tp) = (parts(&f), parts(&t));
    if fp.first().map(|s| s.to_lowercase()) != tp.first().map(|s| s.to_lowercase()) { return t } let same = fp.iter().zip(&tp).take_while(|(a, b)| a.to_lowercase() == b.to_lowercase()).count();
    [vec!["..".to_string(); fp.len() - same], tp[same..].to_vec()].concat().join(&js::SEP.to_string())
}
/// The nearest folder above a file, inside the workspace, that holds one of these.
fn nearest(ws: &str, file: &str, test: &dyn Fn(&str) -> bool) -> Option<String> {
    let mut dir = js::dirname(file);
    loop {
        let names = js::names(Path::new(&dir), "").unwrap_or_default(); if names.iter().any(|n| test(n)) { return Some(dir) }
        let r = relative(ws, &dir); if r.is_empty() || js::dirname(&dir) == dir || r.starts_with("..") { return None } dir = js::dirname(&dir);
    }
}
fn is_cpp_root(n: &str) -> bool { ["platformio.ini", "compile_commands.json", "compile_flags.txt", ".clangd", "CMakeLists.txt"].contains(&n) }
fn is_csharp_root(n: &str) -> bool { re!(r"(?i)\.(sln|slnx|csproj)$").is_match(n) }
/// The folder a language server works in.
pub fn root_for(lang: &str, ws: &str, file: &str) -> String {
    match lang {
        // PlatformIO wins over the CMakeLists.txt some frameworks keep in src/.
        "cpp" => nearest(ws, file, &|n| n == "platformio.ini").or_else(|| nearest(ws, file, &|n| n == "compile_commands.json")).or_else(|| nearest(ws, file, &is_cpp_root)).unwrap_or_else(|| ws.into()),
        "csharp" => nearest(ws, file, &|n| re!(r"(?i)\.slnx?$").is_match(n)).or_else(|| nearest(ws, file, &is_csharp_root)).unwrap_or_else(|| ws.into()),
        "rust" => nearest(ws, file, &|n| n == "Cargo.toml").unwrap_or_else(|| ws.into()), _ => ws.into(),
    }
}

// ── C and C++ ──
// Which source of include folders and flags to use. "auto" is PlatformIO, then compile_commands.json, then plain clangd. The choice of a project is kept in its .dispatch folder.
fn choice_file(ws: &str) -> String { j(&j(ws, ".dispatch"), "intellisense.json") }
fn choices(ws: &str) -> Map<String, Value> { read_json(Path::new(&choice_file(ws))).and_then(|v| v["cpp"].as_object().cloned()).unwrap_or_default() }
fn choice_key(ws: &str, root: &str) -> String { let r = relative(ws, root).replace('\\', "/"); if r.is_empty() { ".".into() } else { r } }
fn choice_of(ws: &str, root: &str) -> String { choices(ws).get(&choice_key(ws, root)).filter(|v| js::truthy(v)).map_or("auto".into(), |v| js::lit(Some(v))) }
pub fn set_choice(ws: &str, root: &str, value: &str) -> Result<()> {
    let mut all = choices(ws); if value == "auto" { all.shift_remove(&choice_key(ws, root)); } else { all.insert(choice_key(ws, root), value.into()); }
    fs::create_dir_all(js::dirname(&choice_file(ws)))?; fs::write(choice_file(ws), serde_json::to_string_pretty(&json!({ "cpp": all }))?)?; Ok(())
}
pub fn pio_envs(root: &str) -> Vec<String> { read_text(Path::new(&j(root, "platformio.ini"))).map(|t| re!(r"(?m)^\[env:([^\]\r\n]+)\]").captures_iter(&t).map(|m| trim(&m[1]).to_string()).collect()).unwrap_or_default() }
fn pio_default(root: &str) -> Option<String> {
    static D: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?m)^[{WS}]*default_envs[{WS}]*=[{WS}]*([^{WS},;]+)")).unwrap());
    let envs = pio_envs(root); let t = read_text(Path::new(&j(root, "platformio.ini"))).unwrap_or_default(); let d = D.captures(&t).map(|m| m[1].to_string()); d.filter(|d| envs.contains(d)).or_else(|| envs.first().cloned())
}
/// The compile_commands.json files in the project and one folder below the usual build folders.
pub fn databases(root: &str) -> Vec<String> {
    fn look(dir: &str, rel: &str, depth: u32, out: &mut Vec<String>) {
        if exists(&j(dir, "compile_commands.json")) { out.push(if rel.is_empty() { ".".into() } else { rel.into() }); } if depth == 0 { return }
        for e in fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) { let n = e.file_name().to_string_lossy().into_owned();
            if (depth != 2 || re!(r"(?i)^(build|out|cmake-build|debug|release|bin)").is_match(&n)) && !re!(r"^(\.git|node_modules|CMakeFiles|_deps)$").is_match(&n) { look(&j(dir, &n), &if rel.is_empty() { n.clone() } else { format!("{rel}/{n}") }, depth - 1, out); } }
    }
    let mut out = vec![]; look(root, "", 2, &mut out); out.truncate(8); out
}
pub fn c_options(ws: &str, root: &str) -> Value {
    let value = choice_of(ws, root); let mut o = vec![("auto".to_string(), "Automatic".to_string())];
    for e in pio_envs(root) { o.push((format!("pio:{e}"), format!("PlatformIO: {e}"))); } for d in databases(root) { o.push((format!("db:{d}"), if d == "." { "compile_commands.json".into() } else { format!("{d}/compile_commands.json") })); }
    o.push(("plain".into(), "No project settings".into())); o.push(("off".into(), "Off".into()));
    json!({ "value": if o.iter().any(|x| x.0 == value) { value } else { "auto".into() }, "options": o.iter().map(|(id, label)| json!({ "id": id, "label": label })).collect::<Vec<_>>() })
}
pub fn resolve_choice(ws: &str, root: &str) -> String {
    let v = text(&c_options(ws, root)["value"]); if v != "auto" { return v } if !pio_envs(root).is_empty() { return format!("pio:{}", pio_default(root).unwrap_or_else(|| "undefined".into())) } databases(root).first().map_or("plain".into(), |d| format!("db:{d}"))
}
fn pio_path() -> Option<String> { let p = j(&j(&j(&j(&js::home().to_string_lossy(), ".platformio"), "penv"), if cfg!(windows) { "Scripts" } else { "bin" }), &js::exe("pio")); if exists(&p) { Some(p) } else { which("pio") } }
/// clang has no Xtensa in its ready builds: a 32-bit x86 has the same type sizes, and the chip's own macros are added.
pub fn target_of(cc: &str) -> Vec<String> {
    let n = Path::new(cc).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let t = if n.contains("xtensa") { "--target=i386-unknown-none-elf" } else if n.contains("riscv") { "--target=riscv32-unknown-elf" } else if n.starts_with("arm-none-eabi") { "--target=arm-none-eabi" } else if n.starts_with("avr") { "--target=avr" } else { return vec![] }; vec![t.into()]
}
/// The compiler's @file arguments, opened up.
pub fn expand(flags: &[String], cwd: &str) -> Vec<String> {
    static TOK: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r#""[^"]*"|[^{WS}]+"#)).unwrap());
    flags.iter().flat_map(|f| match f.strip_prefix('@') { None => vec![f.clone()], Some(r) => { let r = r.strip_prefix('"').unwrap_or(r); let r = r.strip_suffix('"').unwrap_or(r); read_text(Path::new(&js::resolve(cwd, r))).map(|t| TOK.find_iter(&t).map(|m| m.as_str().to_string()).collect()).unwrap_or_default() } }).collect()
}
/// Only what clang understands and what changes how the code reads. -Werror and GCC's machine switches are left out.
pub fn keep_flag(f: &str) -> bool { re!(r"^-std=|^-D|^-U|^-f(no-)?(exceptions|rtti|short-enums|permissive)$|^-mmcu=|^-mcpu=|^-mthumb$|^-mfloat-abi=|^-mfpu=").is_match(f) }
fn sources(root: &str) -> Vec<String> {
    fn walk(dir: &str, depth: u32, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() { if out.len() >= 3000 { return } let n = e.file_name().to_string_lossy().into_owned();
            if e.file_type().is_ok_and(|t| t.is_dir()) { if depth > 0 && !re!(r"^(\.git|\.pio|\.cache|node_modules|build|\.dispatch)$").is_match(&n) { walk(&j(dir, &n), depth - 1, out); } } else if re!(r"(?i)\.(c|cc|cpp|cxx|ino|s)$").is_match(&n) && !re!(r"(?i)\.s$").is_match(&n) { out.push(j(dir, &n)); } }
    }
    let mut o = vec![]; walk(root, 6, &mut o); o
}
fn macros(cc: Option<&str>) -> Vec<String> {
    let Some(out) = cc.and_then(|c| run(c, &["-dM", "-E", "-x", "c", "NUL"].map(String::from), None, 20, &[]).ok()) else { return vec![] };
    out.split('\n').filter_map(|l| re!(r"^#define (__(?:XTENSA|xtensa|XTENSA_[A-Za-z0-9_]+|XCHAL_[A-Za-z0-9_]+|AVR[A-Za-z0-9_]*)[A-Za-z0-9_]*) ?(.*)$").captures(l.strip_suffix('\r').unwrap_or(l)).map(|m| format!("-D{}={}", &m[1], &m[2]))).collect()
}
/// SHA-1 in hex: the names of the folders the PlatformIO readings are kept in.
pub fn sha1(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0]; let mut m = data.to_vec(); m.push(0x80); while m.len() % 64 != 56 { m.push(0); } m.extend(((data.len() as u64) * 8).to_be_bytes());
    for c in m.chunks(64) {
        let mut w = [0u32; 80]; for i in 0..16 { w[i] = u32::from_be_bytes(c[i * 4..i * 4 + 4].try_into().unwrap()); } for i in 16..80 { w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1); }
        let [mut a, mut b, mut cc, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() { let (f, k) = match i { 0..=19 => ((b & cc) | (!b & d), 0x5A827999u32), 20..=39 => (b ^ cc ^ d, 0x6ED9EBA1), 40..=59 => ((b & cc) | (b & d) | (cc & d), 0x8F1BBCDC), _ => (b ^ cc ^ d, 0xCA62C1D6) }; let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi); e = d; d = cc; cc = b.rotate_left(30); b = a; a = t; }
        for (x, y) in h.iter_mut().zip([a, b, cc, d, e]) { *x = x.wrapping_add(y); }
    } h.iter().map(|x| format!("{x:08x}")).collect()
}
/// What the project's own files say, so a changed platformio.ini or sdkconfig is read again.
fn stamp(root: &str, env: &str) -> String {
    let mut s = format!("{root}\0{env}"); for f in ["platformio.ini".to_string(), format!("sdkconfig.{env}"), "sdkconfig.defaults".into()] { let p = j(root, &f); if let (Ok(m), Some(t)) = (fs::metadata(&p), read_text(Path::new(&p))) { s.push_str(&format!("{f}{}{t}", m.len())); } } sha1(s.as_bytes())
}
fn strings(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().map(|x| js::lit(Some(x))).collect() }
fn flagged(kind: &str, list: Vec<String>) -> Vec<String> { let mut seen = HashSet::new(); list.into_iter().filter(|p| seen.insert(p.clone())).flat_map(|p| [kind.to_string(), p]).collect() }
/// The compile commands for a PlatformIO environment, from `pio project metadata`; kept in ~/.dispatch/lsp/cpp, nothing is written into the project.
pub fn pio_commands(root: &str, env: &str, say: Say) -> Result<String> {
    let pio = pio_path().ok_or_else(|| anyhow!("PlatformIO (pio) is not installed."))?; let key = stamp(root, env); let dir = j(&j(&j(&home(), "lsp"), "cpp"), &sha1(format!("{root}\0{env}").as_bytes())[..16]); let meta_file = j(&dir, "metadata.json");
    let mut meta = read_json(Path::new(&meta_file)).filter(|m| m["key"] == key.as_str()).map(|m| m["meta"].clone());
    if meta.is_none() {
        say(&format!("Reading the PlatformIO project ({env}). The first time can take a minute…")); let out = run(&pio, &["project", "metadata", "--json-output", "-e", env].map(String::from), Some(root), 900, &[("PYTHONUTF8", "1")])?;
        let all: Value = serde_json::from_str(&out[out.find('{').unwrap_or(out.len().saturating_sub(1))..]).map_err(|e| anyhow!("{e}"))?; let m = all[env].clone(); if !js::truthy(&m) { bail!("PlatformIO gave nothing for {env}.") }
        fs::create_dir_all(&dir)?; // The run may write an sdkconfig itself: the key is taken again so the next start does not read it twice.
        fs::write(&meta_file, json!({ "key": stamp(root, env), "meta": m }).to_string())?; meta = Some(m);
    }
    let meta = meta.unwrap(); let inc = &meta["includes"]; let cc = meta["cc_path"].as_str().map(String::from);
    let shared: Vec<String> = [target_of(cc.as_deref().unwrap_or("")), ["-nostdlibinc", "-ferror-limit=0", "-Wno-unknown-warning-option", "-Wno-unknown-attributes", "-Wno-ignored-attributes"].map(String::from).into(), macros(cc.as_deref()), strings(&meta["defines"]).iter().map(|d| format!("-D{d}")).collect(), flagged("-I", [strings(&inc["build"]), strings(&inc["compatlib"])].concat())].concat();
    let system = flagged("-isystem", strings(&inc["toolchain"]));
    let entries: Vec<Value> = sources(root).into_iter().map(|file| {
        let cxx = !re!(r"(?i)\.c$").is_match(&file); let flags: Vec<String> = expand(&strings(&meta[if cxx { "cxx_flags" } else { "cc_flags" }]), root).into_iter().filter(|f| keep_flag(f)).collect();
        let mut a: Vec<String> = vec![if cxx { "clang++" } else { "clang" }.into()]; a.extend(if cxx { vec!["-x".to_string(), "c++".into(), "-nostdinc++".into()] } else { vec!["-x".into(), "c".into()] }); a.extend(shared.clone()); a.extend(flags); a.extend(system.clone());
        if re!(r"(?i)\.ino$").is_match(&file) { a.extend(["-include".to_string(), "Arduino.h".into()]); } a.extend(["-c".to_string(), file.clone()]); json!({ "directory": root, "file": file, "arguments": a })
    }).collect();
    fs::write(j(&dir, "compile_commands.json"), json!(entries).to_string())?; Ok(dir)
}
fn cpp(say: Say, ws: &str, root: &str, releases: &str) -> Result<Launch> {
    static FIRST: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r#"^[{WS}]*("[^"]+"|[^{WS}]+)"#)).unwrap());
    let choice = resolve_choice(ws, root); if choice == "off" { return Err(Off.into()) } let bin = clangd_path(say, releases)?;
    let mut args: Vec<String> = ["--background-index=false", "--header-insertion=iwyu", "--pch-storage=memory", "--log=error"].map(String::from).into();
    if let Some(e) = choice.strip_prefix("pio:") { args.push(format!("--compile-commands-dir={}", pio_commands(root, e, say)?)); }
    else if let Some(d) = choice.strip_prefix("db:") {
        args.push(format!("--compile-commands-dir={}", j(root, d)));
        // Lets clangd ask the project's own cross compiler for its include folders.
        if let Some(db) = read_json(Path::new(&j(&j(root, d), "compile_commands.json"))).and_then(|v| v.as_array().cloned()) {
            let mut cc: Vec<String> = vec![]; for e in db.iter().take(200) { let c = e["arguments"][0].as_str().filter(|a| !a.is_empty()).map(String::from).or_else(|| FIRST.captures(&text(&e["command"])).map(|m| m[1].replace('"', ""))); if let Some(c) = c.filter(|c| js::is_absolute(c)) && !cc.contains(&c) { cc.push(c); } }
            if !cc.is_empty() { args.push(format!("--query-driver={}", cc.iter().map(|c| c.replace('\\', "/")).collect::<Vec<_>>().join(","))); }
        }
    }
    Ok(Launch { file: bin, args, options: Some(json!({})), choice: Some(choice) })
}
/// Finds or installs the server of a language and says how to start it. `say` tells the user what is going on; `cpp` is (workspace, root).
pub fn launch(lang: &str, say: Say, cpp_of: Option<(&str, &str)>, releases: &str) -> Result<Launch> {
    match lang { "go" => gopls(say), "rust" => rust(say), "typescript" => typescript(say), "csharp" => csharp(say), "cpp" => { let (ws, root) = cpp_of.ok_or_else(|| anyhow!("The project folder is missing."))?; cpp(say, ws, root, releases) } _ => bail!("No server for {lang}") }
}
