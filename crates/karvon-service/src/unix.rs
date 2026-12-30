use std::{fmt, fs, io, os::unix::fs::PermissionsExt as _, path::Path, str::FromStr};

use anyhow::{Context as _, ensure};
use tokio::{
    net::{UnixListener, UnixStream},
    signal::unix::{SignalKind, signal},
};

use crate::server;

/// The user the helper works for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Owner(u32);

impl FromStr for Owner {
    type Err = anyhow::Error;

    fn from_str(id: &str) -> anyhow::Result<Self> {
        let id = id
            .parse()
            .with_context(|| format!("{id} is not a user id"))?;
        ensure!(id != 0, "the helper is for a user, not for root");
        Ok(Self(id))
    }
}

impl fmt::Display for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

pub(crate) fn check_rights() -> anyhow::Result<()> {
    let is_root = rustix::process::geteuid().is_root();
    ensure!(is_root, "only an administrator can do this");
    Ok(())
}

/// Works for `owner` until the system ends the service.
#[tokio::main(flavor = "current_thread")]
pub(crate) async fn run(owner: Owner) -> anyhow::Result<()> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let asked_to_stop = async {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
    };
    server::run(owner, asked_to_stop).await
}

pub(crate) type Stream = UnixStream;

/// Where the app connects.
#[derive(Debug)]
pub(crate) struct Listener(UnixListener);

impl Listener {
    /// Opens the socket to every user, because [`is_from`] looks at who connects.
    pub(crate) fn open(address: &Path, _owner: &Owner) -> io::Result<Self> {
        if let Some(folder) = address.parent() {
            fs::create_dir_all(folder)?;
        }
        match fs::remove_file(address) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let listener = UnixListener::bind(address)?;
        fs::set_permissions(address, fs::Permissions::from_mode(0o666))?;
        Ok(Self(listener))
    }

    pub(crate) async fn accept(&self) -> io::Result<Stream> {
        self.0.accept().await.map(|(stream, _)| stream)
    }
}

/// Whether `owner` is at the other end.
pub(crate) fn is_from(stream: &Stream, owner: &Owner) -> io::Result<bool> {
    Ok(stream.peer_cred()?.uid() == owner.0)
}
