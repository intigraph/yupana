//! Which repositories a session touched: one small private file per session.
//!
//! Called from the tool hooks, so every failure here is swallowed after one
//! metrics row: bookkeeping must never change or delay a tool call.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{millis, now_ms, reach, Mode};
use crate::hook::HookInput;

/// Repositories remembered per session. Past it the file is marked truncated,
/// and the stop reports that as unknown.
const MAX_REPOS: usize = 64;
/// Session files older than this are dropped when a new session starts one.
/// A live session refreshes its file at every stop.
const MAX_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);
/// Another session counts as sharing a checkout if its file is this recent.
const SHARED_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);
/// Directory entries examined when looking at other sessions' files.
const MAX_SCAN: usize = 1024;
/// Calls remembered as counted, so that the hooks before and after one call do
/// not count its unresolved paths twice.
const MAX_COUNTED: usize = 64;
/// How long a call waits for the other calls of its own session. Reached only
/// when the disk is very slow or a lock holder hangs.
const LOCK_LIMIT: Duration = Duration::from_secs(3);

/// One touched repository.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Touched {
    /// The git top level (a linked worktree is its own).
    pub root: PathBuf,
    /// When this session first touched it.
    pub first_ms: u64,
    /// Every command that reached it clearly only read there.
    #[serde(default)]
    pub read_only: bool,
}

/// What one tool call reached.
#[derive(Debug, Default)]
struct Call {
    /// Git top levels, true when the call clearly only read there.
    roots: BTreeMap<PathBuf, bool>,
    first_ms: u64,
    /// Paths in a shell command whose value its text does not say.
    unresolved: u64,
    /// The harness's id of the call, when it gives one.
    id: Option<String>,
}

/// The session file.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Session {
    pub repositories: Vec<Touched>,
    /// The bound was reached, so the list is known to be incomplete.
    pub truncated: bool,
    /// A call could not be recorded, so a repository may be missing here. Kept
    /// in a file of its own, because the call had no access to this one.
    #[serde(skip)]
    pub missed: bool,
    /// Paths in shell commands that were not guessed.
    pub unresolved_paths: u64,
    /// The latest calls counted in `unresolved_paths`.
    counted: Vec<String>,
}

impl Session {
    /// Whether recording `call` would change nothing.
    fn covers(&self, call: &Call) -> bool {
        let known = |(root, read_only): (&PathBuf, &bool)| {
            let mut all = self.repositories.iter();
            all.find(|t| &t.root == root)
                .map_or(self.truncated, |t| *read_only || !t.read_only)
        };
        self.counts(call) == 0 && call.roots.iter().all(known)
    }

    /// The unresolved paths `call` adds.
    fn counts(&self, call: &Call) -> u64 {
        let before = call.id.as_ref().is_some_and(|id| self.counted.contains(id));
        if before {
            0
        } else {
            call.unresolved
        }
    }

    fn record(&mut self, call: &Call) {
        let new = self.counts(call);
        if new > 0 {
            self.unresolved_paths = self.unresolved_paths.saturating_add(new);
            self.counted.extend(call.id.clone());
            let excess = self.counted.len().saturating_sub(MAX_COUNTED);
            self.counted.drain(..excess);
        }
        for (root, read_only) in &call.roots {
            if let Some(known) = self.repositories.iter_mut().find(|t| &t.root == root) {
                known.read_only &= read_only;
            } else if self.repositories.len() < MAX_REPOS {
                self.repositories.push(Touched {
                    root: root.clone(),
                    first_ms: call.first_ms,
                    read_only: *read_only,
                });
            } else {
                self.truncated = true;
            }
        }
    }
}

