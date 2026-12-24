//! The stop check: at a stop, which repositories did this session touch that
//! still hold uncommitted or unpushed work?
//!
//! Detection is by GIT STATE, never by tool name. [`touch`] records which
//! repositories a session worked in (the directory of each shell call, the
//! paths [`reach`] finds in its command, the path of each edit); at the stop [`git_state`] asks git what is outstanding
//! there, so a file written by a heredoc or a generator is as visible as one
//! written by an edit tool.
//!
//! **Report-only.** The check writes one metrics record and one private local
//! report, and prints nothing on stdout, so it cannot hold a stop. It runs
//! read-only git commands and never commits, pushes, stashes, resets, cleans
//! or deletes.
//!
//! **A failed read is never a pass.** Anything git could not answer in time is
//! `unknown` with its reason, and so is a session with no touch record.
//!
//! Contract: `docs/book/src/reference/stop-check.md`.

mod exempt;
mod git_state;
mod programs;
mod reach;
mod report;
pub(crate) mod touch;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::YupanaConfig;
use crate::hook::HookInput;

/// Ceiling on the total limit. The bundle's `Stop` entry has a 10 s parent
/// timeout: a check killed by its parent records nothing, so the configured
/// total may never reach it.
const MAX_TOTAL: Duration = Duration::from_secs(8);

/// `[yupana.stop_check] mode`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "serde_json::Value", into = "String")]
pub enum Mode {
    /// Record nothing, read nothing.
    #[default]
    Off,
    /// Record touched repositories and report their state at a stop.
    Report,
    /// A value this build does not know. Behaves as [`Mode::Report`] and is
    /// reported; it must never be read as permission to hold a stop.
    Unrecognised(String),
}

impl From<serde_json::Value> for Mode {
    fn from(value: serde_json::Value) -> Self {
        match value.as_str() {
            Some("off") => Self::Off,
            Some("report") => Self::Report,
            Some(other) => Self::Unrecognised(other.to_string()),
            // Not a string at all. An error here would discard the WHOLE
            // `[yupana]` table and with it every other policy.
            None => Self::Unrecognised(value.to_string()),
        }
    }
}

impl From<Mode> for String {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Off => "off".to_string(),
            Mode::Report => "report".to_string(),
            Mode::Unrecognised(value) => value,
        }
    }
}

impl Mode {
    /// The behaviour the mode selects: what runs, as opposed to what was typed.
    fn effective(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Report | Self::Unrecognised(_) => "report",
        }
    }
}

/// One exempt path pattern, with the reason it is exempt.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Exemption {
    /// Repo-relative glob.
    pub glob: String,
    /// Why it is exempt. An entry without a reason is not applied.
    pub reason: String,
}

/// `[yupana.stop_check]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StopCheckConfig {
    /// `off` (default) or `report`.
    pub mode: Mode,
    /// Limit for all git reads of one repository, in milliseconds.
    pub repo_timeout_ms: u64,
    /// Limit for the whole check, in milliseconds (at most 8000).
    pub total_timeout_ms: u64,
    /// Paths that never count, each with its reason. Empty by default.
    pub exempt: Vec<Exemption>,
}

impl Default for StopCheckConfig {
    fn default() -> Self {
        Self {
            mode: Mode::Off,
            repo_timeout_ms: 2000,
            total_timeout_ms: 5000,
            exempt: Vec::new(),
        }
    }
}

/// Where the session files live: beside the metrics spool.
fn state_dir() -> Option<PathBuf> {
    crate::metrics::spool_path().map(|spool| spool.with_file_name("stop-check"))
}

/// Run the check for one `Stop` payload. Never prints on stdout.
pub fn run(payload: &str, default_root: &Path, config_override: Option<&Path>) {
    let started = Instant::now();
    let input = HookInput::parse(payload);
    let parsed = input.is_some();
    let input = input.unwrap_or_default();
    let session = input.session_id.as_deref();
    let config = YupanaConfig::resolve(config_override, &input.root(default_root))
        .map(|config| config.stop_check);
    // Always one liveness row, whatever the mode: "not wired" and "switched
    // off" are different findings and must not look the same.
    let mode = config.as_ref().map_or("unreadable", |c| c.mode.effective());
    emit(
        "stop_invoked",
        session,
        vec![("parsed", parsed.into()), ("mode", mode.into())],
    );

    let report = match config {
        Ok(config) if config.mode == Mode::Off => return,
        Ok(config) => {
            let total = Duration::from_millis(config.total_timeout_ms).min(MAX_TOTAL);
            report::build(&config, session, state_dir().as_deref(), started + total)
        }
        Err(error) => report::Report::unevaluated("config_unreadable", error.to_string()),
    };
    for note in &report.notes {
        eprintln!("yupana stop: {note}");
    }
    // Written first, so the metrics row can say whether the file names exist.
    let recorded = session
        .zip(state_dir())
        .is_some_and(|(id, dir)| touch::write_report(&dir, id, &report).is_ok());
    let mut fields = report.metric_fields();
    fields.push(("mode", mode.into()));
    fields.push(("report_written", recorded.into()));
    let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    fields.push(("duration_ms", elapsed.into()));
    emit("stop_check", session, fields);

    // THE PLACE FOR A REFUSING MODE. A refusal is this function returning a
    // stop decision for the hook adapter to print, taken from `report.verdict`
    // under an explicit new `Mode` variant and a recorded-reason release.
    // `Unrecognised` must stay on the reporting side of that match.
}

/// Emit one record, claiming `item` for this session (see `metrics::emit_to`).
fn emit(kind: &str, session: Option<&str>, mut fields: Vec<(&'static str, serde_json::Value)>) {
    let item = crate::plate::current(session).map_or(serde_json::Value::Null, Into::into);
    fields.push(("item", item));
    fields.push(("session", session.into()));
    crate::metrics::emit(kind, &fields);
}

/// Milliseconds since the epoch.
fn now_ms() -> u64 {
    millis(std::time::SystemTime::now())
}

fn millis(time: std::time::SystemTime) -> u64 {
    time.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}
