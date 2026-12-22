//! `croft update`: explicit in-place update from the configured HTTP ELF URL.

use super::*;
use crate::build_meta::format::format_beijing;
use crate::self_update::{self, Outcome, UpdateOptions};
use std::io::Write;

/// Run `croft update` and print its normal-exit report.
///
/// Fatal errors are returned as `Err` so the caller prints one line and exits
/// non-zero; remote unavailability and `--check` outcomes return `Ok(())`.
pub(super) fn update_command(check: bool, force: bool, url: Option<String>) -> Result<()> {
    if !cfg!(any(target_os = "linux", target_os = "android")) {
        println!(
            "croft update: only supported for ELF binaries on Linux/Android; local binary not changed"
        );
        return Ok(());
    }
    let env_url = std::env::var(self_update::URL_ENV).ok();
    let url = self_update::resolve_url(url.as_deref(), env_url.as_deref());
    let target = self_update::running_exe().map_err(anyhow::Error::msg)?;
    let options = UpdateOptions {
        url,
        target,
        check,
        force,
    };
    let mut drew_progress = false;
    let result = {
        let mut progress = |done: u64, total: u64| {
            drew_progress = true;
            let pct = if total == 0 {
                100
            } else {
                done.saturating_mul(100) / total
            };
            print!(
                "\rDownloading croft: {pct:3}% ({} / {})",
                size_label(done),
                size_label(total)
            );
            let _ = std::io::stdout().flush();
        };
        self_update::run_update_with_progress(&options, &mut progress)
    };
    if drew_progress {
        println!();
    }
    print_outcome(result.map_err(anyhow::Error::msg)?);
    Ok(())
}

/// Byte count for the download progress line.
fn size_label(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB)
    } else if bytes as f64 >= KIB {
        format!("{:.1} KiB", bytes as f64 / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Print the times and result of one update run.
fn print_outcome(outcome: Outcome) {
    match outcome {
        Outcome::RemoteUnavailable { local, reason } => {
            println!("local build:  {}", format_beijing(local.unix_secs));
            println!("croft update: remote unavailable: {reason}; local binary not changed");
        }
        Outcome::Checked {
            local,
            remote,
            newer,
        } => {
            println!("local build:  {}", format_beijing(local.unix_secs));
            println!("remote build: {}", format_beijing(remote.unix_secs));
            if newer {
                println!("update available: remote build is newer");
            } else {
                println!("no update: remote build is not newer than local");
            }
        }
        Outcome::UpToDate { local, remote } => {
            println!("local build:  {}", format_beijing(local.unix_secs));
            println!("remote build: {}", format_beijing(remote.unix_secs));
            println!("no update: remote build is not newer than local");
        }
        Outcome::Updated {
            local,
            remote,
            target,
        } => {
            println!("local build:  {}", format_beijing(local.unix_secs));
            println!("remote build: {}", format_beijing(remote.unix_secs));
            println!(
                "updated {}; re-run croft to use the new build",
                target.display()
            );
        }
        Outcome::ChangedDuringDownload { local, remote } => {
            println!("local build:  {}", format_beijing(local.unix_secs));
            println!("remote build: {}", format_beijing(remote.unix_secs));
            println!("remote binary changed while downloading; local binary not changed");
        }
    }
}
