//! `observe` on the real hooks: one record for each would-be refusal, and not
//! one byte for the agent or the operator.
#![cfg(feature = "quipu")]

use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use yupana::policy::{WorkItemParents, WorkItemScopes};

const DECLARED: &str = "[yupana.policy.scopes.worker]\nallow_paths = ['src/**']\n";
const TARGETS: &str = "[yupana.policy.scopes.worker]\nallow_targets = ['host:build-01.example']\n";

struct Run {
    stdout: String,
    stderr: String,
    rows: Vec<Value>,
}

impl Run {
    fn silent(&self) -> bool {
        self.stdout.is_empty() && self.stderr.is_empty()
    }

    fn kind(&self, kind: &str) -> Vec<&Value> {
        self.rows.iter().filter(|r| r["kind"] == kind).collect()
    }
}

fn pairs(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    rows.iter()
        .map(|(a, b)| ((*a).into(), (*b).into()))
        .collect()
}

/// A block-tier poll policy, which refuses even under an ambient `advise`.
fn poll_policy() -> Value {
    json!({"id":"poll","label":"poll","command_regexes":["gh pr checks"],
        "background_only":false,"exempt_agent_prefixes":[],"retry":null,"effect":"deny",
        "tier":"block","class":"hard","verification_point":"PAG","rationale":null})
}

fn hook(event: &str, policy: &str, ground: &[(&str, &str)], tool: &str, input: &Value) -> Run {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        ".bobbin/config.toml",
        &format!(
            "[yupana.quipu]\nenabled = true\nendpoint = 'http://127.0.0.1:1'\n\
             projection_cache_ttl_secs = 3600\n[yupana.serve]\nuse_daemon = false\n\
             [yupana.policy]\n{policy}"
        ),
    );
    let now = yupana::projection_cache::now_secs();
    write(
        "crew/tester/plate.json",
        &json!({"item":"task-1.2","at":now}).to_string(),
    );
    write(
        "projection.json",
        &json!({
            "version":2, "written_at":now, "endpoint":"http://127.0.0.1:1", "policies":[],
            "text_rules":[], "private_policies":[], "trajectory_policies":[],
            "admission_policies":[], "landing_policies":[], "poll_policies":[poll_policy()],
            "work_item_scopes":WorkItemScopes::from_rows(pairs(ground)),
            "work_item_parents":WorkItemParents::from_rows(pairs(&[("task-1.2","task-1")])),
        })
        .to_string(),
    );
    write("notes/plan.txt", "a\n");
    let mut input = input.clone();
    if let Some(path) = input["file_path"].as_str() {
        input["file_path"] = root.join(path).to_str().unwrap().into();
    }
    let payload =
        json!({"session_id":"observe","cwd":root,"tool_name":tool,"tool_input":input}).to_string();
    run(root, event, &payload)
}

