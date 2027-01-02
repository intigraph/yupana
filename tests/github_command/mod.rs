//! Runs the real `github-publication` command under a synthetic home.
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

pub const FOOTER: &str =
    "-- 🤖🏠 Sent by [Shantytown](https://github.com/intigraph/shantytown) agent `job-7`";

pub fn request() -> Value {
    json!({"repository_id": 123, "repository": "EXAMPLE-org/any.project",
        "operation": "comment", "target": "issue:42", "agent": "job-7", "body": "private text"})
}

pub fn configured() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".config/bobbin");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("config.toml"),
        "[yupana.github_publication]\nowners = ['Example-Org', 'other-lab']",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = dir.join("config.toml");
        for entry in file.ancestors().take(4) {
            let mode = if entry.is_dir() { 0o700 } else { 0o600 };
            std::fs::set_permissions(entry, std::fs::Permissions::from_mode(mode)).unwrap();
        }
    }
    home
}

pub fn invoke(home: &Path, input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_yupana"))
        .arg("github-publication")
        .env("HOME", home)
        .env("BOBBIN_ROLE", "controller")
        .env("TOKIO_WORKER_THREADS", "1")
        .current_dir(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

pub fn refused(home: &Path, input: &str) {
    let out = invoke(home, input);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty());
    // Always the same message, so nothing of the request can be in it.
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "Error: GitHub publication refused. Refer this send to the operator.\n"
    );
}

pub fn assert_rendered(home: &Path, input: &str, expected: &str) {
    let mut req = request();
    req["body"] = json!(input);
    let out = invoke(home, &req.to_string());
    assert_eq!(out.status.code(), Some(0), "{input:?}: {out:?}");
    assert!(out.stderr.is_empty());
    let reply = json!({"body": expected});
    assert_eq!(out.stdout, serde_json::to_vec(&reply).unwrap(), "{input:?}");
}

#[allow(dead_code)] // Not every test file uses it.
pub fn with_body(body: &str) -> String {
    let mut req = request();
    req["body"] = json!(body);
    req.to_string()
}

/// Each body alone, and with the footer already in place as on a retry.
#[allow(dead_code)]
pub fn all_refused<S: AsRef<str>>(home: &Path, bodies: &[S]) {
    let mut permitted = Vec::new();
    for body in bodies.iter().map(AsRef::as_ref) {
        for body in [body.to_owned(), format!("{body}\n\n{FOOTER}")] {
            if invoke(home, &with_body(&body)).status.success() {
                permitted.push(body);
            } else {
                refused(home, &with_body(&body));
            }
        }
    }
    assert!(permitted.is_empty(), "permitted: {permitted:#?}");
}
