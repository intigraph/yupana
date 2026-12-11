//! Off-hook recording preserves observations without becoming a merge gate.
#![cfg(feature = "quipu")]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use ring::{rand::SystemRandom, signature::Ed25519KeyPair};
use serde_json::{json, Value};
use yupana::action_certification::{verify, SignedActionRecord};

fn observation(decision: &str) -> Value {
    json!({
        "record_id": "merge-observation-1", "correlation_id": "operation-1",
        "session": "session-1", "ts": 123, "agent": "worker",
        "item": "issue-7", "verb": "land", "target": "repo_project",
        "target_class": "repo", "tenant": "input-tenant", "result": "attempted",
        "repo": "owner/project", "sha": "a".repeat(40), "ref": "refs/heads/main",
        "remote_authority": "github.com/owner", "scope_provenance": {"as_of": 123},
        "pr": 17, "gate_decision": decision,
        "checks": [{"id": "head-match", "expected": true, "observed": true,
                    "evidence_ref": "snapshot:17"}]
    })
}

fn key(root: &Path) -> Ed25519KeyPair {
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    std::fs::write(root.join("key.pk8"), pkcs8.as_ref()).unwrap();
    Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap()
}

fn record(root: &Path, input: &[u8]) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_yupana"))
        .args([
            "record-action",
            "--key-path",
            "key.pk8",
            "--spool",
            "actions.jsonl",
            "--tenant",
            "adapter-tenant",
        ])
        .current_dir(root)
        .env_clear()
        .env("HOME", root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
}

fn rows(root: &Path) -> Vec<SignedActionRecord> {
    std::fs::read_to_string(root.join("actions.jsonl"))
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

#[test]
fn signed_allow_refuse_and_unknown_preserve_gate_and_action_facts() {
    use ring::signature::KeyPair;
    for decision in ["allow", "refuse", "unknown"] {
        let root = tempfile::tempdir().unwrap();
        let key = key(root.path());
        let input = observation(decision);
        record(root.path(), &serde_json::to_vec(&input).unwrap());
        let records = rows(root.path());
        assert_eq!(records.len(), 1);
        let row = &records[0];
        verify(row, key.public_key().as_ref()).unwrap();
        assert_eq!(row.item.as_deref(), Some("issue-7"));
        assert_eq!(row.repo, "owner/project");
        assert_eq!(row.sha, "a".repeat(40));
        assert_eq!(row.git_ref, "refs/heads/main");
        assert_eq!(row.scope_provenance["pr"], 17);
        assert_eq!(row.scope_provenance["gate_decision"], decision);
        assert_eq!(row.tenant, "adapter-tenant");
        assert_eq!(row.checks[0].evidence_ref, "snapshot:17");
        assert_eq!(
            row.certification_status,
            if decision == "allow" {
                "certified"
            } else {
                "uncertified"
            }
        );
        let mut changed = row.clone();
        changed.scope_provenance["pr"] = 18.into();
        assert!(verify(&changed, key.public_key().as_ref()).is_err());
    }
}

#[test]
fn retry_is_idempotent_and_conflicts_leave_the_original_intact() {
    let root = tempfile::tempdir().unwrap();
    key(root.path());
    let mut input = observation("allow");
    let bytes = serde_json::to_vec(&input).unwrap();
    record(root.path(), &bytes);
    record(root.path(), &bytes);
    input["sha"] = "b".repeat(40).into();
    record(root.path(), &serde_json::to_vec(&input).unwrap());
    let records = rows(root.path());
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].sha, "a".repeat(40));
}

#[test]
fn failed_checks_remain_negative_even_when_gate_allows() {
    let root = tempfile::tempdir().unwrap();
    key(root.path());
    let mut input = observation("allow");
    input["checks"][0]["observed"] = false.into();
    record(root.path(), &serde_json::to_vec(&input).unwrap());
    assert_eq!(rows(root.path())[0].certification_status, "uncertified");
}

#[test]
fn recording_failures_are_silent_and_do_not_create_keys() {
    let root = tempfile::tempdir().unwrap();
    let bytes = serde_json::to_vec(&observation("allow")).unwrap();
    record(root.path(), &bytes);
    assert!(!root.path().join("key.pk8").exists());
    assert!(!root.path().join("actions.jsonl").exists());
    std::fs::write(root.path().join("key.pk8"), b"invalid key").unwrap();
    record(root.path(), &bytes);
    assert!(!root.path().join("actions.jsonl").exists());
    key(root.path());
    record(root.path(), b"not json");
    for (field, value) in [
        ("sha", json!("short")),
        ("pr", json!(0)),
        ("gate_decision", json!("unsupported")),
        ("scope_provenance", Value::Null),
    ] {
        let mut input = observation("allow");
        input[field] = value;
        record(root.path(), &serde_json::to_vec(&input).unwrap());
    }
    assert!(!root.path().join("actions.jsonl").exists());
    std::fs::create_dir(root.path().join("actions.jsonl")).unwrap();
    record(root.path(), &bytes);
    assert!(root.path().join("actions.jsonl").is_dir());
}
