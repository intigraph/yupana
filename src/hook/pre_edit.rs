//! The `PreToolUse` policy guard — a blocking, capability-scoped edit check.
//!
//! This is where the §5.8 trust boundary becomes concrete: an agent's edit tool
//! call is intercepted *before* it lands, sized against the tenant's capability
//! scope (FR-25), and denied with a readable reason when it exceeds it.
//!
//! Availability errors and timeouts fail open so an unavailable guard does not
//! brick the fleet. A recognized native patch that cannot be reconstructed is
//! different: its unchecked targets must not reach the edit tool. Refuse that
//! request through the normal deny envelope. See the policy-guard reference.

use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[path = "decision.rs"]
mod decision;
#[cfg(feature = "quipu")]
#[path = "verdicts.rs"]
mod verdicts;

use decision::Decision;

use super::measure::{measure_within, relative};
use super::{deny_envelope, system_message, HookInput};
use crate::config::YupanaConfig;
use crate::extract::language_for_extension;
use crate::policy::{BlastRadius, Mode};
use crate::types::Freshness;

/// What the guard decided — the value the CLI turns into stdout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Allow the edit, silently. Exit 0, empty stdout.
    Allow,
    /// Block the edit with this model-facing reason.
    Deny(String),
    /// Allow the edit but tell the user something (advise mode, or fail-open).
    Notify(String),
}

/// Run the `pre-edit` guard: read the harness payload from stdin, decide, and
/// print at most one JSON object. Always returns `Ok` — the process must exit 0
/// so denials travel through the explicit permission decision, not process errors.
pub fn run_pre_edit(tenant: Option<&str>, config_override: Option<&Path>) -> anyhow::Result<()> {
    let mut buf = String::new();
    std::io::stdin().lock().read_to_string(&mut buf).ok();
    let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    crate::stop_check::touch::note(&buf, &root, config_override);

    match guard_payload(&buf, &root, tenant, config_override) {
        Outcome::Allow => {}
        Outcome::Deny(reason) => println!("{}", deny_envelope(&reason)),
        Outcome::Notify(message) => {
            if let Some(message) = super::advisory_for_session(&buf, message) {
                println!("{}", advisory_envelope(&buf, &message));
            }
        }
    }
    Ok(())
}

/// Codex delivers `PreToolUse` context through the event-specific envelope.
/// Its `systemMessage` field alone is not delivered to the model.
pub(super) fn advisory_envelope(input: &str, message: &str) -> String {
    #[cfg(feature = "quipu")]
    if message.contains(super::hook_authoring::PREFIX) {
        return serde_json::json!({"systemMessage":message,"hookSpecificOutput":{
            "hookEventName":"PreToolUse","additionalContext":message
        }})
        .to_string();
    }
    if HookInput::parse(input).is_some_and(|i| i.tool_name.as_deref() == Some("apply_patch")) {
        serde_json::json!({"hookSpecificOutput": {
            "hookEventName":"PreToolUse", "additionalContext":message
        }})
        .to_string()
    } else {
        system_message(message)
    }
}

/// Native patches can touch several files. Evaluate every target before choosing
/// the strongest outcome; an early allow must never hide a later denial.
fn guard_payload(buf: &str, root: &Path, tenant: Option<&str>, config: Option<&Path>) -> Outcome {
    let value = serde_json::from_str::<serde_json::Value>(buf).ok();
    let Some(value) = value.filter(|v| v["tool_name"] == "apply_patch") else {
        return guard(buf, root, tenant, config);
    };
    let patch_root = value["cwd"]
        .as_str()
        .map_or_else(|| root.to_path_buf(), PathBuf::from);
    let inputs = match super::codex_patch::inputs(&value, &patch_root) {
        Ok(inputs) => inputs,
        Err(reason) => {
            let input = HookInput::parse(buf).unwrap_or_default();
            crate::metrics::emit(
                "guard",
                &[
                    ("tool", "apply_patch".into()),
                    ("parsed", false.into()),
                    ("result", "unknown".into()),
                    ("response", "denied".into()),
                    (
                        "session",
                        input.session_id.clone().unwrap_or_default().into(),
                    ),
                ],
            );
            return Outcome::Deny(format!(
                "yupana: refusing this apply_patch request: {reason}. \
                 The complete patch could not be reconstructed for policy evaluation; \
                 use supported syntax and unique, ordered context for every hunk."
            ));
        }
    };
    let mut outcome = Outcome::Allow;
    for input in inputs {
        let next = guard(&input, root, tenant, config);
        outcome = match (outcome, next) {
            (Outcome::Deny(a), Outcome::Deny(b)) => Outcome::Deny(format!("{a}\n{b}")),
            (deny @ Outcome::Deny(_), _) | (_, deny @ Outcome::Deny(_)) => deny,
            (Outcome::Notify(a), Outcome::Notify(b)) => Outcome::Notify(format!("{a}\n{b}")),
            (note @ Outcome::Notify(_), _) | (_, note @ Outcome::Notify(_)) => note,
            _ => Outcome::Allow,
        };
    }
    outcome
}

