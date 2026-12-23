//! What git says is outstanding in one repository, within a time limit.
//!
//! Every command here only reads. Optional locks are off, so a status never
//! rewrites the index under another process; file-system monitors and lazy
//! fetches are off, so a read starts no daemon and contacts no remote.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Most bytes read from one git command. Past it the answer is incomplete, so
/// it is a failure and not a shorter list.
const MAX_OUTPUT: u64 = 8 * 1024 * 1024;
/// Commit ids kept for the report; the count is always complete.
const MAX_COMMITS: usize = 20;

/// Variables that would point git at some other repository or configuration.
const LOCAL_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_GRAFT_FILE",
    "GIT_SHALLOW_FILE",
];

/// Why a repository could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Failure {
    /// Short stable word, safe as a metric value.
    pub reason: &'static str,
    /// What git said, for the private report only.
    pub detail: String,
}

impl Failure {
    pub(super) fn new(reason: &'static str, detail: impl Into<String>) -> Self {
        Self {
            reason,
            detail: detail.into(),
        }
    }
}

/// Where the checked-out commit stands relative to an upstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Upstream {
    /// The branch has an upstream.
    Tracked,
    /// The branch has no upstream configured.
    Unset,
    /// An upstream is configured but its ref does not exist here.
    Gone,
    /// `HEAD` names no branch.
    Detached,
    /// The branch has no commit yet.
    Unborn,
    /// The repository has no remote, so nothing can be pushed anywhere.
    NoRemote,
}

impl Upstream {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Tracked => "tracked",
            Self::Unset => "no_upstream",
            Self::Gone => "upstream_gone",
            Self::Detached => "detached",
            Self::Unborn => "unborn",
            Self::NoRemote => "no_remote",
        }
    }
}

/// One path git reports as different from the last commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    pub path: PathBuf,
    pub staged: bool,
    pub modified: bool,
    pub untracked: bool,
}

/// The outstanding work in one repository.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct State {
    pub branch: Option<String>,
    pub upstream: Upstream,
    /// Commits reachable from `HEAD` and from no remote-tracking ref. `None`
    /// when the question has no answer (no remote, or no commit).
    pub unpushed: Option<usize>,
    pub unpushed_commits: Vec<String>,
    pub entries: Vec<Entry>,
}

/// Read `root`, finishing or failing before `deadline`.
pub(super) fn read(root: &Path, deadline: Instant) -> Result<State, Failure> {
    let status = git(
        root,
        deadline,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=all",
        ],
    )?;
    let mut state = parse_status(&status)?;
    if state.upstream == Upstream::Unborn {
        return Ok(state);
    }
    if git(root, deadline, &["remote"])?.is_empty() {
        state.upstream = Upstream::NoRemote;
        return Ok(state);
    }
    // Against EVERY remote-tracking ref, not only the branch's upstream: a
    // commit pushed under another name is not at risk.
    let commits = git(root, deadline, &["rev-list", "HEAD", "--not", "--remotes"])?;
    let commits = String::from_utf8_lossy(&commits);
    state.unpushed = Some(commits.lines().count());
    state.unpushed_commits = commits
        .lines()
        .take(MAX_COMMITS)
        .map(str::to_string)
        .collect();
    Ok(state)
}

