//! A hook with no verdict says NOTHING: empty stdout, empty stderr, exit 0.
//!
//! One test per row of the no-verdict table — binary absent, Quipu
//! unreachable, Quipu slow, no token, projection cache stale, projection cache
//! absent, policy mode off, not a git repository, unknown tenant. Each runs
//! every per-call hook as a real process in an isolated home. The diagnostics
//! those hooks used to print go to the hook log, and a state the operator must
//! know is said once, at session start, in one line. A real verdict (deny,
//! advise with a rule) still speaks: the last test is that control.

use std::io::Write;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

/// The per-call hooks and the tool calls they see. The Bash commands are the
/// ones that reach a governed plane: landing, status poll, build hold, a graph
/// write, and an ordinary command.
const COMMANDS: &[&str] = &[
    "git push origin main",
    "gh pr checks 1 --watch",
    "cargo build",
    "curl -d @body http://127.0.0.1:1/update",
    "ls",
];

struct Host {
    _dir: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    env: Vec<(String, String)>,
}

impl Host {
    /// A sandboxed host and project. `config` is the project's
    /// `.bobbin/config.toml`; `git` makes the project a repository.
    fn new(config: &str, git: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let root = dir.path().join("project");
        std::fs::create_dir_all(home.join(".config")).unwrap();
        std::fs::create_dir_all(root.join(".bobbin")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "fn a() {}\nfn b() { a(); }\n").unwrap();
        std::fs::write(root.join(".bobbin/config.toml"), config).unwrap();
        if git {
            let git = |args: &[&str]| {
                let ok = Command::new("git")
                    .args(args)
                    .current_dir(&root)
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .output()
                    .unwrap()
                    .status
                    .success();
                assert!(ok, "git {args:?}");
            };
            git(&["init", "-q"]);
            git(&["add", "-A"]);
            git(&[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-qm",
                "i",
            ]);
        }
        Self {
            root,
            home,
            _dir: dir,
            env: Vec::new(),
        }
    }

