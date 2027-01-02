//! Exercise the installed command protocol without contacting GitHub.
mod github_command;
use github_command::{assert_rendered, configured, invoke, refused, request, FOOTER};
use serde_json::{json, Value};

#[cfg(unix)]
#[test]
fn writable_settings_cannot_grant_ownership() {
    use std::os::unix::fs::PermissionsExt;
    let home = configured();
    let path = home.path().join(".config/bobbin/config.toml");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o664)).unwrap();
    refused(home.path(), &request().to_string());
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
