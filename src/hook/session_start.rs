//! The `SessionStart` hook adapter — context BEFORE the first mistake.
//!
//! Reads the harness payload on stdin, resolves the tracked work item, and
//! prints the work-item briefing in the `SessionStart` envelope, so the graph's
//! knowledge of the item's ground reaches the agent at assignment time rather
//! than at the first denied edit. Silent (empty stdout, exit 0) whenever there
//! is nothing honest to say: no plate, no quipu seam, or an unparseable payload.
//!
//! It is also the ONE place a state the operator must know is said: a guard
//! that cannot reach its governed policy, or a missing Quipu credential. The
//! per-call hooks stay silent about both; this says it once, in one line.
//!
//! It renders the **L0** briefing (`crate::brief_l0`), not the full one. Every
//! line here is spent in the agent's context whether or not it is read, and for
//! an item with a wide ground the full render is most of a page before the
//! agent has done anything. L0 keeps the item, its ground PATHS and the scope
//! posture, and replaces each remaining section with one line naming its size
//! and the `quipu_ask` rung that returns it.
//!
//! The full [`crate::brief::render`] stays — `yupana hook session-start` is not
//! its only caller shape, and an operator reading a briefing by hand wants all
//! of it. What is deliberately NOT done is dropping sections silently: a short
//! briefing with no counts is indistinguishable from a graph that knew nothing,
//! and that ambiguity is the thing the census exists to remove.

use std::io::Read;
use std::path::{Path, PathBuf};

use super::HookInput;
use crate::config::YupanaConfig;

/// Run the `session-start` hook: gather, render, wrap, print. Always `Ok` —
/// a briefing failure must never fail a session open.
pub fn run_session_start(config_override: Option<&Path>) -> anyhow::Result<()> {
    let mut buf = String::new();
    std::io::stdin().lock().read_to_string(&mut buf).ok();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let input = HookInput::parse(&buf);
    let parsed = input.is_some();
    let root = input.map_or_else(|| cwd.clone(), |input| input.root(&cwd));
    let config = YupanaConfig::resolve(config_override, &root).ok();
    let brief = config
        .as_ref()
        .and_then(|config| crate::brief::gather(config, &root));
    let notice = config.as_ref().and_then(operator_notice);
    // Liveness, read by the hook bundle's evidence probe: a SessionStart hook
    // that prints nothing is otherwise indistinguishable from one that never
    // ran, because "no plate" is a silent success (aegis-c6cwdz).
    crate::metrics::emit(
        "session_start_invoked",
        &invocation_fields(&buf, parsed, brief.is_some()),
    );
    if let Some(envelope) = envelope(brief.map(|b| crate::brief_l0::render_l0(&b)), notice) {
        println!("{envelope}");
    }
    Ok(())
}

/// The `SessionStart` reply: the briefing for the model, the operator notice
/// for the pane. `None` when there is neither, so the hook prints nothing.
fn envelope(briefing: Option<String>, notice: Option<String>) -> Option<serde_json::Value> {
    let mut out = serde_json::Map::new();
    if let Some(briefing) = briefing {
        out.insert(
            "hookSpecificOutput".into(),
            serde_json::json!({"hookEventName": "SessionStart", "additionalContext": briefing}),
        );
    }
    if let Some(notice) = notice {
        out.insert("systemMessage".into(), notice.into());
    }
    (!out.is_empty()).then_some(serde_json::Value::Object(out))
}

/// The ONE line an operator must hear this session, or `None`.
///
/// The per-call hooks are silent when they have no verdict, so a guard that
/// cannot reach its governed policy, or a missing Quipu credential, would
/// otherwise go unsaid. It is said here, once, at session start — never per
/// tool call. Nothing is said when the guard is off or Quipu is not configured.
fn operator_notice(config: &YupanaConfig) -> Option<String> {
    if !config.quipu.enabled || config.quipu.endpoint.is_empty() {
        return None;
    }
    let mut gaps: Vec<&str> = Vec::new();
    if !config.policy.mode.is_silent() {
        let mut registry = crate::project::ProjectionRegistry::new(&config.quipu.endpoint);
        if let Err(e) = super::daemon_projection::projected(config, &mut registry) {
            eprintln!("yupana: session start: governed policy unavailable: {e}");
            gaps.push("governed policy unavailable, so the guard is NOT enforcing it this session");
        }
    }
    let auth = crate::quipu_auth::status(&config.quipu.endpoint);
    if matches!(
        auth["state"].as_str(),
        Some("missing" | "invalid" | "unreadable")
    ) {
        gaps.push("Quipu credential missing or unreadable");
    }
    (!gaps.is_empty()).then(|| format!("yupana: {}. Details: `yupana status`.", gaps.join("; ")))
}

/// The fields of a `session_start_invoked` record. Pure, so the contract is
/// testable without the real spool; the same discriminators as
/// `pre_bash_invoked`, plus whether a briefing was printed.
#[must_use]
pub fn invocation_fields(
    payload: &str,
    parsed: bool,
    briefed: bool,
) -> Vec<(&'static str, serde_json::Value)> {
    vec![
        ("parsed", parsed.into()),
        ("payload_bytes", payload.len().into()),
        ("briefed", briefed.into()),
    ]
}

#[cfg(test)]
mod tests {
    use super::{envelope, invocation_fields};

    #[test]
    fn nothing_to_say_prints_nothing_and_a_notice_rides_the_pane_channel() {
        assert!(envelope(None, None).is_none());
        let only = envelope(None, Some("yupana: x".into())).unwrap();
        assert_eq!(only, serde_json::json!({"systemMessage": "yupana: x"}));
        let both = envelope(Some("brief".into()), Some("yupana: x".into())).unwrap();
        assert_eq!(both["hookSpecificOutput"]["additionalContext"], "brief");
        assert_eq!(both["systemMessage"], "yupana: x");
    }

    #[test]
    fn the_record_separates_no_briefing_from_an_unread_payload() {
        let silent = invocation_fields("{}", true, false);
        assert_eq!(silent[0], ("parsed", true.into()));
        assert_eq!(silent[1], ("payload_bytes", 2.into()));
        assert_eq!(silent[2], ("briefed", false.into()));
        let garbled = invocation_fields("not json", false, false);
        assert_eq!(garbled[0], ("parsed", false.into()));
    }
}
