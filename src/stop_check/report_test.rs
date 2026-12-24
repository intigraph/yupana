use super::*;

#[test]
fn a_moved_in_file_with_an_old_timestamp_belongs_to_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f");
    std::fs::write(&path, "x").unwrap();
    let written = now_ms();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    let day = Duration::from_secs(24 * 60 * 60);
    file.set_modified(std::time::SystemTime::now() - 5 * day)
        .unwrap();
    // Setting the time changed the inode just now, exactly as `mv` would.
    #[cfg(unix)]
    assert_eq!(dated(&path, written).0, Since::Session);
    // For a session that starts later it is older, with its content's age.
    let (since, age) = dated(&path, now_ms() + 10_000);
    assert_eq!(since, Since::Older);
    assert_eq!(age.unwrap() / (24 * 60 * 60), 5);
    // A deleted file has no time; that is not evidence of either.
    assert_eq!(
        dated(&dir.path().join("gone"), written),
        (Since::Unknown, None)
    );
}

#[test]
fn an_exemption_that_cannot_be_applied_exempts_nothing_and_says_so() {
    let entry = |glob: &str, reason: &str| Exemption {
        glob: glob.into(),
        reason: reason.into(),
    };
    let mut notes = Vec::new();
    let usable = Exemptions::compile(
        &[
            entry("no-reason/**", " "),
            entry("bad[", "typo"),
            entry("logs/**", "generated"),
        ],
        &mut notes,
    );
    assert_eq!(notes.len(), 2);
    assert_eq!(usable.matching(Path::new("logs/deep/a.txt")), Some(0));
    assert_eq!(usable.matching(Path::new("no-reason/a")), None);
}

#[test]
fn unknown_outranks_clean_and_never_hides_a_refusal() {
    assert!((Verdict::Clean as u8) < Verdict::Unknown as u8);
    assert!((Verdict::Unknown as u8) < Verdict::WouldRefuse as u8);
}

#[test]
fn a_record_with_a_lost_call_is_never_clean() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("s.json"), "{}").unwrap();
    let stop = || {
        let end = Instant::now() + Duration::from_secs(5);
        let report = build(
            &StopCheckConfig::default(),
            Some("s"),
            Some(dir.path()),
            end,
        );
        (report.verdict, report.reason)
    };
    assert_eq!(stop(), (Verdict::Clean, None));
    std::fs::write(dir.path().join("s.missed"), "").unwrap();
    assert_eq!(stop(), (Verdict::Unknown, Some("touch_record_incomplete")));
}
