//! Local evidence for a status-poll exemption, read in the hook process.

use serde::{de, Deserialize};
use serde_json::Value;
use std::path::Path;

pub(super) type Proof = Result<(), &'static str>;

#[derive(Deserialize)]
struct Record {
    identity_version: u32,
    name: String,
    state: String,
    session_process: Session,
}

#[derive(Deserialize)]
struct Session {
    pid: u32,
    start: u64,
    boot: String,
}

// Derived structs also accept positional arrays, and a plain JSON map
// silently overwrites duplicate keys. Preserve only objects, strings and
// unsigned integers for typed decoding. Traverse even ignored extensions.
struct Unique(Value);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(RecordVisitor).map(Self)
    }
}

struct RecordVisitor;

impl<'de> de::Visitor<'de> for RecordVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JSON with unique keys")
    }

    fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<Value, M::Error> {
        let mut fields = serde_json::Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if fields.contains_key(&key) {
                return Err(de::Error::custom("duplicate job record key"));
            }
            fields.insert(key, map.next_value::<Unique>()?.0);
        }
        Ok(Value::Object(fields))
    }

    fn visit_seq<S: de::SeqAccess<'de>>(self, mut seq: S) -> Result<Value, S::Error> {
        while seq.next_element::<Unique>()?.is_some() {}
        Ok(Value::Null)
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_i64<E>(self, _: i64) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, _: bool) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
}

pub(super) fn verify(agent: Option<&str>) -> Proof {
    let name = agent.ok_or("missing agent name")?;
    let root = std::env::var_os("YUPANA_JOB_RECORD_DIR").ok_or("missing job record directory")?;
    verify_at(Path::new(&root), name, verify_session)
}

fn verify_session(session: &Session) -> Proof {
    let boot = platform::boot().ok_or("cannot read boot identity")?;
    let (parent, _) = platform::process(std::process::id()).ok_or("cannot read hook parent")?;
    ancestry(session, &boot, parent, platform::process)
}

fn verify_at(root: &Path, name: &str, check: impl FnOnce(&Session) -> Proof) -> Proof {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("invalid agent name");
    }
    if !root.is_absolute() {
        return Err("invalid job record directory");
    }
    let bytes = read_record(root, name)?;
    let unique: Unique = serde_json::from_slice(&bytes).map_err(|_| "invalid job record")?;
    let record: Record = serde_json::from_value(unique.0).map_err(|_| "invalid job record")?;
    if record.identity_version != 1 {
        return Err("unsupported job identity version");
    }
    if record.name != name {
        return Err("job name mismatch");
    }
    if !matches!(record.state.as_str(), "launching" | "live" | "ending") {
        return Err("job is not live");
    }
    check(&record.session_process)
}

#[cfg(not(unix))]
fn read_record(_: &Path, _: &str) -> Result<Vec<u8>, &'static str> {
    Err("cannot check job record ownership")
}

#[cfg(unix)]
fn trusted(metadata: &std::fs::Metadata, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    metadata.uid() == uid && metadata.mode() & 0o022 == 0
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn read_record(root: &Path, name: &str) -> Result<Vec<u8>, &'static str> {
    use std::fs::File;
    use std::io::Read;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::OpenOptionsExt;

    const LIMIT: u64 = 1024 * 1024;
    const FLAGS: i32 = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    // Remove trailing separators and "." so O_NOFOLLOW checks the directory itself.
    let path: std::path::PathBuf = root.components().collect();
    let dir = File::options()
        .read(true)
        .custom_flags(FLAGS | libc::O_DIRECTORY)
        .open(path)
        .map_err(|_| "missing or unreadable job record directory")?;
    // SAFETY: geteuid takes no arguments and always succeeds.
    let uid = unsafe { libc::geteuid() };
    if !dir.metadata().is_ok_and(|m| m.is_dir() && trusted(&m, uid)) {
        return Err("untrusted job record directory");
    }

    let leaf = std::ffi::CString::new(format!("{name}.json")).map_err(|_| "invalid agent name")?;
    // SAFETY: the checked directory and single NUL-terminated component
    // remain live throughout openat. No creation flag needs a mode argument.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            leaf.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | FLAGS,
        )
    };
    if fd < 0 {
        return Err("missing or unreadable job record");
    }
    // SAFETY: openat returned a fresh descriptor owned solely by this File.
    let file = unsafe { File::from_raw_fd(fd) };
    let metadata = file.metadata().map_err(|_| "cannot inspect job record")?;
    if !metadata.is_file() || !trusted(&metadata, uid) {
        return Err("untrusted job record");
    }
    let size = metadata.len();
    if size > LIMIT {
        return Err("job record too large");
    }
    let mut bytes = Vec::new();
    (&file)
        .take(size)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read job record")?;
    if bytes.len() as u64 != size
        || !file
            .metadata()
            .is_ok_and(|m| m.len() == size && trusted(&m, uid))
    {
        return Err("job record changed");
    }
    Ok(bytes)
}

