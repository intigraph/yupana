//! `pre_bash` feeds harness Bash payloads to the action resolver and guard chain.
//!
//! TWO-SIDED LIVENESS (aegis-tv9ri). Every invocation emits `pre_bash_invoked`
//! BEFORE the payload is inspected, so the trace can tell apart the two ways
//! this hook goes quiet — which need opposite fixes and used to look identical:
//!
//! ```text
//! {"kind":"pre_bash_invoked","parsed":true,"payload_bytes":123,…}
//! {"kind":"pre_bash_invoked","parsed":false,"payload_bytes":123,
//!  "payload_keys":"session_id,tool_name,…"}      <- ran, shape unrecognised
//! ```
//! No `pre_bash_invoked` at all across known Bash traffic means the hook is not
//! wired into the settings THAT SESSION loads — which is a settings-scope
//! question, not a yupana one.
//! ACTION SCOPE IS RECORD-ONLY BY DEFAULT. Governed command policies project
//! from Quipu, while the deployment's `[yupana.policy] mode` remains their ceiling.
//! When armed, only the DECLARED scope's `allow_targets` / `deny_targets` apply;
//! there is no observed rung from which to infer target scope.
//! ABSTENTIONS ARE NEVER VIOLATIONS. An `Unknown` target means no check performed.
//!
//! ALWAYS EXIT 0. Harness denial is expressed through the hook JSON envelope,
//! never through process status. Projection and signal failures are loud
//! fail-open; only a valid governed policy under `enforce` can emit denial.
//! `verb` and `target` are OMITTED on abstention; empty values would replay as facts.
//! But `target_class` is ALWAYS written, including
//! `"unknown"`, because the replay in the next phase needs to divide resolved
//! actions by TOTAL actions. Without a row for the abstentions the denominator
//! is invisible and a resolver covering 5% of traffic looks identical to one
//! covering 95%.

