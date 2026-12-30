use std::{fs, io, path::Path};

use anyhow::{Context as _, ensure};

use super::{Folders, describe, manage};
use crate::system::Owner;

const UNIT: &str = "karvon.service";
const UNIT_FILE: &str = "/etc/systemd/system/karvon.service";
const SYSTEMCTL: &str = "systemctl";

#[expect(clippy::unnecessary_wraps, reason = "other systems can fail here")]
pub(super) fn folders() -> io::Result<Folders> {
    Ok(Folders {
        programs: "/usr/local/libexec/karvon".into(),
        state: "/var/lib/karvon".into(),
    })
}

pub(super) fn check() -> anyhow::Result<()> {
    ensure!(
        Path::new("/run/systemd/system").is_dir(),
        "this system does not use systemd, which the helper needs"
    );
    Ok(())
}

pub(super) fn stop(_: &Folders) -> anyhow::Result<()> {
    if Path::new(UNIT_FILE).exists() {
        manage(SYSTEMCTL, &["stop", UNIT])?;
    }
    Ok(())
}

pub(super) fn start(owner: &Owner, folders: &Folders) -> anyhow::Result<()> {
    describe(Path::new(UNIT_FILE), &unit(owner, folders))
        .context("describing the service to systemd")?;
    manage(SYSTEMCTL, &["daemon-reload"])?;
    manage(SYSTEMCTL, &["enable", "--now", UNIT])
}

pub(super) fn remove(_: &Folders) -> anyhow::Result<()> {
    if Path::new(UNIT_FILE).exists() {
        manage(SYSTEMCTL, &["disable", "--now", UNIT])?;
        fs::remove_file(UNIT_FILE)?;
        manage(SYSTEMCTL, &["daemon-reload"])?;
    }
    Ok(())
}

/// The service, with no more rights than TUN needs: the network, and the names of programs for
/// rules about them.
fn unit(owner: &Owner, folders: &Folders) -> String {
    let helper = folders.helper();
    let helper = helper.display();
    format!(
        "[Unit]
Description=Karvon network helper
Documentation=https://karvon.osoncode.uz/
After=network.target

[Service]
ExecStart={helper} run --owner {owner}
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
