use super::*;
use crate::policy::Mode;
use crate::project_poll::decode_poll_policies;

const STATUS: &str = r"gh\s+(pr\s+(view|checks|status)|run\s+(view|list|watch)|api\s+(-\S+\s+)*\S*(pulls|actions/runs|check-runs|check-suites|statuses|graphql))";

fn row(policy: &str, pattern: &str, extra: &[(&str, &str)]) -> serde_json::Value {
    let mut row = serde_json::json!({
        "policy":{"value": policy},
        "label":{"value": policy.rsplit('/').next().unwrap()},
        "pattern":{"value": pattern},
        "matchType":{"value":"must-match"},
        "effect":{"value":"deny"},
        "constraintClass":{"value":"hard"},
        "verificationPoint":{"value":"PAG"},
        "exempt":{"value":"eph-"}
    });
    for (k, v) in extra {
        row[*k] = serde_json::json!({ "value": v });
    }
    row
}

/// The three policies the backtest on aegis-0zz3 measured.
fn catalogue(tier: &str) -> Vec<crate::project_poll::PollPolicy> {
    let t = [("tier", tier)];
    let watch = r"gh\s+pr\s+checks\b[^|;&\n]*\s--watch\b|gh\s+run\s+watch\b|(^|[;&|(\s])watch\s+(-[^\s;&|]+(\s+[^-\s;&|][^\s;&|]*)?\s+)*gh\s";
    let mut rows = vec![row("http://x/no_status_watch", watch, &t)];
    for p in [
        r"\b(while|until)\b|\bfor\b[^;\n]*\bin\s+(\$\(seq\b|\{\d+\.\.)",
        STATUS,
        r"\bsleep\s",
    ] {
        rows.push(row("http://x/no_status_poll_loop", p, &t));
    }
    rows.push(row(
        "http://x/no_background_status",
        STATUS,
        &[("tier", tier), ("backgroundOnly", "true")],
    ));
    let body = serde_json::json!({"results":{"bindings":rows}}).to_string();
    decode_poll_policies(&body).unwrap()
}

fn verdict(cmd: &str, agent: &str, background: bool, tier: &str) -> Outcome {
    evaluate(&catalogue(tier), cmd, Some(agent), background, Mode::Advise)
}

#[test]
fn watch_wrappers_with_option_values_follow_policy_modes() {
    for cmd in [
        "watch -n 30 gh pr checks 1",
        "watch -n 30 gh run list",
        "watch --interval 5 gh pr checks 1",
        "watch -d -n 10 gh run view 1",
        "watch -n30 gh pr checks 1",
        "watch --interval=5 gh run list",
        "gh pr checks 1 --watch",
        "gh run watch 1",
    ] {
        for mode in [Mode::Advise, Mode::Enforce] {
            for tier in ["warn", "block"] {
                let policies = catalogue(tier);
                let result = evaluate(&policies, cmd, Some("worker"), false, mode);
                assert!(
                    matches!(
                        (&result, tier),
                        (Outcome::Notify(_), "warn") | (Outcome::Deny(_), "block")
                    ),
                    "{cmd} ({mode:?}, {tier}): {result:?}"
                );
                assert_eq!(
                    evaluate(&policies, cmd, Some("eph-task-example"), false, mode),
                    Outcome::Allow,
                    "{cmd}"
                );
            }
        }
    }
    for cmd in [
        "gh pr checks 1",
        "gh run list",
        "watch -n 30 git status",
        // An option or its value must not swallow a shell separator: the gh
        // read after it is a separate one-shot command, not the watched one.
        "watch -t date; gh pr checks 1",
        "watch -t; gh pr checks 1",
        "watch -n 5 date && gh run list",
        "watch -n 5 date | gh run list",
        "watch -n 5 date & gh pr checks 1",
    ] {
        for mode in [Mode::Advise, Mode::Enforce] {
            assert_eq!(
                evaluate(&catalogue("block"), cmd, Some("worker"), false, mode),
                Outcome::Allow,
                "{cmd}"
            );
        }
    }
}

