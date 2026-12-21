//! Optional one-job sessions. Stop the process only after a matching lead review.
//! Keep the saved template, chat, inbox, and all prior attempts intact.
use super::*;
use sha2::{Digest, Sha256};

fn accepted(root: &Path, card: &Value, lead: &str, started: i64, ended: i64) -> bool {
    if card["lead"] != lead || card["status"] != "done" || !card["reason"].is_null() {
        return false;
    }
    let (Some(id), Some(start), Some(worker), Some(finished)) = (
        card["id"].as_str(),
        card["startedAt"].as_str(),
        card["agent"].as_str(),
        card["endedAt"].as_str().and_then(js::from_iso),
    ) else {
        return false;
    };
    if id.is_empty()
        || !js::from_iso(start).is_some_and(|t| started <= t && t <= ended && t <= finished)
        // A forwarded report may reach the board after the terminal turn ends.
        // Require the assignment to belong to the finished turn instead.
        || finished > now()
    {
        return false;
    }
    // Same operation-specific identity as cmd/dispatch/review.go.
    let key = Sha256::digest([id, start, worker, lead].join("\0").as_bytes());
    let Some(review) = js::read_json(&root.join("task-reviews").join(format!("{key:x}.json")))
    else {
        return false;
    };
    review["Review"] == "accepted"
        && review["Decisions"]
            .as_array()
            .and_then(|rows| rows.last())
            .is_some_and(|d| {
                d["Actor"] == lead
                    && d["Review"] == "accepted"
                    && d["At"]
                        .as_str()
                        .and_then(js::from_iso)
                        .is_some_and(|t| t >= finished)
            })
}

fn ready_for_stop(root:&Path,card:&Value,lead:&str,started:i64,ended:i64,name:&str)->bool {
    if card["agent"]!=name || !accepted(root,card,lead,started,ended){return false}
    match fs::read_dir(root.join("inbox").join(name)) {
        Ok(mut entries)=>entries.next().is_none(),
        Err(e)=>e.kind()==std::io::ErrorKind::NotFound,
    }
}
impl Engine {
    pub(super) fn finish_routines(&mut self) {
        let workers: Vec<_> = self
            .processes
            .keys()
            .into_iter()
            .filter(|n| {
                n != "boss"
                    && self
                        .agent(n)
                        .is_some_and(|a| a.template["extra"]["dispatch_routine"] == "once")
            })
            .collect();
        if workers.is_empty() || !self.board_open() {
            return;
        }
        let root = self.dot();
        let tasks = self.board.list();
        for name in workers {
            let Some(a) = self.agent(&name) else { continue };
            if !a.ready
                || !a.at_prompt
                || !a.turn_known
                || a.turn
                || a.blocked
                || a.held
                || a.question.is_some()
                || a.awaiting_answer
                || a.attention.is_some()
                || a.answering
                || a.compacting
                || a.tools_open != 0
                || a.pending_switches.is_some()
                || a.owes.is_some()
                || !a.queue.is_empty()
                || self.is_working(&name)
            {
                continue;
            }
            if a.turn_end_at < a.delivered_at
                || a.typed_at > a.turn_end_at
                || now() - a.turn_end_at < 5000
            {
                continue;
            }
            let Some(lead) = a.enlisted_by.as_deref() else {
                continue;
            };
            if lead == "user" || lead == "you" || lead.is_empty() {
                continue;
            }
            if self.processes.keys().iter().any(|child| {
                self.agent(child)
                    .is_some_and(|x| x.enlisted_by.as_deref() == Some(name.as_str()))
            }) {
                continue;
            }
            let Some(card) = tasks.iter().rev().find(|c| c["agent"] == name) else {
                continue;
            };
            if !ready_for_stop(&root,card,lead,a.started_at,a.turn_end_at,&name) {continue}
            if let Err(err) = self.agent_action(&name, "stop") {
                eprintln!("Could not stop routine {name}: {err}")
            }
        }
    }
}

#[cfg(test)]
#[path = "live_routines.rs"]
mod live_routines;

#[test]
fn only_the_current_completed_and_accepted_attempt_can_stop() {
    let root = std::env::temp_dir().join(js::uuid());
    let reviews = root.join("task-reviews");
    fs::create_dir_all(&reviews).unwrap();
    let mut card = json!({"id":"task123","agent":"worker","lead":"boss","status":"done","startedAt":"2026-01-01T00:00:01Z","endedAt":"2026-01-01T00:00:02Z"});
    let at = js::from_iso("2026-01-01T00:00:00Z").unwrap();
    let check = |c: &Value| accepted(&root, c, "boss", at, at + 3000);
    assert!(!check(&card));
    let file =
        reviews.join("9d5df268755b848137558dbfdc4eeec68e9c5ed933d384040c29fc532c9676b4.json");
    for (actor, outcome, yes) in [
        ("worker", "accepted", false),
        ("boss", "rework", false),
        ("boss", "rejected", false),
        ("boss", "accepted", true),
    ] {
        js::write_json(
            &file,
            &json!({"Review":outcome,"Decisions":[{"Review":outcome,"Actor":actor,"At":"2026-01-01T00:00:03Z"}]}),
        ).unwrap();
        assert_eq!(check(&card), yes);
    }
    let ready=||ready_for_stop(&root,&card,"boss",at,at+3000,"worker");
    assert!(ready());
    let inbox=root.join("inbox").join("worker");
    fs::create_dir_all(&inbox).unwrap();
    fs::write(inbox.join("pending.json"),b"{}").unwrap();
    assert!(!ready());
    fs::remove_file(inbox.join("pending.json")).unwrap();
    assert!(ready());
    assert!(!ready_for_stop(&root,&card,"boss",at,at+3000,"other"));
    assert!(!accepted(&root, &card, "boss", at + 1500, at + 3000));
    assert!(accepted(&root, &card, "boss", at, at + 1500));
    assert!(!accepted(&root, &card, "boss", at, at + 500));
    card["reason"] = "Superseded".into();
    assert!(!check(&card));
    card["reason"] = Value::Null;
    card["status"] = "waiting".into();
    assert!(!check(&card));
    fs::remove_dir_all(root).unwrap();
}
