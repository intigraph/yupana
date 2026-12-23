use super::*;
use serde_json::json;
use std::fs;

fn policy() -> HookAdvice {
    HookAdvice {
        id: "urn:test".into(),
        retry: None,
    }
}

fn check_case(root: &Path, input: &HookInput, cmd: Option<&str>, fires: bool) {
    let run = |policies: &[HookAdvice], mode| evaluate(policies, mode, input, root, cmd);
    for mode in [Mode::Advise, Mode::Enforce] {
        assert_eq!(run(&[], mode), Outcome::Allow);
        let result = run(&[policy()], mode);
        if fires {
            assert!(
                matches!(result,Outcome::Notify(ref s) if s.contains(DEFAULT)),
                "{input:?} {cmd:?} {result:?}"
            );
        } else {
            assert_eq!(result, Outcome::Allow, "{input:?} {cmd:?}");
        }
    }
    assert_eq!(run(&[policy()], Mode::Off), Outcome::Allow);
}

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join(".claude/hooks")).unwrap();
    fs::write(root.join(".claude/hooks/run.sh"), "echo old\n").unwrap();
    fs::write(root.join(".claude/settings.json"),r#"{"hooks":{"PreToolUse":[{"hooks":[{"command":"old"},{"command":"keep"}]}]},"env":{"x":"one"}}"#).unwrap();
    dir
}

