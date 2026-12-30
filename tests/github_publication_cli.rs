//! Exercise the installed command protocol without contacting GitHub.
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const FOOTER: &str =
    "-- 🤖🏠 Sent by [Shantytown](https://github.com/intigraph/shantytown) agent `job-7`";

fn request() -> Value {
    json!({"repository_id": 123, "repository": "EXAMPLE-org/any.project",
        "operation": "comment", "target": "issue:42", "agent": "job-7", "body": "private text"})
}

fn configured() -> tempfile::TempDir {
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

#[cfg(unix)]
#[test]
fn writable_settings_cannot_grant_ownership() {
    use std::os::unix::fs::PermissionsExt;
    let home = configured();
    let path = home.path().join(".config/bobbin/config.toml");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o664)).unwrap();
    refused(home.path(), &request().to_string());
}

fn invoke(home: &Path, input: &str) -> Output {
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

fn refused(home: &Path, input: &str) {
    let out = invoke(home, input);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("private"));
}

fn assert_rendered(home: &Path, input: &str, expected: &str) {
    let mut req = request();
    req["body"] = json!(input);
    let out = invoke(home, &req.to_string());
    assert_eq!(out.status.code(), Some(0), "{input:?}: {out:?}");
    assert!(out.stderr.is_empty());
    let reply = json!({"body": expected});
    assert_eq!(out.stdout, serde_json::to_vec(&reply).unwrap(), "{input:?}");
}

#[test]
fn markdown_footer_preserves_internal_crlf_and_trailing_whitespace() {
    let home = configured();
    for (input, expected) in [
        ("private\r\ntext", "private\r\ntext"),
        ("private text\r\n", "private text"),
        ("private text \t", "private text \t"),
    ] {
        assert_rendered(home.path(), input, &format!("{expected}\n\n{FOOTER}"));
    }
}

#[test]
fn existing_crlf_footer_is_idempotent_only_for_verified_owner() {
    let home = configured();
    let body = format!("private text\r\n\r\n{FOOTER}");
    assert_rendered(home.path(), &body, &body);

    let mut req = request();
    req["body"] = json!(body);
    req["repository"] = json!("example-0rg/any.project");
    refused(home.path(), &req.to_string());
}

#[test]
fn duplicate_crlf_footer_is_refused() {
    let home = configured();
    let mut req = request();
    req["body"] = json!(format!("private text\r\n\r\n{FOOTER}\r\n\r\n{FOOTER}"));
    refused(home.path(), &req.to_string());
}

#[test]
fn retries_and_edits_render_exactly_once() {
    let home = configured();
    let mut req = request();
    for operation in ["comment", "review", "reply", "pr-create", "issue-edit"] {
        req["operation"] = json!(operation);
        let out = invoke(home.path(), &req.to_string());
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty());
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(reply, json!({"body":format!("private text\n\n{FOOTER}")}));
        req["body"] = reply["body"].clone();
        req["repository"] = json!("other-lab/different_repo");
    }
}

#[test]
fn refuses_unverified_destination_author_and_authority() {
    let home = configured();
    for (key, value) in [
        ("repository_id", json!(0)),
        ("repository_id", json!(-1)),
        ("repository", json!("example-org.evil/project")),
        ("repository", json!("example-org-evil/project")),
        ("repository", json!("example-org/a/b")),
        ("repository", json!("unknown")),
        ("target", json!("")),
        ("operation", json!("unknown")),
        ("agent", json!("")),
        ("agent", json!("job\n7")),
        ("agent", json!("a`b")),
        ("body", json!(format!("private\n\n{FOOTER}\n\n{FOOTER}"))),
        ("body", json!(format!("private\n\n{FOOTER} edited"))),
        (
            "body",
            json!(format!(
                "private\n\n{}",
                FOOTER.replace("job-7", "controller")
            )),
        ),
        ("owners", json!(["example-org"])),
        ("policy", json!("allow")),
        ("consent", json!(true)),
        ("queued", json!(true)),
        ("queued", json!(false)),
        ("job", json!("job-7")),
        ("author", json!("controller")),
        ("target", json!("UNKNOWN")),
        ("repository_id", json!(true)),
        ("body", json!(" ")),
        ("token", json!("private")),
    ] {
        let mut req = request();
        req[key] = value;
        refused(home.path(), &req.to_string());
    }
}

#[test]
fn strict_bounded_single_object_and_no_checkout_authority() {
    let home = configured();
    let req = request().to_string();
    for bad in [
        "{private",
        &format!("{req}{req}"),
        &format!("{req}{}", " ".repeat(1 << 20)),
        &req.replacen('{', "{\"agent\":\"job-7\",", 1),
        r#"[123,"example-org/repo","comment","issue:42","job-7","private"]"#,
    ] {
        refused(home.path(), bad);
    }
    let dir = home.path().join(".bobbin");
    std::fs::rename(home.path().join(".config/bobbin"), &dir).unwrap();
    refused(home.path(), &req);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir, home.path().join(".config/bobbin")).unwrap();
        refused(home.path(), &req);
    }
}
