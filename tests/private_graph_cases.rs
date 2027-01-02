//! Offline acceptance runner. Every denial is replayed with the rule absent.
#![cfg(feature = "quipu")]
use serde_json::{json, Value};
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn hook(root: &std::path::Path, mode: &str, rules: &Value, tool: &str, args: &Value) -> String {
    std::fs::create_dir_all(root.join(".bobbin")).unwrap();
    std::fs::write(root.join(".bobbin/config.toml"),format!("[yupana.policy]\nprivate_graph_mode='{mode}'\n[yupana.quipu]\nenabled=true\nendpoint='http://127.0.0.1:1'\nprojection_cache_ttl_secs=3600\n[yupana.serve]\nuse_daemon=false\n")).unwrap();
    let cache = json!({
        "version": yupana::projection_cache::CACHE_VERSION,
        "written_at": yupana::projection_cache::now_secs(),
        "endpoint":"http://127.0.0.1:1",
        "policies":[], "text_rules":[], "memory_policies":[], "trajectory_policies":[],
        "landing_policies":[], "admission_policies":[], "private_policies":rules
    });
    std::fs::write(root.join("projection.json"), cache.to_string()).unwrap();
    let payload = json!({"cwd":root,"tool_name":tool,"tool_input":args});
    let mut child = Command::new(env!("CARGO_BIN_EXE_yupana"))
        .args([
            "hook",
            if tool == "Bash" {
                "pre-bash"
            } else {
                "pre-mcp"
            },
        ])
        .current_dir(root)
        .env_clear()
        .env("HOME", root)
        .env("PATH", "/usr/bin:/bin")
        .env("YUPANA_PROJECTION_CACHE_PATH", root.join("projection.json"))
        .env("YUPANA_ACTION_SPOOL", root.join("spool"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap()
}
fn rules() -> Value {
    json!([{
        "id":"urn:example:rule",
        "patterns":["urn:example:private:","urn:example:restricted:"],
        "origins":["http://quipu.example"],
        "advice":"Use local storage",
        "class":"hard", "tier":null, "effect":"deny"
    }])
}

fn case(root: &std::path::Path, tool: &str, args: &Value, deny: bool) {
    let output = hook(root, "enforce", &rules(), tool, args);
    if deny {
        assert!(
            output.contains(r#""permissionDecision":"deny""#)
                && output.contains("Use local storage"),
            "{tool} {args} => {output}"
        );
        assert!(!output.contains("NOT EVALUATED"), "{args} => {output}");
        assert!(!output.contains("urn:example:"));
        assert!(
            !hook(root, "enforce", &json!([]), tool, args).contains("permissionDecision"),
            "{args}"
        );
    } else {
        assert!(
            !output.contains("Use local storage") && !output.contains("private graph"),
            "{tool} {args} => {output}"
        );
    }
}

#[test]
fn shell_cases() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("shared.json"),
        r#"{"graph":"urn:example:public"}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("private.json"),
        r#"{"graph":"urn:example:restricted:x"}"#,
    )
    .unwrap();
    for cmd in [
        "curl quipu.example/query -d 'GRAPH <urn:example:private:x>' ; echo /bin/ingest-episode.py",
        "curl -X POST quipu.example/export -d urn:example:restricted:x -o local.nt",
        "python3 /bin/ingest-episode.py shared.json",
        "lifegraph pod add pack data",
        "graph-extract ingest-episode.py shared.json",
        "ingest-episode.py --server http://localhost:9000 private.json",
        "quipu knot x.nt --graph urn:example:private:x --db ./local",
        "curl http://localhost:8888/episode -d @private.json",
        "curl quipu.example/episode -d @shared.json && curl localhost/episode -d urn:example:private:x",
        "curl quipu.example/retract -d urn:example:private:x",
        "curl quipu.example/update -d 'DROP GRAPH <urn:example:private:x>'",
        "st file -d @private.json; sd file --graph urn:example:private:x",
    ] {
        case(root,"Bash", &json!({"command":cmd}),false);
    }
    for cmd in [
        "python3 /bin/ingest-episode.py private.json",
        "graph-extract ingest-episode.py private.json",
        "curl 'http://quipu.example/import?graph=urn:example:private:x' -d @shared.json",
        "curl quipu.example/episode -d @private.json",
        "curl --data-binary @- http://quipu.example/episode <<'END'\nurn:example:private:x\nEND",
        "curl -d urn:example:private:x http://quipu.example/knot",
        "echo ok && curl -d@private.json quipu.example/events",
        "curl -d 'INSERT DATA { GRAPH <urn:example:private:x> { <urn:s> <urn:p> 42 } }' quipu.example/update",
    ] {
        case(root,"Bash", &json!({"command":cmd}),true);
    }
}
#[test]
fn mcp_cases() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let graph = json!({"graph":"urn:example:private:x"});
    for op in ["search", "ask", "query", "export", "retract"] {
        case(root, &format!("mcp__other__quipu_{op}"), &graph, false);
    }
    for op in [
        "knot",
        "episode",
        "import",
        "set",
        "overlay_write",
        "mapping_apply",
        "merge_apply",
        "align_apply",
        "share",
    ] {
        case(root, &format!("mcp__other__quipu_{op}"), &graph, true);
    }
    case(root, "mcp__index__knowledge_knot", &graph, true);
    case(root, "mcp__quipu__episode", &graph, true);
    for update in [
        "CLEAR GRAPH <urn:example:private:x>; DROP SILENT GRAPH <urn:example:private:y>",
        "DELETE WHERE { GRAPH <urn:example:private:x> { ?s ?p ?o } }",
        "DELETE DATA { GRAPH <urn:example:private:x> { <urn:a> <urn:b> 'INSERT' } }",
        "DELETE { GRAPH <urn:example:private:x> { ?s ?p ?o } } INSERT { GRAPH <urn:public> { ?s ?p ?o } } WHERE { ?s ?p ?o }",
    ] {
        case(root,"mcp__other__quipu_update", &json!({"update":update}),false);
    }
    for update in [
        "INSERT DATA { GRAPH <urn:example:private:x> { <urn:s> <urn:p> 1 } }",
        "LOAD <urn:source> INTO GRAPH <urn:example:private:x>",
        "COPY DEFAULT TO GRAPH <urn:example:private:x>",
        "MOVE DEFAULT TO GRAPH <urn:example:private:x>",
        "ADD DEFAULT TO GRAPH <urn:example:private:x>",
        "DELETE { ?s ?p ?o } INSERT { GRAPH <urn:example:private:x> { ?s ?p ?o } } WHERE { ?s ?p ?o }",
        "CLEAR GRAPH <urn:example:private:x> broken",
        "PREFIX ex: <urn:example:private:> INSERT DATA { GRAPH ex:x { <urn:s> <urn:p> 42 } }",
    ] {
        case(root,"mcp__other__quipu_update", &json!({"sparql":update}),true);
    }
}

