//! `yupana hook stop` against real temporary repositories, driven the way a
//! harness drives it: tool payloads into the tool hooks, then a stop payload.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tempfile::TempDir;

struct World {
    dir: TempDir,
    /// Prepended to `PATH`, for a stand-in `git`.
    bin: PathBuf,
}

impl World {
    /// A home whose user configuration is `stop_check`.
    fn new(stop_check: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("home/.config/bobbin");
        fs::create_dir_all(&config).unwrap();
        fs::write(config.join("config.toml"), stop_check).unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();
        Self { dir, bin }
    }

    fn report() -> Self {
        Self::new("[yupana.stop_check]\nmode = \"report\"\n")
    }

    fn path(&self, name: &str) -> PathBuf {
        fs::canonicalize(self.dir.path()).unwrap().join(name)
    }

    /// A clone with one pushed commit holding `tracked.txt`.
    fn repo(&self, name: &str) -> PathBuf {
        let (origin, root) = (self.path(&format!("{name}.origin")), self.path(name));
        git(
            self.dir.path(),
            &["init", "-q", "--bare", "-b", "main", s(&origin)],
        );
        git(self.dir.path(), &["clone", "-q", s(&origin), s(&root)]);
        git(&root, &["checkout", "-q", "-B", "main"]);
        fs::write(root.join("tracked.txt"), "one\n").unwrap();
        fs::write(root.join(".gitignore"), "ignored/\n").unwrap();
        commit(&root, "first");
        git(&root, &["push", "-q", "-u", "origin", "main"]);
        root
    }

