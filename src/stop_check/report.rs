//! From touched repositories to one report: the private record with file
//! names, and the metrics fields without them.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use super::exempt::Exemptions;
use super::git_state::{self, Entry, Failure, State};
use super::touch::{self, Touched};
use super::{now_ms, Exemption, Mode, StopCheckConfig};

/// Files listed per repository; the counts are always complete.
const MAX_FILES: usize = 200;
/// File times come from a coarser clock than ours and can trail it slightly.
const CLOCK_SLACK_MS: u64 = 50;

/// What a refusing mode would do with this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Verdict {
    Clean,
    /// Git could not answer. Never counted as clean.
    Unknown,
    WouldRefuse,
}

impl Verdict {
    fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Unknown => "unknown",
            Self::WouldRefuse => "would_refuse",
        }
    }
}

/// When a file changed, relative to this session's first touch of its
/// repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum Since {
    Session,
    /// No time could be read; a deleted file has none.
    Unknown,
    Older,
}

#[derive(Debug, Serialize)]
struct FileRow {
    path: String,
    state: Vec<&'static str>,
    changed: Since,
    #[serde(skip_serializing_if = "Option::is_none")]
    age_seconds: Option<u64>,
}

#[derive(Debug, Serialize)]
struct ExemptRow {
    #[serde(flatten)]
    entry: Exemption,
    files: usize,
}

/// Counts over every non-exempt file.
#[derive(Debug, Default, Clone, Serialize)]
struct Counts {
    modified: usize,
    staged: usize,
    untracked: usize,
    session_files: usize,
    older_files: usize,
    undated_files: usize,
    exempt_files: usize,
    unpushed: usize,
}

impl Counts {
    fn rows(&self) -> [(&'static str, usize); 8] {
        [
            ("modified", self.modified),
            ("staged", self.staged),
            ("untracked", self.untracked),
            ("session_files", self.session_files),
            ("older_files", self.older_files),
            ("undated_files", self.undated_files),
            ("exempt_files", self.exempt_files),
            ("unpushed", self.unpushed),
        ]
    }

    fn files(&self) -> usize {
        self.session_files + self.older_files + self.undated_files
    }
}

/// One touched repository at the stop.
#[derive(Debug, Serialize)]
struct RepoRow {
    root: PathBuf,
    verdict: Verdict,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    first_touched_ms: u64,
    /// Every shell command that reached it clearly only read there.
    read_only_by_command: bool,
    /// Other sessions that touched this checkout in the last day: files here
    /// may be theirs.
    other_sessions: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    upstream: Option<&'static str>,
    counts: Counts,
    unpushed_commits: Vec<String>,
    files: Vec<FileRow>,
    files_omitted: usize,
    exempt: Vec<ExemptRow>,
}

/// The private record of one stop.
#[derive(Debug, Serialize)]
pub(super) struct Report {
    at_ms: u64,
    pub verdict: Verdict,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
    pub notes: Vec<String>,
    /// Paths in shell commands that were counted instead of guessed.
    unresolved_paths: u64,
    repositories: Vec<RepoRow>,
}

impl Report {
    /// A stop the check could not evaluate at all.
    pub(super) fn unevaluated(reason: &'static str, note: String) -> Self {
        Self {
            at_ms: now_ms(),
            verdict: Verdict::Unknown,
            reason: Some(reason),
            notes: vec![note],
            unresolved_paths: 0,
            repositories: Vec::new(),
        }
    }

