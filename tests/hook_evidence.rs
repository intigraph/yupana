//! Execute the shipped evidence command against real writer output and controls.
use std::{
    fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::TempDir;

fn evidence(root: &TempDir, event: &str) -> std::process::Output {
    let bundle = yupana::hooks_install::bundle();
    let hook = bundle["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["event"] == event && h.get("evidence").is_some())
        .unwrap();
    Command::new("sh")
        .args(["-c", hook["evidence"]["command"].as_str().unwrap()])
        .env("YUPANA_METRICS_PATH", root.path().join("metrics.jsonl"))
        .output()
        .unwrap()
}

#[test]
fn guard_receipt_survives_busy_tail_and_rotation_without_other_kinds_refreshing_it() {
    let root = tempfile::tempdir().unwrap();
    let spool = root.path().join("metrics.jsonl");
    yupana::metrics::emit_to(&spool, "guard", &[("item", serde_json::Value::Null)]);
    let receipt = root.path().join("metrics.last/guard.ts");
    let before = fs::read(&receipt).unwrap();
    let recent = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 60;
    fs::write(&receipt, format!("{recent}\n")).unwrap();
    yupana::metrics::emit_to(&spool, "action", &[("padding", "x".repeat(300_000).into())]);
    let read = evidence(&root, "PreToolUse");
    assert!(read.status.success());
    assert_eq!(
        String::from_utf8(read.stdout).unwrap().trim(),
        recent.to_string()
    );
    fs::rename(&spool, spool.with_extension("jsonl.old")).unwrap();
    yupana::metrics::emit_to(&spool, "action_outcome", &[]);
    assert!(evidence(&root, "PreToolUse").status.success());
    assert!(!before.is_empty());
    assert_eq!(fs::read_to_string(receipt).unwrap(), format!("{recent}\n"));
}

#[test]
fn stale_timestamp_is_preserved_for_consumer_to_classify_silent() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("metrics.last")).unwrap();
    fs::write(root.path().join("metrics.last/guard.ts"), "1\n").unwrap();
    let result = evidence(&root, "PreToolUse");
    assert!(result.status.success());
    assert_eq!(result.stdout, b"1\n");
    let bundle = yupana::hooks_install::bundle();
    assert!(bundle["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|h| h["event"] == "PreToolUse")
        .all(|h| h["evidence"]["max_age_seconds"] == 900));
}

#[test]
fn absent_or_malformed_receipt_is_unknown_even_with_fresh_other_activity() {
    let root = tempfile::tempdir().unwrap();
    assert!(!evidence(&root, "PreToolUse").status.success());
    yupana::metrics::emit_to(&root.path().join("metrics.jsonl"), "action_outcome", &[]);
    assert!(!evidence(&root, "PreToolUse").status.success());
    for invalid in ["", "broken", "0", "123456789012345678901234567890123456789"] {
        fs::write(root.path().join("metrics.last/guard.ts"), invalid).unwrap();
        assert!(!evidence(&root, "PreToolUse").status.success());
    }
}

#[test]
fn receipt_failure_does_not_lose_spool_record_and_failed_append_has_no_receipt() {
    let root = tempfile::tempdir().unwrap();
    let spool = root.path().join("metrics.jsonl");
    fs::write(root.path().join("metrics.last"), "blocked directory").unwrap();
    yupana::metrics::emit_to(&spool, "guard", &[]);
    assert!(fs::read_to_string(&spool).unwrap().contains("guard"));
    let failed = root.path().join("directory.jsonl");
    fs::create_dir(&failed).unwrap();
    yupana::metrics::emit_to(&failed, "guard", &[]);
    assert!(!failed.with_extension("last").exists());
}

#[test]
fn unsafe_kind_cannot_escape_receipt_directory() {
    let root = tempfile::tempdir().unwrap();
    yupana::metrics::emit_to(&root.path().join("metrics.jsonl"), "../escaped", &[]);
    assert!(!root.path().join("escaped.ts").exists());
    assert!(!root.path().join("metrics.last").exists());
}

#[test]
fn evidence_resolves_xdg_and_home_defaults_like_writer() {
    let root = tempfile::tempdir().unwrap();
    let bundle = yupana::hooks_install::bundle();
    let cmd = bundle["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["event"] == "PreToolUse")
        .unwrap()["evidence"]["command"]
        .as_str()
        .unwrap();
    for xdg in [true, false] {
        let spool = yupana::metrics::resolve_path(
            None,
            xdg.then(|| root.path().to_str().unwrap()),
            Some(root.path().to_str().unwrap()),
        )
        .unwrap();
        yupana::metrics::emit_to(&spool, "guard", &[]);
        let mut process = Command::new("sh");
        process
            .args(["-c", cmd])
            .env_remove("YUPANA_METRICS_PATH")
            .env("HOME", root.path());
        if xdg {
            process.env("XDG_STATE_HOME", root.path());
        } else {
            process.env_remove("XDG_STATE_HOME");
        }
        let result = process.output().unwrap();
        assert!(result.status.success());
        assert!(
            String::from_utf8(result.stdout)
                .unwrap()
                .trim()
                .parse::<u64>()
                .unwrap()
                > 0
        );
    }
}
