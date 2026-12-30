//! Installs the helper, which needs an administrator once, and removes it again.

#[cfg(target_os = "macos")]
mod launchd;
#[cfg(target_os = "linux")]
mod systemd;

use std::{
    fs, io,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context as _, bail, ensure};

#[cfg(target_os = "macos")]
use launchd as service;
#[cfg(target_os = "linux")]
use systemd as service;

/// The helper's own copies of its programs. Only an administrator can change them, unlike those of
/// an app in someone's home folder.
const PROGRAMS: &str = if cfg!(target_os = "macos") {
    "/Library/PrivilegedHelperTools/karvon"
} else {
    "/usr/local/libexec/karvon"
};
const HELPER: &str = "karvon-service";
const ENGINE: &str = "karvon-proxy";
const PLUGINS: &str = "plugins";

/// The engine's folder, which holds passwords.
pub(crate) const STATE: &str = if cfg!(target_os = "macos") {
    "/Library/Application Support/Karvon"
} else {
    "/var/lib/karvon"
};

pub(crate) fn engine() -> PathBuf {
    Path::new(PROGRAMS).join(ENGINE)
}

pub(crate) fn plugins() -> PathBuf {
    Path::new(PROGRAMS).join(PLUGINS)
}

/// Installs the helper for the user `owner`, or replaces the one that is there. The engine is
/// taken from the folder of this program.
pub(crate) fn install(owner: u32, plugins: &Path) -> anyhow::Result<()> {
    service::check()?;
    ensure!(owner != 0, "the helper is for a user, not for root");
    let this = std::env::current_exe().context("finding this program")?;
    let folder = this.parent().context("finding this program's folder")?;
    service::stop()?;
    // TODO(debt T-018): the helper trusts the files next to the app
    //   What:      it copies the engine and the plugins without checking that they are ours.
    //   Why:       a harmful program could change an app in the user's own folder, such as an
    //              AppImage, and wait until the user allows the next installation.
    //   Done when: only files with the hashes of the same release are installed.
    copy_programs(&this, &folder.join(ENGINE), plugins).context("copying the programs")?;
    private_folder(Path::new(STATE)).context("creating the engine's folder")?;
    service::start(owner)
}

/// Removes the helper and everything it saved.
pub(crate) fn uninstall() -> anyhow::Result<()> {
    service::remove()?;
    for folder in [PROGRAMS, STATE] {
        match fs::remove_dir_all(folder) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("removing {folder}"));
            }
            _ => {}
        }
    }
    Ok(())
}

fn copy_programs(helper: &Path, engine: &Path, plugins: &Path) -> io::Result<()> {
    let target = Path::new(PROGRAMS);
    let plugin_target = target.join(PLUGINS);
    match fs::remove_dir_all(&plugin_target) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    for folder in [target, &plugin_target] {
        fs::create_dir_all(folder)?;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o755))?;
    }
    copy(helper, &target.join(HELPER), 0o755)?;
    copy(engine, &target.join(ENGINE), 0o755)?;
    for plugin in fs::read_dir(plugins)? {
        let plugin = plugin?.path();
        let is_plugin = plugin.extension().is_some_and(|kind| kind == "wasm");
        if let (true, Some(name)) = (is_plugin, plugin.file_name()) {
            copy(&plugin, &plugin_target.join(name), 0o644)?;
        }
    }
    // TODO(verify T-019): the helper was never installed on a computer with SELinux
    //   What:      it was tested on Debian only; the labels for Fedora were never tried.
    //   Why:       SELinux may keep the service from starting, so that TUN cannot be turned on.
    //   Done when: TUN was turned on in the app on Fedora with SELinux enforcing.
    // SELinux only lets the system run programs with the right label. Others have no such tool.
    let _ = Command::new("restorecon").args(["-RF", PROGRAMS]).status();
    Ok(())
}

/// Copies a program in a way that works while the old one runs. Only the content is copied: macOS
/// would also copy the mark of a download, and then refuse to run it in the background.
fn copy(from: &Path, to: &Path, mode: u32) -> io::Result<()> {
    let new = to.with_extension("new");
    io::copy(&mut fs::File::open(from)?, &mut fs::File::create(&new)?)?;
    fs::set_permissions(&new, fs::Permissions::from_mode(mode))?;
    fs::rename(new, to)
}

fn private_folder(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

/// Writes the description of the service, which only an administrator can change.
fn describe(file: &str, text: &str) -> io::Result<()> {
    fs::write(file, text)?;
    fs::set_permissions(file, fs::Permissions::from_mode(0o644))
}

/// Runs a program of the system that manages services.
fn manage(program: &str, args: &[&str]) -> anyhow::Result<()> {
    let output = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("running {program}"))?;
    if !output.status.success() {
        let complaint = String::from_utf8_lossy(&output.stderr);
        bail!("{program} {args:?} failed: {}", complaint.trim());
    }
    Ok(())
}
