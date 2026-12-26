#![cfg(unix)]

use super::super::{evaluate_with, Outcome};
use super::*;
use crate::policy::Mode;
use crate::project_poll::decode_poll_policies;
use serde_json::json;
use std::fs;
use std::os::unix::fs::PermissionsExt;

fn guard(name: &str, verify: impl Fn() -> Proof) -> Outcome {
    let body = json!({"results":{"bindings":[{
        "policy":{"value":"watch"}, "pattern":{"value":"gh run watch"},
        "matchType":{"value":"must-match"}, "effect":{"value":"deny"},
        "constraintClass":{"value":"hard"}, "verificationPoint":{"value":"PAG"},
        "exemptVerifiedEphemeral":{"value":"true"}
    }]}});
    let policies = decode_poll_policies(&body.to_string()).unwrap();
    evaluate_with(
        &policies,
        "gh run watch",
        Some(name),
        false,
        Mode::Enforce,
        verify,
    )
}

fn record(name: &str) -> serde_json::Value {
    json!({"identity_version":1,"extra":true,"name":name,"state":"live","session_process":{"pid":42,"start":700,"boot":"boot"}})
}

fn write_record(path: impl AsRef<Path>, data: impl AsRef<[u8]>) {
    // A permissive umask must not invalidate the positive controls.
    fs::write(path.as_ref(), data).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
    root
}

fn check(root: &Path, name: &str, parent: u32) -> Outcome {
    guard(name, || {
        verify_at(root, name, |s| {
            ancestry(s, "boot", parent, |pid| match pid {
                43 => Some((42, 701)),
                42 => Some((1, 700)),
                77 => Some((1, 990)),
                _ => None,
            })
        })
    })
}

fn denied(result: Outcome, reason: &str) {
    let Outcome::Deny(text) = result else {
        panic!("expected a refusal, got {result:?}");
    };
    assert!(text.contains(&format!("not proven: {reason}")), "{text}");
}

#[test]
fn only_live_records_with_a_matching_ancestor_exempt() {
    let root = fixture();
    for name in ["raptor-example", "eph-task-example"] {
        let path = root.path().join(format!("{name}.json"));
        let mut job = record(name);
        for state in ["launching", "live", "ending"] {
            job["state"] = json!(state);
            write_record(&path, job.to_string());
            assert_eq!(check(root.path(), name, 43), Outcome::Allow);
        }
        // A server parented by init has no session ancestor, even with
        // the exact name and the caller's own directory as the workspace.
        job["workspace"] = json!(std::env::current_dir().unwrap());
        write_record(&path, job.to_string());
        denied(
            check(root.path(), name, 77),
            "session is not a hook ancestor",
        );
        denied(check(root.path(), name, 99), "cannot read hook ancestry");
    }
}

#[test]
fn missing_or_invalid_evidence_explains_refusal() {
    let root = fixture();
    let root = root.path();
    for name in ["worker", "raptor-example"] {
        denied(check(root, name, 43), "missing or unreadable job record");
    }
    for name in ["../worker", "a/b", "..", ""] {
        denied(check(root, name, 43), "invalid agent name");
    }
    let path = root.join("job.json");
    write_record(&path, "{");
    denied(check(root, "job", 43), "invalid job record");
    for (key, value, reason) in [
        ("name", json!("other"), "job name mismatch"),
        ("state", json!("ended"), "job is not live"),
        ("session_process", json!(null), "invalid job record"),
        ("session_process", json!({"pid":42}), "invalid job record"),
        (
            "session_process",
            json!({"pid":42,"start":699,"boot":"boot"}),
            "session start mismatch",
        ),
        (
            "session_process",
            json!({"pid":42,"start":700,"boot":"old"}),
            "boot identity mismatch",
        ),
    ] {
        let mut job = record("job");
        job[key] = value;
        write_record(&path, job.to_string());
        denied(check(root, "job", 43), reason);
    }
}

