//! Installs the helper, which needs an administrator once, and removes it again.

mod access;
#[cfg(target_os = "macos")]
mod launchd;
#[cfg(windows)]
mod services;
#[cfg(target_os = "linux")]
mod systemd;

use std::{
    env::consts::EXE_SUFFIX,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::Context as _;

use crate::system::Owner;
use access::Access;
#[cfg(target_os = "macos")]
use launchd as service;
#[cfg(windows)]
use services as service;
#[cfg(target_os = "linux")]
use systemd as service;

/// Where the helper keeps its files.
#[derive(Debug)]
pub(crate) struct Folders {
    /// Its own copies of its programs. Only an administrator can change them, unlike those of an
    /// app in someone's home folder.
    pub(crate) programs: PathBuf,
    /// Its data, which holds passwords.
    pub(crate) state: PathBuf,
}

impl Folders {
    pub(crate) fn find() -> io::Result<Self> {
        service::folders()
    }

    pub(crate) fn helper(&self) -> PathBuf {
        self.programs.join(format!("karvon-service{EXE_SUFFIX}"))
    }

    pub(crate) fn engine(&self) -> PathBuf {
        self.programs.join(engine_name())
    }

    pub(crate) fn plugins(&self) -> PathBuf {
        self.programs.join("plugins")
    }
}

fn engine_name() -> String {
    format!("karvon-proxy{EXE_SUFFIX}")
}

/// Installs the helper for `owner`, or replaces the one that is there. The engine is taken from
/// the folder of this program.
pub(crate) fn install(owner: &Owner, plugins: &Path) -> anyhow::Result<()> {
    service::check()?;
    let folders = Folders::find().context("finding the helper's folders")?;
    let this = std::env::current_exe().context("finding this program")?;
    service::stop(&folders)?;
    // TODO(debt T-018): the helper trusts the files next to the app
    //   What:      it copies the engine and the plugins without checking that they are ours.
    //   Why:       a harmful program could change an app in the user's own folder, such as an
    //              AppImage, and wait until the user allows the next installation.
    //   Done when: only files with the hashes of the same release are installed.
    copy_programs(&this, plugins, &folders).context("copying the programs")?;
    fs::create_dir_all(&folders.state)
        .and_then(|()| access::set(&folders.state, Access::Private))
        .context("creating the engine's folder")?;
    service::start(owner, &folders)
}

/// Removes the helper and everything it saved.
pub(crate) fn uninstall() -> anyhow::Result<()> {
    let folders = Folders::find().context("finding the helper's folders")?;
    service::remove(&folders)?;
    for folder in [&folders.state, &folders.programs] {
        remove_folder(folder).with_context(|| format!("removing {}", folder.display()))?;
    }
    Ok(())
}

fn copy_programs(this: &Path, plugins: &Path, folders: &Folders) -> io::Result<()> {
    let plugin_target = folders.plugins();
    remove_folder(&plugin_target)?;
    for folder in [&folders.programs, &plugin_target] {
        fs::create_dir_all(folder)?;
        access::set(folder, Access::Program)?;
    }
    copy(this, &folders.helper(), Access::Program)?;
    let engine = this.with_file_name(engine_name());
    copy(&engine, &folders.engine(), Access::Program)?;
    for plugin in fs::read_dir(plugins)? {
        let plugin = plugin?.path();
        let is_plugin = plugin.extension().is_some_and(|kind| kind == "wasm");
        if let (true, Some(name)) = (is_plugin, plugin.file_name()) {
            copy(&plugin, &plugin_target.join(name), Access::File)?;
        }
    }
    if cfg!(target_os = "linux") {
        // TODO(verify T-019): the helper was never installed on a computer with SELinux
        //   What:      it was tested on Debian only; the labels for Fedora were never tried.
        //   Why:       SELinux may keep the service from starting, so that TUN cannot be turned on.
        //   Done when: TUN was turned on in the app on Fedora with SELinux enforcing.
        // SELinux only lets the system run programs with the right label. Others have no such tool.
        let _ = Command::new("restorecon")
            .arg("-RF")
            .arg(&folders.programs)
            .status();
    }
    Ok(())
}

/// Copies a program in a way that works while the old one runs. Only the content is copied: macOS
/// would also copy the mark of a download, and then refuse to run it in the background.
fn copy(from: &Path, to: &Path, access: Access) -> io::Result<()> {
    let new = to.with_extension("new");
    io::copy(&mut fs::File::open(from)?, &mut fs::File::create(&new)?)?;
    access::set(&new, access)?;
    fs::rename(new, to)
}

fn remove_folder(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Writes the description of the service, which only an administrator can change.
#[cfg(unix)]
fn describe(file: &Path, text: &str) -> io::Result<()> {
    fs::write(file, text)?;
    access::set(file, Access::File)
}

/// Runs a program of the system that manages services.
#[cfg(unix)]
fn manage(program: &str, args: &[&str]) -> anyhow::Result<()> {
    let output = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("running {program}"))?;
    if !output.status.success() {
        let complaint = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("{program} {args:?} failed: {}", complaint.trim());
    }
    Ok(())
}
