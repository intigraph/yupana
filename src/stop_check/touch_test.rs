use super::*;
use serde_json::json;

fn repo(dir: &Path, name: &str) -> PathBuf {
    let root = dir.join(name);
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::canonicalize(root).unwrap()
}

/// A call that may write in every one of `roots`.
fn call(roots: impl IntoIterator<Item = PathBuf>, first_ms: u64) -> Call {
    Call {
        roots: roots.into_iter().map(|root| (root, false)).collect(),
        first_ms,
        ..Call::default()
    }
}

#[test]
fn shell_calls_name_their_directory_and_edits_their_path() {
    let cwd = Path::new("/w");
    let of = |tool: &str, args: Value| {
        places(&json!({"tool_name": tool, "tool_input": args}), cwd)
            .map(|found| found.iter().map(|p| p.display().to_string()).collect())
    };
    let some = |paths: &[&str]| Some(paths.iter().map(|p| (*p).to_string()).collect::<Vec<_>>());
    assert_eq!(of("Bash", json!({"command": "ls"})), some(&["/w"]));
    // A call that names its own directory runs there, under either spelling.
    assert_eq!(of("Bash", json!({"workdir": "sub"})), some(&["/w/sub"]));
    assert_eq!(of("Bash", json!({"cwd": "/x"})), some(&["/x"]));
    assert_eq!(of("Bash", json!({"cwd": null})), some(&["/w"]));
    assert_eq!(of("Edit", json!({"file_path": "/x/a"})), some(&["/x/a"]));
    assert_eq!(
        of("NotebookEdit", json!({"notebook_path": "n.ipynb"})),
        some(&["/w/n.ipynb"])
    );
    let patch = "*** Begin Patch\n*** Update File: a.rs\n*** Move to: /y/b.rs\n@@\n\
                 +*** Add File: not-a-header\n*** Delete File: c.rs\n*** End Patch";
    assert_eq!(
        of("apply_patch", json!({"command": patch})),
        some(&["/w/a.rs", "/y/b.rs", "/w/c.rs"])
    );
    assert_eq!(of("Read", json!({"file_path": "/x/a"})), None);
}

#[test]
fn the_top_level_is_found_for_paths_that_do_not_exist_yet() {
    let dir = tempfile::tempdir().unwrap();
    let outer = repo(dir.path(), "outer");
    let inner = repo(&outer, "vendor/inner");
    fs::create_dir_all(outer.join("fake/.git")).unwrap();
    assert_eq!(top_level(&outer.join("fake/x")), Some(outer.clone()));
    assert_eq!(top_level(&outer.join("new/dir/file.rs")), Some(outer));
    assert_eq!(top_level(&inner.join("x")), Some(inner));
    assert_eq!(top_level(&dir.path().join("loose.txt")), None);
}

#[test]
fn the_first_touch_is_kept_and_the_file_is_private() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state/stop-check");
    let root = repo(dir.path(), "r");
    add(&state, "s-1", &call([root.clone()], 100)).unwrap();
    add(&state, "s-1", &call([root.clone()], 900)).unwrap();
    let known = load(&state, "s-1").unwrap().unwrap();
    assert_eq!(
        known.repositories,
        [Touched {
            root,
            first_ms: 100,
            read_only: false,
        }]
    );
    assert!(load(&state, "s-2").unwrap().is_none());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&session_path(&state, "s-1")), 0o600);
        assert_eq!(mode(&state), 0o700);
    }
}

#[test]
fn parallel_calls_do_not_lose_each_others_repositories() {
    let dir = tempfile::tempdir().unwrap();
    std::thread::scope(|scope| {
        for i in 0..12 {
            let dir = dir.path();
            scope.spawn(move || {
                let root = PathBuf::from(format!("/r/{i}"));
                add(dir, "s", &call([root], 1)).unwrap();
            });
        }
    });
    let known = load(dir.path(), "s").unwrap().unwrap();
    assert_eq!(known.repositories.len(), 12);
}

#[test]
fn a_session_does_not_wait_for_another_one() {
    let dir = tempfile::tempdir().unwrap();
    let _held = lock(&side_file(dir.path(), "a", "lock"), Duration::ZERO).unwrap();
    let work = call([PathBuf::from("/r")], 1);
    add_within(dir.path(), "b", &work, Duration::ZERO).unwrap();
    assert!(!load(dir.path(), "b").unwrap().unwrap().missed);
}