/// Decide an edit, and SPOOL the decision (aegis-0nng): one `guard` metrics
/// line per invocation — result, duration, extension, and (yupana #77) the target
/// path and the rule that fired — through the fail-silent spool, after the
/// outcome is already fixed. Measurement rides behind the decision; it can
/// never lean on it.
#[must_use]
pub fn guard(
    input_json: &str,
    default_root: &Path,
    tenant: Option<&str>,
    config_override: Option<&Path>,
) -> Outcome {
    let (outcome, fields) = guard_recorded(input_json, default_root, tenant, config_override);
    crate::metrics::emit("guard", &fields);
    outcome
}

/// The decision itself. Pure apart from reading the repo, so it is directly
/// testable without a spool in the way.
#[must_use]
fn guard_inner(
    input_json: &str,
    default_root: &Path,
    tenant: Option<&str>,
    config_override: Option<&Path>,
) -> Decision {
    let started = Instant::now();

    // An unparseable payload is an ALLOW: the guard only speaks up about edits
    // it genuinely understands.
    let Some(input) = HookInput::parse(input_json) else {
        return Outcome::Allow.into();
    };
    let Some(file_path) = input.tool_input.file_path.clone() else {
        return Outcome::Allow.into();
    };
    let root = input.root(default_root);

    // Honour `--config` if the operator scoped the guard at a specific file. A
    // bad override path errors here and lands in `fail_open` — a loud allow,
    // never a silent revert to the ambient config the operator meant to bypass.
    let config = match YupanaConfig::resolve(config_override, &root) {
        Ok(config) => config,
        Err(e) => return fail_open(&input, "config", &format!("unreadable config ({e})")).into(),
    };

    let file = PathBuf::from(&file_path);
    let rel = relative(&file, &root);

    #[cfg(feature = "quipu")]
    if let Some(outcome) = super::config_drift::check(&config, &input, &file, &rel) {
        if outcome != Outcome::Allow {
            return outcome.into();
        }
    }

    // Tripwires — local Binding/Gate declarations — run FIRST: a wire is the
    // more specific binding (this boundary, this effect), and its declared
    // effect must not be preempted by the ambient-mode outcome the plain rule
    // plane would produce for the same violation.
    if let Some(decision) = tripwire_arm::tripwire_check(&config, &input, &root, &rel) {
        return decision;
    }

    // Structural rules (tree-sitter tier) govern the TEXT an edit introduces and
    // are NOT per-tenant: a "no ticket id in a comment" rule holds for everyone.
    // Evaluate them before the tenant-scope gate so they apply even to an
    // unconstrained tenant. A rule Deny/Notify short-circuits the scope checks —
    // one guard decision per edit.
    if let Some(decision) = rule_check(&config, &input, &rel) {
        return decision;
    }

    // Governed policies projected from quipu (Phase 4), evaluated where the
    // evidence is hot — BOTH planes, one registry refresh, one verdict:
    // language-independent text rules (aegis-mqnl's catalogue: the plane the
    // measured leaks needed, since they were in .md/.yml files no grammar
    // covers) and language-gated structural rules. Opt-in (quipu.enabled +
    // endpoint), and behind the `quipu` feature so a default build carries
    // none of it.
    #[cfg(not(feature = "quipu"))]
    let scope_plane: Option<scope_arm::ScopePlane> = None;
    #[cfg(feature = "quipu")]
    let mut scope_plane: Option<scope_arm::ScopePlane> = None;
    #[cfg(feature = "quipu")]
    if let Some(decision) = governed_check(&config, &input, &root, &rel, &mut scope_plane) {
        return decision;
    }

    // FR-23 at the blocking seam: verify the proposed buffer against the base
    // graph, opt-in (`policy.verify`) and inside the same deadline. Like the
    // rule planes, not per-tenant — a hallucinated reference is wrong whoever
    // writes it.
    if let Some(decision) = verify_arm::verify_check(&config, &input, &root, &rel, started) {
        return decision;
    }

    // No DECLARED scope for this tenant — fall through the trust ladder:
    // the tracked work item's OBSERVED scope (advisory), else UNKNOWN scope,
    // which advises once per session rather than allowing silently.
    let (Some(tenant), Some(scope)) = (tenant, config.policy.scope_for(tenant)) else {
        // Session-scoped, like the record path (aegis-1mp1ls). The ladder's
        // middle rung trusts the work item's OBSERVED ground; reading a plate
        // left by a session that has since died would ground this edit against
        // somebody else's work — advising confidently about the wrong scope,
        // which is worse than the UNKNOWN rung it falls through to.
        let item = crate::plate::current(input.session_id.as_deref());
        return scope_arm::ladder_fallback(
            &config,
            &input,
            tenant,
            &rel,
            item.as_deref(),
            scope_plane.as_ref(),
        );
    };

    // A scope whose globs do not compile is misconfigured; say so rather than
    // quietly under-enforcing it.
    let glob_errors = scope.glob_errors();
    if !glob_errors.is_empty() {
        let detail: Vec<String> = glob_errors
            .iter()
            .map(|(pattern, why)| format!("`{pattern}` ({why})"))
            .collect();
        return fail_open(
            &input,
            "globs",
            &format!(
                "scope for tenant `{tenant}` has malformed path globs: {}",
                detail.join(", ")
            ),
        )
        .into();
    }

    // `work_item_scope = "observe"`: a record, and no advice.
    if scope_observe::declared(&config, &input, scope, tenant, &rel, scope_plane.as_ref()) {
        return Outcome::Allow.into();
    }

    // 1. Path scope — cheap, no graph needed, so it runs even under a blown
    //    deadline. This is the check that must never be skipped.
    if let Some(violation) = scope.check_path(&rel, tenant) {
        return Decision::ruled(
            decide(config.policy.mode, violation.message),
            violation.rule,
        );
    }

    // 2. Blast radius — expensive. Bounded by whatever remains of the budget.
    let budget = Duration::from_millis(config.policy.deadline_ms)
        .checked_sub(started.elapsed())
        .unwrap_or_default();
    if scope.max_impacted_symbols.is_none() && scope.max_impacted_files.is_none() {
        return Outcome::Allow.into(); // Nothing to measure against.
    }

    // Size the edit against the RESIDENT daemon when one is expected and usable,
    // else the transient build (FR-31 thin-client cutover). Both paths yield the
    // same `MeasureReply`; `daemon_absent` is set when a daemon was EXPECTED but
    // could not be used, so we can be LOUD about it below.
    let (reply, daemon_absent) = blast_reply(&config, &root, &file, &rel, &input, budget);

    let radius = if reply.measured {
        BlastRadius {
            symbols: reply.symbols,
            files: reply.files,
        }
    } else {
        // NOT MEASURED. Allowing is still the contract — the guard is fail-open by
        // design and a language we cannot parse must not brick an agent's edits.
        // But allowing SILENTLY is the defect: an unparseable file and a
        // genuinely-clean edit produced identical empty stdout, so a rule that
        // could not be evaluated looked exactly like a rule that passed. Say it
        // instead. Rate-limited to once per session by the same gate the
        // fail-open notice uses, because a per-edit message would be scrolled
        // past and then ignored.
        let reason = reply
            .reason
            .clone()
            .unwrap_or_else(|| "unmeasured".to_string());
        eprintln!("yupana: blast radius UNMEASURED for `{rel}`: {reason}");
        return Decision::ruled(
            Outcome::Notify(format!(
                "yupana: blast-radius rules were NOT EVALUATED for `{rel}` — \
                 {reason}. The edit is allowed (the guard fails open), but \
                 tenant `{tenant}`'s ceilings did not apply to it. Treat this \
                 file as UNGUARDED by blast radius, not as within limits."
            )),
            "unmeasured",
        );
    };

    let verdict = match scope.check_blast(radius, &rel, tenant) {
        Some(violation) => Decision::ruled(
            decide(config.policy.mode, violation.message),
            violation.rule,
        ),
        None => Outcome::Allow.into(),
    };

    // DAEMON EXPECTED BUT DOWN — the cheapest-bypass scenario the daemon exists to
    // prevent. Always log it; and when the edit is otherwise ALLOWED, surface it to
    // the model once per session, because an allowed edit while the resident guard
    // is down is exactly the silent bypass we must not let pass quietly. A Deny wins
    // (blocking the edit is the priority; the daemon-down stays on stderr); an
    // UNMEASURED Notify already returned above. The fail-open is intact: the edit was
    // still guarded, by the transient rebuild.
    if let Some(reason) = daemon_absent {
        eprintln!("yupana: resident guard daemon EXPECTED but unusable: {reason}");
        if matches!(verdict.outcome, Outcome::Allow) {
            return Outcome::Notify(format!(
                "yupana: the resident guard daemon is DOWN ({reason}). This edit was guarded by a \
                 transient rebuild and ALLOWED — but the daemon a caller could kill to bypass \
                 the guard on every edit is not running. Restart it."
            ))
            .into();
        }
    }
    verdict
}

