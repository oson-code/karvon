//! Points the desktop at Karvon's local port, and puts back what was there before.
//!
//! The settings outlive the app. So the old ones are saved before anything changes, and
//! [`SystemProxy::recover`] brings them back if the app crashed. Settings that the user or another
//! program made in the meantime are never touched.

mod desktop;

use std::{
    fs, io,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use desktop::{Desktop, DesktopProxy, SystemDesktop};

use crate::engine::files;

const HOST: &str = "127.0.0.1";

/// How long the system may take to show a change.
const APPLY_LIMIT: Duration = Duration::from_secs(2);

/// Addresses that apps reach without a proxy: this computer and the local network.
const BYPASS: &str = if cfg!(windows) {
    "localhost;127.*;10.*;172.16.*;172.17.*;172.18.*;172.19.*;172.20.*;172.21.*;172.22.*;172.23.*;172.24.*;172.25.*;172.26.*;172.27.*;172.28.*;172.29.*;172.30.*;172.31.*;192.168.*;<local>"
} else if cfg!(target_os = "macos") {
    "127.0.0.1,localhost,*.local,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16"
} else {
    "localhost,127.0.0.0/8,::1,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16"
};

/// Why the system's proxy settings could not be read or changed.
#[derive(Debug, Error)]
pub enum SystemProxyError {
    #[error("the system's proxy settings cannot be used: {0}")]
    Desktop(#[from] sysproxy::Error),
    /// The system reported success, but its settings are not what was asked for.
    #[error("the system did not accept the proxy settings")]
    Ignored,
    #[error("the previous proxy settings cannot be saved")]
    Io(#[from] io::Error),
}

/// What is on disk while the desktop points at Karvon.
#[derive(Debug, Serialize, Deserialize)]
struct Saved {
    port: u16,
    previous: DesktopProxy,
}

/// The switch for the system proxy.
#[derive(Debug)]
pub struct SystemProxy<D = SystemDesktop> {
    desktop: D,
    file: PathBuf,
}

impl<D: Desktop> SystemProxy<D> {
    /// Uses `file` to remember the user's own settings while Karvon's are in place.
    pub fn new(desktop: D, file: impl Into<PathBuf>) -> Self {
        Self {
            desktop,
            file: file.into(),
        }
    }

    /// Puts back the user's settings if an earlier run of the app could not.
    ///
    /// # Errors
    ///
    /// Fails if the settings cannot be read or changed.
    pub fn recover(&self) -> Result<(), SystemProxyError> {
        self.turn_off()
    }

    /// Sends the desktop's traffic to the local `port`.
    ///
    /// # Errors
    ///
    /// Fails if the system refuses. The user's own settings are in place again then.
    pub fn turn_on(&self, port: u16) -> Result<(), SystemProxyError> {
        let current = self.desktop.read()?;
        let previous = match self.saved()? {
            // Already on: what the desktop shows now is not the user's setting.
            Some(saved) if is_ours(&current, saved.port) => saved.previous,
            // Left over from a run whose file is gone.
            None if is_ours(&current, port) => DesktopProxy::default(),
            _ => current,
        };
        // Saved first: a crash right after the change must not lose the user's settings.
        let saved = Saved { port, previous };
        files::write(
            &self.file,
            &serde_json::to_string(&saved).map_err(io::Error::from)?,
        )?;

        let ours = DesktopProxy {
            enabled: true,
            host: HOST.into(),
            port,
            bypass: BYPASS.into(),
            script: None,
        };
        let result = self.desktop.write(&ours).map_err(Into::into);
        result
            .and_then(|()| self.wait_until(|current| is_ours(current, port)))
            .inspect_err(|_| {
                // The first error says more. If this fails too, the next start tries again.
                let _ = self.restore(&saved.previous);
            })
    }

    /// Puts back the user's settings, unless they have been changed since [`turn_on`].
    ///
    /// [`turn_on`]: Self::turn_on
    ///
    /// # Errors
    ///
    /// Fails if the settings cannot be read or changed. Another call tries again then.
    pub fn turn_off(&self) -> Result<(), SystemProxyError> {
        let Some(saved) = self.saved()? else {
            return Ok(());
        };
        if is_ours(&self.desktop.read()?, saved.port) {
            self.restore(&saved.previous)
        } else {
            self.forget()
        }
    }

    fn restore(&self, previous: &DesktopProxy) -> Result<(), SystemProxyError> {
        self.desktop.write(previous)?;
        self.wait_until(|current| in_use(current) == in_use(previous))?;
        self.forget()
    }

    fn wait_until(&self, done: impl Fn(&DesktopProxy) -> bool) -> Result<(), SystemProxyError> {
        let start = Instant::now();
        while !done(&self.desktop.read()?) {
            if start.elapsed() > APPLY_LIMIT {
                return Err(SystemProxyError::Ignored);
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    fn saved(&self) -> Result<Option<Saved>, SystemProxyError> {
        match fs::read_to_string(&self.file) {
            // A damaged file cannot say what the user had; it is replaced or removed.
            Ok(text) => Ok(serde_json::from_str(&text).ok()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn forget(&self) -> Result<(), SystemProxyError> {
        Ok(fs::remove_file(&self.file)?)
    }
}

fn is_ours(current: &DesktopProxy, our_port: u16) -> bool {
    in_use(current) == (Some((HOST, our_port)), None)
}

/// The settings that have an effect: the proxy's address and the script.
fn in_use(settings: &DesktopProxy) -> (Option<(&str, u16)>, Option<&str>) {
    let address = (settings.host.as_str(), settings.port);
    (
        settings.enabled.then_some(address),
        settings.script.as_deref(),
    )
}
