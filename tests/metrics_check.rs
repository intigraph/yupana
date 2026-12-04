//! The retention checker must be read-only, including on failure.
use assert_cmd::Command;
use flate2::{write::GzEncoder, Compression};
use sha2::{Digest, Sha256};
use std::{fs, io::Write};

#[test]
fn metrics_check_reports_coverage_and_gap_without_emitting_events() {
    let root = tempfile::tempdir().unwrap();
    let spool = root.path().join("state/metrics.jsonl");
    fs::create_dir(spool.parent().unwrap()).unwrap();
    let body = b"{\"ts\":10}\n{\"ts\":20}\n";
    fs::write(&spool, body).unwrap();
    let run = || {
        let mut cmd = Command::cargo_bin("yupana").unwrap();
        cmd.env("YUPANA_METRICS_PATH", &spool)
            .args(["metrics-check", "--spool"])
            .arg(&spool);
        cmd
    };
    run().assert().failure();
    assert_eq!(fs::read(&spool).unwrap(), body);
    let dir = yupana::metrics_archive::archive_dir(&spool);
    fs::create_dir_all(&dir).unwrap();
    let mut encoder = GzEncoder::new(
        fs::File::create(dir.join("fixture.gz")).unwrap(),
        Compression::default(),
    );
    encoder.write_all(body).unwrap();
    encoder.finish().unwrap();
    let manifest = serde_json::json!({
        "date": "2026-01-01T00:00:00Z", "file": "fixture.gz", "lines": 2,
        "malformed": 0, "first_ts": 10.0, "last_ts": 20.0,
        "sha256": hex::encode(Sha256::digest(body))
    });
    fs::write(dir.join("MANIFEST.jsonl"), format!("{manifest}\n")).unwrap();
    let result = run().output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["oldest_spool_ts"], 10.0);
    assert_eq!(report["newest_archive_ts"], 20.0);
    assert_eq!(fs::read(&spool).unwrap(), body);
    fs::write(&spool, b"{\"ts\":30}\n").unwrap();
    run()
        .assert()
        .failure()
        .stderr(predicates::str::contains("retention gap"));
    assert_eq!(fs::read(&spool).unwrap(), b"{\"ts\":30}\n");
}
