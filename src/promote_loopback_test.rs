//! A loopback lab Quipu may be promoted into with no credential installed;
//! every other target keeps requiring one.
use super::*;
use std::io::{Read, Write};

const CHILD: &str = "YUPANA_LOOPBACK_PROMOTE_FIXTURE";

/// Re-run one test in a child with an EMPTY home and no credential env, so the
/// operator's own token can never satisfy (or mask) the check.
fn in_tokenless_child(name: &str) -> bool {
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let home = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("promote::promote_wire::loopback_test::{name}"),
        ])
        .env(CHILD, "1")
        .env("HOME", home.path())
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("QUIPU_SESSION", format!("loopback-fixture-{name}"))
        .env_remove("QUIPU_AUTH_TOKEN")
        .env_remove("QUIPU_AUTH_TOKEN_FILE")
        .output()
        .unwrap();
    assert!(output.status.success(), "fixture child failed: {output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "fixture child ran no test: {output:?}"
    );
    false
}

/// One-shot HTTP server: answers `status`/`body` and returns the lowercased
/// request headers it saw.
fn serve_once(status: &str, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let status = status.to_string();
    let handle = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut bytes = Vec::new();
        let mut buf = [0u8; 4096];
        let split = loop {
            let n = sock.read(&mut buf).unwrap();
            bytes.extend_from_slice(&buf[..n]);
            if let Some(split) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..split]).to_ascii_lowercase();
                let length = headers
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: ")?.trim().parse().ok())
                    .unwrap_or(0usize);
                if bytes.len() >= split + 4 + length {
                    break split;
                }
            }
            assert!(n > 0, "client closed before a full request");
        };
        write!(
            sock,
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        String::from_utf8_lossy(&bytes[..split]).to_ascii_lowercase()
    });
    (format!("http://{addr}"), handle)
}

#[test]
fn loopback_lab_target_promotes_without_a_credential() {
    if !in_tokenless_child("loopback_lab_target_promotes_without_a_credential") {
        return;
    }
    let (endpoint, server) = serve_once("200 OK", r#"{"count":1,"tx_id":7}"#);
    let result = write_knot(&endpoint, "<urn:a> <urn:b> <urn:c> .", "fixture").unwrap();
    assert_eq!(result.count, 1);
    let headers = server.join().unwrap();
    assert!(
        !headers.lines().any(|l| l.starts_with("authorization:")),
        "a tokenless lab write must send no Authorization header: {headers}"
    );
}

#[test]
fn loopback_lab_401_names_the_missing_credential() {
    if !in_tokenless_child("loopback_lab_401_names_the_missing_credential") {
        return;
    }
    let (endpoint, server) = serve_once("401 Unauthorized", "{}");
    let err = write_knot(&endpoint, "<urn:a> <urn:b> <urn:c> .", "fixture")
        .unwrap_err()
        .to_string();
    server.join().unwrap();
    assert!(err.contains("requires a credential"), "{err}");
}

#[test]
fn production_target_still_refuses_without_a_credential() {
    if !in_tokenless_child("production_target_still_refuses_without_a_credential") {
        return;
    }
    // `.invalid` never resolves: the refusal must come before any network use.
    let err = write_knot(
        "https://quipu.invalid",
        "<urn:a> <urn:b> <urn:c> .",
        "fixture",
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("credential missing"), "{err}");
}