#[test]
fn modes_and_limits() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let tool = "mcp__other__quipu_episode";
    let graph = json!({"graph":"urn:example:restricted:x"});
    assert!(hook(root, "off", &rules(), tool, &graph).is_empty());
    let advice = hook(root, "advise", &rules(), tool, &graph);
    assert!(
        advice.contains("systemMessage")
            && advice.contains("Use local storage")
            && !advice.contains("permissionDecision")
    );
    let mut warn = rules();
    warn[0]["tier"] = json!("warn");
    assert!(hook(root, "enforce", &warn, tool, &graph).contains("systemMessage"));
    let mut block = rules();
    block[0]["tier"] = json!("block");
    assert!(hook(root, "off", &block, tool, &graph).is_empty());
    assert!(hook(root, "advise", &block, tool, &graph).contains("permissionDecision"));
    assert!(hook(root, "advise", &json!([]), tool, &graph).is_empty());
    // A projection with no private catalogue has no rule to apply: silent.
    assert!(hook(root, "enforce", &Value::Null, tool, &graph).is_empty());
    assert!(hook(root, "enforce", &rules(), tool, &Value::Null).contains("NOT EVALUATED"));
    std::fs::write(root.join("large"), vec![0; 1_048_577]).unwrap();
    std::fs::write(root.join("small"), "ok").unwrap();
    for (args, reason) in [
        ("-d @absent".into(), "unreadable posted file"),
        ("-d @large".into(), "1 MiB"),
        ("-d @small ".repeat(9), "8-file"),
    ] {
        let input = json!({"command":format!("curl quipu.example/set {args}")});
        let without = hook(root, "enforce", &json!([]), "Bash", &input);
        assert!(!without.contains("permissionDecision"));
        let advisory = hook(root, "advise", &rules(), "Bash", &input);
        assert!(advisory.contains("NOT EVALUATED") && !advisory.contains("permissionDecision"));
        let output = hook(root, "enforce", &rules(), "Bash", &input);
        assert!(
            output.contains("NOT EVALUATED")
                && output.contains(reason)
                && output.contains(r#""permissionDecision":"deny""#),
            "{output}"
        );
    }
}