    fn with_env(mut self, key: &str, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    fn state(&self) -> PathBuf {
        self.home.join("state")
    }

    fn run(&self, args: &[&str], payload: &serde_json::Value) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_yupana"));
        cmd.args(args)
            .current_dir(&self.root)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_STATE_HOME", self.state())
            .env("TMPDIR", self.home.join("tmp"))
            .env("YUPANA_FAILOPEN_MARKER_DIR", self.home.join("markers"))
            .env(
                "YUPANA_PROJECTION_CACHE_PATH",
                self.state().join("projection.json"),
            )
            .env("YUPANA_PROJECTION_HTTP_TIMEOUT_SECS", "1")
            .env("YUPANA_PROJECTION_TOTAL_BUDGET_SECS", "2")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        std::fs::create_dir_all(self.home.join("tmp")).unwrap();
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    /// Every per-call hook, several times in one session, as a tenant or not.
    fn every_call(&self, tenant: Option<&str>) -> Vec<(String, Output)> {
        let file = self.root.join("src/lib.rs");
        let edit = serde_json::json!({
            "file_path": file, "old_string": "fn a() {}", "new_string": "fn a() { c(); }"
        });
        let mut runs = Vec::new();
        for (i, command) in COMMANDS.iter().enumerate() {
            let calls: Vec<(&str, serde_json::Value)> = vec![
                (
                    "pre-edit",
                    serde_json::json!({"tool_name": "Edit", "tool_input": edit}),
                ),
                (
                    "post-edit",
                    serde_json::json!({"tool_name": "Edit", "tool_input": edit, "tool_response": {}}),
                ),
                (
                    "pre-bash",
                    serde_json::json!({"tool_name": "Bash", "tool_input": {"command": command}}),
                ),
                (
                    "post-bash",
                    serde_json::json!({"tool_name": "Bash", "tool_input": {"command": command},
                    "tool_response": {"stdout": "", "stderr": ""}}),
                ),
                (
                    "post-read",
                    serde_json::json!({"tool_name": "Read", "tool_input": {"file_path": file},
                    "tool_response": {}}),
                ),
                (
                    "pre-mcp",
                    serde_json::json!({"tool_name": "mcp__quipu__quipu_episode",
                    "tool_input": {"text": "x"}}),
                ),
            ];
            for (hook, mut payload) in calls {
                payload["session_id"] = "silence-session".into();
                payload["cwd"] = self.root.to_str().unwrap().into();
                payload["tool_use_id"] = format!("toolu_{i}_{hook}").into();
                let mut args = Vec::new();
                if let Some(t) = tenant {
                    args.extend(["--tenant", t]);
                }
                args.extend(["hook", hook]);
                runs.push((format!("{hook} `{command}`"), self.run(&args, &payload)));
            }
        }
        let stop = serde_json::json!({"session_id": "silence-session", "cwd": self.root});
        runs.push(("stop".into(), self.run(&["hook", "stop"], &stop)));
        runs
    }

    fn session_start(&self) -> Output {
        let payload = serde_json::json!({
            "session_id": "silence-session", "cwd": self.root, "hook_event_name": "SessionStart"
        });
        self.run(&["hook", "session-start"], &payload)
    }

    #[cfg_attr(not(feature = "quipu"), allow(dead_code))]
    fn hook_log(&self) -> String {
        std::fs::read_to_string(self.state().join("yupana/hook.log")).unwrap_or_default()
    }

    fn metrics(&self) -> String {
        std::fs::read_to_string(self.state().join("yupana/metrics.jsonl")).unwrap_or_default()
    }
}

fn assert_silent(runs: &[(String, Output)]) {
    for (what, out) in runs {
        assert!(out.status.success(), "{what}: exit {:?}", out.status.code());
        assert!(
            out.stdout.is_empty(),
            "{what} printed: {}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(
            out.stderr.is_empty(),
            "{what} wrote stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// The session-start reply: silent, or exactly one operator line.
fn session_notice(out: &Output) -> Option<String> {
    assert!(out.status.success());
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout.clone()).unwrap();
    if text.trim().is_empty() {
        return None;
    }
    assert_eq!(text.trim().lines().count(), 1, "{text}");
    let reply: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    let notice = reply["systemMessage"].as_str().map(str::to_string);
    if let Some(n) = &notice {
        assert!(!n.contains('\n'), "the notice is one line: {n}");
    }
    notice
}

fn governed(endpoint: &str, mode: &str) -> String {
    format!(
        "[yupana.policy]\nmode = \"{mode}\"\nwork_item_scope = \"advise\"\naction_scope = \"advise\"\n\
         [yupana.quipu]\nenabled = true\npromote_on = \"manual\"\nendpoint = \"{endpoint}\"\n"
    )
}

/// A port nothing listens on.
fn closed_port() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    format!("http://{addr}")
}

/// The installed hook lines and the documented ones, on a host where yupana is
/// not installed at all.
#[cfg(unix)]
#[test]
fn binary_absent_the_installed_and_documented_hook_lines_print_nothing() {
    let mut lines: Vec<String> = yupana::hooks_install::bundle()["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| yupana::hooks_install::installed(h["command"].as_str().unwrap()))
        .collect();
    lines.push(documented_guard_line());
    let empty = tempfile::tempdir().unwrap();
    for line in lines {
        let out = Command::new("/bin/sh")
            .arg("-c")
            .arg(&line)
            .env_clear()
            .env("PATH", empty.path())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_silent(&[(line, out)]);
    }
}

/// The skew-proof wrapper the policy-guard reference documents, verbatim.
fn documented_guard_line() -> String {
    let doc = include_str!("../docs/book/src/reference/policy-guard.md");
    let start = doc
        .find("```sh\ncommand -v yupana")
        .expect("documented wrapper")
        + 6;
    let end = start + doc[start..].find("```").unwrap();
    doc[start..end].to_string()
}

#[cfg(feature = "quipu")] // the governed plane and session start
#[test]
fn quipu_unreachable_is_silent_per_call_and_said_once_at_session_start() {
    let host = Host::new(&governed(&closed_port(), "enforce"), true);
    let notice = session_notice(&host.session_start()).expect("the operator must hear it once");
    assert!(notice.contains("NOT enforcing"), "{notice}");
    assert_silent(&host.every_call(None));
    // The reason is kept, where `yupana status` shows it.
    assert!(
        host.hook_log().contains("failed open"),
        "{}",
        host.hook_log()
    );
}

#[cfg(feature = "quipu")] // the governed plane and session start
#[test]
fn quipu_slow_budget_exhausted_is_silent() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    // Accept and never answer: every request runs out its budget.
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            held.push(stream);
        }
    });
    let host = Host::new(&governed(&endpoint, "enforce"), true);
    assert!(session_notice(&host.session_start()).is_some());
    assert_silent(&host.every_call(None));
}

