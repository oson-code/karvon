use std::{io, path::PathBuf, time::Duration};

use karvon_core::{
    session::{Folders, Problem, Session, SessionError},
    system_proxy::SystemDesktop,
};
use tauri::{AppHandle, Manager as _};

/// Name of the bundled engine, which sits next to the app's own executable.
const ENGINE: &str = if cfg!(windows) {
    "karvon-proxy.exe"
} else {
    "karvon-proxy"
};

/// The privileged helper that runs the engine with TUN, next to it.
const HELPER: &str = if cfg!(windows) {
    "karvon-service.exe"
} else {
    "karvon-service"
};

/// How long quitting may take. Whatever is left then is cleaned up at the next start.
const CLOSE_LIMIT: Duration = Duration::from_secs(5);

/// The session, or the reason why there is none. The window opens in both cases and shows it.
#[derive(Debug)]
pub(crate) struct Core(Result<Session, Problem>);

impl Core {
    pub(crate) fn open(app: &AppHandle) -> Self {
        let session = tauri::async_runtime::block_on(async {
            let folders = folders(app)?;
            Session::open(&folders, SystemDesktop)
        });
        Self(session.map_err(|error| Problem::from(&error)))
    }

    pub(crate) fn session(&self) -> Result<&Session, Problem> {
        self.0.as_ref().map_err(Clone::clone)
    }

    /// Turns everything off, and blocks until that is done.
    pub(crate) fn close(&self) {
        if let Ok(session) = &self.0 {
            tauri::async_runtime::block_on(async {
                let _ = tokio::time::timeout(CLOSE_LIMIT, session.close()).await;
            });
        }
    }
}

pub(crate) fn engine_path() -> io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(ENGINE))
}

/// The folder for everything that belongs to this user.
pub(crate) fn data_dir(app: &AppHandle) -> io::Result<PathBuf> {
    app.path().app_local_data_dir().map_err(io::Error::other)
}

fn folders(app: &AppHandle) -> Result<Folders, SessionError> {
    let resources = app.path().resource_dir().map_err(io::Error::other)?;
    Ok(Folders {
        engine: engine_path()?,
        helper: engine_path()?.with_file_name(HELPER),
        plugins: resources.join("plugins"),
        data: data_dir(app)?,
    })
}