    /// The metrics fields. Repository names only: no path and no file name.
    pub(super) fn metric_fields(&self) -> Vec<(&'static str, Value)> {
        let with = |verdict| {
            let rows = self.repositories.iter();
            rows.filter(|r| r.verdict == verdict).count()
        };
        let written = || self.repositories.iter().filter(|r| !r.read_only_by_command);
        // Something not evaluated stays unknown in both verdicts.
        let without_read_only = match (strongest(written()), self.reason) {
            (Verdict::Clean, Some(_)) => Verdict::Unknown,
            (verdict, _) => verdict,
        };
        let mut fields: Vec<(&'static str, Value)> = vec![
            ("verdict", self.verdict.as_str().into()),
            (
                "verdict_without_read_only",
                without_read_only.as_str().into(),
            ),
            ("unresolved_paths", self.unresolved_paths.into()),
            ("reason", self.reason.into()),
            ("notes", self.notes.len().into()),
            ("repositories", self.repositories.len().into()),
            (
                "repositories_read_only",
                (self.repositories.len() - written().count()).into(),
            ),
            ("repositories_clean", with(Verdict::Clean).into()),
            ("repositories_unknown", with(Verdict::Unknown).into()),
            (
                "repositories_would_refuse",
                with(Verdict::WouldRefuse).into(),
            ),
        ];
        for (i, (name, _)) in Counts::default().rows().iter().enumerate() {
            let rows = self.repositories.iter();
            let total: usize = rows.map(|r| r.counts.rows()[i].1).sum();
            fields.push((name, total.into()));
        }
        let repos: Vec<Value> = self.repositories.iter().map(RepoRow::metric).collect();
        fields.push(("repos", repos.into()));
        fields
    }
}

impl RepoRow {
    fn metric(&self) -> Value {
        let mut row = serde_json::Map::new();
        let name = self.root.file_name().unwrap_or(self.root.as_os_str());
        row.insert("repo".into(), name.to_string_lossy().into());
        row.insert("verdict".into(), self.verdict.as_str().into());
        row.insert("other_sessions".into(), self.other_sessions.into());
        row.insert(
            "read_only_by_command".into(),
            self.read_only_by_command.into(),
        );
        for (key, value) in [("reason", self.reason), ("upstream", self.upstream)] {
            if let Some(value) = value {
                row.insert(key.into(), value.into());
            }
        }
        if self.verdict != Verdict::Unknown {
            for (key, count) in self.counts.rows() {
                row.insert(key.into(), count.into());
            }
        }
        Value::Object(row)
    }
}

/// Check every repository this session touched, all within `end`.
pub(super) fn build(
    config: &StopCheckConfig,
    session: Option<&str>,
    dir: Option<&Path>,
    end: Instant,
) -> Report {
    let (Some(session), Some(dir)) = (session, dir) else {
        return Report::unevaluated("no_session", "no session id or state directory".into());
    };
    let known = match touch::load(dir, session) {
        Ok(Some(known)) => known,
        Ok(None) => {
            return Report::unevaluated(
                "no_touch_record",
                "no tool call of this session was recorded".into(),
            )
        }
        Err(e) => return Report::unevaluated("touch_record_unreadable", e.to_string()),
    };

    let mut notes = Vec::new();
    if let Mode::Unrecognised(value) = &config.mode {
        notes.push(format!(
            "[yupana.stop_check] mode `{value}` is not known; treated as `report`"
        ));
    }
    let exemptions = Exemptions::compile(&config.exempt, &mut notes);
    let roots: Vec<PathBuf> = known.repositories.iter().map(|t| t.root.clone()).collect();
    let shared = touch::shared_with(dir, session, &roots);
    let limit = Duration::from_millis(config.repo_timeout_ms);
    let repositories: Vec<RepoRow> = known
        .repositories
        .iter()
        .zip(shared)
        .map(|(touched, other_sessions)| {
            let state = read_within(&touched.root, limit, end);
            RepoRow::new(touched, other_sessions, state, &exemptions)
        })
        .collect();
    let mut verdict = strongest(repositories.iter());
    let mut reason = None;
    if known.missed {
        notes.push("a tool call could not be recorded; a repository may be missing".into());
        reason = Some("touch_record_incomplete");
    }
    if known.truncated {
        notes.push("too many repositories touched; some were not recorded".into());
        reason = Some("touch_record_truncated");
    }
    if reason.is_some() && verdict == Verdict::Clean {
        verdict = Verdict::Unknown;
    }
    Report {
        at_ms: now_ms(),
        verdict,
        reason,
        notes,
        unresolved_paths: known.unresolved_paths,
        repositories,
    }
}

/// The strongest verdict; nothing to check is clean.
fn strongest<'a>(rows: impl Iterator<Item = &'a RepoRow>) -> Verdict {
    rows.map(|r| r.verdict)
        .max_by_key(|v| *v as u8)
        .unwrap_or(Verdict::Clean)
}

