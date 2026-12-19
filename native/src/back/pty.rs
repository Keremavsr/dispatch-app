//! A program in a terminal of its own (Windows' pseudo console): agents, shells, custom tools, ssh with a password. Started the way
//! node-pty did it, with no flags: other settings change how typed keys reach the program.
use anyhow::{Result, anyhow};
use std::{collections::BTreeMap, fs::File, io::{Read as _, Write as _}, os::windows::io::FromRawHandle as _, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}, thread::JoinHandle, time::Duration};
use windows::{Win32::{Foundation::{CloseHandle, HANDLE}, System::{Console::*, Pipes::CreatePipe, Threading::*}}, core::{PCWSTR, PWSTR}};

/// file and args, or line: what comes after the file, word for word (cmd reads its line its own way).
#[derive(Default, Clone)]
pub struct Start { pub file: String, pub args: Vec<String>, pub line: Option<String>, pub cwd: String, pub env: Vec<(String, String)>, pub without: Vec<String>, pub cols: u16, pub rows: u16 }
pub enum Said { Text(String), Exit(i64) }
struct Inner { console: Mutex<Option<HPCON>>, process: HANDLE, ended: AtomicBool }
// Handles may be used from any thread; they are closed once, with the last owner.
unsafe impl Send for Inner {} unsafe impl Sync for Inner {}
impl Inner { fn close(&self) { let c = self.console.lock().unwrap().take(); if let Some(c) = c { unsafe { ClosePseudoConsole(c) } } } }
impl Drop for Inner { fn drop(&mut self) { self.close(); unsafe { let _ = CloseHandle(self.process); } } }
pub struct Term { inner: Arc<Inner>, write: Mutex<File>, pub pid: u32 }