/// Record the repositories one tool call touches, if the check is on.
pub(crate) fn note(payload: &str, default_root: &Path, config_override: Option<&Path>) {
    let Ok(raw) = serde_json::from_str::<Value>(payload) else {
        return;
    };
    let input = HookInput::parse(payload).unwrap_or_default();
    let cwd = input.root(default_root);
    let Some(places) = places(&raw, &cwd) else {
        return;
    };
    let on = crate::config::YupanaConfig::resolve(config_override, &cwd)
        .is_ok_and(|config| config.stop_check.mode != Mode::Off);
    if !on {
        return;
    }
    // A completed call began `duration_ms` ago, and what it wrote is this
    // session's work.
    let first_ms = now_ms().saturating_sub(input.duration_ms.unwrap_or(0));
    let mut call = Call {
        first_ms,
        id: input.tool_use_id.as_deref().map(file_stem),
        ..Call::default()
    };
    let command = raw["tool_input"]["command"].as_str();
    if let (Some("Bash"), Some(command)) = (raw["tool_name"].as_str(), command) {
        let home = std::env::var("HOME").ok().filter(|home| !home.is_empty());
        for base in &places {
            let reached = reach::read(command, base, home.as_deref());
            call.unresolved += reached.unresolved;
            for (place, read_only) in reached.places {
                call.reach(&place, read_only);
            }
        }
    } else {
        for place in &places {
            call.reach(place, false);
        }
    }
    let stored = match (input.session_id.as_deref(), super::state_dir()) {
        (Some(id), Some(dir)) => add(&dir, id, &call).map_err(|e| e.kind().to_string()),
        (None, _) => Err("no session id".to_string()),
        (_, None) => Err("no state directory".to_string()),
    };
    if let Err(reason) = stored {
        super::emit(
            "stop_touch_failed",
            input.session_id.as_deref(),
            vec![("reason", reason.into())],
        );
    }
}

impl Call {
    fn reach(&mut self, place: &Path, read_only: bool) {
        if let Some(root) = top_level(place) {
            let known = self.roots.entry(root).or_insert(true);
            *known &= read_only;
        }
    }
}

/// The directory a shell call starts in or the files an edit names, or `None`
/// for a tool that is neither.
fn places(raw: &Value, cwd: &Path) -> Option<Vec<PathBuf>> {
    let args = &raw["tool_input"];
    let named = |keys: &[&str]| -> Vec<PathBuf> {
        keys.iter()
            .filter_map(|key| args[key].as_str())
            .filter(|path| !path.is_empty())
            .map(|path| cwd.join(path))
            .collect()
    };
    match raw["tool_name"].as_str()? {
        "Bash" => {
            // Some harnesses give a call its own directory beside the
            // session's; the command then runs there.
            let own = named(&["cwd", "workdir"]);
            Some(if own.is_empty() {
                vec![cwd.to_path_buf()]
            } else {
                own
            })
        }
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            Some(named(&["file_path", "notebook_path"]))
        }
        "apply_patch" => Some(
            args["command"]
                .as_str()?
                .lines()
                .filter_map(|line| {
                    ["Add File: ", "Update File: ", "Delete File: ", "Move to: "]
                        .iter()
                        .find_map(|header| line.strip_prefix("*** ")?.strip_prefix(header))
                })
                .map(|path| cwd.join(path))
                .collect(),
        ),
        _ => None,
    }
}

/// The git top level holding `path`, found without running git. The path may
/// not exist yet, so the walk starts at its nearest existing ancestor. Like
/// git, it passes over a `.git` directory that is not a repository.
fn top_level(path: &Path) -> Option<PathBuf> {
    let existing = path.ancestors().find(|p| p.exists())?;
    let real = fs::canonicalize(existing).ok()?;
    real.ancestors()
        .find(|dir| {
            let marker = dir.join(".git");
            marker.is_file() || marker.join("HEAD").symlink_metadata().is_ok()
        })
        .map(Path::to_path_buf)
}

/// A file name for a session id that cannot leave the directory or collide.
fn file_stem(session: &str) -> String {
    let plain = !session.is_empty()
        && session.len() <= 64
        && session
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if plain {
        session.to_string()
    } else {
        use sha2::Digest;
        let digest = sha2::Sha256::digest(session.as_bytes());
        format!("sha256-{}", hex::encode(&digest[..16]))
    }
}

fn session_path(dir: &Path, session: &str) -> PathBuf {
    dir.join(format!("{}.json", file_stem(session)))
}

/// A file beside the session file, removed together with it.
fn side_file(dir: &Path, session: &str, extension: &str) -> PathBuf {
    session_path(dir, session).with_extension(extension)
}