    fn hook(&self, event: &str, payload: &Value) -> Output {
        use std::io::Write;
        let path = std::env::var("PATH").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_yupana"))
            .args(["hook", event])
            .current_dir(self.dir.path())
            .env_remove("XDG_STATE_HOME")
            .env("HOME", self.path("home"))
            .env("YUPANA_METRICS_PATH", self.path("state/metrics.jsonl"))
            .env("PATH", format!("{}:{path}", self.bin.display()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(payload.to_string().as_bytes()).unwrap();
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        output
    }

    /// Deliver the pre-hook, then really run the command, as a harness does.
    fn bash(&self, cwd: &Path, command: &str) {
        self.hook(
            "pre-bash",
            &json!({"session_id": "s1", "cwd": cwd, "tool_name": "Bash",
                    "hook_event_name": "PreToolUse", "tool_input": {"command": command}}),
        );
        let status = Command::new("sh")
            .args(["-c", command])
            .current_dir(cwd)
            .status();
        assert!(status.unwrap().success(), "{command}");
    }

    /// Stop, and return the private report. Nothing may reach stdout.
    fn stop(&self, cwd: &Path) -> Value {
        let output = self.stop_output(cwd);
        assert!(output.stdout.is_empty(), "{output:?}");
        let report = self.path("state/stop-check/s1.report.json");
        serde_json::from_slice(&fs::read(report).unwrap()).unwrap()
    }

    fn stop_output(&self, cwd: &Path) -> Output {
        self.hook(
            "stop",
            &json!({"session_id": "s1", "cwd": cwd, "hook_event_name": "Stop",
                    "stop_hook_active": false}),
        )
    }

    fn metrics(&self, kind: &str) -> Vec<Value> {
        fs::read_to_string(self.path("state/metrics.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|row| row["kind"] == kind)
            .collect()
    }

    /// Replace `git` for the hook, leaving a marker whenever it runs.
    fn fake_git(&self, body: &str) -> PathBuf {
        let (script, marker) = (self.bin.join("git"), self.path("git-ran"));
        let text = format!("#!/bin/sh\n: > '{}'\n{body}\n", marker.display());
        fs::write(&script, text).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        marker
    }
}

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false", "-C", s(root)])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

fn commit(root: &Path, message: &str) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", message]);
}

/// Enough for file times to fall clearly before the session's first touch.
fn before_session() {
    std::thread::sleep(Duration::from_millis(200));
}

/// `(path, state, changed)` for every listed file of the only repository.
fn files(report: &Value) -> Vec<(String, String, String)> {
    let rows = report["repositories"][0]["files"].as_array().unwrap();
    rows.iter()
        .map(|f| {
            let states: Vec<&str> = f["state"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            (
                f["path"].as_str().unwrap().to_string(),
                states.join("+"),
                f["changed"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn row(path: &str, state: &str, changed: &str) -> (String, String, String) {
    (path.into(), state.into(), changed.into())
}

#[test]
fn a_tracked_file_changed_through_the_shell_is_listed() {
    let world = World::report();
    let repo = world.repo("r");
    before_session();
    world.bash(&repo, "cat >> tracked.txt <<'X'\ntwo\nX");
    let report = world.stop(&repo);
    assert_eq!(report["verdict"], "would_refuse");
    assert_eq!(files(&report), [row("tracked.txt", "modified", "session")]);

    let metrics = world.metrics("stop_check");
    assert_eq!(metrics.len(), 1, "one record per stop");
    let m = &metrics[0];
    assert_eq!(m["verdict"], "would_refuse");
    assert_eq!(
        (&m["modified"], &m["session_files"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(m["repos"][0]["repo"], "r");
    assert_eq!(m["session"], "s1");
    assert!(m["duration_ms"].is_u64());
    let text = m.to_string();
    assert!(
        !text.contains("tracked.txt"),
        "no file name in metrics: {m}"
    );
    assert!(!text.contains(s(&repo)), "no path in metrics: {m}");
}

#[test]
fn a_clean_pushed_repository_is_clean() {
    let world = World::report();
    let repo = world.repo("r");
    world.bash(&repo, "true");
    let report = world.stop(&repo);
    assert_eq!(report["verdict"], "clean");
    assert_eq!(report["repositories"][0]["upstream"], "tracked");
    assert_eq!(world.metrics("stop_check")[0]["repositories_clean"], 1);
}

#[test]
fn untracked_and_staged_count_while_ignored_and_exempt_do_not() {
    let world = World::new(
        "[yupana.stop_check]\nmode = \"report\"\n\
         [[yupana.stop_check.exempt]]\nglob = \"notes/**\"\nreason = \"local notes\"\n",
    );
    let repo = world.repo("r");
    before_session();
    world.bash(
        &repo,
        "mkdir -p ignored notes/deep new && echo x > ignored/a && echo x > notes/deep/b \
         && echo x > 'new/un tracked' && echo x > staged && git add staged",
    );
    let report = world.stop(&repo);
    assert_eq!(
        files(&report),
        [
            row("new/un tracked", "untracked", "session"),
            row("staged", "staged", "session"),
        ]
    );
    assert_eq!(
        report["repositories"][0]["exempt"],
        json!([{"glob": "notes/**", "reason": "local notes", "files": 1}])
    );
    fs::remove_dir_all(repo.join("new")).unwrap();
    git(&repo, &["rm", "-q", "-f", "staged"]);
    assert_eq!(world.stop(&repo)["verdict"], "clean", "only exempt files");
}

#[test]
fn unpushed_commits_and_each_head_state_have_their_own_answer() {
    let world = World::report();
    let repo = world.repo("r");
    let ask = || {
        let report = world.stop(&repo);
        let r = &report["repositories"][0];
        (
            r["verdict"].as_str().unwrap().to_string(),
            r["upstream"].as_str().unwrap().to_string(),
            r["counts"]["unpushed"].as_u64().unwrap(),
        )
    };
    let answer = |v: &str, u: &str, n: u64| (v.to_string(), u.to_string(), n);
    world.bash(&repo, "echo two >> tracked.txt");
    commit(&repo, "local");
    assert_eq!(ask(), answer("would_refuse", "tracked", 1));

    // No upstream: the commit is at risk until some remote ref holds it.
    git(&repo, &["checkout", "-q", "--no-track", "-b", "topic"]);
    assert_eq!(ask(), answer("would_refuse", "no_upstream", 1));
    git(&repo, &["push", "-q", "origin", "topic:other-name"]);
    assert_eq!(ask(), answer("clean", "no_upstream", 0));

    git(&repo, &["checkout", "-q", "--detach"]);
    assert_eq!(ask(), answer("clean", "detached", 0));
    fs::write(repo.join("tracked.txt"), "three\n").unwrap();
    commit(&repo, "on no branch");
    assert_eq!(ask(), answer("would_refuse", "detached", 1));

    // Without a remote there is nowhere to push, and that is said.
    git(&repo, &["remote", "remove", "origin"]);
    assert_eq!(ask(), answer("clean", "no_remote", 0));
}

#[test]
fn a_file_dirty_before_the_session_is_older_and_has_an_age() {
    let world = World::report();
    let repo = world.repo("r");
    let old = repo.join("tracked.txt");
    fs::write(&old, "left behind\n").unwrap();
    let three_days = Duration::from_secs(3 * 24 * 60 * 60 + 60);
    let file = fs::File::options().write(true).open(&old).unwrap();
    file.set_modified(std::time::SystemTime::now() - three_days)
        .unwrap();
    before_session();
    world.bash(&repo, "echo mine > mine.txt");
    let report = world.stop(&repo);
    assert_eq!(
        files(&report),
        [
            row("mine.txt", "untracked", "session"),
            row("tracked.txt", "modified", "older"),
        ]
    );
    let age = report["repositories"][0]["files"][1]["age_seconds"].as_u64();
    assert_eq!(age.unwrap() / (24 * 60 * 60), 3);
    let m = &world.metrics("stop_check")[0];
    assert_eq!(
        (&m["session_files"], &m["older_files"]),
        (&json!(1), &json!(1))
    );
}

#[test]
fn a_failing_git_is_unknown_with_its_reason() {
    let world = World::report();
    let repo = world.repo("r");
    world.bash(&repo, "true");
    world.fake_git("echo 'fatal: no can do' >&2; exit 128");
    let report = world.stop(&repo);
    assert_eq!(report["verdict"], "unknown");
    assert_eq!(report["repositories"][0]["reason"], "git_failed");
    assert_eq!(report["repositories"][0]["detail"], "fatal: no can do");
    let m = &world.metrics("stop_check")[0];
    assert_eq!(
        (&m["verdict"], &m["repositories_clean"]),
        (&json!("unknown"), &json!(0))
    );
    assert_eq!(m["repos"][0]["reason"], "git_failed");
}

#[test]
fn a_hanging_git_is_unknown_and_stays_inside_the_total_limit() {
    let world = World::new(
        "[yupana.stop_check]\nmode = \"report\"\n\
         repo_timeout_ms = 500\ntotal_timeout_ms = 1500\n",
    );
    let repos = ["a", "b", "c"].map(|name| world.repo(name));
    for repo in &repos {
        world.bash(repo, "true");
    }
    world.fake_git("sleep 30");
    let started = Instant::now();
    let report = world.stop(&repos[0]);
    assert!(started.elapsed() < Duration::from_secs(5), "limit not kept");
    let reasons: Vec<&str> = report["repositories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            assert_eq!(r["verdict"], "unknown");
            r["reason"].as_str().unwrap()
        })
        .collect();
    assert_eq!((reasons[0], reasons[2]), ("timeout", "total_limit"));
}

#[test]
fn every_repository_of_the_session_is_checked_wherever_it_stops() {
    let world = World::report();
    let (a, b) = (world.repo("a"), world.repo("b"));
    let tree = world.path("linked");
    git(&a, &["worktree", "add", "-q", "-b", "wt", s(&tree)]);
    let outside = world.path("outside");
    fs::create_dir(&outside).unwrap();
    before_session();
    world.bash(&a, "true");
    world.bash(&tree, "echo x >> tracked.txt");
    // An edit tool names a file; its repository counts, not the directory.
    world.hook(
        "pre-edit",
        &json!({"session_id": "s1", "cwd": outside, "tool_name": "Write",
                "tool_input": {"file_path": b.join("new.txt"), "content": "x"}}),
    );
    fs::write(b.join("new.txt"), "x").unwrap();
    world.bash(&outside, "echo x > loose.txt");

    let report = world.stop(&outside);
    let seen: Vec<(&str, &str)> = report["repositories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["root"].as_str().unwrap(), r["verdict"].as_str().unwrap()))
        .collect();
    assert_eq!(
        seen,
        [
            (s(&a), "clean"),
            (s(&tree), "would_refuse"),
            (s(&b), "would_refuse"),
        ]
    );
}

#[test]
fn work_outside_any_repository_is_clean_but_no_record_at_all_is_unknown() {
    let world = World::report();
    let outside = world.path("outside");
    fs::create_dir(&outside).unwrap();
    assert_eq!(world.stop(&outside)["reason"], "no_touch_record");
    assert_eq!(world.metrics("stop_check")[0]["verdict"], "unknown");
    world.bash(&outside, "true");
    let report = world.stop(&outside);
    assert_eq!(report["verdict"], "clean");
    assert_eq!(report["repositories"], json!([]));
}

#[test]
fn native_patches_and_completed_calls_are_touches() {
    let world = World::report();
    let (a, b) = (world.repo("a"), world.repo("b"));
    world.hook(
        "pre-edit",
        &json!({"session_id": "s1", "cwd": a, "tool_name": "apply_patch", "tool_input":
                {"command": "*** Begin Patch\n*** Add File: p.txt\n+x\n*** End Patch"}}),
    );
    // Only the completed call is delivered, after the write: the time the
    // harness measured puts the write inside the session.
    before_session();
    fs::write(b.join("new.txt"), "x").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    world.hook(
        "post-bash",
        &json!({"session_id": "s1", "cwd": b, "tool_name": "Bash", "duration_ms": 60_000,
                "hook_event_name": "PostToolUse", "tool_input": {"command": "x"}}),
    );
    let report = world.stop(&a);
    assert_eq!(report["repositories"][0]["root"], s(&a));
    assert_eq!(report["repositories"][1]["root"], s(&b));
    assert_eq!(report["repositories"][1]["files"][0]["changed"], "session");
}

#[test]
fn another_session_in_the_same_checkout_is_reported() {
    let world = World::report();
    let repo = world.repo("r");
    world.bash(&repo, "true");
    assert_eq!(world.stop(&repo)["repositories"][0]["other_sessions"], 0);
    world.hook(
        "pre-bash",
        &json!({"session_id": "s2", "cwd": repo, "tool_name": "Bash",
                "tool_input": {"command": "true"}}),
    );
    assert_eq!(world.stop(&repo)["repositories"][0]["other_sessions"], 1);
}

#[test]
fn the_default_configuration_prints_nothing_and_never_runs_git() {
    let world = World::new("");
    let repo = world.repo("r");
    world.bash(&repo, "echo x >> tracked.txt");
    let marker = world.fake_git("exit 1");
    let output = world.stop_output(&repo);
    assert!(
        output.stdout.is_empty() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert!(!marker.exists(), "git ran");
    assert!(!world.path("state/stop-check").exists(), "state was kept");
    assert!(world.metrics("stop_check").is_empty());
    // It still says it is wired, and off.
    assert_eq!(world.metrics("stop_invoked")[0]["mode"], "off");
}

#[test]
fn an_unknown_mode_is_reported_and_only_reports() {
    for value in ["\"refuse\"", "true"] {
        let world = World::new(&format!("[yupana.stop_check]\nmode = {value}\n"));
        let repo = world.repo("r");
        world.bash(&repo, "echo x >> tracked.txt");
        let output = world.stop_output(&repo);
        assert!(output.stdout.is_empty(), "{output:?}");
        let said = String::from_utf8(output.stderr).unwrap();
        assert!(said.contains("treated as `report`"), "{said}");
        let m = &world.metrics("stop_check")[0];
        assert_eq!((&m["mode"], &m["notes"]), (&json!("report"), &json!(1)));
        assert_eq!(m["verdict"], "would_refuse");
    }
}

#[test]
fn a_state_directory_that_cannot_be_written_never_breaks_a_call() {
    let world = World::report();
    let repo = world.repo("r");
    fs::create_dir_all(world.path("state")).unwrap();
    fs::write(world.path("state/stop-check"), "in the way").unwrap();
    world.bash(&repo, "echo x >> tracked.txt");
    assert_eq!(world.metrics("stop_touch_failed").len(), 1);
    let output = world.stop_output(&repo);
    assert!(output.stdout.is_empty());
    let m = &world.metrics("stop_check")[0];
    assert_eq!(
        (&m["verdict"], &m["report_written"]),
        (&json!("unknown"), &json!(false))
    );
}

#[test]
fn the_check_changes_nothing_in_the_repository() {
    let world = World::report();
    let repo = world.repo("r");
    world.bash(&repo, "echo x >> tracked.txt && echo y > new.txt");
    // An unchanged file with a new time makes an ordinary status rewrite the
    // index. Not a time in this second: git leaves those entries alone.
    let same = fs::File::options()
        .write(true)
        .open(repo.join(".gitignore"))
        .unwrap();
    same.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    let snapshot = || {
        let read = |name: &str| fs::read(repo.join(name)).unwrap();
        (
            read(".git/index"),
            read(".git/HEAD"),
            read("tracked.txt"),
            read("new.txt"),
        )
    };
    let before = snapshot();
    assert_eq!(world.stop(&repo)["verdict"], "would_refuse");
    assert!(before == snapshot(), "the repository changed");
}

#[test]
fn the_bundle_wires_stop_for_every_harness_and_its_evidence_reads_the_receipt() {
    let bundle = yupana::hooks_install::bundle();
    let hooks = bundle["hooks"].as_array().unwrap();
    let stop: Vec<&Value> = hooks.iter().filter(|h| h["event"] == "Stop").collect();
    assert_eq!(stop.len(), 1);
    assert_eq!(
        stop[0]["harnesses"],
        json!(["claude", "codex", "opencode", "agy"])
    );
    assert!(stop[0]["command"].as_str().unwrap().contains("|| exit 0"));

    let world = World::new("");
    let probe = || {
        Command::new("sh")
            .args(["-c", stop[0]["evidence"]["command"].as_str().unwrap()])
            .env("YUPANA_METRICS_PATH", world.path("state/metrics.jsonl"))
            .output()
            .unwrap()
    };
    assert!(!probe().status.success());
    world.stop_output(world.dir.path());
    assert!(
        probe().status.success(),
        "the default mode still leaves a receipt"
    );
}
