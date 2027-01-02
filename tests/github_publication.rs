//! Offline replay of the managed agent hook boundary.
#![cfg(feature = "quipu")]
use serde_json::{json, Value};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn hook(managed: bool, mode: &str, tool: &str, args: &Value) -> String {
    let dir = tempfile::tempdir().unwrap();
    host(dir.path(), managed, mode, "", true);
    run(dir.path(), tool, args).0
}

/// A synthetic home that is also the project. `policy` extends the user's
/// `[yupana.policy]` table, and `pair` decides whether the cached projection
/// holds the two GitHub rules.
fn host(root: &Path, managed: bool, mode: &str, policy: &str, pair: bool) {
    std::fs::create_dir_all(root.join(".config/bobbin")).unwrap();
    std::fs::write(
        root.join(".config/bobbin/config.toml"),
        format!(
            r#"[yupana.policy]
mode='{mode}'
shantytown_github={managed}
{policy}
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
    let mut cache = json!({
        "version":yupana::projection_cache::CACHE_VERSION,
        "written_at":yupana::projection_cache::now_secs(),
        "endpoint":"http://127.0.0.1:1",
        "policies":[], "text_rules":[], "memory_policies":[], "trajectory_policies":[],
        "landing_policies":[], "admission_policies":[], "private_policies":[], "github_policies":policies
    });
    if !pair {
        cache.as_object_mut().unwrap().remove("github_policies");
    }
    std::fs::write(root.join("projection.json"), cache.to_string()).unwrap();
}

/// One real hook process: its stdout and its metrics spool.
fn run(root: &Path, tool: &str, args: &Value) -> (String, String) {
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
        .env("YUPANA_METRICS_PATH", root.join("metrics.jsonl"))
        .env("BOBBIN_ROLE", "worker")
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
    assert!(out.stderr.is_empty(), "{out:?}");
    for bytes in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(bytes).contains("sensitive"));
    }
    (
        String::from_utf8(out.stdout).unwrap(),
        std::fs::read_to_string(root.join("metrics.jsonl")).unwrap_or_default(),
    )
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
    let mut wrong = Vec::new();
    for (cmd, deny) in [
        ("gh pr view 42", false),
        ("echo 'gh pr review 42 --comment'", false),
        ("gh issue edit 2 --add-label bug", false),
        ("gh pr create --body-file draft", true),
        ("gh issue comment 1 -b sensitive", true),
        ("echo ok && gh -R org/repo pr review 3 --approve", true),
        ("gh pr edit 1 --body=sensitive", true),
        // An option may stand before the verb, which still receives it.
        ("gh pr -R org/repo comment 1 -b sensitive", true),
        ("gh pr -Rorg/repo comment 1", true),
        ("gh pr -R=org/repo review 1 --approve", true),
        ("gh pr --repo org/repo create --fill", true),
        ("gh issue --repo=org/repo comment 1", true),
        ("gh -R org/repo issue -R org/repo edit 1 -F draft", true),
        ("gh pr --body sensitive edit 1", true),
        ("gh pr -bsensitive edit 1", true),
        ("bash -c 'gh pr -R org/repo comment 1 -F draft'", true),
        ("gh pr new --fill", true),
        ("gh issue -R org/repo new -F draft", true),
        // Body files, and values joined to a short option.
        ("gh pr edit 1 -F draft", true),
        ("gh pr edit 1 -Fdraft", true),
        ("gh issue edit 1 --body-file=draft", true),
        ("gh issue edit 1 -F - <<'EOF'\nsensitive\nEOF", true),
        ("gh pr edit 1 -bsensitive", true),
        ("gh issue edit 1 -b=sensitive", true),
        ("gh pr edit 1 -b\"$(cat draft)\"", true),
        ("gh pr comment 1 -bsensitive", true),
        ("gh pr close 1 -csensitive", true),
        ("gh pr close 1 -dcsensitive", true),
        ("gh pr close 1 -dc sensitive", true),
        ("gh issue close 1 -r completed -c sensitive", true),
        ("gh issue reopen 1 -csensitive", true),
        // The same letters in a value, an operand or a read are not a body.
        ("gh pr -R org/repo view 42", false),
        ("gh pr -R comment view 42", false),
        ("gh pr --repo org/create list", false),
        ("gh pr -R org/repo edit 1 --add-label bug", false),
        ("gh pr edit 1 -t -bold", false),
        ("gh pr edit 1 --title -bold -B main", false),
        ("gh pr edit 1 -tbFc", false),
        ("gh pr edit 1 -Rbob/cli -mFc", false),
        ("gh pr close 1 -d", false),
        ("gh issue close 1 -rcompleted", false),
        ("gh issue close 1 --reason -c", false),
        ("gh pr list -B main", false),
        ("gh pr close -- -c", false),
        // Cut off before the verb or its value.
        ("gh", false),
        ("gh pr", false),
        ("gh pr -R", false),
        ("gh pr -R org/repo", false),
        ("gh pr -- comment 1", false),
        ("gh pr edit 1 -", false),
        // Known to stay open: see the list in the outbound guard reference.
        ("gh release create v1 -n sensitive", false),
        ("gh api repos/org/repo/issues/1/comments -f body=x", false),
        ("gh pr merge 1 -b sensitive", false),
        ("gh pr edit 1 -t sensitive", false),
    ] {
        let out = hook(true, "enforce", "Bash", &json!({"command":cmd}));
        if out.contains(r#""permissionDecision":"deny""#) != deny {
            wrong.push(format!("{cmd:?}, expected deny={deny}: {out}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Recognizing more forms must not switch the check on.
#[test]
fn bash_sends_stay_silent_until_enabled() {
    for cmd in [
        "gh pr -R org/repo comment 1",
        "gh pr edit 1 -F draft",
        "gh pr edit 1 -bsensitive",
    ] {
        let args = json!({"command":cmd});
        assert_eq!(hook(false, "enforce", "Bash", &args), "", "{cmd}");
        assert_eq!(hook(true, "observe", "Bash", &args), "", "{cmd}");
        let advice = hook(true, "advise", "Bash", &args);
        assert!(advice.contains(GITHUB) && !advice.contains("deny"), "{cmd}");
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

const SCOPE: &str = "deny_targets pattern";
const GITHUB: &str = "Unverified GitHub destination";

/// The action scope and the GitHub pair each put their own entry in the
/// pre-bash list. Drop either entry and its verdict disappears here.
#[test]
fn pre_bash_folds_scope_and_github_and_an_allow_prints_nothing() {
    let (remote, send) = (
        "ssh build-01.example uptime",
        "gh pr comment 1 -b sensitive",
    );
    let both = format!("{remote}\n{send}");
    let case = |mode: &str, scope_mode: &str, command: &str| {
        let dir = tempfile::tempdir().unwrap();
        let policy = format!(
            "action_scope='{scope_mode}'\n[yupana.policy.scopes.worker]\n\
             deny_targets=['host:build-01.example']"
        );
        host(dir.path(), true, mode, &policy, true);
        run(dir.path(), "Bash", &json!({"command":command})).0
    };
    for (mode, scope_mode, command, scope, github, deny) in [
        // Two advisories are both heard, and each is heard alone.
        ("advise", "advise", both.as_str(), true, true, false),
        ("advise", "advise", remote, true, false, false),
        ("advise", "advise", send, false, true, false),
        // A GitHub refusal outranks a scope advisory.
        ("enforce", "advise", &both, false, true, true),
        // A scope refusal still comes first and alone.
        ("enforce", "enforce", &both, true, false, true),
    ] {
        let out = case(mode, scope_mode, command);
        let what = format!("{mode}/{scope_mode} {command:?}: {out}");
        assert_eq!(out.contains(SCOPE), scope, "{what}");
        assert_eq!(out.contains(GITHUB), github, "{what}");
        assert_eq!(
            out.contains(r#""permissionDecision":"deny""#),
            deny,
            "{what}"
        );
        assert_eq!(out.trim().lines().count(), 1, "{what}");
    }
    for command in ["ssh other.example uptime", "gh pr view 1", "ls"] {
        for mode in ["advise", "enforce"] {
            assert_eq!(case(mode, mode, command), "", "{mode} {command}");
        }
    }
}

/// A policy that cannot be reached, or a projection without the pair, has no
/// verdict. Neither hook says anything, and the miss is counted.
#[test]
fn no_projected_pair_is_silent_and_counted() {
    for what in ["no pair", "no cache", "no endpoint"] {
        for mode in ["advise", "enforce"] {
            for (tool, args) in [
                ("Bash", json!({"command":"gh pr comment 1 -b sensitive"})),
                (
                    "mcp__github__add_issue_comment",
                    json!({"owner":"example-org","repo":"example","body":"sensitive"}),
                ),
            ] {
                let dir = tempfile::tempdir().unwrap();
                host(dir.path(), true, mode, "", false);
                if what == "no cache" {
                    std::fs::remove_file(dir.path().join("projection.json")).unwrap();
                }
                if what == "no endpoint" {
                    let path = dir.path().join(".config/bobbin/config.toml");
                    let text = std::fs::read_to_string(&path).unwrap();
                    std::fs::write(path, text.replace("http://127.0.0.1:1", "")).unwrap();
                }
                let (out, metrics) = run(dir.path(), tool, &args);
                assert_eq!(out, "", "{what} {mode} {tool}");
                assert!(metrics.contains("github_policy_unknown"), "{what} {tool}");
            }
        }
    }
}
