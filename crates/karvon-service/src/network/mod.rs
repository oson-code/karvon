//! What the engine leaves to others: the system's DNS settings, and the traces of a crash.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use std::{ffi::OsStr, process::Stdio};

use tokio::process::Command;

#[cfg(target_os = "linux")]
pub(crate) use linux::{EngineDns, clean_up};
#[cfg(target_os = "macos")]
pub(crate) use macos::{EngineDns, clean_up};
#[cfg(windows)]
pub(crate) use windows::{EngineDns, clean_up};

/// Runs a program that may be missing, and whose failure changes nothing.
async fn succeeds(program: impl AsRef<OsStr>, args: &[&str]) -> bool {
    let status = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
    status.is_ok_and(|status| status.success())
}
