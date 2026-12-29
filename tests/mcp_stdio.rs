//! Offline transcripts against the actual read-only stdio entry point.
#![cfg(feature = "mcp")]

use serde_json::{json, Value};
use std::{process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const PROBE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{}}"#;
const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"offline","version":"1"}}}"#;
const READY: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
const LIST: &str = r#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}"#;

async fn transcript(steps: &[(&str, bool)], success: bool) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_yupana"))
        .args(["serve", "--read-only", "--quiet"])
        .current_dir(dir.path())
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
    let steps = [
        (PROBE, true),
        (INITIALIZE, true),
        (READY, false),
        (LIST, true),
    ];
    let baseline = transcript(&steps[1..], true).await;
    let probed = transcript(&steps, true).await;
    assert_eq!(
        probed[0],
        json!({"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"Method not found"}})
    );
    assert_eq!(baseline[0]["id"], 2);
    assert_eq!(baseline[0]["result"]["serverInfo"]["name"], "yupana");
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
