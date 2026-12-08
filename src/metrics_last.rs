//! Small per-kind firing receipts, independent of metrics spool volume/rotation.

use std::io::Write;
use std::path::Path;

/// Best-effort atomic replacement; bookkeeping errors never affect enforcement.
pub(crate) fn record(spool: &Path, kind: &str, ts: u64) {
    if kind.is_empty()
        || kind.len() > 64
        || !kind
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return;
    }
    let dir = spool.with_extension("last");
    let _ = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        let mut pending = tempfile::NamedTempFile::new_in(&dir)?;
        writeln!(pending, "{ts}")?;
        pending.persist(dir.join(format!("{kind}.ts")))?;
        Ok(())
    })();
}
