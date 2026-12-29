use std::{fs, io, os::unix::fs::PermissionsExt as _, path::Path, sync::Arc, time::Duration};

use anyhow::{Context as _, bail, ensure};
use karvon_engine::{Sidecar, plugins};
use tokio::{
    net::UnixListener,
    signal::unix::{SignalKind, signal},
    time,
};

use crate::{network, server::Server, setup};

const USAGE: &str = "usage:
  karvon-service install --owner <user id> --plugins <folder>
  karvon-service uninstall
  karvon-service run --owner <user id>";

/// How long the engine may take to stop when the system shuts down.
const CLOSE_LIMIT: Duration = Duration::from_secs(5);

pub(crate) fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let is_root = rustix::process::geteuid().is_root();
    ensure!(is_root, "only an administrator can do this");
    match args.as_slice() {
        ["install", "--owner", owner, "--plugins", plugins] => {
            setup::install(user(owner)?, Path::new(plugins))
        }
        ["uninstall"] => setup::uninstall(),
        ["run", "--owner", owner] => run(user(owner)?),
        _ => bail!(USAGE),
    }
}

fn user(id: &str) -> anyhow::Result<u32> {
    id.parse().with_context(|| format!("{id} is not a user id"))
}

#[tokio::main(flavor = "current_thread")]
async fn run(owner: u32) -> anyhow::Result<()> {
    let work_dir = Path::new(setup::STATE).join("engine");
    // This also stops an engine that a crashed helper left behind.
    let sidecar = Sidecar::new(setup::engine(), &work_dir).context("preparing the engine")?;
    let plugins = plugins::install(&setup::plugins(), &work_dir).context("copying the plugins")?;
    network::clean_up().await;
    let server = Arc::new(Server::new(owner, sidecar, plugins));
    let listener = listen(karvon_protocol::address()).context("opening the socket")?;
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    tokio::select! {
        () = Arc::clone(&server).serve(listener) => {}
        _ = terminate.recv() => {}
        _ = interrupt.recv() => {}
    }
    // Whatever is left then ends with the service.
    let _ = time::timeout(CLOSE_LIMIT, server.close()).await;
    Ok(())
}

/// Opens the socket to every user, because the server looks at who connects.
fn listen(address: &Path) -> io::Result<UnixListener> {
    if let Some(folder) = address.parent() {
        fs::create_dir_all(folder)?;
    }
    match fs::remove_file(address) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let listener = UnixListener::bind(address)?;
    fs::set_permissions(address, fs::Permissions::from_mode(0o666))?;
    Ok(listener)
}
