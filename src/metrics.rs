//! metrics — the usage spool (aegis-0nng: the measurement layer for the
//! aegis-m9ln policy circuit).
//!
//! One JSON line per event, appended to a local spool that a textfile
//! converter turns into Prometheus counters. A spool and NOT a /metrics
//! endpoint on purpose: the pre-edit hook is a short-lived per-edit process
//! with nothing to scrape, and coupling its numbers to the resident daemon
//! would make the metrics vanish exactly when the daemon is down — the moment
//! they matter most. The daemon can grow a /metrics later; the spool is the
//! form that is true for every process shape yupana runs as.
//!
//! ABSOLUTE FAIL-SILENCE, stricter than the guard's own fail-open: a metrics
//! write must never change a guard outcome, never block an edit, never print.
//! The night this was designed, ENOSPC killed a supervisor through an uncaught
//! error in a bookkeeping write — a metrics layer that can take enforcement
//! down with it measures negative value. Every error here is swallowed whole.
//!
//! Event kinds and their fields (the label taxonomy agreed on aegis-0nng —
//! quipu's own vocabulary on the quipu side, the guard's REAL Outcome enum on
//! this side, and "allowed clean" vs "allowed because unguarded" never share
//! a label):
//!   guard     {result: allow|deny|notify, parsed, `duration_ms`, ext, mode,
//!              session?, item?, path?, rule?, exposure?, repo?}                   every pre-edit
//!   `fail_open` {`fail_kind`}              the guard degraded, and why-kind
//!   governed  {rules: [...], structural: n, blocking, exposure,
//!              repo}                                            a rule spoke
//!   command   {cmd}                      DELIBERATE use — the leverage signal
//!   `landing_not_applicable` {repo, ref, `ref_resolution`, verb, item?,
//!              `item_match`, `job_item`?, plate fields}   a landing no policy governs
//! Every line also carries ts (unix secs), agent (`$SHANTY_AGENT`) and tenant
//! (`$BOBBIN_ROLE`), the two identity envs every st launch exports.
//!
//! `session` and `item` are what make these records REPLAYABLE rather than
//! merely auditable. A rule is a saved query over records, and the questions
//! anyone actually asks are scoped: "which piece of work caused this" needs
//! `item`, and "has this session already done N of these" needs `session` to
//! group by. Both are OMITTED when unresolved — an unreadable or stale plate is
//! UNKNOWN, and since these rows are replayed to DERIVE enforcement rules, a
//! fabricated value manufactures evidence for a rule that then applies to
//! everyone. An honest gap costs one row of coverage; a confident wrong answer
//! costs the rule.
//!
//! `parsed` on `guard` is the two-sided half: the record fires on every
//! invocation, so its absence means the hook never ran, and `parsed: false`
//! means it ran against a payload shape it did not recognise. Without the flag
//! that second case is indistinguishable from a clean allow, which is how a
//! guard gets believed to be passing while it inspects nothing.

use std::path::PathBuf;

/// Ceiling before the spool rotates to `<name>.old` (one slot, replace). The
/// converter reads both. Unbounded growth on a 96%-full host is how this
/// feature would recreate the incident that motivated its own fail-silence.
const ROTATE_BYTES: u64 = 64 * 1024 * 1024;

/// Where the spool lives: `$YUPANA_METRICS_PATH`, else
/// `$XDG_STATE_HOME/yupana/metrics.jsonl`, else `~/.local/state/yupana/metrics.jsonl`.
/// Pure so the precedence is testable without touching the process environment
/// (parallel tests race on env vars).
pub fn resolve_path(
    explicit: Option<&str>,
    xdg_state: Option<&str>,
    home: Option<&str>,
) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return Some(PathBuf::from(p));
    }
    if let Some(x) = xdg_state {
        return Some(PathBuf::from(x).join("yupana").join("metrics.jsonl"));
    }
    home.map(|h| {
        PathBuf::from(h)
            .join(".local")
            .join("state")
            .join("yupana")
            .join("metrics.jsonl")
    })
}