fn ancestry(
    session: &Session,
    boot: &str,
    mut pid: u32,
    process: impl Fn(u32) -> Option<(u32, u64)>,
) -> Proof {
    if boot.is_empty() || boot != session.boot {
        return Err("boot identity mismatch");
    }
    // Bound the walk even if processes disappear and PIDs are reused.
    for _ in 0..256 {
        if pid <= 1 {
            return Err("session is not a hook ancestor");
        }
        let (parent, start) = process(pid).ok_or("cannot read hook ancestry")?;
        if pid == session.pid {
            return (start == session.start)
                .then_some(())
                .ok_or("session start mismatch");
        }
        pid = parent;
    }
    Err("hook ancestry too deep")
}

#[cfg(target_os = "linux")]
mod platform {
    pub(super) fn boot() -> Option<String> {
        let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
        Some(id.trim_end().to_owned())
    }

    pub(super) fn process(pid: u32) -> Option<(u32, u64)> {
        stat(&std::fs::read(format!("/proc/{pid}/stat")).ok()?)
    }

    fn stat(bytes: &[u8]) -> Option<(u32, u64)> {
        // comm may contain parentheses, whitespace and non-UTF8 bytes.
        let end = bytes.iter().rposition(|&b| b == b')')?;
        let mut fields = std::str::from_utf8(&bytes[end + 1..])
            .ok()?
            .split_ascii_whitespace();
        let parent = fields.nth(1)?.parse().ok()?; // field 4
        Some((parent, fields.nth(17)?.parse().ok()?)) // field 22
    }

    #[test]
    fn stat_uses_last_parenthesis() {
        assert_eq!(
            stat(b"17 (a ) b\xff) S 42 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 987 23"),
            Some((42, 987))
        );
    }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod platform {
    pub(super) fn boot() -> Option<String> {
        let mut buf = [0u8; 37];
        let mut len = buf.len();
        // SAFETY: the name is NUL-terminated, the output buffer has len
        // writable bytes, and no new value is supplied.
        let result = unsafe {
            libc::sysctlbyname(
                c"kern.bootsessionuuid".as_ptr(),
                buf.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if result != 0 || len != buf.len() || buf[36] != 0 {
            return None;
        }
        Some(std::str::from_utf8(&buf[..36]).ok()?.to_owned())
    }

    pub(super) fn process(pid: u32) -> Option<(u32, u64)> {
        let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
        let size = i32::try_from(std::mem::size_of_val(&info)).ok()?;
        // SAFETY: PROC_PIDTBSDINFO writes a proc_bsdinfo into a suitably
        // aligned buffer. Only read it on a full-size return.
        let info = unsafe {
            if libc::proc_pidinfo(
                pid.try_into().ok()?,
                libc::PROC_PIDTBSDINFO,
                0,
                info.as_mut_ptr().cast(),
                size,
            ) != size
            {
                return None;
            }
            info.assume_init()
        };
        let start = info
            .pbi_start_tvsec
            .checked_mul(1_000_000)?
            .checked_add(info.pbi_start_tvusec)?;
        Some((info.pbi_ppid, start))
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod platform {
    pub(super) fn boot() -> Option<String> {
        None
    }
    pub(super) fn process(_: u32) -> Option<(u32, u64)> {
        None
    }
}

#[cfg(test)]
#[path = "poll_identity_test.rs"]
mod tests;
