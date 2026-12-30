use std::{io, process::Stdio};

use tokio::process::Command;

use super::succeeds;
use crate::tun;

/// The engine marks its routing rules with this number.
const RULES_OF_ENGINE: &str = "236";

/// The system asks the engine for names. systemd-resolved forgets this by itself when the card
/// disappears, so there is nothing to undo.
#[derive(Debug)]
pub(crate) struct EngineDns;

impl EngineDns {
    /// Makes systemd-resolved ask the engine. It would ask the servers of the real network card
    /// otherwise, and does so in a way that goes around the engine.
    ///
    /// Systems without it need nothing: the engine catches the questions that programs send by
    /// themselves.
    pub(crate) async fn set() -> io::Result<Self> {
        if !uses_resolved().await {
            return Ok(Self);
        }
        let servers = if tun::has_ipv6() {
            &tun::DNS[..]
        } else {
            &tun::DNS[..1]
        };
        resolvectl(&[&["dns", tun::DEVICE], servers].concat()).await?;
        resolvectl(&["default-route", tun::DEVICE, "yes"]).await?;
        // Every name, except those that another card has servers of its own for.
        resolvectl(&["domain", tun::DEVICE, "~."]).await?;
        forget_answers().await;
        Ok(Self)
    }
}

/// Removes what an engine leaves behind when it is killed, and the answers it gave.
pub(crate) async fn clean_up() {
    for family in ["-4", "-6"] {
        let flush = [family, "rule", "flush", "protocol", RULES_OF_ENGINE];
        succeeds("ip", &flush).await;
    }
    forget_answers().await;
}

/// Old answers would be used for as long as their servers allowed.
async fn forget_answers() {
    if uses_resolved().await {
        succeeds("resolvectl", &["flush-caches"]).await;
    }
}

/// Asked first, because a question to systemd-resolved would start it.
async fn uses_resolved() -> bool {
    succeeds("systemctl", &["is-active", "--quiet", "systemd-resolved"]).await
}

async fn resolvectl(args: &[&str]) -> io::Result<()> {
    let output = Command::new("resolvectl")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .await?;
    if output.status.success() {
        return Ok(());
    }
    let complaint = String::from_utf8_lossy(&output.stderr);
    let complaint = complaint.trim();
    Err(io::Error::other(format!(
        "systemd-resolved refused {args:?}: {complaint}"
    )))
}