fn run(root: &Path, event: &str, payload: &str) -> Run {
    let mut child = Command::new(env!("CARGO_BIN_EXE_yupana"))
        .args(["hook", event])
        .current_dir(root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("YUPANA_METRICS_PATH", root.join("metrics.jsonl"))
        .env("YUPANA_PROJECTION_CACHE_PATH", root.join("projection.json"))
        .env("YUPANA_FAILOPEN_MARKER_DIR", root.join("markers"))
        .env("SHANTY_ROOT", root)
        .env("SHANTY_AGENT", "tester")
        .env("BOBBIN_ROLE", "worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    Run {
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
        rows: std::fs::read_to_string(root.join("metrics.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect(),
    }
}

fn edit(event: &str, policy: &str, ground: &[(&str, &str)]) -> Run {
    let input = json!({"file_path":"notes/plan.txt","old_string":"a","new_string":"b"});
    hook(event, policy, ground, "Edit", &input)
}

fn command(policy: &str, command: &str) -> Run {
    hook("pre-bash", policy, &[], "Bash", &json!({"command":command}))
}

type Ground = Vec<(&'static str, &'static str)>;

/// Each source of a path scope, with an edit outside of it.
fn sources() -> [(&'static str, &'static str, Ground); 3] {
    [
        ("declared", DECLARED, vec![]),
        ("observed", "", vec![("task-1.2", "src/a.rs")]),
        ("derived", "", vec![("task-1", "src/a.rs")]),
    ]
}

#[test]
fn observe_records_each_scope_source_once_and_says_nothing() {
    for (source, scope, ground) in sources() {
        for modes in [
            "mode = 'advise'\nwork_item_scope = 'observe'\n",
            "mode = 'observe'\nwork_item_scope = 'enforce'\n",
        ] {
            let run = edit("pre-edit", &format!("{modes}{scope}"), &ground);
            assert!(run.silent(), "{source}: {} {}", run.stdout, run.stderr);
            let rows = run.kind("scope");
            assert_eq!(rows.len(), 1, "{source} {modes}");
            assert_eq!(rows[0]["result"], "observe");
            assert_eq!(rows[0]["provenance"], source);
            assert_eq!(rows[0]["item"], "task-1.2");
            assert_eq!(rows[0]["rule"], "allow_paths");
            assert_eq!(rows[0]["path_class"], "docs");
            assert_eq!(run.kind("guard")[0]["result"], "allow");
            // The post-edit notice is the other place this rung speaks.
            let after = edit("post-edit", &format!("{modes}{scope}"), &ground);
            assert!(after.silent(), "{source}: {}", after.stdout);
            assert!(after.kind("scope_notice").is_empty());
        }
    }
}

/// The controls: without them, silence could mean the fixture never violated.
#[test]
fn off_records_nothing_and_advise_still_speaks() {
    for (source, scope, ground) in sources() {
        let off = format!("mode = 'off'\nwork_item_scope = 'enforce'\n{scope}");
        let run = edit("pre-edit", &off, &ground);
        assert!(run.silent() && run.kind("scope").is_empty(), "{source}");

        let advise = format!("mode = 'advise'\nwork_item_scope = 'advise'\n{scope}");
        let run = edit("pre-edit", &advise, &ground);
        assert!(run.stdout.contains("systemMessage"), "{source}");
        assert!(run.kind("scope").iter().all(|r| r["result"] == "advise"));
    }
}

#[test]
fn an_edit_no_scope_could_judge_leaves_no_record() {
    let policy = "mode = 'advise'\nwork_item_scope = 'observe'\n";
    let run = edit("pre-edit", policy, &[]);
    assert!(run.silent(), "{}", run.stdout);
    assert!(run.kind("scope").is_empty());
}

#[test]
fn observing_never_removes_a_declared_refusal() {
    let policy = format!("mode = 'enforce'\nwork_item_scope = 'observe'\n{DECLARED}");
    let run = edit("pre-edit", &policy, &[]);
    assert!(run.stdout.contains("\"deny\""), "{}", run.stdout);
}

/// A tenant that declares only action targets still has its paths observed.
#[test]
fn a_target_only_scope_does_not_hide_the_items_ground() {
    let policy = format!("mode = 'advise'\nwork_item_scope = 'observe'\n{TARGETS}");
    let run = edit("pre-edit", &policy, &[("task-1.2", "src/a.rs")]);
    assert!(run.silent(), "{}", run.stdout);
    assert_eq!(run.kind("scope")[0]["provenance"], "observed");
}

#[test]
fn action_scope_observes_without_output() {
    let ssh = "ssh prod-01.example uptime";
    for modes in [
        "mode = 'advise'\naction_scope = 'observe'\n",
        "mode = 'observe'\naction_scope = 'enforce'\n",
    ] {
        let run = command(&format!("{modes}{TARGETS}"), ssh);
        assert!(run.silent(), "{} {}", run.stdout, run.stderr);
        let rows = run.kind("action_scope");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["result"], "observe");
        assert_eq!(rows[0]["provenance"], "declared");
        assert_eq!(rows[0]["item"], "task-1.2");
        assert_eq!(rows[0]["rule"], "allow_targets");
        assert_eq!(rows[0]["class"], "host");
        assert_eq!(rows[0]["target"], "prod-01.example");
        // An abstention is not a permitted action, so it has no row here.
        let unknown = command(&format!("{modes}{TARGETS}"), "some_function | tee x");
        assert!(unknown.silent() && unknown.kind("action_scope").is_empty());
    }

    let off = command(&format!("mode = 'enforce'\n{TARGETS}"), ssh);
    assert!(off.silent() && off.kind("action_scope").is_empty());
    let with = |mode: &str| {
        command(
            &format!("mode = '{mode}'\naction_scope = '{mode}'\n{TARGETS}"),
            ssh,
        )
    };
    let advise = with("advise");
    // An advise is a verdict: it reaches the pane, not stderr.
    assert!(
        advise.stdout.contains("outside the capability scope"),
        "{}",
        advise.stdout
    );
    assert!(advise.stderr.is_empty());
    assert_eq!(advise.kind("action_scope")[0]["result"], "advise");
    let enforce = with("enforce");
    assert!(enforce.stdout.contains("\"deny\""));
    assert_eq!(enforce.kind("action_scope")[0]["result"], "deny");
}

/// An ambient `observe` disarms the guards that cannot record silently. Each
/// case refuses under `enforce`, so the silence is not an inert fixture.
#[test]
fn ambient_observe_silences_policies_that_would_deny() {
    let wire =
        "[[yupana.policy.tripwires]]\nname = 'notes'\npaths = ['notes/*']\neffect = 'deny'\n";
    let edits = |mode: &str| edit("pre-edit", &format!("mode = '{mode}'\n{wire}"), &[]);
    let polls = |mode: &str| command(&format!("mode = '{mode}'\n"), "gh pr checks 1 --watch");
    for case in [&edits as &dyn Fn(&str) -> Run, &polls] {
        assert!(case("enforce").stdout.contains("\"deny\""));
        let run = case("observe");
        assert!(run.silent(), "{} {}", run.stdout, run.stderr);
    }
}

#[test]
fn a_misspelled_mode_is_still_a_loud_error() {
    for policy in ["mode = 'observed'\n", "work_item_scope = 'observ'\n"] {
        let run = edit("pre-edit", policy, &[]);
        assert!(run.stdout.contains("configuration error"), "{}", run.stdout);
    }
}
