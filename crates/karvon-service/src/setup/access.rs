//! Decides who may read the helper's files. Only an administrator may change them.

use std::{io, path::Path};

/// Who may read something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    /// Everyone, who may also run it or look into it.
    Program,
    /// Everyone.
    File,
    /// Only the system.
    Private,
}

#[cfg(unix)]
pub(super) fn set(path: &Path, access: Access) -> io::Result<()> {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    let mode = match access {
        Access::Program => 0o755,
        Access::File => 0o644,
        Access::Private => 0o700,
    };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// Everything is inside a folder of Windows that has the right rules for programs already.
#[cfg(windows)]
pub(super) fn set(path: &Path, access: Access) -> io::Result<()> {
    use std::process::Command;

    use windows::Win32::UI::Shell::FOLDERID_System;

    /// The system and the administrators, by the numbers they have in every language.
    const ONLY: [&str; 2] = ["*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F"];

    if access != Access::Private {
        return Ok(());
    }
    let program = crate::windows::known_folder(&FOLDERID_System)?.join("icacls.exe");
    let output = Command::new(program)
        .arg(path)
        .args(["/inheritance:r", "/grant:r"])
        .args(ONLY)
        .output()?;
    if output.status.success() {
        return Ok(());
    }
    let complaint = String::from_utf8_lossy(&output.stderr);
    Err(io::Error::other(complaint.trim().to_owned()))
}