/// Parse `status --porcelain=v2 --branch -z`.
fn parse_status(bytes: &[u8]) -> Result<State, Failure> {
    let bad = |what: &str| Failure::new("git_unparseable", what);
    let (mut oid, mut head) = (None, None);
    let (mut tracked, mut compared) = (false, false);
    let mut entries = Vec::new();
    let mut records = bytes.split(|b| *b == 0).filter(|r| !r.is_empty());
    while let Some(record) = records.next() {
        let (fields_before_path, kind) = match record[0] {
            b'#' => {
                let line = String::from_utf8_lossy(record);
                let mut words = line.splitn(3, ' ').skip(1);
                let (key, value) = (words.next(), words.next().unwrap_or_default());
                match key {
                    Some("branch.oid") => oid = Some(value.to_string()),
                    Some("branch.head") => head = Some(value.to_string()),
                    Some("branch.upstream") => tracked = true,
                    Some("branch.ab") => compared = true,
                    _ => {}
                }
                continue;
            }
            b'1' => (8, b'1'),
            b'2' => (9, b'2'),
            b'u' => (10, b'u'),
            b'?' => (1, b'?'),
            b'!' => continue,
            _ => return Err(bad("unknown status record")),
        };
        let path = record
            .splitn(fields_before_path + 1, |b| *b == b' ')
            .nth(fields_before_path)
            .filter(|path| !path.is_empty())
            .ok_or_else(|| bad("short status record"))?;
        if kind == b'2' {
            // A rename carries its old path as the next record.
            records.next().ok_or_else(|| bad("rename without origin"))?;
        }
        let untracked = kind == b'?';
        entries.push(Entry {
            path: path_from(path),
            staged: !untracked && record.get(2) != Some(&b'.'),
            modified: !untracked && record.get(3) != Some(&b'.'),
            untracked,
        });
    }
    let (Some(oid), Some(head)) = (oid, head) else {
        return Err(bad("no branch header"));
    };
    let detached = head == "(detached)";
    let upstream = match (oid == "(initial)", detached, tracked, compared) {
        (true, ..) => Upstream::Unborn,
        (_, true, ..) => Upstream::Detached,
        (_, _, true, true) => Upstream::Tracked,
        (_, _, true, false) => Upstream::Gone,
        (_, _, false, _) => Upstream::Unset,
    };
    Ok(State {
        branch: (!detached).then_some(head),
        upstream,
        unpushed: None,
        unpushed_commits: Vec::new(),
        entries,
    })
}

#[cfg(unix)]
fn path_from(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
fn path_from(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

/// Run one read-only git command, or say why there is no answer.
fn git(root: &Path, deadline: Instant, args: &[&str]) -> Result<Vec<u8>, Failure> {
    let mut command = Command::new("git");
    command
        .args(["-c", "core.fsmonitor=false", "-C"])
        .arg(root)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for name in LOCAL_ENV {
        command.env_remove(name);
    }
    own_group(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| Failure::new("git_not_run", e.to_string()))?;

    let (send, receive) = channel();
    if let (Some(mut stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) {
        let errors = std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = stderr.by_ref().take(2048).read_to_end(&mut text);
            // Keep draining, or a noisy git blocks on a full pipe.
            let _ = std::io::copy(&mut stderr, &mut std::io::sink());
            text
        });
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let read = stdout.by_ref().take(MAX_OUTPUT + 1).read_to_end(&mut out);
            // Report an overflow at once: git is still blocked on the pipe.
            let text = if out.len() as u64 > MAX_OUTPUT {
                Vec::new()
            } else {
                errors.join().unwrap_or_default()
            };
            let _ = send.send((read.map(|_| out), text));
        });
    }
    let timeout = || Failure::new("timeout", format!("git {} did not finish", args[0]));
    let left = deadline.saturating_duration_since(Instant::now());
    let (out, errors) = match receive.recv_timeout(left) {
        Ok(answer) => answer,
        Err(RecvTimeoutError::Timeout) => {
            stop(&mut child);
            return Err(timeout());
        }
        Err(RecvTimeoutError::Disconnected) => {
            stop(&mut child);
            return Err(Failure::new("git_failed", "no output"));
        }
    };
    let out = match out {
        Ok(out) if out.len() as u64 > MAX_OUTPUT => {
            stop(&mut child);
            return Err(Failure::new("output_limit", format!("git {}", args[0])));
        }
        Ok(out) => out,
        Err(e) => {
            stop(&mut child);
            return Err(Failure::new("git_failed", e.to_string()));
        }
    };
    match exit(&mut child, deadline) {
        Some(status) if status.success() => Ok(out),
        Some(_) => {
            let text = String::from_utf8_lossy(&errors);
            Err(Failure::new("git_failed", text.trim()))
        }
        None => {
            stop(&mut child);
            Err(timeout())
        }
    }
}

/// The exit status, or `None` if it does not arrive in time. The pipes are
/// already closed, so this is normally immediate.
fn exit(child: &mut Child, deadline: Instant) -> Option<ExitStatus> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
            Ok(None) | Err(_) => return None,
        }
    }
}

/// Git may start helpers (filters, submodule status), so it leads its own
/// process group and the whole group is ended with it.
#[cfg(unix)]
fn own_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

#[cfg(not(unix))]
fn own_group(_command: &mut Command) {}

/// End the git process this module started, and reap it.
fn stop(child: &mut Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
#[path = "git_state_test.rs"]
mod git_state_test;
