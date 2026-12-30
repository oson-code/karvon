//! Karvon's helper: a small service that runs the engine with the rights TUN needs.
//!
//! The app itself has no more rights than its user. It connects to this service, which checks who
//! is asking and what the engine is asked to do.

mod network;
mod server;
mod setup;
mod tun;
#[cfg(unix)]
mod unix;
mod vet;
#[cfg(windows)]
mod windows;

use std::path::Path;

use anyhow::bail;

#[cfg(unix)]
use unix as system;
#[cfg(windows)]
use windows as system;

const USAGE: &str = "usage:
  karvon-service install --owner <user id> --plugins <folder>
  karvon-service uninstall
  karvon-service run --owner <user id>";

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    system::check_rights()?;
    match args.as_slice() {
        ["install", "--owner", owner, "--plugins", plugins] => {
            setup::install(&owner.parse()?, Path::new(plugins))
        }
        ["uninstall"] => setup::uninstall(),
        ["run", "--owner", owner] => system::run(owner.parse()?),
        _ => bail!(USAGE),
    }
}
