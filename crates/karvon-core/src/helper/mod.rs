//! The privileged helper, a small service that runs the engine with TUN.
//!
//! The app has no more rights than its user. An administrator installs the helper once; from then
//! on it runs the engine for this user, and only as long as the app wants it.

mod engine;
mod install;

use std::{io, path::PathBuf, time::Duration};

use karvon_protocol::{Failure, Greeting, Stream, VERSION, read};
use thiserror::Error;
use tokio::time;

pub use engine::HelperEngine;

/// How long the helper may take to say hello.
const GREETING_LIMIT: Duration = Duration::from_secs(3);

/// Why the helper did not do something.
#[derive(Debug, Error)]
pub enum HelperError {
    #[error("TUN does not work on this system yet")]
    Unsupported,
    #[error("the helper is not installed")]
    Missing(#[source] io::Error),
    /// It belongs to an older or newer version of the app.
    #[error("the helper has version {0}, which does not fit the app")]
    Outdated(String),
    #[error("the helper works for another user of this computer")]
    Foreign,
    #[error("the user did not allow it")]
    NotAllowed,
    #[error("the helper was not installed or removed: {0}")]
    Setup(String),
    #[error("the engine was not started: {detail}")]
    Failed { failure: Failure, detail: String },
    #[error("the connection to the helper broke")]
    Broken(#[from] io::Error),
}

/// Where the helper is, and where it can be installed from.
#[derive(Debug, Clone)]
pub struct Helper {
    /// Where it listens.
    pub address: PathBuf,
    /// Its bundled program, next to the engine.
    pub program: PathBuf,
    /// The bundled plugins.
    pub plugins: PathBuf,
}

impl Helper {
    /// Whether this system has TUN at all.
    pub const IS_SUPPORTED: bool = cfg!(any(target_os = "linux", target_os = "macos", windows));

    /// Checks that the helper is there and can be used.
    ///
    /// # Errors
    ///
    /// Fails if it has to be installed or updated first, or if it works for someone else.
    pub async fn check(&self) -> Result<(), HelperError> {
        self.connect().await.map(drop)
    }

    /// Whether a helper is there, even if it cannot be used.
    pub async fn is_installed(&self) -> bool {
        !matches!(
            self.check().await,
            Err(HelperError::Missing(_) | HelperError::Unsupported)
        )
    }

    async fn connect(&self) -> Result<Stream, HelperError> {
        if !Self::IS_SUPPORTED {
            return Err(HelperError::Unsupported);
        }
        let mut stream = match karvon_protocol::connect(&self.address).await {
            Ok(stream) => stream,
            // Windows itself keeps other users out.
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                return Err(HelperError::Foreign);
            }
            Err(error) => return Err(HelperError::Missing(error)),
        };
        let greeting = time::timeout(GREETING_LIMIT, read(&mut stream)).await;
        match greeting.map_err(io::Error::from)?? {
            Greeting::Welcome { version } if version == VERSION => Ok(stream),
            Greeting::Welcome { version } => Err(HelperError::Outdated(version)),
            Greeting::Stranger => Err(HelperError::Foreign),
        }
    }
}