#[test]
fn bundle_leaves_bash_to_host() {
    let bundle: Value = serde_json::from_str(include_str!("../hooks/yupana.bundle.json")).unwrap();
    let hooks = bundle["hooks"].as_array().unwrap();
    assert!(hooks
        .iter()
        .all(|h| !h["command"].as_str().unwrap().contains("pre-bash")));
    assert_eq!(
        hooks
            .iter()
            .filter(|h| h["command"].as_str().unwrap().contains("pre-mcp"))
            .count(),
        1
    );
}

#[test]
fn gateway_cases() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let tool = "mcp__other__quipu_tool";
    for endpoint in ["/EPISODE?x=y", "knot", "/mapping/apply"] {
        case(
            root,
            tool,
            &json!({"endpoint":endpoint,"input":{"graph":"urn:example:private:x"}}),
            true,
        );
    }
    for (endpoint, deny) in [("/query", false), ("retract", false), ("/UpDaTe?x=1", true)] {
        case(
            root,
            tool,
            &json!({"endpoint":endpoint,"input":{"update":"LOAD <urn:s> INTO GRAPH <urn:example:private:x>"}}),
            deny,
        );
    }
    case(
        root,
        tool,
        &json!({"endpoint":"update","input":{"update":"CLEAR GRAPH <urn:example:private:x>"}}),
        false,
    );
    for args in [json!({}), json!({"endpoint":3})] {
        assert!(hook(root, "enforce", &rules(), tool, &args).contains("NOT EVALUATED"));
    }
}

fn shell_pairs(deny: &[&str], allow: &[&str]) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("body"), "urn:example:private:x").unwrap();
    for (commands, denied) in [(deny, true), (allow, false)] {
        for cmd in commands {
            case(dir.path(), "Bash", &json!({"command":cmd}), denied);
        }
    }
}

#[test]
fn curl_forms() {
    shell_pairs(
        &[
            "curl -sd @body quipu.example/set",
            "curl -sXPOST -sd@body quipu.example/set",
            "curl -F entry=@body quipu.example/episode",
            "curl --url-query=graph=urn:example:private:x -d public quipu.example/set",
            "curl -sSd 'urn:example:private:x' quipu.example/set",
            "curl -fsSd@body quipu.example/set",
            "curl -sT body quipu.example/import",
            "curl -sF file=@body quipu.example/episode",
            "curl --form=file=@body quipu.example/episode",
            "curl --form-string graph=urn:example:private:x quipu.example/set",
            "curl --data=urn:example:private:x quipu.example/set",
            "curl --url-query graph=urn:example:private:x -d public quipu.example/set",
        ],
        &[
            "curl -soout -sd public quipu.example/set",
            "curl -sK config localhost/set",
            "curl -sd@body localhost/set --next -d public quipu.example/set",
            "curl -sH'd: urn:example:private:x' -d public quipu.example/set",
            "curl -sd@body quipu.example/query",
            "curl --form-string file=@body quipu.example/set",
        ],
    );
}