use super::pre_bash_grounding::action_fields;
use crate::action;
use std::io::Read;
/// Handle a Claude Code `PreToolUse` payload for the Bash tool.
///
/// Reads the payload on stdin, resolves the command to (verb, target,
/// `target_class`), and records it. Unreadable input is reported
/// by projection-enabled builds and leaves the call unblocked.
pub fn run_pre_bash() -> anyhow::Result<()> {
    let mut buf = String::new();
    if std::io::stdin().lock().read_to_string(&mut buf).is_err() {
        buf.clear();
    }
    let cmd = command_of(&buf);
    record_invocation(&buf, cmd.is_some());

    // A payload with no readable command has no verdict: counted, not said.
    #[cfg(feature = "quipu")]
    if cmd.is_none() {
        let _ = super::unknown_quietly("pre_bash_unreadable", "no command in the hook payload");
    }
    if let Some(cmd) = cmd {
        let input = crate::hook::HookInput::parse(&buf);
        // Observe a governed artifact-producing command attempt. PreToolUse
        // cannot prove success; the post-edit advice preserves that distinction.
        // This observer never refuses a command.
        super::delegate_line::note_command(&buf, &cmd);
        let grounding = input
            .as_ref()
            .and_then(|i| i.grounding.as_ref())
            .map(|reference| {
                let state = crate::turn_grounding::assess(
                    Some(reference),
                    crate::turn_grounding::cache_dir().as_deref(),
                    crate::turn_grounding::now_secs(),
                    crate::turn_grounding::max_age_secs(),
                );
                (reference, state)
            });
        let resolved = action::resolve(&cmd);
        // Trace resolution cannot broaden the enforcement resolver below.
        let cwd = std::env::current_dir().unwrap_or_default();
        let root = input
            .as_ref()
            .map_or_else(|| cwd.clone(), |input| input.root(&cwd));
        crate::stop_check::touch::note(&buf, &cwd, None);
        for action in action::resolve_records_at(&cmd, &root) {
            record(
                &action,
                grounding.clone(),
                input.as_ref().and_then(|i| i.tool_use_id.clone()),
                input.as_ref().and_then(|i| i.session_id.as_deref()),
            );
        }
        #[cfg(feature = "quipu")]
        let ci = crate::ci_shift::hook_advisory(&buf, &cmd);
        #[cfg(not(feature = "quipu"))]
        let ci = super::pre_edit::Outcome::Allow;
        #[cfg(feature = "quipu")]
        let disk = super::disk_guard::observe_and_check(&buf, &cmd);
        #[cfg(not(feature = "quipu"))]
        let disk = super::pre_edit::Outcome::Allow;
        let memory = super::memory_guard::check(&buf, &cmd);
        // Quiet-time build hold (media playback): refuses heavy builds only.
        let hold = super::hold_guard::check(&buf, &cmd);
        // The governed LANDING policy — who may put code on a repository's
        // protected ref. Same chain, so the mode stays the single ceiling.
        let landing = super::landing_guard::check(&buf, &cmd);
        // Waiting on GitHub PR/CI status (aegis-0zz3): advise, then enforce.
        let poll = super::poll_guard::check(&buf, &cmd);
        #[cfg(feature = "quipu")]
        let private = super::private_graph::check_bash(&buf, &cmd);
        #[cfg(feature = "quipu")]
        let github = super::github::bash(&cmd);
        #[cfg(not(feature = "quipu"))]
        let github = super::pre_edit::Outcome::Allow;
        #[cfg(not(feature = "quipu"))]
        let private = super::pre_edit::Outcome::Allow;
        // The scope check rides AFTER the record, deliberately: the trace is
        // the product and must not depend on a policy decision succeeding.
        let scope = scope_refusal(&buf, &resolved);
        if let Some(super::pre_edit::Outcome::Deny(text)) = &scope {
            println!("{}", super::deny_envelope(text));
        } else {
            let scope = scope.unwrap_or(super::pre_edit::Outcome::Allow);
            // Folded rather than nested: a plane is added by extending this
            // list, not by wrapping the expression one layer deeper.
            let outcome = [
                scope, hold, memory, landing, poll, ci, disk, private, github,
            ]
            .into_iter()
            .fold(super::pre_edit::Outcome::Allow, combine_advisories);
            #[cfg(feature = "quipu")]
            let outcome = super::hook_authoring::bash_advice(outcome, input.as_ref(), &root, &cmd);
            match outcome {
                super::pre_edit::Outcome::Allow => {}
                super::pre_edit::Outcome::Deny(reason) => {
                    println!("{}", super::deny_envelope(&reason));
                }
                super::pre_edit::Outcome::Notify(message) => {
                    if let Some(message) = super::advisory_for_session(&buf, message) {
                        println!("{}", super::pre_edit::advisory_envelope(&buf, &message));
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn combine_advisories(
    first: super::pre_edit::Outcome,
    second: super::pre_edit::Outcome,
) -> super::pre_edit::Outcome {
    use super::pre_edit::Outcome;
    match (first, second) {
        (Outcome::Deny(a), Outcome::Deny(b)) => Outcome::Deny(format!("{a}\n{b}")),
        (Outcome::Deny(a), _) | (_, Outcome::Deny(a)) => Outcome::Deny(a),
        (Outcome::Notify(a), Outcome::Notify(b)) => Outcome::Notify(format!("{a}\n{b}")),
        (Outcome::Notify(a), _) | (_, Outcome::Notify(a)) => Outcome::Notify(a),
        (Outcome::Allow, Outcome::Allow) => Outcome::Allow,
    }
}

/// The action-scope verdict for a resolved command, or `None` for silence.
///
/// A DENY at `enforce`. At `advise` it emits the record and returns the
/// advisory — a verdict with its rule, delivered like every other advise — the
/// same staging the path rung uses, and for the same reason: a deployment arms
/// the boundary once it has seen what it would have refused. At `observe` it
/// emits the record and nothing else.
///
/// Every failure path here is silence. No config, no tenant, an unresolvable
/// target, or a scope with no target globs all mean "no check performed", which
/// is not the same as "permitted" and is recorded as neither.
fn scope_refusal(payload: &str, resolved: &action::Action) -> Option<super::pre_edit::Outcome> {
    // An abstention is not a target. See the module note: `Unknown` must never
    // reach a glob, or every pipeline on the host becomes a violation.
    if resolved.target_class == action::TargetClass::Unknown {
        return None;
    }
    let target = resolved.target.as_deref()?;

    let input = super::HookInput::parse(payload)?;
    let root = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let root = input.root(&root);
    let config = crate::config::YupanaConfig::resolve(None, &root).ok()?;

    let rung = config.policy.effective_action_scope();
    if rung == crate::policy::Mode::Off {
        return None;
    }

    // Tenant resolution matches the edit guard's: the explicit identity the
    // launcher exports. No tenant means no declared scope to check against.
    let tenant = std::env::var("BOBBIN_ROLE").ok()?;
    let scope = config.policy.scopes.get(&tenant)?;
    let violation = scope.check_target(resolved.target_class.as_str(), target, &tenant)?;

    let denying = rung == crate::policy::Mode::Enforce;
    let observing = rung == crate::policy::Mode::Observe;
    let result = match rung {
        crate::policy::Mode::Enforce => "deny",
        crate::policy::Mode::Observe => "observe",
        _ => "advise",
    };
    let mut fields = vec![
        ("class", resolved.target_class.as_str().into()),
        ("target", target.to_string().into()),
        ("rule", violation.rule.clone().into()),
        ("result", result.into()),
    ];
    if observing {
        fields.push((
            "provenance",
            crate::policy::ScopeProvenance::Declared.as_str().into(),
        ));
        // Read for this session. Null claims the field, so `emit` cannot fill
        // it from a plate that belongs to another session.
        fields.push((
            "item",
            crate::plate::current(input.session_id.as_deref())
                .map_or(serde_json::Value::Null, Into::into),
        ));
    }
    crate::metrics::emit("action_scope", &fields);
    if observing {
        return None;
    }
    if !denying {
        return Some(super::pre_edit::Outcome::Notify(format!(
            "yupana: {} (advisory: action_scope is not \"enforce\")",
            violation.message
        )));
    }
    Some(super::pre_edit::Outcome::Deny(violation.message))
}

/// Emit ONE record per invocation, unconditionally, before anything can
/// suppress it. This is what makes the trace two-sided (aegis-tv9ri).
///
/// The `action` record only appears when the payload parsed, so its ABSENCE was
/// ambiguous in exactly the way that matters: "the hook never ran" and "the hook
/// ran and did not recognise the payload" produced identical evidence — an
/// empty trace — and they need opposite fixes. Measured 2026-08-04: 22 action
/// records total, 21 of them from one 62-second verification burst on 08-02,
/// while ordinary agent Bash traffic produced none for two days. Nothing in the
/// trace could say which failure that was.
///
/// So: `pre_bash_invoked` present with no `action` means the payload shape is
/// wrong and this hook is running; `pre_bash_invoked` absent across known Bash
/// traffic means the hook is not wired into the settings that session loads.
///
/// `payload_keys` is recorded ONLY on the failure path, and only the top-level
/// KEY NAMES — never values. It is the field that names an unexpected payload
/// shape without putting command text into a record whose whole purpose is to
/// be readable by someone debugging a hook. `payload_bytes` separates "stdin was
/// empty" from "stdin was a payload we did not understand"; both are silent
/// no-ops today and they are not the same bug.
fn record_invocation(payload: &str, parsed: bool) {
    crate::metrics::emit("pre_bash_invoked", &invocation_fields(payload, parsed));
}

/// The fields of a `pre_bash_invoked` record. Pure, so the contract is testable
/// without touching the process environment or the real spool — the same reason
/// [`crate::metrics::resolve_path`] is pure (parallel tests race on env vars).
#[must_use]
pub fn invocation_fields(payload: &str, parsed: bool) -> Vec<(&'static str, serde_json::Value)> {
    let mut fields: Vec<(&'static str, serde_json::Value)> = vec![
        ("parsed", parsed.into()),
        ("payload_bytes", payload.len().into()),
    ];
    if !parsed && !payload.is_empty() {
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_str(payload) {
            let keys: Vec<&str> = map.keys().map(String::as_str).collect();
            fields.push(("payload_keys", keys.join(",").into()));
        }
    }
    fields
}

/// Pull `tool_input.command` out of a harness payload.
///
/// Returns `None` for anything that is not a Bash-shaped payload, which
/// includes the case where this hook is wired to a matcher that also delivers
/// other tools: recording a non-command as a command would put fiction in the
/// trace, and the trace's only value is that it is evidence.
#[must_use]
pub fn command_of(payload: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(payload).ok()?;
    let cmd = v.get("tool_input")?.get("command")?.as_str()?;
    if cmd.trim().is_empty() {
        return None;
    }
    Some(cmd.to_string())
}

fn record(
    a: &action::Action,
    grounding: Option<(
        &crate::turn_grounding::GroundingRef,
        crate::turn_grounding::GroundingState,
    )>,
    action_id: Option<String>,
    session: Option<&str>,
) {
    // Scope the plate read to THIS session, then hand the resolved value to the
    // pure builder. A plate stamped by a session that has since died no longer
    // answers for the command being run now, and `plate::current(None)` — which
    // is what this path took until aegis-1mp1ls — cannot tell the difference.
    let plate = crate::plate::details(session);
    let item = plate
        .as_ref()
        .and_then(|p| p.item.clone())
        .map_or(serde_json::Value::Null, Into::into);
    let mut fields = action_record_fields(a, grounding, action_id, item, session);
    append_plate_fields(&mut fields, plate.as_ref());
    crate::metrics::emit("action", &fields);
}

/// The fields of an `action` record.
///
/// PURE IN THE PLATE: the resolved work item is passed in rather than read
/// here, so the contract that matters — that the field is ALWAYS claimed — is
/// testable without an environment. That is the mutation-sensitive part, and
/// it is the part that was missing: `metrics::emit` fills `item` from an
/// UNSCOPED `plate::current(None)` for any caller that does not claim it, so a
/// builder that merely omits the field on abstention has its abstention
/// silently overridden (aegis-368cu.7 measured exactly that on the edit path;
/// aegis-1mp1ls measured it still live here, an `action` record carrying a dead
/// session's item).
///
/// `item` is `Null` for "I looked and abstained" — claimed, and dropped by
/// `emit` rather than written, so the record stays honestly silent.
#[must_use]
pub fn action_record_fields<'a>(
    a: &'a action::Action,
    grounding: Option<(
        &'a crate::turn_grounding::GroundingRef,
        crate::turn_grounding::GroundingState,
    )>,
    action_id: Option<String>,
    item: serde_json::Value,
    session: Option<&str>,
) -> Vec<(&'a str, serde_json::Value)> {
    let mut fields = action_fields(a, grounding);
    // The harness's id for this tool call, carried so the OUTCOME record can be
    // joined to the action (aegis-368cu.10). OMITTED when the harness did not
    // supply one, never blanked: a reader must be able to tell "this payload
    // carried no id" from "the id was empty", because the first means the join
    // is impossible for that row and the second would be a bug.
    if let Some(id) = action_id {
        fields.push(("action_id", id.into()));
    }
    // ALWAYS pushed, including as Null — see the note above.
    fields.push(("item", item));
    // Keep the harness session alongside its scoped item. Missing stays
    // missing; never borrow an ambient session from another hook invocation.
    if let Some(session) = session.filter(|session| !session.is_empty()) {
        fields.push(("session", session.into()));
    }
    fields
}

#[cfg(test)]
#[path = "pre_bash_test.rs"]
mod pre_bash_test;

fn append_plate_fields(
    fields: &mut Vec<(&str, serde_json::Value)>,
    plate: Option<&crate::plate::Observation>,
) {
    if let Some(plate) = plate {
        fields.extend(plate.record_fields());
    }
}

#[cfg(test)]
#[test]
fn action_plate_provenance() {
    let a = action::resolve("ssh build-01 uptime");
    for (doc, source, revision) in [
        (
            r#"{"item":"task-1","at":100,"source":"spawn","revision":7}"#,
            Some("spawn"),
            Some(7),
        ),
        (r#"{"item":"task-1","at":100}"#, None, None),
        (
            r#"{"item":"task-1","at":100,"source":9,"revision":"bad"}"#,
            None,
            None,
        ),
    ] {
        let plate = crate::plate::parse_details(doc, 100, 60, None).unwrap();
        let mut fields =
            action_record_fields(&a, None, None, plate.item.clone().unwrap().into(), None);
        append_plate_fields(&mut fields, Some(&plate));
        let fields: serde_json::Map<String, serde_json::Value> =
            fields.into_iter().map(|(k, v)| (k.into(), v)).collect();
        assert_eq!(fields["item"], "task-1");
        assert_eq!(fields["plate_at"], 100);
        assert_eq!(
            fields.get("item_source"),
            source.map(serde_json::Value::from).as_ref()
        );
        assert_eq!(
            fields.get("item_revision"),
            revision.map(serde_json::Value::from).as_ref()
        );
    }
}
