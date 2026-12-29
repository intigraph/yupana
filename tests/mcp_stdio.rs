//! Offline transcripts against the actual read-only stdio entry point.
#![cfg(feature = "mcp")]

use serde_json::{json, Value};
use std::{process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const PROBE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{}}"#;
const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"AGY","version":"1.6.4"}}}"#;
const READY: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
const LIST: &str = r#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}"#;

async fn transcript(steps: &[(&str, bool)], success: bool) -> Vec<Value> {
    run_stdio(steps, success, None).await
}

async fn run_stdio(steps: &[(&str, bool)], success: bool, tenant: Option<&str>) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("fixture.rs"), "pub fn local_symbol() {}").unwrap();
    std::fs::write(dir.path().join("outside.rs"), "pub fn outside() {}").unwrap();
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_yupana"))
        .args(["serve", "--read-only", "--quiet"])
        .args(tenant.into_iter().flat_map(|name| ["--tenant", name]))
        .current_dir(root)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    tokio::time::timeout(Duration::from_secs(10), async move {
        let mut replies = Vec::new();
        for (frame, expect_reply) in steps {
            input
                .write_all(format!("{frame}\n").as_bytes())
                .await
                .unwrap();
            if *expect_reply {
                let line = lines.next_line().await.unwrap().expect("missing reply");
                replies.push(serde_json::from_str(&line).unwrap());
            }
        }
        drop(input);
        assert!(
            lines.next_line().await.unwrap().is_none(),
            "unexpected reply"
        );
        let output = child.wait_with_output().await.unwrap();
        assert_eq!(
            output.status.success(),
            success,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        replies
    })
    .await
    .expect("stdio stalled")
}

#[tokio::test]
async fn discovery_falls_back_to_the_same_read_only_handshake() {
    for tenant in [None, Some("unknown-fixture")] {
        check_read_only_session(tenant).await;
    }
}

async fn check_read_only_session(tenant: Option<&str>) {
    let steps = [
        (PROBE, true),
        (INITIALIZE, true),
        (READY, false),
        (LIST, true),
        (
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"yupana_status","arguments":{}}}"#,
            true,
        ),
        (
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"yupana_ingest","arguments":{"game_id":"demo","faction_id":"blue"}}}"#,
            true,
        ),
        (
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"yupana_symbols","arguments":{"file":"../outside.rs"}}}"#,
            true,
        ),
        (
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"yupana_symbols","arguments":{"file":"fixture.rs"}}}"#,
            true,
        ),
    ];
    let baseline = run_stdio(&steps[1..], true, tenant).await;
    let probed = run_stdio(&steps, true, tenant).await;
    assert_eq!(
        probed[0],
        json!({"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"Method not found"}})
    );
    assert_eq!(baseline[0]["id"], 2);
    assert_eq!(baseline[0]["result"]["serverInfo"]["name"], "yupana");
    assert_eq!(baseline[0]["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(probed[1], baseline[0]);
    for reply in [&baseline[1], &probed[2]] {
        assert_eq!(reply["id"], 3);
        let tools = reply["result"]["tools"].as_array().unwrap();
        let mut names = Vec::new();
        for tool in tools {
            assert_eq!(tool["annotations"]["readOnlyHint"], true);
            names.push(tool["name"].as_str().unwrap());
        }
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "yupana_analyze",
                "yupana_callers",
                "yupana_dataflow",
                "yupana_impact",
                "yupana_references",
                "yupana_status",
                "yupana_symbols"
            ]
        );
    }
    for calls in [&baseline[2..], &probed[3..]] {
        // Stdio accepts a session label even without a resident tenant layer.
        let status = tool_payload(&calls[0], 4);
        assert_eq!(status["tenant"], tenant.unwrap_or("(single-tenant)"));
        assert!(status["tenant_layer"].is_null());
        for (reply, id, message) in [
            (&calls[1], 5, "tool not found"),
            (&calls[2], 6, "file must be within the analysis root"),
        ] {
            assert_eq!(reply["id"], id);
            assert_eq!(reply["error"]["code"], -32602);
            assert_eq!(reply["error"]["message"], message);
            assert!(reply.get("result").is_none());
        }
        // A refused call must leave the initialized session usable.
        let symbols = tool_payload(&calls[3], 7);
        assert_eq!(symbols["file"], "fixture.rs");
        assert_eq!(symbols["count"], 1);
        assert_eq!(symbols["symbols"][0]["name"], "local_symbol");
        assert_eq!(symbols["symbols"][0]["tier"], "treesitter");
    }
}

fn tool_payload(reply: &Value, id: u64) -> Value {
    assert_eq!(reply["id"], id);
    assert!(reply.get("error").is_none(), "{reply}");
    let result = &reply["result"];
    assert_eq!(result["isError"], false);
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[tokio::test]
async fn discovery_never_advances_initialization() {
    for frame in [
        LIST,
        READY,
        PROBE,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"yupana_ingest","arguments":{}}}"#,
    ] {
        transcript(&[(PROBE, true), (frame, false)], false).await;
    }
    transcript(&[(PROBE, true), (INITIALIZE, true), (LIST, false)], false).await;
}

#[tokio::test]
async fn only_the_exact_probe_gets_a_reply() {
    for frame in [
        PROBE.replace("discover", "other"),
        PROBE.replace("{}", r#"{"path":"."}"#),
        PROBE.replace("{}", "[]"),
        PROBE.replace("{}", "null"),
        r#"["2.0",1,"server/discover",{}]"#.to_owned(),
        PROBE.replace("1,", "1,\"id\":2,"),
        PROBE.replace(r#""id":1,"#, ""),
        PROBE.replace("2.0", "1.0"),
        PROBE.replace("1,", "null,"),
        "{".to_owned(),
        LIST.to_owned(),
    ] {
        transcript(&[(&frame, false)], false).await;
    }
}

#[tokio::test]
async fn buffered_initialize_survives_discovery() {
    let probe = PROBE.replace("1,", r#""probe","#);
    let frames = format!("{probe}\n{INITIALIZE}");
    let replies = transcript(&[(&frames, true), (READY, true), (LIST, true)], true).await;
    assert_eq!(replies[0]["id"], "probe");
    assert_eq!(replies[0]["error"]["code"], -32601);
    assert_eq!(replies[1]["id"], 2);
    assert_eq!(replies[2]["id"], 3);
}
