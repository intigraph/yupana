//! The hook log: where a hook's diagnostics go instead of the agent's pane.
//!
//! A harness hook runs on every tool call, and anything it writes to stderr is
//! shown to the agent and to the operator watching it, call after call. A hook
//! with no verdict must say nothing there. So every `yupana hook …` process
//! points its stderr at this file before doing anything else: the diagnostic
//! lines every guard already writes (fail-open reasons, cache fallbacks,
//! unmeasured edits) are kept, in one place, and `yupana status` shows the last
//! of them when an operator asks.
//!
//! Resolution: `$YUPANA_HOOK_LOG`, else `$XDG_STATE_HOME/yupana/hook.log`, else
//! `$HOME/.local/state/yupana/hook.log`. `YUPANA_HOOK_STDERR=inherit` keeps the
//! terminal's stderr, for debugging a hook by hand. A log that cannot be opened
//! is replaced by the null device: silence beats noise on the agent's pane.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Past this size the log is rotated to `hook.log.1` on the next hook run, so
/// a host that fails open on every call cannot fill its disk with the log.
const MAX_BYTES: u64 = 1024 * 1024;

/// Resolve the log path from the three inputs; pure, so it is testable.
#[must_use]
pub fn resolve_path(
    explicit: Option<&str>,
    xdg_state: Option<&str>,
    home: Option<&str>,
) -> Option<PathBuf> {
    if let Some(p) = explicit.filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    if let Some(x) = xdg_state.filter(|x| !x.is_empty()) {
        return Some(PathBuf::from(x).join("yupana").join("hook.log"));
    }
    home.map(|h| PathBuf::from(h).join(".local/state/yupana/hook.log"))
}

/// The hook log of this environment.
#[must_use]
pub fn path() -> Option<PathBuf> {
    resolve_path(
        std::env::var("YUPANA_HOOK_LOG").ok().as_deref(),
        std::env::var("XDG_STATE_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
    )
}

/// Open the log for appending, rotating it first when it is over the bound.
fn open(path: &Path) -> Option<File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok()?;
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// Point this process's stderr at the hook log (or the null device).
///
/// Called first thing in a `yupana hook …` process. Never fails: a hook must
/// never fail the harness, and a diagnostic that cannot be kept is dropped.
pub fn divert_stderr() {
    if std::env::var("YUPANA_HOOK_STDERR").is_ok_and(|v| v == "inherit") {
        return;
    }
    let file = path()
        .and_then(|p| open(&p))
        .or_else(|| OpenOptions::new().write(true).open(null_device()).ok());
    if let Some(file) = file {
        redirect(&file);
    }
}

fn null_device() -> &'static str {
    if cfg!(windows) {
        "NUL"
    } else {
        "/dev/null"
    }
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn redirect(file: &File) {
    use std::os::fd::AsRawFd;
    // SAFETY: dup2 on two valid descriptors; fd 2 is replaced atomically and
    // `file` stays owned by the caller, which closes only its own descriptor.
    unsafe {
        libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO);
    }
}

#[cfg(not(unix))]
fn redirect(_file: &File) {}

/// The last `n` lines of the log, oldest first. Empty when there is no log.
#[must_use]
pub fn tail(path: &Path, n: usize) -> Vec<String> {
    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    // Read at most the last 64 KiB: enough for any `n` status shows.
    let len = file.metadata().map_or(0, |m| m.len());
    let _ = file.seek(SeekFrom::Start(len.saturating_sub(64 * 1024)));
    let lines: Vec<String> = BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter(|l| !l.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(n)..].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolution_order_is_explicit_then_xdg_then_home() {
        assert_eq!(
            resolve_path(Some("/x/h.log"), Some("/s"), Some("/h")),
            Some(PathBuf::from("/x/h.log"))
        );
        assert_eq!(
            resolve_path(None, Some("/s"), Some("/h")),
            Some(PathBuf::from("/s/yupana/hook.log"))
        );
        assert_eq!(
            resolve_path(Some(""), None, Some("/h")),
            Some(PathBuf::from("/h/.local/state/yupana/hook.log"))
        );
        assert_eq!(resolve_path(None, None, None), None);
    }

    #[test]
    fn tail_returns_the_last_lines_and_nothing_for_no_log() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("hook.log");
        assert!(tail(&log, 3).is_empty());
        std::fs::write(&log, "a\nb\n\nc\nd\n").unwrap();
        assert_eq!(tail(&log, 3), vec!["b", "c", "d"]);
    }

    #[test]
    fn an_oversized_log_is_rotated_before_appending() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("hook.log");
        std::fs::write(&log, vec![b'x'; usize::try_from(MAX_BYTES).unwrap() + 1]).unwrap();
        drop(open(&log).unwrap());
        assert_eq!(std::fs::metadata(&log).unwrap().len(), 0);
        assert!(dir.path().join("hook.log.1").exists());
    }
}