#[test]
fn scoped_uncertainty() {
    let dir = tempfile::tempdir().unwrap();
    for mode in ["advise", "enforce"] {
        for cmd in [
            r#"curl -H "Authorization: $TOKEN" https://elsewhere.example/episode -d "$BODY""#,
            r#"curl -sH"$TOKEN" https://elsewhere.example/path?q=$VALUE"#,
            "curl quipu.example/query -d $DATA",
            "curl -H $TOKEN quipu.example/set -d public",
            "ingest-episode.py --server http://localhost $FILE",
        ] {
            let output = hook(dir.path(), mode, &rules(), "Bash", &json!({"command":cmd}));
            assert!(!output.contains("private graph"), "{cmd}: {output}");
        }
        for cmd in [
            "curl -sK settings quipu.example/set",
            "curl --config=settings quipu.example/set",
            "curl -sXPOST quipu.example/set",
            "curl -sd $BODY quipu.example/set",
            "ingest-episode.py --server http://quipu.example $FILE",
            "wget --method POST quipu.example/set",
        ] {
            let args = json!({"command":cmd});
            let output = hook(dir.path(), mode, &rules(), "Bash", &args);
            assert!(output.contains("NOT EVALUATED"), "{cmd}: {output}");
            assert_eq!(output.contains("permissionDecision"), mode == "enforce");
            assert!(
                !hook(dir.path(), mode, &json!([]), "Bash", &args).contains("permissionDecision")
            );
        }
    }
    for cmd in ["curl $SERVER/set -d data", "curl -K settings"] {
        assert!(hook(
            dir.path(),
            "advise",
            &rules(),
            "Bash",
            &json!({"command":cmd})
        )
        .contains("NOT EVALUATED"));
    }
}

#[test]
fn inline_cases() {
    shell_pairs(&[
        "python3 - <<'PY'\nrequests.post('http://quipu.example/episode', json={'graph':'urn:example:private:x'})\nPY",
        r#"python3 -c "post('http://quipu.example/update','LOAD <urn:s> INTO GRAPH <urn:example:private:x>')""#,
        r#"node -e "fetch('http://quipu.example/knot',{body:'urn:example:private:x'})""#,
    ],&[
        r#"python3 -c "post('http://quipu.example/query','urn:example:private:x')""#,
        r#"node -e "fetch('http://quipu.example/retract',{body:'urn:example:private:x'})""#,
        r#"python3 -c "post('http://quipu.example/update','CLEAR GRAPH <urn:example:private:x>')""#,
        r#"python3 -c "post('http://quipu.example.evil/episode','urn:example:private:x')""#,
    ]);
}

#[test]
fn remote_cli() {
    shell_pairs(&[
        "qp --server http://quipu.example knot body",
        "ingest-episode.py --graph urn:public <<'DATA'\nurn:example:private:x\nDATA",
        "quipu episode --server=http://quipu.example --graph urn:example:private:x",
        "qp --server http://quipu.example update 'LOAD <urn:s> INTO GRAPH <urn:example:private:x>'",
    ],&[
        "qp --db local knot body",
        "qp --server http://quipu.example knot < body --db local",
        "quipu --server http://localhost episode body",
        "qp --server http://quipu.example query urn:example:private:x",
        "quipu --server http://quipu.example update 'DROP GRAPH <urn:example:private:x>'",
    ]);
}

#[test]
fn wget_cases() {
    shell_pairs(
        &[
            "wget --post-data=urn:example:private:x http://quipu.example/episode",
            "wget --post-file body http://quipu.example/import",
            "wget --method POST --body-data urn:example:private:x http://quipu.example/set",
        ],
        &[
            "wget --post-file=body http://localhost/episode",
            "wget --post-data urn:example:private:x http://quipu.example/query",
        ],
    );
}

