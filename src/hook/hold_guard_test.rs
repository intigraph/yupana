use super::*;
use crate::policy::Mode;
use crate::project_hold::HoldPolicy;

const SERIES: &str = "aegis_quiet_time_hold_active{effect=\"no-heavy-builds\"}";

fn policy() -> HoldPolicy {
    HoldPolicy {
        id: "http://example/policy_media_build_hold".into(),
        label: "media build hold".into(),
        command_regex: "(^|[;&|[:space:]])(cargo[[:space:]]+(build|test|clippy)|just[[:space:]]+(build|test|lint|check))".into(),
        series: SERIES.into(),
        signal_path: "/var/lib/node_exporter/textfile/gaming.prom".into(),
        max_age_secs: 300,
        retry: Some("retry after media stops plus lift_delay (`st fleet hold all --status` exits 0)".into()),
        effect: "deny".into(),
        tier: None,
        class: crate::constraint::ConstraintClass::Hard,
        verification_point: crate::constraint::VerificationPoint::Pag,
        rationale: None,
    }
}

fn textfile(builds: u8) -> String {
    format!(
        "# TYPE aegis_quiet_time_hold_active gauge\n\
         aegis_quiet_time_hold_active{{effect=\"full\"}} 0\n\
         aegis_quiet_time_hold_active{{effect=\"no-heavy-builds\"}} {builds}\n"
    )
}

#[test]
fn media_playing_refuses_cargo_build_naming_the_hold() {
    let got = evaluate(&[policy()], "cargo build", |_| Signal::Held, Mode::Enforce);
    match got {
        Outcome::Deny(m) => {
            assert!(m.contains("media build hold"), "{m}");
            assert!(m.contains(SERIES), "{m}");
            assert!(m.contains("lift_delay"), "names when to retry: {m}");
        }
        other => panic!("expected deny, got {other:?}"),
    }
}

#[test]
fn light_work_is_never_touched_by_a_hold() {
    for cmd in [
        "git push origin HEAD",
        "st agent spawn --report",
        "cargo fmt",
        "ls",
    ] {
        assert_eq!(
            evaluate(&[policy()], cmd, |_| Signal::Held, Mode::Enforce),
            Outcome::Allow,
            "{cmd}"
        );
    }
}

#[test]
fn media_stopped_allows_builds() {
    assert_eq!(
        evaluate(&[policy()], "just test", |_| Signal::Clear, Mode::Enforce),
        Outcome::Allow
    );
}

#[test]
fn unknown_signal_fails_closed() {
    let unknown = |_: &HoldPolicy| Signal::Unknown("cannot read".into());
    assert!(matches!(
        evaluate(&[policy()], "cargo clippy", unknown, Mode::Enforce),
        Outcome::Deny(m) if m.contains("UNKNOWN")
    ));
}

#[test]
fn advise_reports_without_refusing() {
    assert!(matches!(
        evaluate(&[policy()], "cargo test", |_| Signal::Held, Mode::Advise),
        Outcome::Notify(_)
    ));
}

#[test]
fn reads_the_exact_series_not_the_full_hold() {
    assert_eq!(read_signal(&textfile(1), SERIES, 5, 300), Signal::Held);
    assert_eq!(read_signal(&textfile(0), SERIES, 5, 300), Signal::Clear);
}

#[test]
fn stale_missing_or_garbled_signal_is_unknown() {
    assert!(matches!(
        read_signal(&textfile(0), SERIES, 301, 300),
        Signal::Unknown(_)
    ));
    // A pre-effect fleet writes only the unlabelled gauge: not a reading.
    let legacy = "aegis_quiet_time_hold_active 0\n";
    assert!(matches!(
        read_signal(legacy, SERIES, 5, 300),
        Signal::Unknown(_)
    ));
    let garbled = format!("{SERIES} 0.5\n");
    assert!(matches!(
        read_signal(&garbled, SERIES, 5, 300),
        Signal::Unknown(_)
    ));
}

#[test]
fn routing_superset_covers_declared_heavy_commands() {
    assert!(might_be_heavy_build("nice cargo build"));
    assert!(might_be_heavy_build("just test"));
    assert!(!might_be_heavy_build("git status"));
    assert!(!might_be_heavy_build("echo cargo_notes"));
}

#[test]
fn block_tier_refuses_in_advise_only_while_held_or_unknown() {
    let mut p = policy();
    p.tier = Some(crate::textrules::TextTier::Block);
    let policies = [p];
    for signal in [Signal::Held, Signal::Unknown("unreadable".into())] {
        assert!(matches!(
            evaluate(&policies, "cargo build", |_| signal.clone(), Mode::Advise),
            Outcome::Deny(m) if m.contains("media build hold")
        ));
    }
    assert_eq!(
        evaluate(&policies, "cargo build", |_| Signal::Clear, Mode::Advise),
        Outcome::Allow
    );
    assert_eq!(
        evaluate(&policies, "st agent spawn", |_| Signal::Held, Mode::Advise),
        Outcome::Allow
    );
}

#[test]
fn prose_and_inert_shell_data_do_not_select_a_hold() {
    for command in [
        r#"st inbox -d harding 'cargo build was refused; just test next'"#,
        r#"sd comments add item --body "cargo build""#,
        "st work item comment item --file /tmp/cargo-build.txt",
        r#"printf '%s\\n' 'cargo build | just test'"#,
        "cat <<'EOF'\ncargo build\njust test\nEOF",
        "cat <<EOF\ncargo build\nEOF",
        "# cargo build\necho done",
        "build_later() { cargo build; }",
        r#"just echo 'cargo build'"#,
        r#"cargo 'build --release'"#,
        "command -v cargo",
    ] {
        assert_eq!(
            evaluate(
                &[policy()],
                command,
                |_| panic!("inert input read signal: {command}"),
                Mode::Enforce
            ),
            Outcome::Allow,
            "{command}"
        );
        assert!(
            !might_be_heavy_build(command)
                || command.starts_with("just ")
                || command.starts_with("cargo "),
            "{command}"
        );
    }
}

#[test]
fn executable_segments_and_literal_wrappers_still_select_a_hold() {
    for command in [
        "cargo build",
        "cd /tmp && cargo test",
        "printf hi | cargo build",
        "echo done; just check",
        "echo done\ncargo clippy",
        "CARGO_BUILD_JOBS=1 /usr/bin/cargo build",
        "env RUST_BACKTRACE=1 cargo test",
        "sudo -u builder cargo build",
        "timeout 30s cargo build",
        "nice -n 10 cargo build",
        "bash -lc 'cargo build'",
        "eval 'cargo build'",
        r#"echo "$(cargo build)""#,
        "cat <<EOF\n$(cargo build)\nEOF",
        "echo <(cargo build)",
        r#"'cargo' 'build'"#,
        "cat <<'EOF'\ncargo build is prose\nEOF\ncargo test",
    ] {
        assert!(might_be_heavy_build(command), "{command}");
        assert!(
            matches!(
                evaluate(&[policy()], command, |_| Signal::Held, Mode::Enforce),
                Outcome::Deny(_)
            ),
            "{command}"
        );
    }
}