#[test]
fn watch_wrapper_long_flag_run_finishes_promptly() {
    let policies = catalogue("block");
    let cmd = format!("watch {}gh pr checks 1", "-d ".repeat(200));
    let start = std::time::Instant::now();
    assert!(matches!(
        evaluate(&policies, &cmd, Some("worker"), false, Mode::Enforce),
        Outcome::Deny(_)
    ));
    let unrelated = format!("watch {}git status", "-d ".repeat(200));
    assert_eq!(
        evaluate(&policies, &unrelated, Some("worker"), false, Mode::Enforce),
        Outcome::Allow
    );
    assert!(start.elapsed() < std::time::Duration::from_millis(500));
}

#[test]
fn waits_on_status_are_advised_under_warn() {
    for cmd in [
        "gh pr checks 919 -R intigraph/shantytown --watch",
        "timeout 540 gh pr checks 45 --repo intigraph/shuttle --watch --interval 20 | tail",
        "gh run watch 46034676992 --repo intigraph/shantytown --exit-status",
        "until ! gh pr checks 764 2>/dev/null | grep -q pending; do sleep 30; done",
        "for i in $(seq 1 40); do out=$(gh pr checks 284 -R x/y); sleep 45; done",
        "while true; do gh api repos/x/y/commits/abc/check-runs; sleep 60; done",
        "timeout 90 bash -c 'until gh run view 41 --json status | grep -q completed; do sleep 10; done'",
    ] {
        match verdict(cmd, "dearing", false, "warn") {
            Outcome::Notify(m) => assert!(m.contains("governed, not blocking"), "{cmd}: {m}"),
            other => panic!("{cmd}: expected an advisory, got {other:?}"),
        }
    }
}

#[test]
fn block_tier_denies_and_names_the_alternative() {
    match verdict("gh run watch 1 -R x/y", "dearing", false, "block") {
        Outcome::Deny(m) => {
            assert!(m.contains("auto-merge"), "{m}");
            assert!(m.contains("ephemeral job"), "{m}");
        }
        other => panic!("expected a denial, got {other:?}"),
    }
}

#[test]
fn background_status_reads_match_only_in_the_background() {
    let cmd = "sleep 1800; gh pr checks 1267 -R intigraph/quipu";
    assert_eq!(verdict(cmd, "malcolm", false, "warn"), Outcome::Allow);
    match verdict(cmd, "malcolm", true, "warn") {
        Outcome::Notify(m) => assert!(m.contains("as a background task"), "{m}"),
        other => panic!("expected an advisory, got {other:?}"),
    }
}

#[test]
fn one_shot_reads_and_unrelated_loops_are_silent() {
    for cmd in [
        "gh pr view 919 -R intigraph/shantytown --json state",
        "gh pr checks 919 -R intigraph/shantytown",
        "gh pr merge 919 --auto --squash --match-head-commit abc",
        "for p in 555 553; do gh api -X PUT repos/x/y/pulls/$p/update-branch; done",
        "while read l; do echo \"$l\"; sleep 1; done < f",
        "cargo test --lib",
    ] {
        assert_eq!(
            verdict(cmd, "dearing", false, "warn"),
            Outcome::Allow,
            "{cmd}"
        );
    }
}

#[test]
fn ephemeral_jobs_are_exempt() {
    assert_eq!(
        verdict("gh pr checks 1 --watch", "eph-merge-f96053", false, "block"),
        Outcome::Allow
    );
    assert_eq!(
        verdict("gh pr checks 1 --watch", "eph-task-504208", true, "block"),
        Outcome::Allow
    );
}

#[test]
fn heredoc_bodies_are_prose_not_commands() {
    let cmd = "gh pr comment 758 --body-file - <<'EOF'\nI stopped the gh run watch loop.\n\
               while true; do gh pr view 1; sleep 5; done\nEOF\necho done";
    assert_eq!(verdict(cmd, "dearing", false, "block"), Outcome::Allow);
    // An unterminated heredoc is a mis-parse: the whole text is matched.
    let open = "cat <<EOF\nwhile true; do gh pr view 1; sleep 5; done";
    assert!(matches!(
        verdict(open, "dearing", false, "block"),
        Outcome::Deny(_)
    ));
}