/// Compose turn-grounding advice with an existing decision without weakening it.
fn apply_turn_grounding(
    decision: &mut Decision,
    reference: &crate::turn_grounding::GroundingRef,
    state: &crate::turn_grounding::GroundingState,
) {
    if *state == crate::turn_grounding::GroundingState::NotApplicable {
        return;
    }
    let outcome = match state {
        crate::turn_grounding::GroundingState::Used => crate::trace::Outcome::Satisfied,
        crate::turn_grounding::GroundingState::Empty => crate::trace::Outcome::Unsatisfied,
        _ => crate::trace::Outcome::Unknown,
    };
    let response = if state.advice().is_some() {
        crate::trace::Response::Warned
    } else {
        crate::trace::Response::NoAction
    };
    decision.constraints.push(
        crate::trace::ConstraintEvaluation::new("na-turn-grounding", outcome, response)
            .placed(
                Some(crate::constraint::ConstraintClass::Soft),
                Some(crate::constraint::VerificationPoint::Pag),
            )
            .hosted_at(crate::hosting::YUPANA_HOSTS_AT)
            .grounded(reference, state),
    );
    if let Some(advice) = state.advice() {
        match &mut decision.outcome {
            Outcome::Allow => decision.outcome = Outcome::Notify(advice),
            Outcome::Notify(existing) | Outcome::Deny(existing) => {
                existing.push('\n');
                existing.push_str(&advice);
            }
        }
    }
}

