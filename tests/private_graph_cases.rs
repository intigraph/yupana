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
    assert!(hook(root, "enforce", &Value::Null, tool, &graph).contains("NOT EVALUATED"));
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
