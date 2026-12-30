use std::{fs, io, path::Path, process::Command, thread, time::Duration};

use anyhow::{Context as _, bail};

use super::{Folders, describe, manage};
use crate::system::Owner;

const LABEL: &str = "io.github.oson-code.karvon.helper";
const TARGET: &str = "system/io.github.oson-code.karvon.helper";
const FILE: &str = "/Library/LaunchDaemons/io.github.oson-code.karvon.helper.plist";
const LAUNCHCTL: &str = "/bin/launchctl";

const PAUSE: Duration = Duration::from_millis(100);
/// How often to look whether the old helper is gone. It needs a moment to restore the network.
const LOOKS: u32 = 100;

#[expect(clippy::unnecessary_wraps, reason = "other systems can fail here")]
pub(super) fn folders() -> io::Result<Folders> {
    Ok(Folders {
        programs: "/Library/PrivilegedHelperTools/karvon".into(),
        state: "/Library/Application Support/Karvon".into(),
    })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "other systems can lack what the helper needs"
)]
pub(super) fn check() -> anyhow::Result<()> {
    Ok(())
}

/// Stops the helper and waits until it is gone: macOS refuses a new one until then.
pub(super) fn stop(_: &Folders) -> anyhow::Result<()> {
    if !is_loaded() {
        return Ok(());
    }
    // It answers with an error if stopping takes a while, although it goes on.
    let _ = manage(LAUNCHCTL, &["bootout", TARGET]);
    for _ in 0..LOOKS {
        if !is_loaded() {
            return Ok(());
        }
        thread::sleep(PAUSE);
    }
    bail!("the old helper does not stop")
}

pub(super) fn start(owner: &Owner, folders: &Folders) -> anyhow::Result<()> {
    describe(Path::new(FILE), &daemon(owner, folders))
        .context("describing the service to macOS")?;
    // It stays switched off otherwise if someone did that in the system's settings.
    manage(LAUNCHCTL, &["enable", TARGET])?;
    manage(LAUNCHCTL, &["bootstrap", "system", FILE])
}

pub(super) fn remove(folders: &Folders) -> anyhow::Result<()> {
    stop(folders)?;
    if Path::new(FILE).exists() {
        fs::remove_file(FILE)?;
    }
    Ok(())
}

fn is_loaded() -> bool {
    let output = Command::new(LAUNCHCTL).args(["print", TARGET]).output();
    output.is_ok_and(|output| output.status.success())
}

/// The service. macOS starts it again at once if it ends, so that it can clean up.
fn daemon(owner: &Owner, folders: &Folders) -> String {
    let helper = folders.helper();
    let helper = helper.display();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{helper}</string>
    <string>run</string>
    <string>--owner</string>
    <string>{owner}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ThrottleInterval</key>
  <integer>1</integer>
</dict>
</plist>
"#
    )
}
