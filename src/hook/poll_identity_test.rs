use super::super::{evaluate_with, Outcome};
use super::*;
use crate::policy::Mode;
use crate::project_poll::decode_poll_policies;
use serde_json::json;
use std::fs;

fn guard(name: &str, verify: impl Fn() -> Proof) -> Outcome {
    let body = json!({"results":{"bindings":[{
        "policy":{"value":"watch"}, "pattern":{"value":"gh run watch"},
        "matchType":{"value":"must-match"}, "effect":{"value":"deny"},
        "constraintClass":{"value":"hard"}, "verificationPoint":{"value":"PAG"},
        "exemptVerifiedEphemeral":{"value":"true"}
    }]}});
    let policies = decode_poll_policies(&body.to_string()).unwrap();
    evaluate_with(
        &policies,
        "gh run watch",
        Some(name),
        false,
        Mode::Enforce,
        verify,
    )
}

fn record(name: &str) -> serde_json::Value {
    json!({"name":name,"state":"live","session_process":{"pid":42,"start":700,"boot":"boot"}})
}

fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("ephemeral")).unwrap();
    root
}

fn check(root: &Path, name: &str, parent: u32) -> Outcome {
    guard(name, || {
        verify_at(root, name, |s| {
            ancestry(s, "boot", parent, |pid| match pid {
                43 => Some((42, 701)),
                42 => Some((1, 700)),
                77 => Some((1, 990)),
                _ => None,
            })
        })
    })
}

fn denied(result: Outcome, reason: &str) {
    let Outcome::Deny(text) = result else {
        panic!("expected a refusal, got {result:?}");
    };
    assert!(text.contains(&format!("not proven: {reason}")), "{text}");
}

#[test]
fn only_live_records_with_a_matching_ancestor_exempt() {
    let root = fixture();
    for name in ["raptor-example", "eph-task-example"] {
        let path = root.path().join(format!("ephemeral/{name}.json"));
        let mut job = record(name);
        for state in ["launching", "live", "ending"] {
            job["state"] = json!(state);
            fs::write(&path, job.to_string()).unwrap();
            assert_eq!(check(root.path(), name, 43), Outcome::Allow);
        }
        // A server parented by init has no session ancestor, even with
        // the exact name and the caller's own directory as the workspace.
        job["workspace"] = json!(std::env::current_dir().unwrap());
        fs::write(&path, job.to_string()).unwrap();
        denied(
            check(root.path(), name, 77),
            "session is not a hook ancestor",
        );
        denied(check(root.path(), name, 99), "cannot read hook ancestry");
    }
}

#[test]
fn missing_or_invalid_evidence_explains_refusal() {
    let root = fixture();
    let root = root.path();
    for name in ["worker", "raptor-example"] {
        denied(check(root, name, 43), "missing or unreadable job record");
    }
    for name in ["../worker", "a/b", "..", ""] {
        denied(check(root, name, 43), "invalid agent name");
    }
    let path = root.join("ephemeral/job.json");
    fs::write(&path, "{").unwrap();
    denied(check(root, "job", 43), "invalid job record");
    for (key, value, reason) in [
        ("name", json!("other"), "job name mismatch"),
        ("state", json!("ended"), "job is not live"),
        ("session_process", json!(null), "missing session process"),
        ("session_process", json!({"pid":42}), "invalid job record"),
        (
            "session_process",
            json!({"pid":42,"start":699,"boot":"boot"}),
            "session start mismatch",
        ),
        (
            "session_process",
            json!({"pid":42,"start":700,"boot":"old"}),
            "boot identity mismatch",
        ),
    ] {
        let mut job = record("job");
        job[key] = value;
        fs::write(&path, job.to_string()).unwrap();
        denied(check(root, "job", 43), reason);
    }
}

#[cfg(unix)]
#[test]
fn refuses_symlink_to_valid_record() {
    let root = fixture();
    let path = root.path().join("record");
    fs::write(&path, record("job").to_string()).unwrap();
    std::os::unix::fs::symlink(path, root.path().join("ephemeral/job.json")).unwrap();
    denied(
        check(root.path(), "job", 43),
        "missing or unreadable job record",
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn actual_parent_and_boot_match() {
    let root = fixture();
    let (pid, _) = platform::process(std::process::id()).unwrap();
    let (_, start) = platform::process(pid).unwrap();
    let boot = platform::boot().unwrap();
    let mut job = record("job");
    job["session_process"] = json!({"pid":pid,"start":start,"boot":boot});
    fs::write(root.path().join("ephemeral/job.json"), job.to_string()).unwrap();
    let begin = std::time::Instant::now();
    for _ in 0..100 {
        verify_at(root.path(), "job", verify_session).unwrap();
    }
    eprintln!("mean job verification time {:?}", begin.elapsed() / 100);
}