pub(crate) fn spool_path() -> Option<PathBuf> {
    resolve_path(
        std::env::var("YUPANA_METRICS_PATH").ok().as_deref(),
        std::env::var("XDG_STATE_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
    )
}

/// Append one event line to the spool. Swallows every error by contract.
pub fn emit(kind: &str, fields: &[(&str, serde_json::Value)]) {
    let Some(path) = spool_path() else { return };
    emit_to(&path, kind, fields);
}

/// The writable core, path injected — the seam tests use.
pub fn emit_to(path: &std::path::Path, kind: &str, fields: &[(&str, serde_json::Value)]) {
    // Never let a panic escape: this is bookkeeping about enforcement, not
    // enforcement. catch_unwind is cheap at this call rate (~1/edit).
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut obj = serde_json::Map::new();
        obj.insert("kind".into(), kind.into());
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        obj.insert("ts".into(), ts.into());
        if let Ok(agent) = std::env::var("SHANTY_AGENT") {
            obj.insert("agent".into(), agent.into());
        }
        if let Ok(tenant) = std::env::var("BOBBIN_ROLE") {
            obj.insert("tenant".into(), tenant.into());
        }
        // The WORK ITEM this action belongs to (aegis-qdjof). Absent when
        // UNKNOWN rather than recorded as null or a guess: a record that omits
        // the field is honestly silent, whereas one asserting the wrong item
        // would be replayed later as justification for a rule.
        // THIS IS A FALLBACK AND MUST NOT OVERRIDE A CALLER'S DECISION. A
        // caller that resolved the plate ITSELF — `pre_edit_record` does, scoped
        // to the hook payload's session — may have deliberately ABSTAINED, and
        // this read is UNSCOPED. Filling the field here reinstates exactly the
        // attribution the caller just refused to make: measured on
        // aegis-368cu.7, a mismatched session abstained and the record still
        // carried the item, so the session guard was inert for the one field it
        // exists to protect. A caller claims the field by passing `item`,
        // including as Null for "I looked and abstained"; Null is dropped below.
        if !fields.iter().any(|(k, _)| *k == "item") {
            if let Some(item) = crate::plate::current(None) {
                obj.insert("item".into(), item.into());
            }
        }
        for (k, v) in fields {
            // OMITTED, NEVER BLANKED: a caller passes Null to claim a field and
            // declare it unknown. Writing null would make "I abstained"
            // indistinguishable from "the value is null" to every reader.
            if v.is_null() {
                continue;
            }
            obj.insert((*k).into(), v.clone());
        }
        let Ok(line) = serde_json::to_string(&serde_json::Value::Object(obj)) else {
            return;
        };

        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Never overwrite `.old` until its compressed archive and manifest
        // are durable. A failed archive leaves both spool files intact.
        let _ = crate::metrics_archive::rotate(path, ROTATE_BYTES);
        // O_APPEND makes ONE `write` atomic against concurrent appenders — so the
        // record and its newline must leave in ONE call. `writeln!` does not do
        // that: `write_fmt` issues the payload and the `\n` as SEPARATE writes,
        // and another agent's record can land between them. That is not
        // theoretical and the comment here used to claim it was "atomic enough":
        // measured 2026-09-05 over 243,374 spool lines written by ~10 concurrent
        // agents, 88 were malformed — 87 pairs concatenated by a swallowed
        // newline, and 1 genuinely torn with bytes lost (aegis-x894x2).
        //
        // A corrupt line is not a cosmetic problem here: `jq` ABORTS at the first
        // one, so a reader measuring this spool silently sees only the records
        // BEFORE it — 265 guard rows out of 771 in the case that found this. The
        // spool is the evidence base for the enforcement soak, so a lossy writer
        // makes the soak unadjudicable rather than merely untidy.
        let mut bytes = line.into_bytes();
        bytes.push(b'\n');
        if crate::metrics_archive::append(path, &bytes).is_ok() {
            crate::metrics_last::record(path, kind, ts);
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precedence_explicit_then_xdg_then_home() {
        assert_eq!(
            resolve_path(Some("/x/m.jsonl"), Some("/s"), Some("/h")).unwrap(),
            PathBuf::from("/x/m.jsonl")
        );
        assert_eq!(
            resolve_path(None, Some("/s"), Some("/h")).unwrap(),
            PathBuf::from("/s/yupana/metrics.jsonl")
        );
        assert_eq!(
            resolve_path(None, None, Some("/h")).unwrap(),
            PathBuf::from("/h/.local/state/yupana/metrics.jsonl")
        );
        assert!(resolve_path(None, None, None).is_none());
    }

    /// CONCURRENT APPENDERS MUST NOT TEAR EACH OTHER'S LINES.
    ///
    /// The spool is written by ~10 agents at once and is the evidence base for
    /// the enforcement soak. Before this test `emit_to` used `writeln!`, whose
    /// `write_fmt` emits the payload and the newline as two separate `write`
    /// calls; `O_APPEND` makes each atomic individually, so a second writer's
    /// record could land between them. Measured on the live spool: 88 malformed
    /// lines in 243,374 (aegis-x894x2).
    ///
    /// The assertion is on EVERY line parsing, not on a line count alone: the
    /// dominant corruption shape was two intact records sharing one line, which
    /// keeps the byte count right while making the file unreadable to `jq` —
    /// and `jq` ABORTS at the first bad line rather than skipping it, so one
    /// tear silently truncates every measurement taken over this file.
    #[test]
    fn concurrent_writers_do_not_tear_each_others_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("metrics.jsonl");

        const THREADS: usize = 8;
        const PER_THREAD: usize = 250;

        std::thread::scope(|s| {
            for t in 0..THREADS {
                let path = path.clone();
                s.spawn(move || {
                    for i in 0..PER_THREAD {
                        // A payload long enough that a split write leaves an
                        // obvious seam, and unique so a duplicate is visible.
                        emit_to(
                            &path,
                            "guard",
                            &[
                                ("writer", t.into()),
                                ("seq", i.into()),
                                ("filler", "x".repeat(200).into()),
                            ],
                        );
                    }
                });
            }
        });

        let body = std::fs::read_to_string(&path).unwrap();
        let mut seen = 0;
        for (n, line) in body.lines().enumerate() {
            if line.is_empty() {
                continue;
            }
            assert!(
                serde_json::from_str::<serde_json::Value>(line).is_ok(),
                "line {n} is not one whole record — a concurrent write tore it: {line:.120}"
            );
            seen += 1;
        }
        assert_eq!(
            seen,
            THREADS * PER_THREAD,
            "every record must appear exactly once, on its own line"
        );
    }

    #[test]
    fn a_line_is_valid_json_with_kind_and_fields() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("m.jsonl");
        emit_to(
            &p,
            "guard",
            &[("result", "deny".into()), ("duration_ms", 12.into())],
        );
        let text = std::fs::read_to_string(&p).unwrap();
        let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(v["kind"], "guard");
        assert_eq!(v["result"], "deny");
        assert_eq!(v["duration_ms"], 12);
        assert!(v["ts"].as_u64().unwrap() > 0);
    }

    /// A caller's ABSTENTION must survive the unscoped fallback.
    ///
    /// `pre_edit_record` resolves the plate scoped to the hook payload's
    /// session; `emit` resolves it UNSCOPED as a fallback for callers that do
    /// not. Measured on aegis-368cu.7: when the scoped read abstained on a
    /// session mismatch it pushed nothing, the fallback filled the field
    /// anyway, and the record asserted an item the guard had just refused to
    /// attribute — the session guard inert for the one field it protects.
    #[test]
    fn a_null_item_claims_the_field_and_is_omitted_not_blanked() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("m.jsonl");
        emit_to(
            &p,
            "guard",
            &[
                ("result", "allow".into()),
                ("item", serde_json::Value::Null),
            ],
        );
        let line = std::fs::read_to_string(&p).unwrap();
        let v: serde_json::Value = serde_json::from_str(line.lines().next().unwrap()).unwrap();
        assert!(
            v.get("item").is_none(),
            "an abstained item must be OMITTED, never written as null and never \
             refilled by the unscoped fallback: {v}"
        );
        assert_eq!(v.get("result").and_then(|x| x.as_str()), Some("allow"));
    }

    #[test]
    fn a_supplied_item_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("m.jsonl");
        emit_to(&p, "guard", &[("item", "aegis-1".into())]);
        let line = std::fs::read_to_string(&p).unwrap();
        let v: serde_json::Value = serde_json::from_str(line.lines().next().unwrap()).unwrap();
        assert_eq!(v.get("item").and_then(|x| x.as_str()), Some("aegis-1"));
    }

    #[test]
    fn lines_append_never_replace() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("m.jsonl");
        emit_to(&p, "command", &[("cmd", "impact".into())]);
        emit_to(&p, "command", &[("cmd", "verify".into())]);
        assert_eq!(std::fs::read_to_string(&p).unwrap().lines().count(), 2);
    }

    #[test]
    fn an_unwritable_path_is_swallowed_whole() {
        // The contract that outranks all others: bookkeeping must never break
        // enforcement. A directory-as-file path cannot be opened for append —
        // and nothing may escape.
        let dir = tempfile::tempdir().unwrap();
        emit_to(dir.path(), "guard", &[("result", "allow".into())]);
        // reaching here IS the assertion (no panic, no error, no output)
    }

    #[test]
    fn the_spool_rotates_at_the_ceiling_instead_of_growing() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("m.jsonl");
        std::fs::write(&p, vec![b'x'; (ROTATE_BYTES + 1) as usize]).unwrap();
        emit_to(&p, "guard", &[("result", "allow".into())]);
        assert!(
            p.with_extension("jsonl.old").exists(),
            "the big file rolled aside"
        );
        assert_eq!(
            std::fs::read_to_string(&p).unwrap().lines().count(),
            1,
            "the fresh spool holds only the new line"
        );
    }
}
