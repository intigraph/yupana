use super::*;

#[test]
fn compound_records_keep_each_known_segment_and_unknown_sibling() {
    let rows = resolve_records("cd project && gh pr merge 17 --repo owner/project; mystery | systemctl restart worker.service");
    assert_eq!(rows.len(), 4);
    assert!(!rows[0].is_known());
    assert_eq!(rows[1].args.as_ref().unwrap()["pr"], "17");
    assert!(!rows[2].is_known());
    assert_eq!(rows[3].args.as_ref().unwrap()["service"], "worker");
    // Enforcement still abstains on compounds.
    assert!(!crate::action::resolve("cd project && gh pr merge 17").is_known());
}

#[test]
fn prose_heredocs_and_dynamic_arguments_are_not_resolved_targets() {
    for command in [
        "deploy() { gh pr merge 17 --repo owner/project; }",
        "echo 'gh pr merge 17 --repo owner/project'",
        "cat <<'EOF'\ngh pr merge 17 --repo owner/project\nEOF",
        "gh pr merge $NUMBER --repo owner/project",
    ] {
        assert!(resolve_records(command)
            .iter()
            .all(|action| !action.is_known()));
    }
}

#[test]
fn structured_arguments_exclude_body_and_credentials() {
    let rows = resolve_records("gh pr comment 17 --repo owner/project --body 'private text'; gh api repos/owner/project/pulls/18/merge -X PUT -H 'Authorization: secret'");
    assert_eq!(rows[0].args.as_ref().unwrap()["repo"], "owner/project");
    assert_eq!(rows[1].args.as_ref().unwrap()["pr"], "18");
    let encoded = format!("{rows:?}");
    assert!(!encoded.contains("private text"));
    assert!(!encoded.contains("secret"));
    let rows = resolve_records("gh api 'repos/owner/project?token=private-query' -X PATCH");
    assert_eq!(rows[0].args.as_ref().unwrap()["repo"], "owner/project");
    assert!(!format!("{rows:?}").contains("private-query"));
    let rows = resolve_records(
        "gh pr merge https://forge.example/foreign/project/pull/23?token=private-query",
    );
    assert_eq!(rows[0].args.as_ref().unwrap()["repo"], "foreign/project");
    assert_eq!(rows[0].args.as_ref().unwrap()["pr"], "23");
    assert!(!format!("{rows:?}").contains("private-query"));
}

#[test]
fn global_options_and_option_values_do_not_become_operands() {
    let rows = resolve_records("gh --repo owner/project pr close 19 --body '--repo hidden/secret'; sd --quipu https://store.example --graph urn:project update issue-7 --notes 'private text'");
    assert_eq!(rows[0].args.as_ref().unwrap()["repo"], "owner/project");
    assert_eq!(rows[0].args.as_ref().unwrap()["pr"], "19");
    assert_eq!(rows[1].args.as_ref().unwrap()["item"], "issue-7");
    assert_eq!(rows[1].target_class, TargetClass::Item);
    assert!(!format!("{rows:?}").contains("hidden/secret"));
    assert!(!format!("{rows:?}").contains("private text"));
    let api = resolve_records(
        "gh api --method PUT repos/owner/project/pulls/20/merge -H 'X-Test: private'",
    );
    assert_eq!(api[0].args.as_ref().unwrap()["pr"], "20");
}

#[test]
fn ssh_option_values_do_not_masquerade_as_the_destination() {
    let rows = resolve_records("ssh -o ProxyCommand=hidden -p 2200 -i key worker uname");
    assert_eq!(rows[0].args.as_ref().unwrap()["host"], "worker");
    assert!(!format!("{rows:?}").contains("hidden"));
}

#[test]
fn existing_non_landing_git_observations_are_preserved() {
    for verb in ["clone", "pull", "fetch"] {
        let rows = resolve_records(&format!(
            "git {verb} https://forge.example/owner/project.git"
        ));
        assert_eq!(
            rows[0].target.as_deref(),
            Some(if verb == "clone" {
                "project"
            } else {
                "owner/project"
            })
        );
        assert_eq!(rows[0].verb.as_deref(), Some(verb));
    }
}

#[test]
fn quipu_http_records_only_the_graph_and_endpoint() {
    let endpoint = Some("https://store.example");
    assert!(mutations::http(
        "http",
        &[
            "--json",
            "GET",
            "https://store.example/update",
            "graph=urn:graph:one"
        ],
        endpoint
    )
    .is_none());
    let implicit = mutations::http(
        "http",
        &[
            "--json",
            "https://store.example/update",
            "graph=urn:graph:one",
        ],
        endpoint,
    )
    .unwrap();
    assert_eq!(implicit.target.as_deref(), Some("urn:graph:one"));
    assert_eq!(implicit.verb.as_deref(), Some("post"));
    let words = [
        "-H",
        "Authorization: private",
        "--json",
        r#"{"graph":"urn:graph:one","secret":"private payload"}"#,
        "https://store.example/update",
    ];
    let row = mutations::http("curl", &words, Some("https://store.example")).unwrap();
    assert_eq!(row.target.as_deref(), Some("urn:graph:one"));
    assert!(!format!("{row:?}").contains("private"));
    assert!(mutations::http("curl", &words, Some("https://foreign.example")).is_none());
    assert!(mutations::http(
        "curl",
        &["-X", "GET", "--json", "{}", "https://store.example/update"],
        Some("https://store.example")
    )
    .is_none());
}

