//! Offline acceptance runner. Every denial is replayed with the rule absent.
#![cfg(feature = "quipu")]
use serde_json::{json, Value};
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn hook(root: &std::path::Path, mode: &str, rules: Value, tool: &str, args: Value) -> String {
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

fn case(root: &std::path::Path, tool: &str, args: Value, deny: bool) {
    let output = hook(root, "enforce", rules(), tool, args.clone());
    if deny {
        assert!(
            output.contains(r#""permissionDecision":"deny""#)
                && output.contains("Use local storage"),
            "{tool} {args} => {output}"
        );
        assert!(!output.contains("NOT EVALUATED"), "{args} => {output}");
        assert!(!output.contains("urn:example:"));
        assert!(
            !hook(root, "enforce", json!([]), tool, args.clone()).contains("permissionDecision"),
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
        case(root,"Bash",json!({"command":cmd}),false);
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
        case(root,"Bash",json!({"command":cmd}),true);
    }
}
#[test]
fn mcp_cases() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let graph = json!({"graph":"urn:example:private:x"});
    for op in ["search", "ask", "query", "export", "retract"] {
        case(
            root,
            &format!("mcp__other__quipu_{op}"),
            graph.clone(),
            false,
        );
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
        case(
            root,
            &format!("mcp__other__quipu_{op}"),
            graph.clone(),
            true,
        );
    }
    case(root, "mcp__index__knowledge_knot", graph.clone(), true);
    case(root, "mcp__quipu__episode", graph, true);
    for update in [
        "CLEAR GRAPH <urn:example:private:x>; DROP SILENT GRAPH <urn:example:private:y>",
        "DELETE WHERE { GRAPH <urn:example:private:x> { ?s ?p ?o } }",
        "DELETE DATA { GRAPH <urn:example:private:x> { <urn:a> <urn:b> 'INSERT' } }",
        "DELETE { GRAPH <urn:example:private:x> { ?s ?p ?o } } INSERT { GRAPH <urn:public> { ?s ?p ?o } } WHERE { ?s ?p ?o }",
    ] {
        case(root,"mcp__other__quipu_update",json!({"update":update}),false);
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
        case(root,"mcp__other__quipu_update",json!({"sparql":update}),true);
    }
}

#[test]
fn modes_and_limits() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let tool = "mcp__other__quipu_episode";
    let graph = json!({"graph":"urn:example:restricted:x"});
    assert!(hook(root, "off", rules(), tool, graph.clone()).is_empty());
    let advice = hook(root, "advise", rules(), tool, graph.clone());
    assert!(
        advice.contains("systemMessage")
            && advice.contains("Use local storage")
            && !advice.contains("permissionDecision")
    );
    let mut warn = rules();
    warn[0]["tier"] = json!("warn");
    assert!(hook(root, "enforce", warn, tool, graph.clone()).contains("systemMessage"));
    let mut block = rules();
    block[0]["tier"] = json!("block");
    assert!(hook(root, "off", block.clone(), tool, graph.clone()).is_empty());
    assert!(hook(root, "advise", block, tool, graph.clone()).contains("permissionDecision"));
    assert!(hook(root, "advise", json!([]), tool, graph.clone()).is_empty());
    assert!(hook(root, "enforce", Value::Null, tool, graph).contains("NOT EVALUATED"));
    assert!(hook(root, "enforce", rules(), tool, Value::Null).contains("NOT EVALUATED"));
    std::fs::write(root.join("large"), vec![0; 1_048_577]).unwrap();
    std::fs::write(root.join("small"), "ok").unwrap();
    for (args, reason) in [
        ("-d @absent".into(), "unreadable posted file"),
        ("-d @large".into(), "1 MiB"),
        ("-d @small ".repeat(9), "8-file"),
    ] {
        let input = json!({"command":format!("curl quipu.example/set {args}")});
        let without = hook(root, "enforce", json!([]), "Bash", input.clone());
        assert!(!without.contains("permissionDecision"));
        let advisory = hook(root, "advise", rules(), "Bash", input.clone());
        assert!(advisory.contains("NOT EVALUATED") && !advisory.contains("permissionDecision"));
        let output = hook(root, "enforce", rules(), "Bash", input);
        assert!(
            output.contains("NOT EVALUATED")
                && output.contains(reason)
                && output.contains(r#""permissionDecision":"deny""#),
            "{output}"
        );
    }
}
