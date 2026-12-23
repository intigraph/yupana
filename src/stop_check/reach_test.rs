use super::*;

/// `base`, `other` and `a b` with a `sub` directory each, and a `home`.
struct Dirs(tempfile::TempDir);

impl Dirs {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for name in ["base", "other", "a b", "home"] {
            std::fs::create_dir_all(dir.path().join(name).join("sub")).unwrap();
        }
        Self(dir)
    }

    /// Places as `path` or `path (read)`, and the unresolved count. `@` in
    /// the source is the directory that holds them all.
    fn read(&self, source: &str) -> (Vec<String>, u64) {
        let root = &self.0.path().canonicalize().unwrap();
        let text = root.to_str().unwrap();
        let home = format!("{text}/home");
        let reached = read(&source.replace('@', text), &root.join("base"), Some(&home));
        let show = |(path, read_only): (&PathBuf, &bool)| {
            let real = path.canonicalize().unwrap_or_else(|_| path.clone());
            let name = real.strip_prefix(root).unwrap_or(&real).display();
            format!("{name}{}", if *read_only { " (read)" } else { "" })
        };
        (
            reached.places.iter().map(show).collect(),
            reached.unresolved,
        )
    }

    fn check(&self, cases: &[(&str, &[&str], u64)]) {
        for (source, places, unresolved) in cases {
            let places = places.iter().map(|p| (*p).to_string()).collect();
            assert_eq!(self.read(source), (places, *unresolved), "{source}");
        }
    }
}

#[test]
fn directory_changes_are_followed_in_their_own_shell() {
    Dirs::new().check(&[
        ("cd ../other && make", &["base (read)", "other"], 0),
        (
            "cd ../other; cd sub; make",
            &["base (read)", "other (read)", "other/sub"],
            0,
        ),
        ("(cd ../other && make); make", &["base", "other"], 0),
        ("cd ../other | cat; make", &["base", "other (read)"], 0),
        (
            "pushd ../other; make; popd; ls",
            &["base (read)", "other"],
            0,
        ),
        ("cd ../other; cd -; make", &["base", "other (read)"], 0),
        ("cd; make", &["base (read)", "home"], 0),
        (
            "sh -c 'cd ../other; make'; ls",
            &["base (read)", "other"],
            0,
        ),
        ("env -C ../other make", &["base (read)", "other"], 0),
        // The change can fail, so what follows can run where it was.
        ("cd ../missing; make", &["base"], 0),
        (
            "cd ../other || cd '../a b'; make",
            &["a b", "base (read)", "other"],
            0,
        ),
        ("f() { cd ../other; }; f; make", &["base", "other"], 0),
        ("if x; then cd ../other; fi; ls", &["base", "other"], 0),
    ]);
}

#[test]
fn git_options_name_directories() {
    Dirs::new().check(&[
        ("git -C ../other commit", &["base (read)", "other"], 0),
        (
            "git -C .. -C other -C sub add x",
            &["base (read)", "other/sub"],
            0,
        ),
        ("git --work-tree=../other add x", &["base", "other"], 0),
        (
            "git -C ../other --work-tree sub add x",
            &["base (read)", "other", "other/sub"],
            0,
        ),
        ("git -C \"@/a b\" -c x.y=z log", &["a b", "base (read)"], 0),
        ("git -C $W log", &["base (read)"], 1),
        ("git -C @/nowhere commit", &["base (read)"], 0),
    ]);
}

#[test]
fn unknown_directories_are_counted_and_nothing_is_built_on_them() {
    Dirs::new().check(&[
        ("cd $W && make && cd sub && git -C sub add x", &["base"], 3),
        ("cd $W; cd @/other; make", &["base", "other"], 1),
        ("cd @/oth*; cd `pwd`; cd ~nobody/x", &["base"], 3),
        ("pushd +2", &["base"], 1),
        // Only the paths this check takes are counted.
        ("echo $W; cat \"$F\"", &["base (read)"], 0),
    ]);
}

#[test]
fn what_is_not_clear_is_touched() {
    let dirs = Dirs::new();
    for source in [
        "make",
        "$CMD x",
        "bash run.sh",
        "echo ls | sh",
        "git $ARGS",
        "git log --output=x",
        "git branch new",
        "git stash",
        "git -c alias.log=x log",
        "git --git-dir=x log",
        "find . -delete",
        "find . 2>/dev/null -delete",
        "sort -o f f",
        "sed 'w f' f",
        "echo $(make)",
        "ls | xargs sed -i s/a/b/",
        "timeout --odd ls",
        "echo '",
        "echo x > $F",
        "rm -rf x",
        "ls && make",
    ] {
        let (places, _) = dirs.read(source);
        assert!(places.contains(&"base".to_string()), "{source}: {places:?}");
    }
    for source in [
        "ls",
        "cat x | head",
        "git status --short",
        "git --no-pager log -3 | cat",
        "git branch --show-current",
        "git worktree list",
        "find . -name '*.rs'",
        "sed -n '1,40p' x",
        "rg -n $X src",
        "timeout 5 git diff",
        "ls | xargs grep x",
        "",
    ] {
        assert_eq!(dirs.read(source).0, ["base (read)"], "{source}");
    }
}

#[test]
fn written_files_count_where_they_are_and_not_where_the_command_runs() {
    let dirs = Dirs::new();
    let new = ["base (read)", "other/new"];
    for source in [
        "echo x > @/other/new",
        "echo x >> \"@/other/new\"",
        "cat <<'X' > @/other/new\ncd @/home\nX",
        "{ ls; pwd; } &> @/other/new",
        "echo x | tee -a @/other/new",
        "sed -i s/a/b/ @/other/new",
        "sed -i.bak -e s/a/b/ -e s/c/d/ @/other/new",
        "sed -Ei '' s/a/b/ @/other/new",
        "cp -r x y @/other/new",
        "install -Dm 644 x @/other/new",
        "install -m644 -t @/other/new x y",
        "cp --target-directory=@/other/new x",
    ] {
        let expected = (new.map(str::to_string).to_vec(), 0);
        assert_eq!(dirs.read(source), expected, "{source}");
    }
    dirs.check(&[
        (
            "mv @/home/x @/other/",
            &["base (read)", "home/x", "other"],
            0,
        ),
        (
            "tee @/other/one @/home/two",
            &["base (read)", "home/two", "other/one"],
            0,
        ),
        ("echo x > @/missing/new", &["base (read)"], 0),
        ("cp x $D/", &["base"], 1),
        (
            "cd ../other > log && ls > log",
            &["base (read)", "base/log", "other (read)", "other/log"],
            0,
        ),
    ]);
}