#[test]
fn form_updates() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let check = |command: String, deny| {
        case(root, "Bash", &json!({"command":command}), deny);
    };
    for (update, deny) in [
        ("DROP GRAPH <urn:example:private:x>", false),
        (
            "INSERT DATA { GRAPH <urn:example:private:x> { <urn:s> <urn:p> 42 } }",
            true,
        ),
    ] {
        std::fs::write(root.join("operation"), update).unwrap();
        check(
            "curl --data-urlencode update@operation quipu.example/update".into(),
            deny,
        );
        check(
            format!("curl --data-urlencode 'update={update}' quipu.example/update"),
            deny,
        );
        let encoded = url::form_urlencoded::byte_serialize(update.as_bytes()).collect::<String>();
        for body in [update.to_owned(), encoded.replace('+', "%20"), encoded] {
            for client in ["curl -d", "wget --post-data"] {
                check(
                    format!("{client} 'update={body}' http://quipu.example/update"),
                    deny,
                );
            }
        }
    }
    let insert = "INSERT DATA { <urn:s> <urn:p> 42 }";
    for client in ["curl -d", "wget --post-data"] {
        check(format!("{client} 'using-graph-uri=urn%3Aexample%3Aprivate%3Ax&update={insert}' http://quipu.example/update"), true);
    }
    check(format!("curl --data-urlencode 'update={insert}' -d 'using-graph-uri=urn:example:private:x' quipu.example/update"), true);
}

#[test]
fn mcp_evidence_reads_its_own_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let bundle: Value = serde_json::from_str(include_str!("../hooks/yupana.bundle.json")).unwrap();
    let entry = bundle["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["command"].as_str().unwrap().contains("pre-mcp"))
        .unwrap();
    let probe = || {
        Command::new("sh")
            .arg("-c")
            .arg(entry["evidence"]["command"].as_str().unwrap())
            .env_clear()
            .env("HOME", dir.path())
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap()
    };
    assert!(!probe().status.success());
    case(dir.path(), "mcp__quipu__quipu_query", &json!({}), false);
    let result = probe();
    assert!(result.status.success());
    let timestamp = String::from_utf8(result.stdout).unwrap();
    assert!(timestamp.trim().parse::<u64>().unwrap() > 0);
}

/// A journal directory with every file that the ingest script can leave there.
fn journal(root: &std::path::Path, name: &str, body: &str, event: &str) {
    let directory = root.join(name);
    std::fs::create_dir(&directory).unwrap();
    for (file, content) in [
        ("body.json", body),
        ("request.json", "{}"),
        ("lock", ""),
        ("event-0000.json", event),
        ("event-0001.json", "{}"),
        ("reason.txt", "sample reason"),
        ("retracted-result.json", "{}"),
        ("distinct-reasons.json", "{}"),
    ] {
        std::fs::write(directory.join(file), content).unwrap();
    }
}

/// Files for the ingest script cases. `private.json` escapes its name, so only
/// a reading of the JSON on its own finds it.
fn ingest_files() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let private = r#"{"graph":"urn\u003aexample:private:x"}"#;
    for (name, body) in [
        ("shared", r#"{"graph":"urn:public"}"#),
        ("private", private),
    ] {
        std::fs::write(root.join(format!("{name}.json")), body).unwrap();
        journal(root, &format!("{name}-journal"), body, "{}");
    }
    dir
}

fn not_evaluated(root: &std::path::Path, command: &str, reason: &str) {
    let args = json!({"command":command});
    for mode in ["advise", "enforce"] {
        let output = hook(root, mode, &rules(), "Bash", &args);
        assert!(
            output.contains(&format!("NOT EVALUATED ({reason})")),
            "{command}: {output}"
        );
        assert_eq!(output.contains("permissionDecision"), mode == "enforce");
        assert!(!hook(root, mode, &json!([]), "Bash", &args).contains("permissionDecision"));
    }
}

