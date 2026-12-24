use super::*;

#[test]
fn quoted_heredoc_marker_does_not_hide_a_real_push() {
    let parsed = parse("echo 'text << EOF'\ngit push origin main");
    assert!(!parsed.incomplete);
    assert_eq!(parsed.commands.len(), 2);
    assert_eq!(parsed.commands[1].words, ["git", "push", "origin", "main"]);
}

#[test]
fn quoted_semicolon_is_data_but_pipeline_commands_are_selected() {
    let parsed = parse("echo 'text; git push origin main' | cat");
    assert!(!parsed.incomplete);
    assert_eq!(parsed.commands.len(), 2);
    assert_eq!(
        parsed.commands[0].words,
        ["echo", "text; git push origin main"]
    );
    assert_eq!(parsed.commands[1].words, ["cat"]);
}

#[test]
fn literal_heredoc_body_is_not_command_position() {
    let parsed = parse("cat <<'EOF'\ngit push origin main\nEOF\ngh pr merge 3");
    assert!(!parsed.incomplete);
    assert_eq!(parsed.commands.len(), 2);
    assert_eq!(parsed.commands[1].words, ["gh", "pr", "merge", "3"]);
}

#[test]
fn quoted_directory_and_assignment_prefix_keep_argument_boundaries() {
    let parsed = parse("cd 'a b' && X=1 git push origin main");
    assert!(!parsed.incomplete);
    assert_eq!(parsed.commands[0].words, ["cd", "a b"]);
    assert_eq!(parsed.commands[1].words, ["git", "push", "origin", "main"]);
}

#[test]
fn subshell_directory_changes_have_a_distinct_scope() {
    let parsed = parse("(cd elsewhere); git push origin main");
    assert!(!parsed.commands[0].scope.is_empty());
    assert!(parsed.commands[1].scope.is_empty());
}

#[test]
fn malformed_input_is_explicitly_incomplete() {
    assert!(parse("echo '").incomplete);
    let parsed = parse("git push origin main; echo '");
    assert!(parsed.incomplete);
    assert_eq!(parsed.commands[0].words, ["git", "push", "origin", "main"]);
}

#[test]
fn expansions_remain_uncertain_but_single_quoted_dollars_are_literal() {
    assert!(parse("git push \"$REMOTE\" main").incomplete);
    assert!(parse("git push \"$(echo origin)\" main").incomplete);
    assert!(!parse("echo '$REMOTE'").incomplete);
}

#[test]
fn a_word_is_a_path_only_when_the_text_says_which() {
    let known = |word: &str| {
        let parsed = parse(&format!("cd {word}"));
        assert_eq!(
            parsed.commands[0].paths.len(),
            parsed.commands[0].words.len()
        );
        parsed.commands[0].paths[1].text(Some("/h"))
    };
    for (word, path) in [
        ("/a", "/a"),
        ("'a b'", "a b"),
        ("a\\ b", "a b"),
        ("\"a b\"/c", "a b/c"),
        ("~", "/h"),
        ("~/a", "/h/a"),
        ("~/\"a b\"/c", "/h/a b/c"),
        ("$HOME", "/h"),
        ("\"${HOME}/a b\"", "/h/a b"),
        ("'~/a'", "~/a"),
        ("'$HOME'", "$HOME"),
        ("'a*b'", "a*b"),
        ("a\\*b", "a*b"),
        ("''", ""),
    ] {
        assert_eq!(known(word).as_deref(), Some(path), "{word}");
    }
    for word in [
        "$X",
        "\"$X/a\"",
        "$HOMES",
        "${HOME%/}",
        "~other/a",
        "a*",
        "a?",
        "[ab]",
        "a{b,c}",
        "$(pwd)",
        "`pwd`",
        "$'a'",
        "~\"/a\"",
    ] {
        assert_eq!(known(word), None, "{word}");
    }
}

