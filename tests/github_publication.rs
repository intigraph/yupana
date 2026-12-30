//! Offline replay of the managed agent hook boundary.
#![cfg(feature = "quipu")]
use serde_json::{json, Value};
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn hook(managed: bool, mode: &str, tool: &str, args: &Value) -> String {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join(".config/bobbin")).unwrap();
    std::fs::write(
        root.join(".config/bobbin/config.toml"),
        format!(
            r#"[yupana.policy]
mode='{mode}'
shantytown_github={managed}
[yupana.quipu]
enabled=true
endpoint='http://127.0.0.1:1'
projection_cache_ttl_secs=3600
[yupana.serve]
use_daemon=false
"#
        ),
    )
    .unwrap();
    std::fs::create_dir(root.join(".bobbin")).unwrap();
    std::fs::write(
        root.join(".bobbin/config.toml"),
        format!("[yupana.policy]\nshantytown_github={}", !managed),
    )
    .unwrap();
    let policies =
        yupana::github_publication::decode(include_str!("fixtures/github_publication.json"))
            .unwrap()
            .unwrap();
    let cache = json!({
        "version":yupana::projection_cache::CACHE_VERSION,
        "written_at":yupana::projection_cache::now_secs(),
        "endpoint":"http://127.0.0.1:1",
        "policies":[], "text_rules":[], "memory_policies":[], "trajectory_policies":[],
        "landing_policies":[], "admission_policies":[], "private_policies":[], "github_policies":policies
    });
    std::fs::write(root.join("projection.json"), cache.to_string()).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_yupana"))
        .args([
            "hook",
            if tool == "Bash" {
                "pre-bash"
            } else {
                "pre-mcp"
            },
        ])
        .current_dir(root)
        .env_clear()
        .env("HOME", root)
        .env("PATH", "/usr/bin:/bin")
        .env("YUPANA_PROJECTION_CACHE_PATH", root.join("projection.json"))
        .env("YUPANA_ACTION_SPOOL", root.join("spool"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let payload = json!({"cwd":root,"tool_name":tool,"tool_input":args});
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    for bytes in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(bytes).contains("sensitive"));
    }
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn mcp_requires_protected_author_and_consent() {
    let tool = "mcp__github__add_issue_comment";
    let mut args = json!({"owner":"EXAMPLE-ORG","repo":"example","body":"sensitive","consent":"sensitive","agent":"forged"});
    let denied = |s: &str| s.contains(r#""permissionDecision":"deny""#);
    assert!(!denied(&hook(false, "enforce", tool, &args)));
    assert!(!denied(&hook(true, "advise", tool, &args)));
    assert!(!denied(&hook(
        true,
        "enforce",
        "mcp__github__get_issue",
        &args
    )));
    assert!(!denied(&hook(
        true,
        "enforce",
        "mcp__other__add_issue_comment",
        &args
    )));
    let out = hook(true, "enforce", tool, &args);
    assert!(denied(&out) && out.contains("attribution"), "{out}");
    args["owner"] = json!("other");
    for _ in 0..2 {
        let out = hook(true, "enforce", tool, &args);
        assert!(denied(&out) && out.contains("operator"), "{out}");
    }
    args["owner"] = Value::Null;
    assert!(denied(&hook(true, "enforce", tool, &args)));
}

#[test]
fn bash_only_recognized_sends() {
    for (cmd, deny) in [
        ("gh pr view 42", false),
        ("echo 'gh pr review 42 --comment'", false),
        ("gh issue edit 2 --add-label bug", false),
        ("gh pr create --body-file draft", true),
        ("gh issue comment 1 -b sensitive", true),
        ("echo ok && gh -R org/repo pr review 3 --approve", true),
        ("gh pr edit 1 --body=sensitive", true),
    ] {
        let out = hook(true, "enforce", "Bash", &json!({"command":cmd}));
        assert_eq!(
            out.contains(r#""permissionDecision":"deny""#),
            deny,
            "{out}"
        );
    }
}

#[test]
fn connector_routes_by_destination_not_fork() {
    let out = hook(
        true,
        "enforce",
        "mcp__codex_apps__github_create_pull_request",
        &json!({"repository_full_name":"elsewhere/base","head_repo":"example-org/fork","body":"sensitive"}),
    );
    assert!(out.contains("operator") && out.contains("deny"), "{out}");
    let out = hook(
        true,
        "enforce",
        "mcp__codex_apps__github_reply_to_review_comment",
        &json!({"repo_full_name":"example-org/repo","comment":"sensitive"}),
    );
    assert!(out.contains("attribution") && out.contains("deny"), "{out}");
}
