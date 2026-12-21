use super::*;
use std::{process::Command, thread, time::Duration};
#[test]
#[ignore = "launches the seven installed provider CLIs under real Dispatch PTYs"]
fn live_provider_terminals() {
    use std::sync::mpsc;
    let mut failed = vec![];
    for name in [
        "codex", "claude", "agy", "gemini", "qodercli", "opencode", "copilot", "codex",
    ] {
        let mut spec = providers::resolve_command(name).unwrap();
        spec.args.push("--version".into());
        let (tx, rx) = mpsc::channel();
        let cmd = pty::Start {
            file: spec.file,
            args: spec.args,
            cwd: std::env::temp_dir().to_string_lossy().into_owned(),
            cols: 100,
            rows: 30,
            ..Default::default()
        };
        let term = pty::spawn(&cmd, move |ev| {
            let _ = tx.send(ev);
        })
        .unwrap();
        let mut output = String::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(25);
        let code = loop {
            match rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
                Ok(pty::Said::Text(v)) => output.push_str(&v),
                Ok(pty::Said::Exit(code)) => break code,
                Err(_) => {
                    let _ = term.kill().join();
                    break -1;
                }
            }
        };
        let version = Regex::new(r"[0-9]+\.[0-9]+\.[0-9]+")
            .unwrap()
            .find(&output)
            .map(|m| m.as_str());
        println!("{name} version={version:?} exit={code}");
        if version.is_none() || code != 0 {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "PTY probes failed: {failed:?}");
}
struct Cleanup(Engine);
impl Drop for Cleanup {
    fn drop(&mut self) {
        self.0.stop_agents();
    }
}

