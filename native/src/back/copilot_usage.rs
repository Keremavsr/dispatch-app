//! Read the signed-in CLI's plan without starting a model session.
use super::{Opts, Spec, kill_tree};
use crate::back::js::Quiet as _;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

fn snapshot(result: &Value) -> Option<Value> {
    // Chat and completions can be unlimited even when the AI credit pool is empty.
    let q = &result["quotaSnapshots"]["premium_interactions"];
    if q["isUnlimitedEntitlement"] == true {
        return None;
    }
    let total = q["entitlementRequests"].as_f64()?;
    let spent = q["usedRequests"].as_f64()?;
    if total <= 0. || spent < 0. {
        return None;
    }
    let reset = q["resetDate"]
        .as_str()
        .and_then(|v| v.parse::<jiff::Timestamp>().ok())
        .map(|t| t.to_string());
    let credits = q["tokenBasedBilling"] == true;
    Some(json!({"source":"GitHub Copilot CLI","windows":[{
        "id":"plan","label":if credits{"AI credits"}else{"Premium requests"},
        "usedPercent":(spent/total*100.).min(100.),"resetsAt":reset,
        "remaining":(total-spent).max(0.),"total":total,"spent":spent
    }]}))
}

fn response(stream: impl Read) -> Option<Value> {
    let mut input = BufReader::new(stream.take(1024 * 1024));
    loop {
        let mut size = None;
        loop {
            let mut header = String::new();
            if input.read_line(&mut header).ok()? == 0 {
                return None;
            }
            if header.trim().is_empty() {
                break;
            }
            let (k, v) = header.split_once(':')?;
            if k.eq_ignore_ascii_case("Content-Length") {
                size = Some(v.trim().parse::<usize>().ok()?);
            }
        }
        let mut buf = vec![0; size.filter(|n| *n <= 512 * 1024)?];
        input.read_exact(&mut buf).ok()?;
        let msg: Value = serde_json::from_slice(&buf).ok()?;
        if msg["id"] == 1 {
            return snapshot(&msg["result"]);
        }
    }
}

fn read(spec: &Spec, o: &Opts) -> Option<Value> {
    let mut child = Command::new(&spec.file)
        .args(&spec.args)
        .args(["--headless", "--stdio", "--no-auto-update"])
        .current_dir(std::env::temp_dir())
        .envs(o.env.iter().cloned())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()
        .ok()?;
    let (tx, rx) = mpsc::channel();
    let mut input = child.stdin.take()?;
    let output = child.stdout.take()?;
    thread::spawn(move || {
        let body =
            json!({"jsonrpc":"2.0","id":1,"method":"account.getQuota","params":{}}).to_string();
        let data = if write!(input, "Content-Length: {}\r\n\r\n{}", body.len(), body)
            .and_then(|_| input.flush())
            .is_ok()
        {
            response(output)
        } else {
            None
        };
        drop(input);
        let _ = tx.send(data);
    });
    let data = rx.recv_timeout(Duration::from_secs(10)).ok().flatten();
    for _ in 0..20 {
        if let Ok(Some(_)) = child.try_wait() {
            return data;
        }
        thread::sleep(Duration::from_millis(25));
    }
    kill_tree(child.id());
    let _ = child.kill();
    let _ = child.wait();
    data
}

pub(super) fn fetch(o: &Opts) -> Value {
    let Some(spec) = o.resolve.and_then(|r| r("copilot").ok()) else {
        return json!({"error":"Copilot CLI is not installed.","errorCode":"not-installed"});
    };
    read(&spec,o).unwrap_or_else(||json!({"error":"Copilot quota unavailable. Check your CLI sign-in and refresh.","errorCode":"unavailable"}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credit_windows() {
        let mut r = json!({"quotaSnapshots":{"chat":{"isUnlimitedEntitlement":true},"premium_interactions":{
            "tokenBasedBilling":true,"entitlementRequests":80,"usedRequests":12.5,"resetDate":"2027-01-01T00:00:00Z"}}});
        let w = &snapshot(&r).unwrap()["windows"][0];
        assert_eq!(w["remaining"], 67.5);
        assert_eq!(w["usedPercent"], 15.625);
        assert!(w["resetsAt"].is_string());
        r["quotaSnapshots"]["premium_interactions"]["usedRequests"] = 90.into();
        assert_eq!(snapshot(&r).unwrap()["windows"][0]["remaining"], 0.);
        r["quotaSnapshots"]["premium_interactions"]["isUnlimitedEntitlement"] = true.into();
        assert!(snapshot(&r).is_none());
        assert!(snapshot(&json!({})).is_none());
        assert!(response(&b"Content-Length: 9999999999\r\n\r\n"[..]).is_none());
    }
    #[test]
    #[ignore = "uses installed signed-in Copilot CLI, no model turn"]
    fn live_copilot_usage() {
        let resolve = |name: &str| {
            let s = crate::back::providers::resolve_command(name)?;
            Ok(Spec {
                file: s.file,
                args: s.args,
            })
        };
        let u = super::super::Usage::new("");
        let o = Opts {
            resolve: Some(&resolve),
            ..Default::default()
        };
        let v = u.get_usage("copilot", &o);
        assert_eq!(v["windows"][0]["label"], "AI credits", "{v}");
        assert_eq!(u.get_usage("copilot", &o), v);
        println!("{}", v["windows"][0]);
    }
}
