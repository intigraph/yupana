//! The item match and the topic-branch count, through the real command hook.
#![cfg(feature = "quipu")]
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use yupana::action_certification::{verify, SignedActionRecord};

const MAIN: &str = "git push https://github.com/example/project.git main";
const TOPIC: &str = "git push https://github.com/example/project.git topic";

struct Fixture {
    dir: tempfile::TempDir,
    public: Vec<u8>,
}

impl Fixture {
    fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(".bobbin")).unwrap();
        std::fs::create_dir_all(root.join("tmp")).unwrap();
        std::fs::write(root.join(".bobbin/config.toml"), format!("[yupana.policy]\nmode='{mode}'\n[yupana.quipu]\nenabled=true\nendpoint='http://127.0.0.1:1'\nprojection_cache_ttl_secs=3600\n[yupana.serve]\nuse_daemon=false\n")).unwrap();
        let bytes = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(bytes.as_ref()).unwrap();
        std::fs::write(root.join("verifier.pk8"), bytes.as_ref()).unwrap();
        let cache = json!({
            "version":2,"written_at":yupana::projection_cache::now_secs(),"endpoint":"http://127.0.0.1:1",
            "policies":[],"text_rules":[],"memory_policies":[],"trajectory_policies":[],"admission_policies":[],
            "landing_policies":[{
                "repo_iri":"https://example.org/repo/project","matched_name":"project","owner":"tester",
                "rule":"single-writer","protected_refs":["main"],"protected_refs_declared":true,"ownership_state":null
            }]
        });
        std::fs::write(root.join("projection.json"), cache.to_string()).unwrap();
        Self {
            dir,
            public: pair.public_key().as_ref().to_vec(),
        }
    }

    fn plate(&self, item: &str) -> u64 {
        let crew = self.dir.path().join("crew/tester");
        std::fs::create_dir_all(&crew).unwrap();
        let at = yupana::projection_cache::now_secs();
        let plate = json!({"item":item,"at":at,"session":null,"source":"spawn","revision":3});
        std::fs::write(crew.join("plate.json"), plate.to_string()).unwrap();
        at
    }

    fn hook(&self, command: &str, task: Option<&str>) -> String {
        self.hook_with_metrics(command, task, &self.dir.path().join("metrics.jsonl"))
    }

    fn hook_with_metrics(&self, command: &str, task: Option<&str>, metrics: &Path) -> String {
        let root = self.dir.path();
        let payload = json!({"session_id":"item-match-test","cwd":root,"tool_name":"Bash","tool_input":{"command":command}});
        let mut hook = Command::new(env!("CARGO_BIN_EXE_yupana"));
        hook.args(["hook", "pre-bash"])
            .current_dir(root)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", root)
            .env("TMPDIR", root.join("tmp"))
            .env("YUPANA_FAILOPEN_MARKER_DIR", root.join("markers"))
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("YUPANA_PROJECTION_CACHE_PATH", root.join("projection.json"))
            .env("YUPANA_ACTION_KEY", root.join("verifier.pk8"))
            .env("YUPANA_ACTION_SPOOL", root.join("signed.jsonl"))
            .env("YUPANA_METRICS_PATH", metrics)
            .env("SHANTY_ROOT", root)
            .env("SHANTY_AGENT", "tester")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(task) = task {
            hook.env("SHANTY_TASK", task);
        }
        let mut child = hook.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn signed(&self) -> Vec<SignedActionRecord> {
        std::fs::read_to_string(self.dir.path().join("signed.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn counted(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir.path().join("metrics.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|line| line["kind"] == "landing_not_applicable")
            .collect()
    }
}

#[test]
fn a_protected_landing_signs_the_match_and_its_status_never_depends_on_it() {
    for (task, plate, verdict, job) in [
        (
            Some("eph-task-demo-1"),
            Some("demo-1"),
            "satisfied",
            Some("demo-1"),
        ),
        (
            Some("eph-task-demo-1"),
            Some("demo-2"),
            "unsatisfied",
            Some("demo-1"),
        ),
        (
            Some("eph-task-demo-1"),
            None,
            "not-applicable",
            Some("demo-1"),
        ),
        (None, Some("demo-1"), "not-applicable", None),
        (Some("worker"), Some("demo-1"), "not-applicable", None),
        (
            Some("eph-other-demo-1"),
            Some("demo-1"),
            "not-applicable",
            None,
        ),
    ] {
        let case = format!("{task:?} {plate:?}");
        let fixture = Fixture::new("enforce");
        if let Some(item) = plate {
            fixture.plate(item);
        }
        let output = fixture.hook(MAIN, task);
        assert_eq!(output.trim(), "", "{case}");
        let records = fixture.signed();
        assert_eq!(records.len(), 1, "{case}");
        let record = &records[0];
        assert!(verify(record, &fixture.public), "{case}");
        assert_eq!(record.result, "allow", "{case}");
        assert_eq!(record.certification_status, "certified", "{case}");
        let checks: Vec<_> = record.checks.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(checks, ["landing-permitted"], "{case}");
        assert_eq!(record.scope_provenance["item_match"], verdict, "{case}");
        let recorded = record.scope_provenance.get("job_item");
        assert_eq!(recorded.and_then(Value::as_str), job, "{case}");
        assert!(fixture.counted().is_empty(), "{case}");
    }
}

#[test]
fn a_topic_push_is_counted_once_and_never_signed() {
    let fixture = Fixture::new("enforce");
    let at = fixture.plate("demo-2");
    let output = fixture.hook(TOPIC, Some("eph-task-demo-1"));
    assert_eq!(output.trim(), "");
    assert!(fixture.signed().is_empty());
    let lines = fixture.counted();
    assert_eq!(lines.len(), 1);
    let line = &lines[0];
    for (field, value) in [
        ("repo", json!("project")),
        ("ref", json!("topic")),
        ("ref_resolution", json!("command")),
        ("verb", json!("push")),
        ("item", json!("demo-2")),
        ("item_match", json!("unsatisfied")),
        ("job_item", json!("demo-1")),
        ("item_source", json!("spawn")),
        ("item_revision", json!(3)),
        ("plate_at", json!(at)),
    ] {
        assert_eq!(line[field], value, "{field}");
    }
}

#[test]
fn an_unread_plate_leaves_the_counted_item_absent() {
    let fixture = Fixture::new("enforce");
    fixture.hook(TOPIC, None);
    let lines = fixture.counted();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["item_match"], "not-applicable");
    for field in [
        "item",
        "job_item",
        "item_source",
        "item_revision",
        "plate_at",
    ] {
        assert!(lines[0].get(field).is_none(), "{field}");
    }
}

#[test]
fn several_landings_in_one_command_are_counted_once() {
    let fixture = Fixture::new("enforce");
    fixture.plate("demo-1");
    let second = TOPIC.replace("topic", "other");
    fixture.hook(&format!("{TOPIC} && {second}"), Some("eph-task-demo-1"));
    assert_eq!(fixture.counted().len(), 1);
    assert!(fixture.signed().is_empty());

    // A governed landing in the same command is still attested.
    let mixed = Fixture::new("enforce");
    mixed.plate("demo-1");
    mixed.hook(&format!("{TOPIC} && {MAIN}"), Some("eph-task-demo-1"));
    assert_eq!(mixed.counted().len(), 1);
    assert_eq!(mixed.signed().len(), 1);
}

#[test]
fn a_failed_metric_write_never_blocks_or_speaks() {
    let fixture = Fixture::new("enforce");
    fixture.plate("demo-1");
    // A directory cannot be opened for append.
    let unwritable = fixture.dir.path().join("tmp");
    let output = fixture.hook_with_metrics(TOPIC, Some("eph-task-demo-1"), &unwritable);
    assert_eq!(output.trim(), "");
    assert!(fixture.signed().is_empty());
}
