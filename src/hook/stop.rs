//! `yupana hook stop` (`Stop`): report touched repositories that still hold
//! uncommitted or unpushed work. See [`crate::stop_check`].

use std::io::Read;
use std::path::{Path, PathBuf};

/// Run the check. Report-only: stdout stays empty and the exit code is 0, so
/// no harness can read this as a request to continue.
pub fn run_stop(config_override: Option<&Path>) -> anyhow::Result<()> {
    let mut buf = String::new();
    std::io::stdin().lock().read_to_string(&mut buf).ok();
    let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    crate::stop_check::run(&buf, &root, config_override);
    Ok(())
}
