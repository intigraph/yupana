//! Local evidence for a status-poll exemption, read in the hook process.

use serde::Deserialize;
use std::path::Path;

pub(super) type Proof = Result<(), &'static str>;

#[derive(Deserialize)]
struct Record {
    name: String,
    state: String,
    session_process: Option<Session>,
}

#[derive(Deserialize)]
struct Session {
    pid: u32,
    start: u64,
    boot: String,
}

pub(super) fn verify(agent: Option<&str>) -> Proof {
    let name = agent.ok_or("missing agent name")?;
    let root = std::env::var_os("SHANTY_ROOT").ok_or("missing launcher root")?;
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
        return Err("invalid launcher root");
    }
    let path = root.join("ephemeral").join(format!("{name}.json"));
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|_| "missing or unreadable job record")?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err("job record is not a regular file");
    }
    let record: Record =
        serde_json::from_reader(std::io::BufReader::new(file)).map_err(|_| "invalid job record")?;
    if record.name != name {
        return Err("job name mismatch");
    }
    if !matches!(record.state.as_str(), "launching" | "live" | "ending") {
        return Err("job is not live");
    }
    check(&record.session_process.ok_or("missing session process")?)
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