/// One command line from a program and its arguments, quoted as node-pty quotes.
pub fn line_of(file: &str, args: &[String]) -> String {
    let mut out = String::new();
    for (i, a) in std::iter::once(file).chain(args.iter().map(String::as_str)).enumerate() {
        if i > 0 { out.push(' '); } let quote = a.is_empty() || (a.contains([' ', '\t']) && super::js::len(a) > 1 && !(a.starts_with('"') && a.ends_with('"'))); if quote { out.push('"'); } let mut slashes = 0;
        for c in a.chars() { match c { '\\' => slashes += 1, '"' => { out.push_str(&"\\".repeat(slashes * 2 + 1)); out.push('"'); slashes = 0; } c => { out.push_str(&"\\".repeat(slashes)); slashes = 0; out.push(c); } } }
        out.push_str(&"\\".repeat(if quote { slashes * 2 } else { slashes })); if quote { out.push('"'); }
    } out
}
fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
/// This program's environment with changes; Windows does not tell capitals in names apart.
fn env_block(s: &Start) -> Vec<u16> {
    let mut all: BTreeMap<String, (String, String)> = std::env::vars_os().map(|(k, v)| { let k = k.to_string_lossy().into_owned(); (k.to_uppercase(), (k, v.to_string_lossy().into_owned())) }).collect();
    for k in &s.without { all.remove(&k.to_uppercase()); } for (k, v) in &s.env { all.insert(k.to_uppercase(), (k.clone(), v.clone())); }
    let mut b: Vec<u16> = all.into_values().flat_map(|(k, v)| wide(&format!("{k}={v}").replace('\0', ""))).collect(); b.push(0); b
}
fn open(s: &Start) -> windows::core::Result<(Inner, File, File, u32)> {
    let mut line = wide(&match &s.line { Some(l) => format!("{} {l}", line_of(&s.file, &[])), None => line_of(&s.file, &s.args) }); let env = env_block(s); let cwd = wide(&s.cwd);
    unsafe {
        let (mut in_read, mut in_write, mut out_read, mut out_write) = Default::default(); CreatePipe(&mut in_read, &mut in_write, None, 0)?; CreatePipe(&mut out_read, &mut out_write, None, 0)?; let (write, read) = (File::from_raw_handle(in_write.0), File::from_raw_handle(out_read.0));
        let console = CreatePseudoConsole(COORD { X: s.cols.max(1) as i16, Y: s.rows.max(1) as i16 }, in_read, out_write, 0); let _ = CloseHandle(in_read); let _ = CloseHandle(out_write); let console = console?;
        let mut size = 0; let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size); let mut room = vec![0usize; size / 8 + 1]; let list = LPPROC_THREAD_ATTRIBUTE_LIST(room.as_mut_ptr().cast());
        // Standard handles set to nothing: else the program would take ours instead of the terminal's.
        let mut info = STARTUPINFOEXW { lpAttributeList: list, ..Default::default() }; info.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32; info.StartupInfo.dwFlags = STARTF_USESTDHANDLES; let mut p = PROCESS_INFORMATION::default();
        let made = InitializeProcThreadAttributeList(Some(list), 1, None, &mut size).and_then(|_| UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize, Some(console.0 as *const _), size_of::<HPCON>(), None, None))
            .and_then(|_| CreateProcessW(None, Some(PWSTR(line.as_mut_ptr())), None, None, false, EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | BELOW_NORMAL_PRIORITY_CLASS, Some(env.as_ptr().cast()), if s.cwd.is_empty() { PCWSTR::null() } else { PCWSTR(cwd.as_ptr()) }, &info.StartupInfo, &mut p));
        DeleteProcThreadAttributeList(list); if let Err(e) = made { ClosePseudoConsole(console); return Err(e) } let _ = CloseHandle(p.hThread);
        Ok((Inner { console: Mutex::new(Some(console)), process: p.hProcess, ended: false.into() }, read, write, p.dwProcessId))
    }
}
/// `say` hears everything the program prints, then its exit code, on a thread of its own.
pub fn spawn(s: &Start, mut say: impl FnMut(Said) + Send + 'static) -> Result<Arc<Term>> {
    let (inner, mut read, write, pid) = open(s).map_err(|e| if matches!(e.code().0 as u32, 0x8007_0002 | 0x8007_0003) { anyhow!("File not found: {}", s.file) } else { anyhow!("{} could not start: {}", s.file, e.message()) })?; let inner = Arc::new(inner);
    let (end, talk) = (inner.clone(), inner.clone());
    // The terminal stays open as long as we hold it: after the program ends it gets a moment for its last lines, then it is closed.
    std::thread::spawn(move || { unsafe { WaitForSingleObject(end.process, INFINITE) }; end.ended.store(true, Ordering::Relaxed); std::thread::sleep(Duration::from_millis(150)); end.close(); });
    std::thread::spawn(move || {
        let (mut b, mut left) = (vec![0u8; 65536], Vec::<u8>::new());
        while let Ok(n) = read.read(&mut b) {
            if n == 0 { break } left.extend(&b[..n]);
            // A letter cut in half waits for its other half.
            let whole = match std::str::from_utf8(&left) { Err(e) if e.error_len().is_none() => e.valid_up_to(), _ => left.len() }; if whole > 0 { let t = String::from_utf8_lossy(&left[..whole]).into_owned(); left.drain(..whole); say(Said::Text(t)); }
        }
        let mut code = 0; unsafe { WaitForSingleObject(talk.process, INFINITE); let _ = GetExitCodeProcess(talk.process, &mut code); } say(Said::Exit(i64::from(code)));
    });
    Ok(Arc::new(Term { inner, write: Mutex::new(write), pid }))
}
impl Term {
    pub fn write(&self, t: &str) { if !t.is_empty() { let _ = self.write.lock().unwrap().write_all(t.as_bytes()); } }
    pub fn resize(&self, cols: u16, rows: u16) { if let Some(c) = *self.inner.console.lock().unwrap() { unsafe { let _ = ResizePseudoConsole(c, COORD { X: cols.max(1) as i16, Y: rows.max(1) as i16 }); } } }
    pub fn ended(&self) -> bool { self.inner.ended.load(Ordering::Relaxed) }
    /// Ends the program and everything that runs in its terminal. Join the handle where it has to be gone.
    pub fn kill(&self) -> JoinHandle<()> {
        let (i, pid) = (self.inner.clone(), self.pid);
        std::thread::spawn(move || {
            if !i.ended.load(Ordering::Relaxed) && let Ok(exe) = std::env::current_exe() { use std::os::windows::process::CommandExt as _; let _ = std::process::Command::new(exe).args(["--end-console", &pid.to_string()]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).creation_flags(0x0800_0000).status(); }
            unsafe { let _ = TerminateProcess(i.process, 1); } i.close();
        })
    }
}
/// `--end-console pid`: only a program inside a console may ask who else is in it, so a second copy of us steps in and ends them.
pub fn end_console() -> Option<i32> {
    let mut a = std::env::args().skip(1); if a.next().as_deref() != Some("--end-console") { return None } let pid = a.next()?.parse().ok()?;
    unsafe { let _ = FreeConsole(); if AttachConsole(pid).is_err() { return Some(1) } let _ = SetConsoleCtrlHandler(None, true); let mut l = vec![0u32; 1024]; let n = GetConsoleProcessList(&mut l) as usize; for p in &l[..n.min(1024)] { if *p != std::process::id() && let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, *p) { let _ = TerminateProcess(h, 1); let _ = CloseHandle(h); } } } Some(0)
}
