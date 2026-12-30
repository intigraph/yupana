//! An MCP session label and a filesystem root are independent inputs.
#![cfg(feature = "mcp")]

use serde_json::{json, Value};
use std::{fs, path::Path, process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[tokio::test]
async fn symbols_follow_the_launch_root_with_or_without_tenancy_config() {
    let sandbox = tempfile::tempdir().unwrap();
    let roots = [("alpha", "beta"), ("beta", "alpha")];
    for (local, _) in roots {
        let root = sandbox.path().join(local);
        fs::create_dir(&root).unwrap();
        fs::write(root.join("shared.rs"), format!("pub fn {local}() {{}}")).unwrap();
        fs::write(root.join(format!("{local}.rs")), "pub fn exclusive() {}").unwrap();
        fs::write(
            root.join("config.toml"),
            format!("[yupana]\nbase_ref = '{local}'\n[yupana.tenancy]\nmax_overlays = 2\n"),
        )
        .unwrap();
    }

    for (local, peer) in roots {
        let root = sandbox.path().join(local);
        for configured in [false, true] {
            for label in [None, Some(local), Some(peer), Some("unknown")] {
                let (status, symbol) = tokio::time::timeout(
                    Duration::from_secs(10),
                    check_session(&root, peer, configured, label),
                )
                .await
                .expect("stdio session stalled");
                assert_eq!(status["base_ref"], if configured { local } else { "main" });
                assert_eq!(status.get("tenant_layer"), Some(&Value::Null));
                assert_eq!(symbol, local);
            }
        }
    }
}

async fn check_session(
    root: &Path,
    peer: &str,
    configured: bool,
    label: Option<&str>,
) -> (Value, Value) {
    let direct = replay(root, peer, configured, label, false).await;
    let probed = replay(root, peer, configured, label, true).await;
    for field in ["tenant", "tenant_layer", "base_ref"] {
        assert_eq!(direct.0.get(field), probed.0.get(field), "{field}");
    }
    assert_eq!(direct.1, probed.1);
    direct
}

async fn replay(
    root: &Path,
    peer: &str,
    configured: bool,
    label: Option<&str>,
    discover: bool,
) -> (Value, Value) {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_yupana"));
    command
        .current_dir(root)
        .env_clear()
        .env("HOME", root)
        .env("RUST_LOG", "error");
    if configured {
        command.args(["--config", "config.toml"]);
    }
    if let Some(name) = label {
        command.args(["--tenant", name]);
    }
    let mut child = command
        .args(["serve", "--read-only", "--quiet"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    let symbols = |id: u64, file: String| {
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
               "params":{"name":"yupana_symbols","arguments":{"file":file}}})
    };
    let mut replies = Vec::new();
    let probe = json!({"jsonrpc":"2.0","id":0,"method":"server/discover","params":{}});
    let frames = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2024-11-05","capabilities":{},
            "clientInfo":{"name":"fixture","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
               "params":{"name":"yupana_status","arguments":{}}}),
        symbols(3, format!("../{peer}/shared.rs")),
        symbols(
            4,
            root.with_file_name(peer)
                .join("shared.rs")
                .to_str()
                .unwrap()
                .into(),
        ),
        symbols(5, format!("{peer}.rs")),
        symbols(6, "shared.rs".into()),
    ];
    for frame in discover.then_some(probe).into_iter().chain(frames) {
        input
            .write_all(format!("{frame}\n").as_bytes())
            .await
            .unwrap();
        if let Some(id) = frame.get("id") {
            let line = output.next_line().await.unwrap().expect("missing reply");
            let reply: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(&reply["id"], id, "{reply}");
            replies.push(reply);
        }
    }
    drop(input);
    assert!(child.wait().await.unwrap().success());
    if discover {
        assert_eq!(
            replies.remove(0),
            json!({"jsonrpc":"2.0","id":0,"error":{"code":-32601,"message":"Method not found"}})
        );
    }
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "yupana");
    let status = payload(&replies[1]);
    assert_eq!(status["tenant"], label.unwrap_or("(single-tenant)"));
    for refused in &replies[2..5] {
        assert_eq!(refused["error"]["code"], -32602, "{refused}");
        assert!(refused.get("result").is_none());
    }
    for outside in &replies[2..4] {
        assert_eq!(
            outside["error"]["message"],
            "file must be within the analysis root"
        );
    }
    assert!(replies[4]["error"]["message"]
        .as_str()
        .unwrap()
        .starts_with("code graph holds no symbols"));
    let shared = payload(&replies[5]);
    assert_eq!(shared["file"], "shared.rs");
    assert_eq!(shared["count"], 1);

    assert_eq!(shared["symbols"][0]["tier"], "treesitter");
    (status, shared["symbols"][0]["name"].clone())
}

fn payload(reply: &Value) -> Value {
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[tokio::test]
async fn resident_layer_and_symbols_require_the_same_root_regardless_of_label() {
    use axum::{http::Uri, routing::get, Json, Router};
    let sandbox = tempfile::tempdir().unwrap();
    let alpha = sandbox.path().join("alpha");
    let beta = sandbox.path().join("beta");
    for (root, name) in [(&alpha, "disk_alpha"), (&beta, "disk_beta")] {
        fs::create_dir(root).unwrap();
        fs::write(root.join("shared.rs"), format!("fn {name}() {{}}")).unwrap();
    }
    fs::write(alpha.join("alpha.rs"), "fn exclusive() {}").unwrap();
    let layer = json!({"active_overlays":[{"tenant":"alpha"},{"tenant":"beta"}]});
    let status = json!({"root":alpha,"tenant_layer":layer});
    let (send, mut queries) = tokio::sync::mpsc::unbounded_channel();
    let app = Router::new()
        .route("/status", get(move || async move { Json(status) }))
        .route(
            "/symbols",
            get(move |uri: Uri| async move {
                send.send(uri.to_string()).unwrap();
                let file = uri.query().unwrap().strip_prefix("file=").unwrap();
                let symbols = if file == "shared.rs" {
                    vec![json!({"name":"resident_alpha","kind":"function","start_line":1})]
                } else {
                    vec![]
                };
                Json(
                    json!({"file":file,"known":!symbols.is_empty(),"count":symbols.len(),
                        "symbols":symbols,"tier":"treesitter"}),
                )
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    for (root, peer) in [(&alpha, "beta"), (&beta, "alpha")] {
        fs::write(root.join("config.toml"), format!(
            "[yupana.serve]\nuse_daemon = true\nbind_address = '127.0.0.1'\nmcp_http_port = {port}\n"
        )).unwrap();
        for label in ["alpha", "beta", "unknown"] {
            let (status, symbol) = tokio::time::timeout(
                Duration::from_secs(10),
                check_session(root, peer, true, Some(label)),
            )
            .await
            .unwrap();
            if root == &alpha {
                assert_eq!(status["tenant_layer"], layer);
                assert_eq!(symbol, "resident_alpha");
                for _ in 0..2 {
                    assert_eq!(queries.try_recv().unwrap(), "/symbols?file=beta.rs");
                    assert_eq!(queries.try_recv().unwrap(), "/symbols?file=shared.rs");
                }
            } else {
                assert_eq!(status.get("tenant_layer"), Some(&Value::Null));
                assert_eq!(symbol, "disk_beta");
            }
            assert!(queries.is_empty());
        }
    }
    server.abort();
}
