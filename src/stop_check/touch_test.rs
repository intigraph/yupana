use super::*;
use serde_json::json;

fn repo(dir: &Path, name: &str) -> PathBuf {
    let root = dir.join(name);
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::canonicalize(root).unwrap()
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
    let roots = BTreeSet::from([root.clone()]);
    add(&state, "s-1", &roots, 100).unwrap();
    add(&state, "s-1", &roots, 900).unwrap();
    let known = load(&state, "s-1").unwrap().unwrap();
    assert_eq!(
        known.repositories,
        [Touched {
            root,
            first_ms: 100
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
                let roots = BTreeSet::from([PathBuf::from(format!("/r/{i}"))]);
                add(dir, "s", &roots, 1).unwrap();
            });
        }
    });
    let known = load(dir.path(), "s").unwrap().unwrap();
    assert_eq!(known.repositories.len(), 12);
}

#[test]
fn the_list_is_bounded_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let roots = (0..=MAX_REPOS)
        .map(|i| PathBuf::from(format!("/r/{i}")))
        .collect();
    add(dir.path(), "s", &roots, 1).unwrap();
    let known = load(dir.path(), "s").unwrap().unwrap();
    assert_eq!(known.repositories.len(), MAX_REPOS);
    assert!(known.truncated);
}

#[test]
fn a_damaged_file_is_an_error_and_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(session_path(dir.path(), "s"), "{broken").unwrap();
    let roots = BTreeSet::from([PathBuf::from("/r")]);
    assert!(add(dir.path(), "s", &roots, 1).is_err());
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
    let roots = BTreeSet::new();
    for name in ["old", "live"] {
        add(dir.path(), name, &roots, 1).unwrap();
    }
    let long_ago = SystemTime::now() - MAX_AGE - Duration::from_secs(60);
    for name in ["old", "live"] {
        let path = session_path(dir.path(), name);
        let file = OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(long_ago).unwrap();
    }
    write_report(dir.path(), "live", &json!({})).unwrap();
    add(dir.path(), "new", &roots, 1).unwrap();
    assert!(load(dir.path(), "old").unwrap().is_none());
    assert!(load(dir.path(), "live").unwrap().is_some());
}