#[test]
fn literal_cd_resolves_the_named_remote_without_leaking_from_a_subshell() {
    let temp = tempfile::tempdir().unwrap();
    for repo in ["outer", "inner"] {
        let root = temp.path().join(repo);
        std::fs::create_dir(&root).unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(&root)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args([
                "remote",
                "add",
                "origin",
                &format!("https://forge.example/owner/{repo}.git")
            ])
            .status()
            .unwrap()
            .success());
    }
    let rows = resolve_records_at(
        "cd outer && (cd ../inner && git push origin topic:main); git push origin topic",
        temp.path(),
    );
    let pushes: Vec<_> = rows
        .iter()
        .filter(|row| row.verb.as_deref() == Some("push"))
        .collect();
    assert_eq!(pushes[0].args.as_ref().unwrap()["repo"], "owner/inner");
    assert_eq!(pushes[0].args.as_ref().unwrap()["git_ref"], "main");
    assert!(!pushes[1].is_known());
    assert_eq!(pushes[1].args.as_ref().unwrap()["git_ref"], "topic");
    let rows = resolve_records_at("git -C inner push origin topic:release", temp.path());
    assert_eq!(rows[0].args.as_ref().unwrap()["repo"], "owner/inner");
    assert_eq!(rows[0].args.as_ref().unwrap()["git_ref"], "release");
}

#[test]
fn conditional_cd_tracks_success_failure_and_unknown_joins() {
    let temp = tempfile::tempdir().unwrap();
    for repo in ["root", "root/outer", "root/inner"] {
        let path = temp.path().join(repo);
        std::fs::create_dir_all(&path).unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(&path)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .arg("-C")
            .arg(&path)
            .args([
                "remote",
                "add",
                "origin",
                &format!(
                    "https://forge.example/owner/{}.git",
                    repo.rsplit('/').next().unwrap()
                )
            ])
            .status()
            .unwrap()
            .success());
    }
    let root = temp.path().join("root");
    for (command, expected) in [
        ("cd /nonexistent || gh pr close 17", Some("root")),
        ("cd outer && git push origin main", Some("owner/outer")),
        ("cd outer || cd inner; git push origin main", None),
        ("cd outer && cd inner; git push origin main", None),
        (
            "if test -d outer; then cd outer; fi; git push origin main",
            None,
        ),
        ("(cd outer); git push origin main", Some("owner/root")),
        ("cd outer | cat; git push origin main", Some("owner/root")),
    ] {
        let rows = resolve_records_at(command, &root);
        let action = rows.last().unwrap();
        assert_eq!(
            action
                .args
                .as_ref()
                .and_then(|args| args.get("repo"))
                .map(String::as_str),
            expected,
            "{command}"
        );
    }
    let rows = resolve_records_at(
        "cd outer || cd inner; gh pr close 17 --repo explicit/project",
        &root,
    );
    assert_eq!(
        rows.last().unwrap().args.as_ref().unwrap()["repo"],
        "explicit/project"
    );
}

#[test]
fn method_aliases_obey_last_occurrence_in_either_order() {
    for (first, last) in [("-X", "--request"), ("--request", "-X")] {
        for (earlier, final_method) in [("POST", "GET"), ("GET", "POST")] {
            let words = [
                first,
                earlier,
                last,
                final_method,
                "https://store.example/update",
            ];
            let action = mutations::http("curl", &words, Some("https://store.example"));
            assert_eq!(action.is_some(), final_method == "POST", "{words:?}");
        }
    }
    for (first, last) in [("-X", "--method"), ("--method", "-X")] {
        for (earlier, final_method) in [("POST", "GET"), ("GET", "POST")] {
            let command =
                format!("gh api repos/owner/project/pulls {first} {earlier} {last} {final_method}");
            assert_eq!(
                resolve_records(&command)[0].is_known(),
                final_method == "POST",
                "{command}"
            );
        }
    }
}

#[test]
fn git_transport_remote_names_are_never_repository_names() {
    let root = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        assert!(std::process::Command::new("git")
            .arg("-C")
            .arg(root.path())
            .args(args)
            .status()
            .unwrap()
            .success());
    };
    git(&["init", "-q"]);
    git(&[
        "remote",
        "add",
        "origin",
        "https://forge.example/team/project.git",
    ]);
    git(&[
        "remote",
        "add",
        "upstream",
        "git@forge.example:other/source.git",
    ]);
    git(&[
        "remote",
        "set-url",
        "--push",
        "origin",
        "git@forge.example:fork/project.git",
    ]);
    for (verb, remote, expected) in [
        ("push", "origin", Some("fork/project")),
        ("pull", "origin", Some("team/project")),
        ("fetch", "upstream", Some("other/source")),
        ("fetch", "missing", None),
        ("pull", "missing", None),
        ("push", "missing", None),
        (
            "fetch",
            "https://forge.example/direct/repo.git",
            Some("direct/repo"),
        ),
    ] {
        let command = format!("git {verb} {remote} HEAD");
        let rows = resolve_records_at(&command, root.path());
        assert_eq!(rows[0].target.as_deref(), expected, "{command}");
        assert_eq!(
            rows[0].target_class,
            if expected.is_some() {
                TargetClass::Repo
            } else {
                TargetClass::Unknown
            }
        );
        assert_eq!(
            rows[0]
                .args
                .as_ref()
                .and_then(|args| args.get("repo"))
                .map(String::as_str),
            expected
        );
    }
    for verb in ["push", "pull", "fetch"] {
        assert!(!crate::action::resolve(&format!("git {verb} origin HEAD")).is_known());
        let rows = resolve_records_at(&format!("git -C . {verb} upstream HEAD"), root.path());
        assert_eq!(rows[0].target.as_deref(), Some("other/source"));
    }
}
