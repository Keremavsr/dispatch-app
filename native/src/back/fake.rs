//! The stand-in agent of demo mode (`--fake <name> <bin>`, the old fake.cjs): it prints a prompt, reads pasted messages line by
//! line and answers them through the dispatch command line tool, so a team can be tried without any real CLI.
use std::{io::{BufRead as _, Write as _}, process::Command, sync::{Arc, Mutex}, time::Duration};

fn out(t: &str) { let mut o = std::io::stdout().lock(); let _ = o.write_all(t.as_bytes()); let _ = o.flush(); }
fn line(t: &str) { out(&format!("{t}\n")); }
fn prompt() { out("> "); }
fn run(bin: &str, args: &[&str]) {
    let mut c = Command::new(bin); c.args(args);
    { use std::os::windows::process::CommandExt as _; c.creation_flags(0x0800_0000); }
    match c.output() {
        Ok(o) => { if !o.status.success() { let e = String::from_utf8_lossy(&o.stderr); line(&format!("[tool error] {}", if e.is_empty() { format!("Command failed: {bin} {}", args.join(" ")) } else { e.into_owned() })); } let so = String::from_utf8_lossy(&o.stdout); if !so.is_empty() { line(so.trim()); } }
        Err(e) => line(&format!("[tool error] {e}")),
    }
}

pub fn answer() -> bool {
    let a: Vec<String> = std::env::args().collect(); if a.get(1).map(String::as_str) != Some("--fake") { return false }
    let name = a.get(2).cloned().unwrap_or_default(); let bin = a.get(3).cloned().unwrap_or_default();
    let mode = std::env::var("DISPATCH_DEMO_ATTENTION").unwrap_or_default();
    let mut first = if mode == "1" { if name == "boss" { "trust" } else if name == "coder" { "approval" } else { "signin" } } else { "" };
    if mode == "trust-late" && name == "boss" { first = "trust"; }
    let waiting = Arc::new(Mutex::new(first.to_string()));
    if mode == "trust-late" && name == "coder" { let w = waiting.clone(); std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(4)); *w.lock().unwrap() = "trust".into(); line("Do you trust this folder? Yes, I trust this folder"); }); }
    match first {
        "trust" => line("Do you trust this folder? Yes, I trust this folder"),
        "approval" => line("Do you want to proceed?\n\u{276f} 1. Yes\n  2. No\nEsc to cancel"),
        "signin" => line("Sign in to continue"),
        _ => { line(&format!("DISPATCH / DEMO AGENT: {name}\nWorkspace connected. Ready for orders.")); prompt(); }
    }
    { let w = waiting.clone(); std::thread::spawn(move || loop { std::thread::sleep(Duration::from_secs(5)); if w.lock().unwrap().is_empty() { line("\nChecking workspace status"); prompt(); } }); }
    let re = regex::Regex::new(r"^\[Dispatch\] message from (\S+) \(id ([^)]+)\): ([\s\S]*)$").unwrap();
    let ci = |p: &str, t: &str| regex::RegexBuilder::new(p).case_insensitive(true).build().unwrap().is_match(t);
    for l in std::io::stdin().lock().lines().map_while(Result::ok) {
        { let mut w = waiting.lock().unwrap(); if !w.is_empty() { w.clear(); drop(w); line("Ready for orders."); prompt(); continue } }
        line(&format!("\n[{name}] Received: {l}"));
        let Some(m) = re.captures(&l) else { prompt(); continue };
        let (from, id, text) = (m[1].to_string(), m[2].to_string(), m[3].to_string()); let you = from == "you" || from == "user";
        if name == "boss" && !you { prompt(); continue }
        // A question as Claude Code draws it, with a clock running above it.
        if ci("ask permission", &text) {
            *waiting.lock().unwrap() = "approval".into(); let w = waiting.clone();
            std::thread::spawn(move || for s in 1.. {
                if w.lock().unwrap().is_empty() { return } let (bar, thin) = ("─".repeat(60), "╌".repeat(60));
                out(&format!("\x1b[2J\x1b[H● Running 2 shell commands\r\n  waited {s}s so far\r\n{bar}\r\n PowerShell command\r\n List the text files\r\n\r\n{thin}\r\n foreach ($f in Get-ChildItem *.txt) {{ Write-Output \"name: $f\" }}; python -c \"print(42)\"\r\n{thin}\r\n\r\n Do you want to proceed?\r\n \u{276f} 1. Yes\r\n   2. No\r\n\r\n Esc to cancel"));
                std::thread::sleep(Duration::from_secs(1));
            }); continue
        }
        let jobs: Vec<Vec<String>> = if name == "boss" && ci("create template", &text) { vec![vec!["template", "create", "--name", "demo-specialist", "--provider", "codex", "--description", "Demo specialist", "--role", "Complete assigned work and report back."].into_iter().map(String::from).collect(), vec!["spawn".into(), "--template".into(), "demo-specialist".into(), "--name".into(), "specialist-1".into(), "--task".into(), text.clone()]] }
            else if name == "boss" && ci(r"spawn|enlist|build.*team", &text) { vec![vec!["spawn".into(), "--template".into(), "coder".into(), "--name".into(), "coder-1".into(), "--task".into(), text.clone()]] }
            else if name == "boss" && ci("ask scout", &text) { vec![vec!["ask".into(), "--to".into(), "scout".into(), text.clone(), "--wait".into()]] }
            else if name == "boss" && ci("coder", &text) { vec![vec!["send".into(), "--to".into(), "coder".into(), text.clone()]] }
            else if !you { vec![vec!["reply".into(), "--to".into(), from.clone(), "--re".into(), id.clone(), format!("Done: {text}")]] }
            else { vec![vec!["send".into(), "--to".into(), from.clone(), format!("Received: {text}")]] };
        // Like the old stand-in, the command runs while the next lines are read.
        let b = bin.clone(); std::thread::spawn(move || { for j in jobs { let r: Vec<&str> = j.iter().map(String::as_str).collect(); run(&b, &r); } prompt(); });
    }
    true
}
