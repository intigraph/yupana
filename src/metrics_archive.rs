//! Durable, content-addressed retention of the metrics rotation slot.
//!
//! Arming: library — `metrics::emit_to` invokes rotation at the spool ceiling.
//! All file locks are nonblocking; ordinary appenders share an inode lock.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

// Closing one descriptor does not release a flock while a duplicate remains
// open (including one inherited during another thread's process spawn).
struct UnlockOnDrop(File);

impl Drop for UnlockOnDrop {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Reject a descriptor opened before rotation changed the active spool inode.
#[cfg(unix)]
fn is_current(file: &File, spool: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let opened = file.metadata()?;
    let current = fs::metadata(spool)?;
    Ok(opened.dev() == current.dev() && opened.ino() == current.ino())
}

#[cfg(not(unix))]
fn is_current(_file: &File, _spool: &Path) -> io::Result<bool> {
    Ok(true)
}

/// Append one whole record, refusing a stale or currently rotating inode.
pub(crate) fn append(spool: &Path, bytes: &[u8]) -> io::Result<()> {
    for _ in 0..3 {
        let file = OpenOptions::new().create(true).append(true).open(spool)?;
        if file.try_lock_shared().is_ok() {
            let mut file = UnlockOnDrop(file);
            if is_current(&file.0, spool)? {
                return file.0.write_all(bytes);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::WouldBlock,
        "metrics rotation in progress",
    ))
}

/// Read-only retention inspection, excluded from deliberate-use metrics.
#[derive(Debug, clap::Args)]
pub struct CheckArgs {
    /// Spool file (defaults to the guard's spool path).
    #[arg(long)]
    pub spool: Option<PathBuf>,
}

impl CheckArgs {
    pub fn run(&self) -> anyhow::Result<()> {
        let path = self
            .spool
            .clone()
            .or_else(crate::metrics::spool_path)
            .ok_or_else(|| anyhow::anyhow!("metrics spool path is unknown"))?;
        println!("{}", serde_json::to_string(&check(&path)?)?);
        Ok(())
    }
}

/// Default archive location, outside the spool directory, separated by spool name.
#[must_use]
pub fn archive_dir(spool: &Path) -> PathBuf {
    if spool.is_relative() {
        if let Ok(cwd) = std::env::current_dir() {
            return archive_dir(&cwd.join(spool));
        }
    }
    let parent = spool
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = parent.file_name().unwrap_or(std::ffi::OsStr::new("yupana"));
    let mut sibling = name.to_os_string();
    sibling.push("-archive");
    parent
        .parent()
        .unwrap_or(Path::new("."))
        .join(sibling)
        .join(
            spool
                .file_name()
                .unwrap_or(std::ffi::OsStr::new("metrics.jsonl")),
        )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Summary {
    pub lines: u64,
    pub malformed: u64,
    pub first_ts: Option<f64>,
    pub last_ts: Option<f64>,
    pub sha256: String,
}

/// Count every physical row and hash the exact bytes, including malformed rows.
fn summarize(reader: impl Read) -> io::Result<Summary> {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let mut hash = Sha256::new();
    let mut result = Summary {
        lines: 0,
        malformed: 0,
        first_ts: None,
        last_ts: None,
        sha256: String::new(),
    };
    while reader.read_until(b'\n', &mut line)? != 0 {
        hash.update(&line);
        result.lines += 1;
        let ts = serde_json::from_slice::<serde_json::Value>(&line)
            .ok()
            .and_then(|v| v.get("ts").and_then(serde_json::Value::as_f64))
            .filter(|ts| ts.is_finite());
        if let Some(ts) = ts {
            result.first_ts = Some(result.first_ts.map_or(ts, |old| old.min(ts)));
            result.last_ts = Some(result.last_ts.map_or(ts, |old| old.max(ts)));
        } else {
            result.malformed += 1;
        }
        line.clear();
    }
    result.sha256 = hex::encode(hash.finalize());
    Ok(result)
}

#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    date: String,
    file: String,
    #[serde(flatten)]
    summary: Summary,
}

fn manifest(dir: &Path) -> anyhow::Result<Vec<Entry>> {
    match fs::read(dir.join("MANIFEST.jsonl")) {
        Ok(bytes) => BufReader::new(bytes.as_slice())
            .lines()
            .map(|line| Ok(serde_json::from_str(&line?)?))
            .collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn verify(dir: &Path, entry: &Entry) -> anyhow::Result<()> {
    // Manifest filenames are data, never a path outside the archive directory.
    anyhow::ensure!(
        Path::new(&entry.file).components().count() == 1
            && entry.file.ends_with(".gz")
            && !entry.file.starts_with('.'),
        "invalid archive filename"
    );
    let actual = summarize(GzDecoder::new(File::open(dir.join(&entry.file))?))?;
    anyhow::ensure!(
        actual == entry.summary,
        "archive integrity mismatch: {}",
        entry.file
    );
    Ok(())
}

fn archive(source: &Path, dir: &Path) -> anyhow::Result<()> {
    let summary = summarize(File::open(source)?)?;
    let mut entries = manifest(dir)?;
    if let Some(entry) = entries.iter().find(|e| e.summary.sha256 == summary.sha256) {
        verify(dir, entry)?;
        return Ok(());
    }
    let date = chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%S%.fZ")
        .to_string();
    let filename = format!("{}-{}.jsonl.gz", &date[..10], summary.sha256);
    let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
    let mut encoder = GzEncoder::new(temporary.as_file_mut(), Compression::default());
    io::copy(&mut File::open(source)?, &mut encoder)?;
    encoder.finish()?.sync_all()?;
    // A changing source must never authorize overwriting the rotation slot.
    anyhow::ensure!(
        summarize(GzDecoder::new(File::open(temporary.path())?))? == summary,
        "spool changed while archiving"
    );
    temporary.persist(dir.join(&filename))?;
    entries.push(Entry {
        date,
        file: filename,
        summary,
    });
    // Replace the manifest atomically, rather than leaving a partial JSON line
    // on a crash. A blob orphaned before this point is safe to regenerate.
    let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
    for entry in entries {
        serde_json::to_writer(temporary.as_file_mut(), &entry)?;
        temporary.write_all(b"\n")?;
    }
    temporary.as_file().sync_all()?;
    temporary.persist(dir.join("MANIFEST.jsonl"))?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

/// Archive the previous slot before replacing it, and the new slot afterward.
/// Any failure prevents the next destructive rename. No lock wait or output.
pub(crate) fn rotate(spool: &Path, ceiling: u64) -> anyhow::Result<()> {
    if fs::metadata(spool)?.len() <= ceiling {
        return Ok(());
    }
    let dir = archive_dir(spool);
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&dir)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("rotation.lock"))?;
    lock.try_lock()?;
    let _lock = UnlockOnDrop(lock);
    // A competing rotator may already have installed a small live file.
    if fs::metadata(spool)?.len() <= ceiling {
        return Ok(());
    }
    let old = spool.with_extension("jsonl.old");
    match File::open(&old) {
        Ok(file) => {
            file.try_lock()?;
            let _file = UnlockOnDrop(file);
            archive(&old, &dir)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    let current = File::open(spool)?;
    current.try_lock()?;
    let current = UnlockOnDrop(current);
    if current.0.metadata()?.len() <= ceiling || !is_current(&current.0, spool)? {
        return Ok(());
    }
    fs::rename(spool, &old)?;
    archive(&old, &dir)?;
    Ok(())
}

/// Coverage observed by the read-only checker. Missing timestamps are errors.
#[derive(Debug, Serialize)]
pub struct Coverage {
    pub oldest_spool_ts: f64,
    pub newest_archive_ts: f64,
    pub archives: usize,
    pub malformed_spool_rows: u64,
}

/// Fail on missing/corrupt archives, unknown ranges, or an archive behind the
/// oldest timestamp retained in `.old` and the active spool.
pub fn check(spool: &Path) -> anyhow::Result<Coverage> {
    let dir = archive_dir(spool);
    let entries = manifest(&dir)?;
    anyhow::ensure!(!entries.is_empty(), "no metrics archives");
    let mut newest: Option<f64> = None;
    for entry in &entries {
        verify(&dir, entry)?;
        let ts = entry
            .summary
            .last_ts
            .ok_or_else(|| anyhow::anyhow!("archive has no valid timestamps"))?;
        newest = Some(newest.map_or(ts, |old| old.max(ts)));
    }
    let mut oldest: Option<f64> = None;
    let mut malformed = 0;
    for path in [spool.with_extension("jsonl.old"), spool.to_path_buf()] {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        let summary = summarize(file)?;
        malformed += summary.malformed;
        if summary.lines == 0 {
            continue;
        }
        let ts = summary
            .first_ts
            .ok_or_else(|| anyhow::anyhow!("spool has no valid timestamps"))?;
        oldest = Some(oldest.map_or(ts, |old| old.min(ts)));
    }
    let oldest = oldest.ok_or_else(|| anyhow::anyhow!("no timestamped spool records"))?;
    let newest = newest.expect("nonempty validated manifest");
    anyhow::ensure!(
        newest >= oldest,
        "metrics retention gap: archive ends at {newest}, spool starts at {oldest}"
    );
    Ok(Coverage {
        oldest_spool_ts: oldest,
        newest_archive_ts: newest,
        archives: entries.len(),
        malformed_spool_rows: malformed,
    })
}

#[cfg(test)]
#[path = "metrics_archive_tests.rs"]
mod tests;