#[test]
fn a_call_that_cannot_be_recorded_leaves_a_mark() {
    let dir = tempfile::tempdir().unwrap();
    add(dir.path(), "s", &call([PathBuf::from("/r/1")], 1)).unwrap();
    let held = lock(&side_file(dir.path(), "s", "lock"), Duration::ZERO).unwrap();
    let error = add(dir.path(), "s", &call([PathBuf::from("/r/2")], 1)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    drop(held);
    // A later success does not say what the lost call reached.
    add(dir.path(), "s", &call([PathBuf::from("/r/3")], 1)).unwrap();
    let known = load(dir.path(), "s").unwrap().unwrap();
    assert_eq!((known.repositories.len(), known.missed), (2, true));
}

#[test]
fn the_list_is_bounded_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let roots = (0..=MAX_REPOS).map(|i| PathBuf::from(format!("/r/{i}")));
    add(dir.path(), "s", &call(roots, 1)).unwrap();
    let known = load(dir.path(), "s").unwrap().unwrap();
    assert_eq!(known.repositories.len(), MAX_REPOS);
    assert!(known.truncated);
}

#[test]
fn a_damaged_file_is_an_error_and_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(session_path(dir.path(), "s"), "{broken").unwrap();
    assert!(add(dir.path(), "s", &call([PathBuf::from("/r")], 1)).is_err());
    assert!(load(dir.path(), "s").is_err());
}

#[test]
fn a_session_id_cannot_leave_the_directory() {
    assert_eq!(file_stem("0a1b-2c_3"), "0a1b-2c_3");
    for hostile in ["", "../x", "a/b", "s.report", &"x".repeat(65)] {
        assert!(file_stem(hostile).starts_with("sha256-"), "{hostile}");
    }
    assert_ne!(file_stem("a/b"), file_stem("a.b"));
}

#[test]
fn old_session_files_go_and_live_ones_stay() {
    let dir = tempfile::tempdir().unwrap();
    let nothing = call([], 1);
    for name in ["old", "live"] {
        add(dir.path(), name, &nothing).unwrap();
    }
    let long_ago = SystemTime::now() - MAX_AGE - Duration::from_secs(60);
    for name in ["old", "live"] {
        let path = session_path(dir.path(), name);
        let file = OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(long_ago).unwrap();
    }
    write_report(dir.path(), "live", &json!({})).unwrap();
    add(dir.path(), "new", &nothing).unwrap();
    assert!(load(dir.path(), "old").unwrap().is_none());
    assert!(!side_file(dir.path(), "old", "lock").exists());
    assert!(load(dir.path(), "live").unwrap().is_some());
}

#[test]
fn a_repository_stays_read_only_until_one_call_may_write_there() {
    let dir = tempfile::tempdir().unwrap();
    let root = PathBuf::from("/r");
    let seen = |read_only| Call {
        roots: BTreeMap::from([(root.clone(), read_only)]),
        ..Call::default()
    };
    let read_only = || load(dir.path(), "s").unwrap().unwrap().repositories[0].read_only;
    add(dir.path(), "s", &seen(true)).unwrap();
    assert!(read_only());
    add(dir.path(), "s", &seen(false)).unwrap();
    assert!(!read_only());
    add(dir.path(), "s", &seen(true)).unwrap();
    assert!(!read_only());
}

#[test]
fn a_file_from_before_the_mark_existed_is_not_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let old = r#"{"repositories":[{"root":"/r","first_ms":7}],"truncated":false}"#;
    fs::write(session_path(dir.path(), "s"), old).unwrap();
    let known = load(dir.path(), "s").unwrap().unwrap();
    assert_eq!(
        (known.repositories[0].read_only, known.unresolved_paths),
        (false, 0)
    );
}

#[test]
fn unresolved_paths_add_up_and_one_call_counts_once() {
    let dir = tempfile::tempdir().unwrap();
    let seen = |id: Option<&str>| Call {
        unresolved: 2,
        id: id.map(str::to_string),
        ..Call::default()
    };
    // The hooks before and after a call both report it.
    for id in [Some("a"), Some("b"), Some("a"), Some("b"), None, None] {
        add(dir.path(), "s", &seen(id)).unwrap();
    }
    for i in 0..2 * MAX_COUNTED {
        add(dir.path(), "s", &seen(Some(&format!("n{i}")))).unwrap();
    }
    let known = load(dir.path(), "s").unwrap().unwrap();
    assert_eq!(known.unresolved_paths, 8 + 4 * MAX_COUNTED as u64);
    assert_eq!(known.counted.len(), MAX_COUNTED);
}