/// Read one repository inside its own limit and the total one, naming which
/// of the two ran out.
fn read_within(root: &Path, limit: Duration, end: Instant) -> Result<State, Failure> {
    let own = Instant::now() + limit;
    if Instant::now() >= end {
        return Err(Failure::new("total_limit", "not read"));
    }
    if !root.join(".git").exists() {
        return Err(Failure::new("repository_missing", "no longer there"));
    }
    git_state::read(root, own.min(end)).map_err(|failure| {
        if failure.reason == "timeout" && end <= own {
            Failure::new("total_limit", failure.detail)
        } else {
            failure
        }
    })
}

impl RepoRow {
    fn new(
        touched: &Touched,
        other_sessions: usize,
        state: Result<State, Failure>,
        exemptions: &Exemptions,
    ) -> Self {
        let mut row = Self {
            root: touched.root.clone(),
            verdict: Verdict::Unknown,
            reason: None,
            detail: None,
            first_touched_ms: touched.first_ms,
            read_only_by_command: touched.read_only,
            other_sessions,
            branch: None,
            upstream: None,
            counts: Counts::default(),
            unpushed_commits: Vec::new(),
            files: Vec::new(),
            files_omitted: 0,
            exempt: Vec::new(),
        };
        let state = match state {
            Ok(state) => state,
            Err(failure) => {
                row.reason = Some(failure.reason);
                row.detail = Some(failure.detail);
                return row;
            }
        };
        let mut exempt = vec![0; exemptions.0.len()];
        for entry in &state.entries {
            if let Some(i) = exemptions.matching(&entry.path) {
                exempt[i] += 1;
                row.counts.exempt_files += 1;
                continue;
            }
            row.add(entry, touched.first_ms);
        }
        // This session's files first, so a long list drops the oldest news.
        row.files
            .sort_by(|a, b| (a.changed, &a.path).cmp(&(b.changed, &b.path)));
        row.files_omitted = row.files.len().saturating_sub(MAX_FILES);
        row.files.truncate(MAX_FILES);
        row.exempt = exemptions
            .0
            .iter()
            .zip(exempt)
            .filter(|(_, files)| *files > 0)
            .map(|((_, entry), files)| ExemptRow {
                entry: entry.clone(),
                files,
            })
            .collect();
        row.branch = state.branch;
        row.upstream = Some(state.upstream.as_str());
        row.counts.unpushed = state.unpushed.unwrap_or(0);
        row.unpushed_commits = state.unpushed_commits;
        // Older files count too: work left by an earlier session is still
        // uncommitted work. The separate counts let a reader measure without.
        row.verdict = if row.counts.files() + row.counts.unpushed > 0 {
            Verdict::WouldRefuse
        } else {
            Verdict::Clean
        };
        row
    }

    fn add(&mut self, entry: &Entry, first_ms: u64) {
        let (changed, age_seconds) = dated(&self.root.join(&entry.path), first_ms);
        let mut state = Vec::new();
        for (set, name, count) in [
            (entry.staged, "staged", &mut self.counts.staged),
            (entry.modified, "modified", &mut self.counts.modified),
            (entry.untracked, "untracked", &mut self.counts.untracked),
        ] {
            if set {
                state.push(name);
                *count += 1;
            }
        }
        *match changed {
            Since::Session => &mut self.counts.session_files,
            Since::Older => &mut self.counts.older_files,
            Since::Unknown => &mut self.counts.undated_files,
        } += 1;
        self.files.push(FileRow {
            path: entry.path.to_string_lossy().into_owned(),
            state,
            changed,
            age_seconds,
        });
    }
}

/// Whether a file changed since `first_ms`, and how long ago its content did.
///
/// The LATER of content and inode change time decides, so a file moved or
/// copied in with an old timestamp still belongs to the session. The age is
/// the content's.
fn dated(path: &Path, first_ms: u64) -> (Since, Option<u64>) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return (Since::Unknown, None);
    };
    let Ok(modified) = meta.modified().map(super::millis) else {
        return (Since::Unknown, None);
    };
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        let ms = meta.ctime() * 1000 + meta.ctime_nsec() / 1_000_000;
        modified.max(u64::try_from(ms).unwrap_or(0))
    };
    #[cfg(not(unix))]
    let changed = modified;
    let since = if changed + CLOCK_SLACK_MS >= first_ms {
        Since::Session
    } else {
        Since::Older
    };
    (since, Some(now_ms().saturating_sub(modified) / 1000))
}

#[cfg(test)]
#[path = "report_test.rs"]
mod report_test;