#[test]
fn strip_heredocs_handles_dash_and_quotes() {
    assert_eq!(
        strip_heredocs("a <<-\"END\"\n\tbody\n\tEND\nb"),
        "a <<-\"END\"\nb"
    );
    assert_eq!(strip_heredocs("x\ny"), "x\ny");
}

#[test]
fn background_flag_is_read_from_the_payload() {
    assert!(backgrounded(
        r#"{"tool_input":{"command":"x","run_in_background":true}}"#
    ));
    assert!(!backgrounded(r#"{"tool_input":{"command":"x"}}"#));
    assert!(!backgrounded("not json"));
}

#[test]
fn off_mode_never_speaks() {
    assert_eq!(
        evaluate(
            &catalogue("block"),
            "gh run watch 1",
            Some("dearing"),
            false,
            Mode::Off
        ),
        Outcome::Allow
    );
}

#[test]
fn poll_mode_override_is_scoped_and_preserves_exemptions() {
    let policy = crate::policy::PolicyConfig {
        mode: Mode::Advise,
        poll_mode: Some(Mode::Enforce),
        ..Default::default()
    };
    let decide = |tier, cmd, agent| {
        evaluate(
            &catalogue(tier),
            cmd,
            Some(agent),
            false,
            policy.effective_poll_mode(),
        )
    };
    assert!(matches!(
        decide("block", "gh run watch 1", "worker"),
        Outcome::Deny(_)
    ));
    assert!(matches!(
        decide("warn", "gh run watch 1", "worker"),
        Outcome::Notify(_)
    ));
    assert_eq!(
        decide("block", "gh run watch 1", "eph-example"),
        Outcome::Allow
    );
    assert_eq!(decide("block", "gh pr checks 1", "worker"), Outcome::Allow);
    assert!(!crate::constraint::ConstraintClass::Hard.blocks(policy.mode));
    assert_eq!(policy.status_for(None).poll_mode, Some(Mode::Enforce));
}

#[test]
fn unset_poll_mode_preserves_all_ambient_decisions() {
    for mode in [Mode::Off, Mode::Advise, Mode::Enforce] {
        let policy = crate::policy::PolicyConfig {
            mode,
            ..Default::default()
        };
        assert_eq!(policy.effective_poll_mode(), mode);
        assert!(serde_json::to_value(policy.status_for(None))
            .unwrap()
            .get("poll_mode")
            .is_none());
        for tier in ["block", "warn"] {
            assert_eq!(
                evaluate(&catalogue(tier), "gh run watch 1", None, false, mode),
                evaluate(
                    &catalogue(tier),
                    "gh run watch 1",
                    None,
                    false,
                    policy.effective_poll_mode()
                )
            );
        }
    }
}

#[test]
fn verification_is_lazy_shared_and_policy_specific() {
    let mut policies = catalogue("block");
    let run = |p: &[_], cmd, background| {
        evaluate_with(p, cmd, Some("worker"), background, Mode::Enforce, || {
            panic!("unexpected proof")
        })
    };
    assert!(matches!(
        run(&policies, "gh run watch", false),
        Outcome::Deny(_)
    ));
    for p in &mut policies {
        p.exempt_verified_ephemeral = true;
    }
    assert_eq!(run(&policies, "gh run view", false), Outcome::Allow);
    let calls = std::cell::Cell::new(0);
    let verify = || {
        calls.set(calls.get() + 1);
        Ok(())
    };
    assert_eq!(
        evaluate_with(
            &policies,
            "gh run watch",
            Some("worker"),
            true,
            Mode::Enforce,
            verify
        ),
        Outcome::Allow
    );
    assert_eq!(calls.get(), 1);
    policies[0].exempt_verified_ephemeral = false;
    assert!(matches!(
        evaluate_with(
            &policies,
            "gh run watch",
            Some("worker"),
            true,
            Mode::Enforce,
            verify
        ),
        Outcome::Deny(_)
    ));
}