#[test]
fn output_redirections_are_effects_in_their_place() {
    let writes = |source: &str| -> Vec<(usize, String)> {
        let text = |what: &EffectKind| match what {
            EffectKind::Write(path) => path.text(None).unwrap_or("?".into()),
            EffectKind::Opaque => "opaque".into(),
        };
        let effects = parse(source).effects;
        effects.iter().map(|e| (e.before, text(&e.what))).collect()
    };
    let at = |before: usize, path: &str| (before, path.to_string());
    for operator in [">", ">>", "&>", "&>>", ">|", ">&", "2>"] {
        assert_eq!(
            writes(&format!("a {operator} f")),
            [at(0, "f")],
            "{operator}"
        );
    }
    assert_eq!(writes("a < f; b 2>&1; c 2>&-; d > >(cat)"), []);
    assert_eq!(writes("a; { b; c; } > f"), [at(1, "f")]);
    assert_eq!(writes("a; cat <<'X' > f && b\n> g\nX"), [at(2, "f")]);
    assert_eq!(writes("a > \"$F\""), [at(0, "?")]);
    // Each belongs to its own command, not to the whole list.
    assert_eq!(writes("a > f && b && c > g"), [at(0, "f"), at(2, "g")]);
    assert_eq!(writes("a && b | c > g; d"), [at(1, "g")]);
    assert_eq!(writes("a && b > f && c > g && d"), [at(1, "f"), at(2, "g")]);
    assert_eq!(writes("a && b <<'X' > f && c\nX"), [at(2, "f")]);
    assert_eq!(writes("a && cat > g <<'X'\nb > h\nX"), [at(1, "g")]);
    // Wrappers change the number of commands, not the place.
    assert_eq!(writes("env -C d a; b > f"), [at(2, "f")]);
    assert_eq!(writes("a; sh -c 'b; c > f'"), [at(2, "f")]);
    assert_eq!(writes("a; sh run.sh; b"), [at(1, "opaque")]);
    assert_eq!(writes("find . 2> f -delete"), [at(0, "f"), at(0, "opaque")]);
}

#[test]
fn a_command_that_may_be_skipped_says_so() {
    let source = "a || b; if c; then d; fi; for x in y; do e; done; f && g";
    let conditional: Vec<bool> = parse(source)
        .commands
        .iter()
        .map(|c| c.conditional)
        .collect();
    assert_eq!(conditional, [false, true, true, true, true, false, false]);
}

#[test]
fn a_long_chain_is_read_whole_and_deep_nesting_does_not_overflow() {
    for part in ["ls && ", "ls || ", "ls > f && "] {
        let parsed = parse(&format!("git push && {}git pull", part.repeat(10_000)));
        assert!(!parsed.incomplete);
        assert_eq!(parsed.commands.len(), 10_002);
        assert_eq!(parsed.commands[0].words, ["git", "push"]);
        assert_eq!(parsed.commands[10_001].words, ["git", "pull"]);
    }
    let deep = parse(&format!(
        "{}ls{}; git push",
        "(".repeat(5000),
        ")".repeat(5000)
    ));
    assert!(deep.incomplete && deep.partial);
    assert_eq!(deep.commands.last().unwrap().words, ["git", "push"]);
}

#[cfg(feature = "quipu")]
#[test]
fn a_redirected_input_and_the_words_after_it_belong_to_the_command() {
    for (source, file, late) in [
        ("load < a.json", Some("a.json"), vec![]),
        ("load --x y < 'a b' | tail -3", Some("a b"), vec![]),
        ("ok && load - < a.json", Some("a.json"), vec![]),
        ("load < a.json --x y", Some("a.json"), vec!["--x", "y"]),
        ("load > log --x y", None, vec!["--x", "y"]),
        ("load 3< a.json 2>&1", None, vec![]),
        ("load < a.json < b.json", Some("b.json"), vec![]),
        ("load - <<'E' --x y\nbody\nE", None, vec!["--x", "y"]),
    ] {
        let parsed = parse(source);
        let command = parsed
            .commands
            .iter()
            .find(|command| command.words[0] == "load")
            .unwrap();
        let input = &command.input;
        let read = input.file.as_ref().and_then(|path| path.text(None));
        assert_eq!(read.as_deref(), file, "{source}");
        let words: Vec<_> = input.late_words.iter().map(|(w, _)| w.as_str()).collect();
        assert_eq!(words, late, "{source}");
    }
    let parsed = parse("load < $FILE --x \"$Y\"");
    let input = &parsed.commands[0].input;
    assert!(!input.file.as_ref().unwrap().is_known());
    assert_eq!(input.late_words[1], ("$Y".to_string(), true));
}
