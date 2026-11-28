//! Observe the real hook's spool without executing any observed command.
#![cfg(feature = "mcp")]

use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn compound_action_rows_retain_session_arguments_and_correlation_without_payload_text() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(".bobbin")).unwrap();
    std::fs::write(
        root.path().join(".bobbin/config.toml"),
        "[yupana.policy]\nmode = 'off'\n[yupana.quipu]\nenabled = false\n",
    )
    .unwrap();
    let spool = root.path().join("observations.jsonl");
    let payload = serde_json::json!({
        "session_id":"fixture-session", "tool_use_id":"fixture-call", "cwd":root.path(),
        "tool_name":"Bash", "tool_input":{"command":"cd absent && gh pr comment 17 --repo owner/project --body 'private-body'; sd update issue-7 --notes 'private-notes'; unknown-program"}
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_yupana"))
        .args(["hook", "pre-bash"])
        .current_dir(root.path())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", root.path())
        .env("XDG_STATE_HOME", root.path().join("state"))
        .env("XDG_CONFIG_HOME", root.path().join("config"))
        .env("YUPANA_METRICS_PATH", &spool)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = std::fs::read_to_string(spool).unwrap();
    assert!(!text.contains("private-body"));
    assert!(!text.contains("private-notes"));
    let rows: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|row: &serde_json::Value| row["kind"] == "action")
        .collect();
    assert_eq!(rows.len(), 4);
    assert!(rows
        .iter()
        .all(|row| row["session"] == "fixture-session" && row["action_id"] == "fixture-call"));
    assert_eq!(rows[1]["args"]["repo"], "owner/project");
    assert_eq!(rows[1]["args"]["pr"], "17");
    assert_eq!(rows[2]["args"]["item"], "issue-7");
    assert_eq!(rows[3]["target_class"], "unknown");
}
