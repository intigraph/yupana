use super::*;

fn parse(records: &[&str]) -> State {
    parse_status(records.join("\0").as_bytes()).unwrap()
}

#[test]
fn every_record_shape_yields_its_own_path() {
    let state = parse(&[
        "# branch.oid abc",
        "# branch.head main",
        "# branch.upstream origin/main",
        "# branch.ab +0 -0",
        "1 .M N... 100644 100644 100644 h1 h2 a dir/a file.rs",
        "1 A. N... 000000 100644 100644 h1 h2 added.rs",
        "2 R. N... 100644 100644 100644 h1 h2 R100 new name.rs",
        "old name.rs",
        "u UU N... 100644 100644 100644 100644 h1 h2 h3 both.rs",
        "? new file.txt",
    ]);
    let seen: Vec<_> = state
        .entries
        .iter()
        .map(|e| (e.path.to_str().unwrap(), e.staged, e.modified, e.untracked))
        .collect();
    assert_eq!(
        seen,
        [
            ("a dir/a file.rs", false, true, false),
            ("added.rs", true, false, false),
            ("new name.rs", true, false, false),
            ("both.rs", true, true, false),
            ("new file.txt", false, false, true),
        ]
    );
    assert_eq!(state.upstream, Upstream::Tracked);
}

#[test]
fn each_head_state_has_its_own_answer() {
    let of = |records: &[&str]| parse(records).upstream;
    let (oid, main) = ("# branch.oid abc", "# branch.head main");
    assert_eq!(of(&[oid, main]), Upstream::Unset);
    assert_eq!(
        of(&[oid, main, "# branch.upstream origin/main"]),
        Upstream::Gone
    );
    assert_eq!(of(&[oid, "# branch.head (detached)"]), Upstream::Detached);
    assert_eq!(of(&["# branch.oid (initial)", main]), Upstream::Unborn);
}

#[test]
fn an_answer_that_is_not_understood_is_a_failure() {
    for text in ["", "garbage", "# branch.oid abc\0# branch.head m\x001 .M"] {
        let failure = parse_status(text.as_bytes()).unwrap_err();
        assert_eq!(failure.reason, "git_unparseable", "{text:?}");
    }
}