#[test]
fn compare_hook_entries() {
    let dir = fixture();
    for (tool, file, text, fires) in [
        (
            "Write",
            ".claude/settings.local.json",
            r#"{"hooks":{"Stop":["run"]}}"#,
            true,
        ),
        (
            "Write",
            ".codex/hooks.json",
            r#"{"hooks":{"Stop":["run"]}}"#,
            true,
        ),
        ("Write", ".codex/config.toml", "[hooks]\nStop=['run']", true),
        (
            "Write",
            ".gemini/settings.json",
            r#"{"hooks":{"BeforeTool":["run"]}}"#,
            true,
        ),
        (
            "Write",
            ".claude/settings.json",
            r#"{"hooks":{"PreToolUse":[{"hooks":[{"command":"keep"}]}]}}"#,
            false,
        ),
        ("Write", ".claude/settings.json", r#"{"hooks":{}}"#, false),
        (
            "Write",
            ".claude/settings.json",
            r#"{"permissions":["hooks"]}"#,
            false,
        ),
        (
            "Write",
            ".claude/settings.json",
            r#"{"hooks":bogus}"#,
            false,
        ),
        ("Write", ".claude/hooks/run.sh", "echo new", true),
        ("Write", ".claude/hooks/run.sh", "echo old\n", false),
        ("Read", ".claude/hooks/run.sh", "echo new", false),
        ("Write", "hooks/pre-tool-use.py", "print(1)", true),
        ("Write", "src/hooks/useState.ts", "function f() {}", false),
        ("Write", "hooks/build.py", "print(1)", false),
        ("Write", ".git/hooks/pre-tool-use", "echo new", false),
        ("Write", ".githooks/pre-commit", "echo new", false),
        ("Write", ".pre-commit-config.yaml", "hooks: []", false),
    ] {
        let input = HookInput::parse(
            &json!({"tool_name":tool,"tool_input":{"file_path":file,"content":text}}).to_string(),
        )
        .unwrap();
        check_case(dir.path(), &input, None, fires);
    }
    for (old, new, fires) in [
        ("old", "new", true),
        ("one", "two", false),
        (r#""env""#, r#""permissions""#, false),
    ] {
        let input=HookInput::parse(&json!({"tool_name":"Edit","tool_input":{"file_path":".claude/settings.json","old_string":old,"new_string":new}}).to_string()).unwrap();
        check_case(dir.path(), &input, None, fires);
    }
}

#[test]
fn bash_writes_and_reads() {
    let dir = fixture();
    fs::write(dir.path().join("source"), r#"{"hooks":{"Stop":["run"]}}"#).unwrap();
    for cmd in [
        "echo new > .claude/hooks/run.sh",
        "printf '%s' 'echo hi' | tee .claude/hooks/new.sh",
        "cp source .claude/hooks/run.sh",
        "mv source hooks/post_tool_use.sh",
        "sed -i 's/old/new/' .claude/hooks/run.sh",
        "cat <<'EOF' > .claude/hooks/new.sh\necho hello\nEOF",
        "cat > .claude/settings.json <<'EOF'\n{\"hooks\":{\"Stop\":[\"x\"]}}\nEOF",
        "cat <<EOF > .codex/hooks.json\n{\"hooks\":{\"Stop\":[\"x\"]}}\nEOF",
        "echo '{\"hooks\":{\"Stop\":[\"x\"]}}' | tee .claude/settings.json",
        "cp source .claude/settings.json",
        "mv source .codex/hooks.json",
        "sed -i 's/old/new/' .claude/settings.json",
    ] {
        check_case(dir.path(), &HookInput::default(), Some(cmd), true);
    }
    for cmd in [
        "cat .claude/hooks/run.sh",
        "cat < .claude/hooks/run.sh",
        "rm .claude/hooks/run.sh",
        "echo 'echo hi > .claude/hooks/run.sh'",
        "cat <<EOF\necho hi > .claude/hooks/run.sh\nEOF",
        "cp .claude/hooks/run.sh backup",
        "mv .claude/hooks/run.sh backup",
        "echo '{}' > .claude/settings.json",
        "echo '{' > .claude/settings.json",
        "sed -i 's/one/two/' .claude/settings.json",
        "echo foo > src/hooks/useBar.ts",
        "tee .git/hooks/pre-commit",
    ] {
        check_case(dir.path(), &HookInput::default(), Some(cmd), false);
    }
}

#[test]
fn native_patch_and_per_path_notice() {
    let dir = fixture();
    let root = dir.path();
    let patch="*** Begin Patch\n*** Add File: .codex/hooks.json\n+{\"hooks\":{\"Stop\":[\"x\"]}}\n*** Update File: .claude/hooks/run.sh\n@@\n-echo old\n+echo new\n*** Delete File: .claude/settings.json\n*** End Patch";
    let payload = json!({"tool_name":"apply_patch","tool_input":{"command":patch}});
    let inputs = super::super::codex_patch::inputs(&payload, root).unwrap();
    assert_eq!(inputs.len(), 3);
    let session = super::super::unique_test_session("hook-author");
    for (index, raw) in inputs.iter().enumerate() {
        let mut input = HookInput::parse(raw).unwrap();
        check_case(root, &input, None, index < 2);
        if index < 2 {
            input.session_id = Some(session.clone());
            let run = || {
                evaluate(
                    &[HookAdvice {
                        retry: Some("custom".into()),
                        ..policy()
                    }],
                    Mode::Enforce,
                    &input,
                    root,
                    None,
                )
            };
            assert!(matches!(run(),Outcome::Notify(s) if s.ends_with("custom")));
            assert_eq!(run(), Outcome::Allow);
        }
    }
}

#[test]
fn declaration_resolves_against_projection_namespace() {
    let ns = crate::project_queries::ONTOLOGY_NAMESPACE;
    let turtle = std::fs::read("docs/book/src/reference/hook-authoring.ttl").unwrap();
    let triples = oxttl::TurtleParser::new()
        .with_base_iri(ns)
        .unwrap()
        .for_reader(turtle.as_slice())
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    for (property, expected) in [
        ("retryAdvice", DEFAULT),
        ("effect", "warn"),
        ("targets", "harness-hook"),
    ] {
        assert!(triples.iter().any(|t| t.subject.to_string()
            == format!("<{ns}policy_hook-authoring>")
            && t.predicate.as_str() == format!("{ns}{property}")
            && t.object.to_string() == format!("\"{expected}\"")));
    }
}

#[test]
fn native_patch_compares_complete_settings() {
    let dir = fixture();
    let root = dir.path();
    let file = root.join(".claude/settings.json");
    let old = fs::read_to_string(&file).unwrap();
    for (new, fires) in [
        (old.replace("old", "updated"), true),
        (old.replace("one", "two"), false),
    ] {
        let patch=format!("*** Begin Patch\n*** Update File: .claude/settings.json\n@@\n-{old}\n+{new}\n*** End Patch");
        let payload = json!({"tool_name":"apply_patch","tool_input":{"command":patch}});
        let inputs = super::super::codex_patch::inputs(&payload, root).unwrap();
        check_case(root, &HookInput::parse(&inputs[0]).unwrap(), None, fires);
    }
    fs::write(&file, "{").unwrap();
    let input = HookInput::parse(
        &json!({"tool_name":"Write","tool_input":{"file_path":file,"content":old}}).to_string(),
    )
    .unwrap();
    check_case(root, &input, None, false);
}

#[test]
fn model_gets_context_without_a_permission_decision() {
    let envelope = super::super::pre_edit::advisory_envelope("{}", &format!("{PREFIX}: {DEFAULT}"));
    let result: Value = serde_json::from_str(&envelope).unwrap();
    let output = &result["hookSpecificOutput"];
    assert!(output["additionalContext"]
        .as_str()
        .unwrap()
        .contains(DEFAULT));
    assert!(output.get("permissionDecision").is_none());
}