/// The session's record. `Ok(None)` means nothing was ever recorded.
pub(super) fn load(dir: &Path, session: &str) -> io::Result<Option<Session>> {
    match fs::read(session_path(dir, session)) {
        Ok(bytes) => {
            let mut known: Session = serde_json::from_slice(&bytes)?;
            known.missed = side_file(dir, session, "missed").exists();
            Ok(Some(known))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Add one call. The file is written even when it reached no repository, so
/// the stop can tell "worked outside any repository" from "nothing was ever
/// recorded". A call that cannot be added leaves a mark, so the stop does not
/// take the list for complete.
fn add(dir: &Path, session: &str, call: &Call) -> io::Result<()> {
    add_within(dir, session, call, LOCK_LIMIT).inspect_err(|_| {
        let _ = File::create(side_file(dir, session, "missed"));
    })
}

fn add_within(dir: &Path, session: &str, call: &Call, limit: Duration) -> io::Result<()> {
    // The common case: nothing new, so no lock and no write.
    if let Ok(Some(known)) = load(dir, session) {
        if known.covers(call) {
            return Ok(());
        }
    }
    create_private_dir(dir)?;
    let _lock = lock(&side_file(dir, session, "lock"), limit)?;
    // An unreadable file is an error, not an empty one: rewriting it would
    // forget repositories the session did touch.
    let mut known = load(dir, session)?.unwrap_or_else(|| {
        prune(dir);
        Session::default()
    });
    known.record(call);
    write_private(dir, &session_path(dir, session), &known)
}

/// Store the stop's report beside the session file, and mark the session live.
pub(super) fn write_report(dir: &Path, session: &str, report: &impl Serialize) -> io::Result<()> {
    create_private_dir(dir)?;
    if let Ok(file) = OpenOptions::new()
        .write(true)
        .open(session_path(dir, session))
    {
        let _ = file.set_modified(SystemTime::now());
    }
    let path = dir.join(format!("{}.report.json", file_stem(session)));
    write_private(dir, &path, report)
}

/// For each root, how many OTHER sessions touched it in the last day. Best
/// effort: it annotates a report and decides nothing.
pub(super) fn shared_with(dir: &Path, session: &str, roots: &[PathBuf]) -> Vec<usize> {
    let mut counts = vec![0; roots.len()];
    let own = session_path(dir, session);
    let cutoff = now_ms().saturating_sub(u64::try_from(SHARED_WINDOW.as_millis()).unwrap_or(0));
    for (path, modified) in session_files(dir) {
        if path == own || is_report(&path) || modified < cutoff {
            continue;
        }
        let Some(other) = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Session>(&bytes).ok())
        else {
            continue;
        };
        for (count, root) in counts.iter_mut().zip(roots) {
            *count += usize::from(other.repositories.iter().any(|t| &t.root == root));
        }
    }
    counts
}

fn is_report(path: &Path) -> bool {
    path.to_string_lossy().ends_with(".report.json")
}

/// Every `.json` file here with its modification time.
fn session_files(dir: &Path) -> Vec<(PathBuf, u64)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .take(MAX_SCAN)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| {
            let modified = fs::metadata(&path).ok()?.modified().ok()?;
            Some((path, millis(modified)))
        })
        .collect()
}

fn prune(dir: &Path) {
    let cutoff = now_ms().saturating_sub(u64::try_from(MAX_AGE.as_millis()).unwrap_or(0));
    for (path, modified) in session_files(dir) {
        if modified < cutoff {
            for extension in ["lock", "missed"] {
                let _ = fs::remove_file(path.with_extension(extension));
            }
            let _ = fs::remove_file(path);
        }
    }
}

fn create_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// Atomic replacement. `NamedTempFile` creates the file 0600.
fn write_private(dir: &Path, path: &Path, value: &impl Serialize) -> io::Result<()> {
    let mut pending = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut pending, value)?;
    pending.write_all(b"\n")?;
    pending.persist(path)?;
    Ok(())
}

/// Unlocks explicitly: closing the file would leave it locked for as long as a
/// process being started elsewhere still holds an inherited copy.
struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Parallel tool calls of one session add to one file, so the read-modify-write
/// is locked. Other sessions have their own lock. The wait has a limit, because
/// bookkeeping must not hold up a tool call for long.
fn lock(path: &Path, limit: Duration) -> io::Result<Lock> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    let end = Instant::now() + limit;
    loop {
        if file.try_lock().is_ok() {
            return Ok(Lock(file));
        }
        if Instant::now() >= end {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "session lock"));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(test)]
#[path = "touch_test.rs"]
mod touch_test;