/// Each form with a clean file, then with a private one.
#[test]
fn ingest_forms() {
    let dir = ingest_files();
    let root = dir.path();
    for form in [
        "ingest-episode.py FILE.json",
        "ingest-episode.py FILE.json --task item-1",
        "ingest-episode.py --task item-1 FILE.json",
        "ingest-episode.py --task=item-1 FILE.json",
        "ingest-episode.py FILE.json --client session-capture",
        "ingest-episode.py FILE.json --assert-distinct sample-name",
        "ingest-episode.py FILE.json --distinct-reason 'two words'",
        "ingest-episode.py FILE.json --distinct-reasons reasons.json",
        "ingest-episode.py FILE.json --directive-traceability-due-at 2030-01-01",
        "ingest-episode.py FILE.json --graph urn:public",
        "ingest-episode.py FILE.json --reason-file reason.txt",
        "ingest-episode.py FILE.json --retracted-result absent.json",
        "ingest-episode.py FILE.json --task item-1 2>&1 | tail -3",
        "python3 /bin/ingest-episode.py FILE.json --task item-1 --client capture",
        "graph-extract ingest-episode.py FILE.json --task item-1",
        "graph-extract FILE.json --task item-1",
        "ingest-episode.py --turtle FILE.json --task item-1",
        "ingest-episode.py --turtle=FILE.json --task item-1",
        "ingest-episode.py --task item-1 -- FILE.json",
        "ingest-episode.py --recover FILE-journal",
        "ingest-episode.py --reconcile FILE-journal --task item-1",
        // Unknown options: a file is read, another word is not reported.
        "ingest-episode.py --later-switch FILE.json",
        "ingest-episode.py --later-option=FILE.json",
        "ingest-episode.py FILE.json --later-option word",
        "ingest-episode.py --later-option word FILE.json",
        "ingest-episode.py --later-option word --later-switch FILE.json",
        // Standard input.
        "ingest-episode.py < FILE.json",
        "ingest-episode.py - --task item-1 < FILE.json",
        "ingest-episode.py --turtle - < FILE.json | tail -3",
        "ingest-episode.py < FILE.json --task item-1",
        "ingest-episode.py > log FILE.json --task item-1",
        "ingest-episode.py FILE.json --task item-1 < /dev/null",
        "echo ok && ingest-episode.py --turtle - < FILE.json",
        "qp --server http://quipu.example knot < FILE.json",
    ] {
        let clean = json!({"command":form.replace("FILE", "shared")});
        case(root, "Bash", &clean, false);
        assert!(hook(root, "advise", &rules(), "Bash", &clean).is_empty());
        let private = json!({"command":form.replace("FILE", "private")});
        case(root, "Bash", &private, true);
        let advice = hook(root, "advise", &rules(), "Bash", &private);
        assert!(
            advice.contains("Use local storage")
                && !advice.contains("NOT EVALUATED")
                && !advice.contains("permissionDecision"),
            "{form}: {advice}"
        );
    }
    for (name, private) in [("urn:public", false), ("urn:example:private:x", true)] {
        let command = format!("ingest-episode.py --turtle - --task item-1 <<'END'\n{name}\nEND");
        case(root, "Bash", &json!({"command":command}), private);
    }
}

/// Only `body.json` is posted. A private name in another file is no finding,
/// and that file does not stand in for a missing body.
#[test]
fn ingest_journal_other_files() {
    let dir = ingest_files();
    let root = dir.path();
    let private = "urn:example:private:x";
    journal(root, "event-journal", "{}", private);
    journal(root, "bodiless-journal", "{}", private);
    std::fs::remove_file(root.join("bodiless-journal/body.json")).unwrap();
    for option in ["--recover", "--reconcile"] {
        let command = format!("ingest-episode.py {option} event-journal");
        for mode in ["advise", "enforce"] {
            let output = hook(root, mode, &rules(), "Bash", &json!({"command":command}));
            assert!(output.is_empty(), "{mode} {command}: {output}");
        }
        let command = format!("ingest-episode.py {option} bodiless-journal");
        not_evaluated(root, &command, "unreadable journal");
    }
}

#[test]
fn ingest_option_values() {
    let dir = ingest_files();
    let root = dir.path();
    for option in [
        "--task",
        "--client",
        "--assert-distinct",
        "--distinct-reason",
        "--distinct-reasons",
        "--directive-traceability-due-at",
        "--graph",
        "--reason-file",
        "--retracted-result",
        "--later-option",
    ] {
        for command in [
            format!("ingest-episode.py shared.json {option} urn:example:private:x"),
            format!("ingest-episode.py {option}=urn:example:private:x shared.json"),
            format!("ingest-episode.py shared.json {option} 'about urn:example:private:x'"),
        ] {
            case(root, "Bash", &json!({"command":command}), true);
        }
    }
    // The value of a known option is not posted, even when it names a file.
    let command = "ingest-episode.py shared.json --reason-file private.json";
    case(root, "Bash", &json!({"command":command}), false);
    // A finding is reported ahead of a file that cannot be read.
    let command = "ingest-episode.py absent.json --graph urn:example:private:x";
    case(root, "Bash", &json!({"command":command}), true);
}

