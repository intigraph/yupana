//! Status-poll arm of the command guard (aegis-0zz3).
//!
//! Policy is projected from Quipu (`crate::project_poll`). A matching command
//! is one that WAITS on GitHub PR, check or run status: a watch, a sleep loop
//! around a status read, or (per policy) any status read run as a harness
//! background task. A one-shot foreground read never matches. The governed
//! advice names what to do instead: arm pinned auto-merge or hand the landing
//! to an ephemeral job, then take the next item.
//!
//! What is matched is the command with heredoc BODIES removed: a message that
//! merely mentions `gh run watch` is prose, not a wait. An unterminated
//! heredoc means the parse was wrong, so the original text is matched instead
//! (fail toward matching, as `crew-only-guard.sh` does).
//!
//! A missing or failed projection is loud fail-open, like every command arm.
//! The poll-family mode applies; a governed `enforcementTier` may raise
//! one policy to block under `advise`, and `off` always disables the arm.

use crate::hook::pre_edit::Outcome;

#[cfg(feature = "quipu")]
/// The command with heredoc bodies removed, or the original when a heredoc
/// never closes.
pub(crate) fn strip_heredocs(command: &str) -> String {
    let opener = regex::Regex::new(r#"<<(-?)\s*['"]?([A-Za-z_][A-Za-z0-9_]*)['"]?"#)
        .expect("static heredoc regex");
    let mut kept = Vec::new();
    let mut pending: Vec<(bool, String)> = Vec::new();
    for line in command.lines() {
        if let Some((dash, word)) = pending.first() {
            let candidate = if *dash { line.trim_start() } else { line };
            if candidate == word {
                pending.remove(0);
            }
            continue;
        }
        kept.push(line);
        pending.extend(
            opener
                .captures_iter(line)
                .map(|c| (&c[1] == "-", c[2].to_string())),
        );
    }
    if pending.is_empty() {
        kept.join("\n")
    } else {
        command.to_string()
    }
}

#[cfg(feature = "quipu")]
/// Whether the harness runs this Bash call as a background task.
pub(crate) fn backgrounded(payload: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(payload)
        .ok()
        .and_then(|v| v.pointer("/tool_input/run_in_background").cloned())
        .is_some_and(|b| b.as_bool() == Some(true))
}

#[cfg(feature = "quipu")]
pub(super) fn check(payload: &str, command: &str) -> Outcome {
    // A cheap routing superset, never the decision: every status read this
    // plane governs is a `gh` invocation, and nothing else pays for a
    // projection.
    if !command
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w == "gh")
    {
        return Outcome::Allow;
    }
    let Some(input) = super::HookInput::parse(payload) else {
        return Outcome::Allow;
    };
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let config = match crate::config::YupanaConfig::resolve(None, &input.root(&cwd)) {
        Ok(config) => config,
        Err(e) => {
            return Outcome::Notify(format!(
                "{} status-poll policy was NOT EVALUATED: unreadable config ({e})",
                super::CONFIG_ERROR_PREFIX
            ))
        }
    };
    let mode = config.policy.effective_poll_mode();
    if mode.is_silent() || !config.quipu.enabled || config.quipu.endpoint.is_empty() {
        return Outcome::Allow;
    }
    let mut registry = crate::project::ProjectionRegistry::new(&config.quipu.endpoint);
    if let Err(e) = super::daemon_projection::projected(&config, &mut registry) {
        // No verdict: the hook log and the metric keep it, the pane hears nothing.
        eprintln!(
            "yupana: status-poll policy was NOT EVALUATED: governed policy projection failed ({e})"
        );
        return super::unknown_quietly("poll_policy_unknown", e);
    }
    evaluate(
        registry.poll_policies(),
        command,
        std::env::var("SHANTY_AGENT").ok().as_deref(),
        backgrounded(payload),
        mode,
    )
}

#[cfg(not(feature = "quipu"))]
pub(super) fn check(_payload: &str, _command: &str) -> Outcome {
    Outcome::Allow
}

#[cfg(feature = "quipu")]
#[path = "poll_identity.rs"]
mod identity;

#[cfg(feature = "quipu")]
pub(crate) fn evaluate(
    policies: &[crate::project_poll::PollPolicy],
    command: &str,
    agent: Option<&str>,
    background: bool,
    mode: crate::policy::Mode,
) -> Outcome {
    evaluate_with(policies, command, agent, background, mode, || {
        identity::verify(agent)
    })
}

#[cfg(feature = "quipu")]
fn evaluate_with(
    policies: &[crate::project_poll::PollPolicy],
    command: &str,
    agent: Option<&str>,
    background: bool,
    mode: crate::policy::Mode,
    verify: impl Fn() -> identity::Proof,
) -> Outcome {
    // `off` disarms the whole guard: no advisory, no metric.
    if mode.is_silent() {
        return Outcome::Allow;
    }
    let text = strip_heredocs(command);
    let mut refusals = Vec::new();
    let mut blocks = false;
    // Only opted-in matches consult the hook environment for a job record.
    let proof = std::cell::OnceCell::new();
    for policy in policies
        .iter()
        .filter(|p| p.applies(agent, background) && p.matches(&text))
    {
        if policy.exempt_verified_ephemeral && proof.get_or_init(&verify).is_ok() {
            continue;
        }
        let instead = policy.retry.clone().unwrap_or_else(|| {
            "arm pinned auto-merge (gh pr merge N --auto --squash --match-head-commit SHA) \
             or hand the landing to an ephemeral job, then take your next item"
                .to_string()
        });
        let policy_blocks = policy.blocks(mode);
        blocks |= policy_blocks;
        refusals.push(format!(
            "status-poll policy `{}`: this command waits on GitHub PR/CI status{}. \
             One-shot reads are fine; instead, {instead}.",
            policy.label,
            if background {
                " as a background task"
            } else {
                ""
            }
        ));
        crate::metrics::emit(
            "poll_policy",
            &[
                ("policy", policy.id.clone().into()),
                ("background", background.to_string().into()),
                (
                    "result",
                    if policy_blocks { "deny" } else { "advise" }.into(),
                ),
            ],
        );
    }
    if let Some(Err(reason)) = proof.get() {
        refusals.push(format!("Ephemeral job not proven: {reason}."));
    }
    if refusals.is_empty() {
        Outcome::Allow
    } else if blocks {
        Outcome::Deny(refusals.join("\n"))
    } else {
        Outcome::Notify(format!(
            "yupana (governed, not blocking): {}",
            refusals.join("\n")
        ))
    }
}

#[cfg(all(test, feature = "quipu"))]
#[path = "poll_guard_test.rs"]
mod poll_guard_test;
