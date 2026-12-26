use super::*;

const STATUS: &str = r"gh\s+(pr\s+(view|checks|status)|run\s+(view|list|watch)|api\s+(-\S+\s+)*\S*(pulls|actions/runs|check-runs|check-suites|statuses|graphql))";

pub(crate) fn row(overrides: &[(&str, &str)]) -> serde_json::Value {
    let mut row = serde_json::json!({
        "policy":{"value":"http://example/policy_no_status_poll_loop"},
        "label":{"value":"no GitHub status poll loop"},
        "pattern":{"value": r"\b(while|until)\b"},
        "matchType":{"value":"must-match"},
        "effect":{"value":"deny"},
        "constraintClass":{"value":"hard"},
        "verificationPoint":{"value":"PAG"}
    });
    for (k, v) in overrides {
        row[*k] = serde_json::json!({ "value": v });
    }
    row
}

pub(crate) fn body(rows: &[serde_json::Value]) -> String {
    serde_json::json!({"results":{"bindings":rows}}).to_string()
}

/// The loop policy as three rows: one per predicate, exemption on each.
pub(crate) fn loop_rows() -> Vec<serde_json::Value> {
    [r"\b(while|until)\b", STATUS, r"\bsleep\s"]
        .iter()
        .map(|p| row(&[("pattern", p), ("exempt", "eph-")]))
        .collect()
}

#[test]
fn folds_predicates_and_exemptions_into_one_policy() {
    let policies = decode_poll_policies(&body(&loop_rows())).unwrap();
    assert_eq!(policies.len(), 1);
    let p = &policies[0];
    assert_eq!(p.command_regexes.len(), 3);
    assert_eq!(p.exempt_agent_prefixes, vec!["eph-".to_string()]);
    assert!(!p.background_only);
    assert!(p.matches("until ! gh pr checks 764 | grep -q pending; do sleep 30; done"));
    assert!(p.matches("while true; do gh run view 1 --json status; sleep 60; done"));
    // Every predicate must hold: a loop with no status read, or no sleep.
    assert!(!p.matches("while read l; do echo $l; done < f"));
    assert!(!p.matches("until gh pr view 1 --json state | grep -q MERGED; do :; done"));
    assert!(!p.matches("gh pr view 919 --json state"));
}

#[test]
fn applies_respects_exemptions_and_background_only() {
    let p = decode_poll_policies(&body(&loop_rows())).unwrap().remove(0);
    assert!(p.applies(Some("dearing"), false));
    assert!(p.applies(None, false));
    assert!(!p.applies(Some("eph-task-504208"), false));
    let bg = decode_poll_policies(&body(&[row(&[
        ("pattern", STATUS),
        ("backgroundOnly", "true"),
    ])]))
    .unwrap()
    .remove(0);
    assert!(bg.background_only);
    assert!(!bg.applies(Some("dearing"), false));
    assert!(bg.applies(Some("dearing"), true));
}

#[test]
fn tier_and_mode_decide_blocking() {
    let p = decode_poll_policies(&body(&[row(&[])])).unwrap().remove(0);
    assert!(p.blocks(Mode::Enforce));
    assert!(!p.blocks(Mode::Advise));
    assert!(!p.blocks(Mode::Off));
    let warn = decode_poll_policies(&body(&[row(&[("tier", "warn")])]))
        .unwrap()
        .remove(0);
    assert!(!warn.blocks(Mode::Enforce), "warn never blocks");
    let block = decode_poll_policies(&body(&[row(&[("tier", "block")])]))
        .unwrap()
        .remove(0);
    assert!(block.blocks(Mode::Advise), "block enforces under advise");
    assert!(!block.blocks(Mode::Off), "off stays off");
}

#[test]
fn refuses_malformed_policies() {
    for (key, value) in [
        ("pattern", "(unclosed"),
        ("matchType", "must-not-match"),
        ("backgroundOnly", "yes"),
        ("exempt", "  "),
        ("constraintClass", "sometimes"),
        ("verificationPoint", "CI"),
        ("tier", "loud"),
    ] {
        assert!(
            decode_poll_policies(&body(&[row(&[(key, value)])])).is_err(),
            "{key}={value} must be refused"
        );
    }
    let mut missing = row(&[]);
    missing.as_object_mut().unwrap().remove("effect");
    assert!(decode_poll_policies(&body(&[missing])).is_err());
}

#[test]
fn conflicting_scalars_across_rows_are_refused() {
    let rows = vec![row(&[]), row(&[("effect", "warn")])];
    assert!(decode_poll_policies(&body(&rows)).is_err());
}

#[test]
fn an_empty_catalogue_is_empty() {
    assert!(decode_poll_policies(&body(&[])).unwrap().is_empty());
}

#[test]
fn verification_requires_explicit_consistent_opt_in() {
    let key = "exemptVerifiedEphemeral";
    let yes = row(&[(key, "true")]);
    let no = row(&[(key, "false")]);
    assert!(decode_poll_policies(&body(&[yes, no])).is_err());
    assert!(decode_poll_policies(&body(&[row(&[(key, "yes")])])).is_err());
    let legacy = decode_poll_policies(&body(&[row(&[])])).unwrap().remove(0);
    assert!(!legacy.exempt_verified_ephemeral);
    assert!(legacy.applies(Some("eph-task-example"), false));
    let mut cached = serde_json::to_value(&legacy).unwrap();
    cached
        .as_object_mut()
        .unwrap()
        .remove("exempt_verified_ephemeral");
    assert_eq!(
        serde_json::from_value::<PollPolicy>(cached).unwrap(),
        legacy
    );
}