/// Size an edit into a [`MeasureReply`], from the resident daemon when one is
/// EXPECTED and usable, else the transient build. Returns `(reply, daemon_absent)`;
/// `daemon_absent` is `Some(reason)` only when a daemon was expected but could not
/// be used — so the caller can be loud about it without ever treating "daemon down"
/// as "allow".
///
/// This is the whole cutover, and its shape is the safety contract:
/// - No daemon expected (`use_daemon = false`, the default and every case today):
///   transient build, `None`. Absence is normal and stays silent.
/// - Daemon expected and it answered: use its reply, `None`.
/// - Daemon expected and it could NOT answer (down, or serving a different repo so
///   `/measure` 400s): FALL BACK to the transient build, and return the reason so
///   the caller warns. The guard still runs — fail-open is preserved.
fn blast_reply(
    config: &YupanaConfig,
    root: &Path,
    file: &Path,
    rel: &str,
    input: &HookInput,
    budget: Duration,
) -> (crate::daemon::MeasureReply, Option<String>) {
    let transient = || {
        crate::daemon::MeasureReply::from_sizing(&measure_within(
            root,
            file,
            rel,
            input,
            config.policy.max_hops,
            budget,
        ))
    };

    if !config.serve.use_daemon {
        return (transient(), None);
    }

    let anchors: Vec<String> = input
        .replaced_texts()
        .into_iter()
        .map(str::to_string)
        .collect();
    match crate::daemon::client::fetch_measure(
        &config.serve.bind_address,
        config.serve.mcp_http_port,
        &file.to_string_lossy(),
        rel,
        &anchors,
        config.policy.max_hops,
        budget,
    ) {
        Ok(reply) => (reply, None),
        Err(reason) => (transient(), Some(reason)),
    }
}

#[cfg(feature = "quipu")]
#[path = "grounded_plane.rs"]
mod grounded_plane;
#[path = "pre_edit_record.rs"]
mod pre_edit_record;
use pre_edit_record::guard_recorded;
#[path = "pre_edit_util.rs"]
mod pre_edit_util;
use pre_edit_util::{decide, fail_open, introduced_text};
#[path = "rule_planes.rs"]
mod rule_planes;
#[path = "scope_arm.rs"]
mod scope_arm;
#[path = "scope_observe.rs"]
mod scope_observe;
#[path = "text_plane.rs"]
mod text_plane_mod;
#[path = "tripwire_arm.rs"]
mod tripwire_arm;
#[path = "verify_arm.rs"]
mod verify_arm;
#[cfg(feature = "quipu")]
use rule_planes::governed_check;
use rule_planes::rule_check;
#[cfg(feature = "quipu")]
pub(super) use verify_arm::proposed_buffer;
// The text plane's pure core is exercised directly by `pre_edit_test`, which
// sits beside this module rather than beside the plane it tests.
#[cfg(all(test, feature = "quipu"))]
use text_plane_mod::text_plane;

#[cfg(test)]
#[path = "pre_edit_test.rs"]
mod pre_edit_test;
