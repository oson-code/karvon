//! Installs the helper, which needs an administrator once, and removes it again.

use std::{
    fs, io,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context as _, bail, ensure};

/// The helper's own copies of its programs. Only an administrator can change them, unlike those of
/// an app in someone's home folder.
const PROGRAMS: &str = "/usr/local/libexec/karvon";
const HELPER: &str = "karvon-service";
const ENGINE: &str = "karvon-proxy";
const PLUGINS: &str = "plugins";

const UNIT: &str = "karvon.service";
const UNIT_FILE: &str = "/etc/systemd/system/karvon.service";

/// The engine's folder, which holds passwords.
pub(crate) const STATE: &str = "/var/lib/karvon";

pub(crate) fn engine() -> PathBuf {
    Path::new(PROGRAMS).join(ENGINE)
}

pub(crate) fn plugins() -> PathBuf {
    Path::new(PROGRAMS).join(PLUGINS)
}

/// Installs the helper for the user `owner`, or replaces the one that is there. The engine is
/// taken from the folder of this program.
pub(crate) fn install(owner: u32, plugins: &Path) -> anyhow::Result<()> {
    ensure!(
        Path::new("/run/systemd/system").is_dir(),
        "this system does not use systemd, which the helper needs"
    );
    ensure!(owner != 0, "the helper is for a user, not for root");
    let this = std::env::current_exe().context("finding this program")?;
    let folder = this.parent().context("finding this program's folder")?;
    if Path::new(UNIT_FILE).exists() {
        systemctl(&["stop", UNIT])?;
    }
    // TODO(debt T-018): the helper trusts the files next to the app
    //   What:      it copies the engine and the plugins without checking that they are ours.
    //   Why:       a harmful program could change an app in the user's own folder, such as an
    //              AppImage, and wait until the user allows the next installation.
    //   Done when: only files with the hashes of the same release are installed.
    copy_programs(&this, &folder.join(ENGINE), plugins).context("copying the programs")?;
    write_unit(owner).context("describing the service to systemd")?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--now", UNIT])
}

/// Removes the helper and everything it saved.
pub(crate) fn uninstall() -> anyhow::Result<()> {
    if Path::new(UNIT_FILE).exists() {
        systemctl(&["disable", "--now", UNIT])?;
        fs::remove_file(UNIT_FILE)?;
        systemctl(&["daemon-reload"])?;
    }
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

/// Copies a program in a way that works while the old one runs.
fn copy(from: &Path, to: &Path, mode: u32) -> io::Result<()> {
    let new = to.with_extension("new");
    fs::copy(from, &new)?;
    fs::set_permissions(&new, fs::Permissions::from_mode(mode))?;
    fs::rename(new, to)
}

fn write_unit(owner: u32) -> io::Result<()> {
    fs::write(UNIT_FILE, unit(owner))?;
    fs::set_permissions(UNIT_FILE, fs::Permissions::from_mode(0o644))
}

/// The service, with no more rights than TUN needs: the network, and the names of programs for
/// rules about them.
fn unit(owner: u32) -> String {
    format!(
        "[Unit]
Description=Karvon network helper
Documentation=https://karvon.osoncode.uz/
After=network.target

[Service]
ExecStart={PROGRAMS}/{HELPER} run --owner {owner}
Restart=on-failure
RuntimeDirectory=karvon
StateDirectory=karvon
StateDirectoryMode=0700
CapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_RAW CAP_SYS_PTRACE CAP_DAC_READ_SEARCH
DevicePolicy=closed
DeviceAllow=/dev/net/tun rw
LockPersonality=yes
NoNewPrivileges=yes
PrivateTmp=yes
ProtectClock=yes
ProtectControlGroups=yes
ProtectHome=yes
ProtectHostname=yes
ProtectKernelLogs=yes
ProtectKernelModules=yes
ProtectSystem=strict
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK
RestrictNamespaces=yes
RestrictRealtime=yes
RestrictSUIDSGID=yes
SystemCallArchitectures=native

[Install]
WantedBy=multi-user.target
"
    )
}

fn systemctl(args: &[&str]) -> anyhow::Result<()> {
    let output = Command::new("systemctl")
        .args(args)
        .output()
        .context("running systemctl")?;
    if !output.status.success() {
        let complaint = String::from_utf8_lossy(&output.stderr);
        bail!("systemctl {args:?} failed: {}", complaint.trim());
    }
    Ok(())
}