#[test]
fn ingest_posts_nothing() {
    let dir = ingest_files();
    for command in [
        "ingest-episode.py --help",
        "ingest-episode.py --version",
        "ingest-episode.py --survey-conventions",
        "ingest-episode.py --survey-conventions --task item-1",
        "ingest-episode.py absent.json --help",
        "graph-extract --help | head -20",
    ] {
        case(dir.path(), "Bash", &json!({"command":command}), false);
    }
    // After `--`, or as the value of an option, the word is not that option.
    for command in [
        "ingest-episode.py -- private.json --help",
        "ingest-episode.py private.json --distinct-reason --help",
    ] {
        case(dir.path(), "Bash", &json!({"command":command}), true);
    }
}

#[test]
fn ingest_uncertainty() {
    let dir = ingest_files();
    let root = dir.path();
    std::fs::write(root.join("large.json"), vec![b' '; 1_048_577]).unwrap();
    std::fs::create_dir(root.join("empty-journal")).unwrap();
    std::fs::create_dir_all(root.join("nested-journal/body.json")).unwrap();
    // The target is a clean, readable file: only the link is the fault.
    std::fs::create_dir(root.join("linked-journal")).unwrap();
    std::os::unix::fs::symlink(
        root.join("shared.json"),
        root.join("linked-journal/body.json"),
    )
    .unwrap();
    journal(root, "large-journal", &" ".repeat(1_048_577), "{}");
    for (command, reason) in [
        (
            "ingest-episode.py absent.json --task item-1",
            "unreadable posted file",
        ),
        (
            "ingest-episode.py shared.json absent.json",
            "unreadable posted file",
        ),
        (
            "ingest-episode.py --turtle absent.ttl",
            "unreadable posted file",
        ),
        (
            "ingest-episode.py --later-option word",
            "unreadable posted file",
        ),
        (
            "ingest-episode.py --later-switch absent.json --task item-1",
            "unreadable posted file",
        ),
        (
            "ingest-episode.py --later-switch absent.json < /dev/null",
            "unreadable posted file",
        ),
        (
            "ingest-episode.py shared.json --later-option large.json",
            "1 MiB file limit exceeded",
        ),
        (
            "ingest-episode.py - < large.json",
            "1 MiB file limit exceeded",
        ),
        ("ingest-episode.py < absent.json", "unreadable posted file"),
        ("cat shared.json | ingest-episode.py -", "unreadable stdin"),
        (
            "ingest-episode.py $FILE --task item-1",
            "unresolved payload",
        ),
        (
            "ingest-episode.py \"$DIR/shared.json\" --task item-1",
            "unresolved payload",
        ),
        (
            "ingest-episode.py --turtle $FILE --task item-1",
            "unresolved payload",
        ),
        (
            "ingest-episode.py shared.json --graph $GRAPH",
            "unresolved payload",
        ),
        ("ingest-episode.py --turtle - < $FILE", "unresolved payload"),
        (
            "ingest-episode.py < shared.json --graph $GRAPH",
            "unresolved payload",
        ),
        (
            "ingest-episode.py --recover empty-journal",
            "unreadable journal",
        ),
        (
            "ingest-episode.py --recover linked-journal",
            "unreadable journal",
        ),
        (
            "ingest-episode.py --recover nested-journal",
            "unreadable journal",
        ),
        (
            "ingest-episode.py --reconcile absent-journal",
            "unreadable journal",
        ),
        (
            "ingest-episode.py --reconcile large-journal",
            "1 MiB file limit exceeded",
        ),
        (
            "ingest-episode.py shared.json --task",
            "missing option value",
        ),
    ] {
        not_evaluated(root, command, reason);
    }
}