#[cfg(feature = "quipu")] // the governed plane and session start
#[test]
fn no_token_is_said_once_at_session_start_and_never_per_call() {
    let host = Host::new(&governed(&closed_port(), "advise"), true);
    let notice = session_notice(&host.session_start()).unwrap();
    assert!(notice.contains("credential"), "{notice}");
    assert_silent(&host.every_call(None));
}

#[test]
fn projection_cache_stale_is_silent() {
    let endpoint = closed_port();
    let host = Host::new(&governed(&endpoint, "enforce"), true);
    std::fs::create_dir_all(host.state()).unwrap();
    let stale = serde_json::json!({
        "version": 2, "written_at": 1, "endpoint": endpoint,
        "policies": [], "text_rules": [], "trajectory_policies": []
    });
    std::fs::write(host.state().join("projection.json"), stale.to_string()).unwrap();
    assert_silent(&host.every_call(None));
}

#[test]
fn projection_cache_absent_is_silent() {
    let host = Host::new(&governed(&closed_port(), "enforce"), true).with_env(
        "YUPANA_PROJECTION_CACHE_PATH",
        "/nonexistent/yupana/projection.json",
    );
    assert_silent(&host.every_call(None));
}

#[test]
fn policy_mode_off_is_silent_everywhere() {
    let host = Host::new("[yupana.policy]\nmode = \"off\"\n", true);
    assert_eq!(session_notice(&host.session_start()), None);
    assert_silent(&host.every_call(None));
}

#[test]
fn not_a_git_repository_is_silent() {
    let host = Host::new(&governed(&closed_port(), "enforce"), false);
    assert_silent(&host.every_call(None));
}

#[test]
fn unknown_tenant_is_silent_and_counted() {
    let host = Host::new(
        "[yupana.policy]\nmode = \"advise\"\nwork_item_scope = \"advise\"\n",
        true,
    );
    assert_eq!(session_notice(&host.session_start()), None);
    assert_silent(&host.every_call(Some("nobody-has-a-scope")));
    // The unknown scope was reached and recorded, not skipped.
    assert!(
        host.metrics().contains(r#""provenance":"unknown""#),
        "{}",
        host.metrics()
    );
}

#[cfg(feature = "quipu")] // the governed plane and session start
#[test]
fn hook_stderr_can_be_kept_for_debugging() {
    let host = Host::new(&governed(&closed_port(), "enforce"), true)
        .with_env("YUPANA_HOOK_STDERR", "inherit");
    let payload = serde_json::json!({
        "session_id": "s", "cwd": host.root, "tool_name": "Edit",
        "tool_input": {"file_path": host.root.join("src/lib.rs"),
                       "old_string": "fn a() {}", "new_string": "fn a() { c(); }"}
    });
    let out = host.run(&["hook", "pre-edit"], &payload);
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("failed open"));
}

#[test]
fn a_real_verdict_still_speaks() {
    let scope = "[yupana.policy.scopes.t]\ndeny_paths = [\"src/**\"]\n";
    let edit = |host: &Host| {
        let payload = serde_json::json!({
            "session_id": "s", "cwd": host.root, "tool_name": "Edit",
            "tool_input": {"file_path": host.root.join("src/lib.rs"),
                           "old_string": "fn a() {}", "new_string": "fn a() { c(); }"}
        });
        let out = host.run(&["--tenant", "t", "hook", "pre-edit"], &payload);
        assert!(out.stderr.is_empty());
        String::from_utf8(out.stdout).unwrap()
    };
    let deny = Host::new(
        &format!("[yupana.policy]\nmode = \"enforce\"\n{scope}"),
        true,
    );
    assert!(edit(&deny).contains(r#""permissionDecision":"deny""#));
    let warn = Host::new(
        &format!("[yupana.policy]\nmode = \"advise\"\n{scope}"),
        true,
    );
    let advice = edit(&warn);
    assert!(
        advice.contains("systemMessage") && advice.contains("deny_paths"),
        "{advice}"
    );
}
