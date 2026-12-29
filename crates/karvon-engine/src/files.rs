//! Writes the app's own files, which hold passwords and links that work like passwords.

use std::{fs, io, path::Path};

/// Creates `dir` for this user only.
///
/// # Errors
///
/// Fails if the folder cannot be created or closed to other users.
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    // On Windows the user's own folders are already closed to others.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Replaces `file` in one step, so that a crash never leaves half of it.
///
/// # Errors
///
/// Fails if the file cannot be written.
pub fn write(file: &Path, text: &str) -> io::Result<()> {
    let new = file.with_extension("new");
    fs::write(&new, text)?;
    fs::rename(new, file)
}
