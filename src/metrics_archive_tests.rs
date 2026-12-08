use super::*;

#[test]
#[cfg(unix)]
fn lock_scope_releases_shared_and_exclusive_locks_despite_duplicate_descriptors() {
    for shared in [false, true] {
        let (_root, spool) = fixture();
        let file = File::create(&spool).unwrap();
        if shared {
            file.try_lock_shared().unwrap();
        } else {
            file.try_lock().unwrap();
        }
        // A duplicate models the open file description inherited by a child.
        let duplicate = file.try_clone().unwrap();
        let contender = File::open(&spool).unwrap();
        drop(file);
        assert!(matches!(
            contender.try_lock(),
            Err(fs::TryLockError::WouldBlock)
        ));
        drop(UnlockOnDrop(duplicate));
        contender.try_lock().unwrap();
        contender.unlock().unwrap();
    }
}

#[test]
fn active_appender_prevents_rotation_and_stale_descriptor_is_rejected() {
    let (_root, spool) = fixture();
    fs::write(&spool, b"{\"ts\":1}\n").unwrap();
    let writer = OpenOptions::new().append(true).open(&spool).unwrap();
    writer.try_lock_shared().unwrap();
    assert!(rotate(&spool, 1).is_err());
    assert!(spool.exists());
    writer.unlock().unwrap();
    rotate(&spool, 1).unwrap();
    fs::write(&spool, b"{\"ts\":2}\n").unwrap();
    #[cfg(unix)]
    assert!(!is_current(&writer, &spool).unwrap());
    append(&spool, b"{\"ts\":3}\n").unwrap();
    assert_eq!(summarize(File::open(&spool).unwrap()).unwrap().lines, 2);
    assert_eq!(check(&spool).unwrap().newest_archive_ts, 1.0);
}

fn fixture() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let spool = root.path().join("state/metrics.jsonl");
    fs::create_dir(spool.parent().unwrap()).unwrap();
    (root, spool)
}

#[test]
fn rotation_preserves_every_generation_and_counts_malformed_rows() {
    let (_root, spool) = fixture();
    let a = b"{\"ts\":1.5}\nbroken\n{\"ts\":2}\n";
    let b = b"{\"ts\":3}\n{\"ts\":4}\n";
    let c = b"{\"ts\":5}\n";
    fs::write(spool.with_extension("jsonl.old"), a).unwrap();
    fs::write(&spool, b).unwrap();
    rotate(&spool, 1).unwrap();
    fs::write(&spool, c).unwrap();
    rotate(&spool, 1).unwrap();
    fs::write(&spool, b"{\"ts\":6}\n").unwrap();
    let dir = archive_dir(&spool);
    assert!(!dir.starts_with(spool.parent().unwrap()));
    let entries = manifest(&dir).unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].summary.lines, 3);
    assert_eq!(entries[0].summary.malformed, 1);
    assert_eq!(entries[0].summary.first_ts, Some(1.5));
    assert_eq!(entries[0].summary.last_ts, Some(2.0));
    for (entry, expected) in entries
        .iter()
        .zip([a.as_slice(), b.as_slice(), c.as_slice()])
    {
        let mut bytes = Vec::new();
        GzDecoder::new(File::open(dir.join(&entry.file)).unwrap())
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(bytes, expected);
        assert_eq!(entry.summary.sha256, hex::encode(Sha256::digest(expected)));
    }
    assert_eq!(check(&spool).unwrap().oldest_spool_ts, 5.0);
}

#[test]
fn unchanged_hash_is_not_archived_twice() {
    let (_root, spool) = fixture();
    for _ in 0..3 {
        fs::write(&spool, b"{\"ts\":1}\n").unwrap();
        rotate(&spool, 1).unwrap();
    }
    assert_eq!(manifest(&archive_dir(&spool)).unwrap().len(), 1);
}

#[test]
fn archive_failure_preserves_old_and_live_and_emit_stays_silent() {
    let (_root, spool) = fixture();
    fs::write(&spool, b"{\"ts\":2}\n").unwrap();
    let old = spool.with_extension("jsonl.old");
    fs::write(&old, b"{\"ts\":1}\n").unwrap();
    fs::write(
        archive_dir(&spool).parent().unwrap(),
        b"cannot create directory",
    )
    .unwrap();
    assert!(rotate(&spool, 1).is_err());
    assert_eq!(fs::read(&old).unwrap(), b"{\"ts\":1}\n");
    assert_eq!(fs::read(&spool).unwrap(), b"{\"ts\":2}\n");
    crate::metrics::emit_to(&spool, "guard", &[]);
    assert_eq!(summarize(File::open(&spool).unwrap()).unwrap().lines, 2);
}

#[test]
fn checker_rejects_missing_stale_unknown_and_corrupt_archives() {
    let (_root, spool) = fixture();
    fs::write(&spool, b"{\"ts\":1}\n").unwrap();
    assert!(check(&spool).is_err());
    rotate(&spool, 1).unwrap();
    fs::write(&spool, b"{\"ts\":2}\n").unwrap();
    assert!(check(&spool).is_ok());
    fs::remove_file(spool.with_extension("jsonl.old")).unwrap();
    assert!(check(&spool)
        .unwrap_err()
        .to_string()
        .contains("retention gap"));
    fs::write(&spool, b"nonsense\n").unwrap();
    assert!(check(&spool)
        .unwrap_err()
        .to_string()
        .contains("no valid timestamps"));
    let dir = archive_dir(&spool);
    let entries = manifest(&dir).unwrap();
    fs::write(dir.join(&entries[0].file), b"truncated gzip").unwrap();
    assert!(check(&spool).is_err());
    fs::write(dir.join("MANIFEST.jsonl"), b"{partial").unwrap();
    assert!(check(&spool).is_err());
}

#[test]
fn competing_rotation_does_not_wait_or_overwrite() {
    let (_root, spool) = fixture();
    fs::write(&spool, b"{\"ts\":2}\n").unwrap();
    let dir = archive_dir(&spool);
    fs::create_dir_all(&dir).unwrap();
    let lock = File::create(dir.join("rotation.lock")).unwrap();
    lock.try_lock().unwrap();
    assert!(rotate(&spool, 1).is_err());
    assert!(spool.exists());
    assert!(!spool.with_extension("jsonl.old").exists());
}

#[test]
fn corrupted_existing_archive_prevents_destructive_rotation() {
    let (_root, spool) = fixture();
    fs::write(&spool, b"{\"ts\":1}\n").unwrap();
    rotate(&spool, 1).unwrap();
    let dir = archive_dir(&spool);
    let entries = manifest(&dir).unwrap();
    fs::remove_file(dir.join(&entries[0].file)).unwrap();
    fs::write(&spool, b"{\"ts\":2}\n").unwrap();
    assert!(rotate(&spool, 1).is_err());
    assert_eq!(
        fs::read(spool.with_extension("jsonl.old")).unwrap(),
        b"{\"ts\":1}\n"
    );
    assert_eq!(fs::read(&spool).unwrap(), b"{\"ts\":2}\n");
}