fn probes(root: &Path) -> [String; 2] {
    use crate::back::codex_rpc::{CodexEvent, CodexRpc, CodexRpcConfig};
    use std::sync::mpsc;
    let connect = |resume: Option<String>| {
        let spec = crate::back::providers::resolve_command("codex").unwrap();
        let mut cfg = CodexRpcConfig::new(spec, root);
        cfg.model = Some("gpt-6.1-terra".into());
        cfg.effort = Some("low".into());
        cfg.developer_instructions=Some("This is a plain text transport test. No tools, no filesystem access. Reply with the requested literal only.".into());
        cfg.resume_thread_id = resume;
        let (tx, rx) = mpsc::channel();
        let rpc = CodexRpc::start(cfg, move |event| {
            if let CodexEvent::TurnCompleted {
                status, final_text, ..
            } = event
            {
                let _ = tx.send((status, final_text));
            }
        })
        .expect("open test thread");
        (rpc, rx)
    };
    let read = |rx: &mpsc::Receiver<(String, Option<String>)>| {
        let (status, reply) = rx
            .recv_timeout(Duration::from_secs(90))
            .expect("turn timeout");
        assert_eq!(status, "completed");
        reply.expect("missing final text").trim().to_owned()
    };
    let (mut a, ra) = connect(None);
    let (mut b, rb) = connect(None);
    assert_ne!(a.thread_id(), b.thread_id());
    a.send("Return exactly ALPHA_STAGE", "a-phase").unwrap();
    b.send("Return exactly BETA_FINAL", "b-phase").unwrap();
    assert_eq!(read(&ra), "ALPHA_STAGE");
    let id = a.thread_id();
    if std::env::var("DISPATCH_LIVE_DISCONNECT").as_deref() == Ok("1") {
        // Only terminate the disposable server owned by this test.
        assert!(!a.exited() && a.pid() > 0);
        js::kill_tree(a.pid());
        for _ in 0..50 {
            if a.exited() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        assert!(a.exited(), "disposable server did not disconnect");
        println!("controlled interruption confirmed after first server response");
    }
    a.shutdown();
    let beta = read(&rb);
    assert_eq!(beta, "BETA_FINAL");
    b.shutdown();
    let (mut again, r) = connect(Some(id.clone()));
    assert_eq!(again.thread_id(), id);
    again.send("Correction: replace STAGE in your previous reply with FINAL. Return just the corrected literal.","a-finish").unwrap();
    let alpha = read(&r);
    assert_eq!(alpha, "ALPHA_FINAL");
    assert!(
        matches!(again.send("duplicate","a-finish"),Err(err) if err.kind==crate::back::codex_rpc::ErrorKind::Duplicate)
    );
    again.shutdown();
    println!("two real provider threads, reconnect, correction and duplicate refusal passed");
    [beta, alpha]
}
#[test]
#[ignore = "requires an isolated temporary home and a real installed Codex terminal"]
fn live_process_review_and_replay() {
    let home = PathBuf::from(std::env::var_os("DISPATCH_TEST_HOME").unwrap());
    assert_eq!(home.parent(), Some(std::env::temp_dir().as_path()));
    assert!(
        home.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("dispatch-live-")
    );
    assert_eq!(js::dispatch_home(), home.join(".dispatch"));
    let root = home.join("work");
    fs::create_dir(&root).unwrap();
    let cli = PathBuf::from(std::env::var_os("DISPATCH_FIXTURE_CLI").unwrap());
    let (engine, mut pump) = crate::back::engine::isolated_test_engine(&root, cli.clone());
    let mut guard = Cleanup(engine);
    let e = &mut guard.0;
    let template = json!({"provider":"codex","model":"gpt-6.1-terra","body":"Isolated lifecycle check. Do not use tools.","extra":{"dispatch_routine":"once"}});
    let mut pids = vec![];
    for name in ["alpha", "beta"] {
        e.start_agent(name, &template, Some("boss"), false, false)
            .unwrap();
        if let Terminal::Pty(t) = &e.agent(name).unwrap().terminal {
            pids.push(t.pid)
        } else {
            panic!("not a terminal")
        }
        e.emit_message("boss", name, "fixture", "send");
    }
    println!("test terminal pids {pids:?}");
    for _ in 0..60 {
        thread::sleep(Duration::from_millis(100));
        pump(e);
        if ["alpha", "beta"].iter().all(|n| {
            e.agent(n)
                .is_some_and(|a| a.saw_output || !a.output.is_empty())
        }) {
            break;
        }
    }
    assert!(e.board_open());
    assert_eq!(e.board.list().len(), 2);
    let replies = if std::env::var("DISPATCH_LIVE_PROBES").as_deref() == Ok("1") {
        probes(&root)
    } else {
        ["beta-test".into(), "alpha-test".into()]
    };
    for (name, reply) in ["beta", "alpha"].into_iter().zip(replies) {
        let a = e.agent_mut(name).unwrap();
        assert!(
            a.saw_output || !a.output.is_empty(),
            "terminal failed to start"
        );
        let serial = a.serial;
        // Drive the lifecycle explicitly to place a delayed report on either side of the turn boundary.
        a.ready = true;
        a.at_prompt = true;
        e.on_turn(name, serial, json!({"turn":true}));
        if name == "alpha" {
            e.on_turn(name, serial, json!({"turn":false}));
            thread::sleep(Duration::from_millis(50));
        }
        e.emit_message(name, "boss", &reply, "send");
        if name == "beta" {
            e.on_turn(name, serial, json!({"turn":false}));
        }
    }
    let out = Command::new(&cli)
        .current_dir(&root)
        .env("DISPATCH_HOME", e.dot())
        .env("DISPATCH_AGENT", "boss")
        .args(["tasks", "--results", "--all"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let results = String::from_utf8_lossy(&out.stdout);
    if std::env::var("DISPATCH_LIVE_PROBES").as_deref() == Ok("1") {
        for word in ["ALPHA_FINAL", "BETA_FINAL"] {
            assert_eq!(results.matches(word).count(), 1);
            let name = if word == "ALPHA_FINAL" {
                "alpha"
            } else {
                "beta"
            };
            let cards = e.board.list();
            let card = cards.iter().find(|v| v["agent"] == name).unwrap();
            let scoped = Command::new(&cli)
                .current_dir(&root)
                .env("DISPATCH_HOME", e.dot())
                .env("DISPATCH_AGENT", "boss")
                .args(["tasks", "--results", "--id", card["id"].as_str().unwrap()])
                .output()
                .unwrap();
            assert!(scoped.status.success());
            let text = String::from_utf8_lossy(&scoped.stdout);
            assert_eq!(text.matches(word).count(), 1);
            assert_eq!(text.matches("_FINAL").count(), 1);
        }
    }
    thread::sleep(Duration::from_millis(5100));
    e.finish_routines();
    assert!(e.agent("alpha").is_some() && e.agent("beta").is_some());
    let inbox = e.dot().join("inbox/alpha");
    fs::create_dir_all(&inbox).unwrap();
    fs::write(inbox.join("pending.json"), b"{}").unwrap();
    for c in e.board.list() {
        assert_eq!(c["status"], "done");
        let output = Command::new(&cli)
            .current_dir(&root)
            .env("DISPATCH_HOME", e.dot())
            .env("DISPATCH_AGENT", "boss")
            .args([
                "tasks",
                "--id",
                c["id"].as_str().unwrap(),
                "--review",
                "accepted",
            ])
            .output()
            .unwrap();
        assert!(output.status.success(), "review failed");
    }
    e.finish_routines();
    assert!(e.agent("alpha").is_some(), "ignored pending input");
    assert!(e.agent("beta").is_none(), "did not stop beta");
    fs::remove_file(inbox.join("pending.json")).unwrap();
    e.finish_routines();
    assert!(e.agent("alpha").is_none(), "did not stop delayed report");
    for n in ["alpha", "beta"] {
        assert_eq!(e.saved(n).unwrap()["stopped"], true);
    }
    assert_eq!(e.board.list().len(), 2);
}
