//! Exclusive temp files shared by the two binary-replacement paths:
//! `update_check::apply_staged` (staged GitHub Release upgrade) and
//! `self_update` (`croft update` from an HTTP ELF). Keeping the naming and
//! permission bits here stops the two paths from drifting apart.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

/// The temp file beside the target. PIDs recycle: a croft killed between
/// open and rename would leave a file that every later process drawing
/// the same PID trips over, so the name carries a clock reading too.
/// Exclusive creation in [`create_exclusive_executable`] still refuses
/// anything planted at the name.
pub(crate) fn temp_beside(dir: &Path) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    dir.join(format!(".croft-update-{}-{nonce}", std::process::id()))
}

/// Create `path` exclusively (`create_new`) with executable permissions
/// (`0755` on Unix), refusing a pre-planted file or symlink rather than
/// following it.
pub(crate) fn create_exclusive_executable(path: &Path) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o755);
    }
    opts.open(path)
}
