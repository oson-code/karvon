use std::{
    io,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::Duration,
};

use thiserror::Error;
use tokio::{
    process::{Child, Command},
    task::JoinHandle,
    time,
};

use super::{
    command::EngineCommand,
    controller::{Controller, ControllerError},
    leftover,
    log::Log,
};
use crate::files;

/// The first start may download the databases for `GEOIP` and `GEOSITE` rules.
const START_LIMIT: Duration = Duration::from_secs(60);

/// How long the engine may take to open its port once it answers.
const PORT_LIMIT: Duration = Duration::from_secs(2);

const POLL: Duration = Duration::from_millis(20);

/// Why the engine is not running.
#[derive(Debug, Error)]
pub enum StartError {
    #[error("the engine could not be started")]
    Io(#[from] io::Error),
    /// The engine ended by itself; `log` holds what it wrote.
    #[error("the engine stopped right away: {log}")]
    Exited { log: String },
    #[error("the engine did not start in time")]
    TimedOut,
    #[error("another program already uses port {0}")]
    PortTaken(u16),
}

/// Runs the engine as a child of the app, with the rights of the user.
///
/// This is enough for the system proxy. TUN needs more rights than the user has.
#[derive(Debug)]
pub struct Sidecar {
    command: EngineCommand,
    work_dir: PathBuf,
}

impl Sidecar {
    /// Prepares `work_dir`, which holds the engine's files, for the engine at `binary`.
    ///
    /// Engines that an earlier run of the app left behind in this folder are stopped.
    ///
    /// # Errors
    ///
    /// Fails if the folder cannot be created or closed to other users, or if an old engine cannot
    /// be stopped.
    pub fn new(binary: impl Into<PathBuf>, work_dir: impl Into<PathBuf>) -> io::Result<Self> {
        let work_dir = work_dir.into();
        // It holds passwords, and a socket that asks for none.
        files::create_private_dir(&work_dir)?;
        leftover::stop_leftovers(&work_dir)?;
        Ok(Self {
            command: EngineCommand::new(binary, &work_dir),
            work_dir,
        })
    }

    /// Asks the engine about `config` without running it. Returns its complaint, or `None` if it
    /// accepts the config. This blocks for some milliseconds.
    ///
    /// # Errors
    ///
    /// Fails if the engine cannot be started.
    pub fn complaint(&self, config: &str) -> io::Result<Option<String>> {
        let file = self.work_dir.join("candidate.json");
        files::write(&file, config)?;
        let output = self.command.check(&file).stdin(Stdio::null()).output()?;
        let complaint = String::from_utf8_lossy(&output.stderr);
        Ok((!output.status.success()).then(|| complaint.trim().to_owned()))
    }

    /// Starts the engine with `config` and waits until `port` accepts connections.
    ///
    /// # Errors
    ///
    /// Fails if the engine refuses the config, takes too long, or finds the port taken. No engine
    /// is left running then.
    pub async fn start(&self, config: &str, port: u16) -> Result<RunningEngine, StartError> {
        let file = self.work_dir.join("config.json");
        files::write(&file, config)?;
        let address = controller_address(&self.work_dir)?;
        let mut engine = RunningEngine::spawn(self.command.run(&file, &address), address)?;
        match engine.wait_until_ready(port).await {
            Ok(()) => Ok(engine),
            Err(error) => {
                engine.stop().await?;
                Err(error)
            }
        }
    }
}

/// An engine that accepts connections. It is killed when this is dropped; prefer
/// [`stop`](Self::stop), which lets it close its connections.
#[derive(Debug)]
pub struct RunningEngine {
    child: Child,
    controller: Controller,
    log: Log,
    readers: [JoinHandle<()>; 2],
}

impl RunningEngine {
    fn spawn(command: std::process::Command, address: PathBuf) -> io::Result<Self> {
        let mut child = Command::from(command)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let log = Log::default();
        let stdout = child.stdout.take().expect("stdout was just piped");
        let stderr = child.stderr.take().expect("stderr was just piped");
        let readers = [
            tokio::spawn(log.clone().follow(stdout)),
            tokio::spawn(log.clone().follow(stderr)),
        ];
        Ok(Self {
            child,
            controller: Controller::new(address),
            log,
            readers,
        })
    }

    /// Reaches the engine while it runs.
    #[must_use]
    pub fn controller(&self) -> &Controller {
        &self.controller
    }

    /// The last lines the engine wrote.
    #[must_use]
    pub fn log(&self) -> String {
        self.log.text()
    }

    /// Waits until the engine ends by itself, which it only does when something is wrong.
    ///
    /// # Errors
    ///
    /// Fails if the system does not say how the engine ended.
    pub async fn exited(&mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait().await?;
        // Whatever the engine wrote last is still on its way.
        for reader in &mut self.readers {
            let _ = reader.await;
        }
        Ok(status)
    }

    /// Stops the engine and waits until it is gone.
    ///
    /// # Errors
    ///
    /// Fails if the system refuses to end the engine.
    pub async fn stop(mut self) -> io::Result<()> {
        let Some(pid) = self.child.id() else {
            return Ok(());
        };
        if leftover::stop(pid).is_err() {
            return self.child.kill().await;
        }
        match time::timeout(leftover::STOP_LIMIT, self.child.wait()).await {
            Ok(status) => status.map(drop),
            Err(_) => self.child.kill().await,
        }
    }

    async fn wait_until_ready(&mut self, port: u16) -> Result<(), StartError> {
        let controller = self.controller.clone();
        tokio::select! {
            status = self.exited() => {
                status?;
                Err(StartError::Exited { log: self.log() })
            }
            result = ready(&controller, port) => result,
        }
    }
}

async fn ready(controller: &Controller, port: u16) -> Result<(), StartError> {
    time::timeout(
        START_LIMIT,
        poll(|| async { controller.version().await.is_ok() }),
    )
    .await
    .map_err(|_| StartError::TimedOut)?;
    time::timeout(PORT_LIMIT, poll(|| listens(controller, port)))
        .await
        .map_err(|_| StartError::PortTaken(port))
}

async fn listens(controller: &Controller, port: u16) -> bool {
    let answer: Result<bool, ControllerError> = controller.is_listening_on(port).await;
    answer.unwrap_or(false)
}

async fn poll<F: Future<Output = bool>>(mut done: impl FnMut() -> F) {
    while !done().await {
        time::sleep(POLL).await;
    }
}

#[cfg(unix)]
#[expect(clippy::unnecessary_wraps, reason = "it can fail on Windows")]
fn controller_address(work_dir: &Path) -> io::Result<PathBuf> {
    // macOS allows 103 bytes for the whole path.
    Ok(work_dir.join("api.sock"))
}

/// All users share the names of pipes, so nobody may be able to guess this one.
#[cfg(windows)]
fn controller_address(_work_dir: &Path) -> io::Result<PathBuf> {
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(io::Error::other)?;
    let name = u128::from_ne_bytes(random);
    Ok(format!(r"\\.\pipe\karvon-{name:032x}").into())
}