#[test]
fn refuses_symlink_to_valid_record() {
    let root = fixture();
    let path = root.path().join("record");
    write_record(&path, record("job").to_string());
    std::os::unix::fs::symlink(path, root.path().join("job.json")).unwrap();
    denied(
        check(root.path(), "job", 43),
        "missing or unreadable job record",
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn actual_parent_and_boot_match() {
    let root = fixture();
    let (pid, _) = platform::process(std::process::id()).unwrap();
    let (_, start) = platform::process(pid).unwrap();
    let boot = platform::boot().unwrap();
    let mut job = record("job");
    job["session_process"] = json!({"pid":pid,"start":start,"boot":boot});
    write_record(root.path().join("job.json"), job.to_string());
    let begin = std::time::Instant::now();
    for _ in 0..100 {
        verify_at(root.path(), "job", verify_session).unwrap();
    }
    eprintln!("mean job verification time {:?}", begin.elapsed() / 100);
}

#[test]
fn only_versioned_objects_with_unique_keys_count() {
    let dir = fixture();
    let reject = |data: String| {
        write_record(dir.path().join("job.json"), &data);
        assert!(
            matches!(check(dir.path(), "job", 43), Outcome::Deny(_)),
            "{data}"
        );
    };
    let mut job = record("job");
    job.as_object_mut().unwrap().remove("identity_version");
    reject(job.to_string());
    for version in [
        json!(0),
        json!(2),
        json!("1"),
        json!(1.0),
        json!(true),
        json!(null),
        json!([]),
        json!({}),
    ] {
        job["identity_version"] = version;
        reject(job.to_string());
    }
    for value in [
        json!(["job", "live", [42, 700, "boot"]]),
        json!([42, 700, "boot"]),
        json!("job"),
        json!(1),
        json!(true),
        json!(null),
    ] {
        reject(value.to_string());
        let mut job = record("job");
        job["session_process"] = value;
        reject(job.to_string());
    }
    let good = record("job").to_string();
    reject(format!("{good}{good}"));
    for key in ["identity_version", "name", "boot", "extra"] {
        let tag = format!(r#""{key}":"#);
        reject(good.replace(&tag, &format!(r#"{tag}null,{tag}"#)));
    }
    for field in [
        "name",
        "state",
        "session_process/pid",
        "session_process/start",
        "session_process/boot",
    ] {
        let mut job = record("job");
        *job.pointer_mut(&format!("/{field}")).unwrap() = json!(false);
        reject(job.to_string());
    }
}

#[test]
fn checks_both_modes_directory_link_and_read_limit() {
    use std::os::unix::fs::symlink;
    let dir = fixture();
    let path = dir.path().join("job.json");
    let mut data = record("job").to_string();
    data.extend(std::iter::repeat_n(' ', 1024 * 1024 - data.len()));
    write_record(&path, &data);
    let rejected = |root: &Path| assert!(matches!(check(root, "job", 43), Outcome::Deny(_)));
    assert_eq!(check(dir.path(), "job", 43), Outcome::Allow);
    let parent = fixture();
    let link = parent.path().join("link");
    symlink(dir.path(), &link).unwrap();
    rejected(&link);
    rejected(&link.join("."));
    for target in [path.as_path(), dir.path()] {
        for mode in [0o720, 0o702] {
            fs::set_permissions(target, fs::Permissions::from_mode(mode)).unwrap();
            rejected(dir.path());
        }
        fs::set_permissions(target, fs::Permissions::from_mode(0o700)).unwrap();
    }
    data.push(' ');
    write_record(path, data);
    rejected(dir.path());
}

#[test]
fn owner_must_match_for_directory_and_file() {
    use std::os::unix::fs::MetadataExt;
    let dir = fixture();
    let path = dir.path().join("job.json");
    write_record(&path, "{}");
    for target in [dir.path(), path.as_path()] {
        let metadata = target.metadata().unwrap();
        assert!(trusted(&metadata, metadata.uid()));
        assert!(!trusted(&metadata, metadata.uid() ^ 1));
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn only_an_absolute_environment_directory_can_prove_a_job() {
    const KEY: &str = "YUPANA_JOB_RECORD_DIR";
    const CHILD: &str = "YUPANA_TEST_EXPECT_PROOF";
    if let Ok(expected) = std::env::var(CHILD) {
        assert_eq!(verify(Some("job")).is_ok(), expected == "yes");
        return;
    }

    // Isolate process-wide environment and working directory in a child.
    let (workspace, config) = crate::config::config_test::poll_config_fixture();
    let dir = workspace.path().join("records");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let pid = std::process::id();
    let (_, start) = platform::process(pid).unwrap();
    let mut job = record("job");
    job["session_process"] = json!({"pid":pid,"start":start,"boot":platform::boot().unwrap()});
    write_record(dir.join("job.json"), job.to_string());
    fs::write(
        config,
        format!("[yupana.policy]\njob_record_dir = {dir:?}\n"),
    )
    .unwrap();
    for value in [
        None,
        Some(Path::new("")),
        Some(Path::new("records")),
        Some(dir.as_path()),
    ] {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child
            .current_dir(workspace.path())
            .env_remove(KEY)
            .env(
                CHILD,
                if value == Some(dir.as_path()) {
                    "yes"
                } else {
                    "no"
                },
            )
            .args(["--exact", std::thread::current().name().unwrap()]);
        if let Some(value) = value {
            child.env(KEY, value);
        }
        let output = child.output().unwrap();
        let log = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && log.contains("1 passed"),
            "{value:?}: {log}"
        );
    }
}
