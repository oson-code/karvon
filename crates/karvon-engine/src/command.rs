use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// Only the user of the engine and the system may use its pipe. An engine of the system itself
/// would let every user in otherwise.
#[cfg(windows)]
const PIPE_ACCESS: &str = "D:P(A;;GRGW;;;OW)(A;;GRGW;;;SY)";

/// Describes how to launch the engine for one working directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineCommand {
    binary: PathBuf,
    work_dir: PathBuf,
}

impl EngineCommand {
    /// Creates a launcher for `binary`, confined to files under `work_dir`.
    pub fn new(binary: impl Into<PathBuf>, work_dir: impl Into<PathBuf>) -> Self {
        Self {
            binary: binary.into(),
            work_dir: work_dir.into(),
        }
    }

    /// Runs the engine with `config`, controlled only through the local socket or pipe
    /// `controller`.
    #[must_use]
    pub fn run(&self, config: &Path, controller: &Path) -> Command {
        let mut command = self.base(config);
        command.arg("--controller-ipc").arg(controller);
        #[cfg(windows)]
        command.args(["--controller-pipe-sddl", PIPE_ACCESS]);
        command
    }

    /// Checks `config` and exits without opening any port.
    #[must_use]
    pub fn check(&self, config: &Path) -> Command {
        let mut command = self.base(config);
        command.arg("--test-config");
        command
    }

    /// Prints the engine's version and exits.
    #[must_use]
    pub fn version(&self) -> Command {
        let mut command = command(&self.binary);
        command.arg("--version");
        command
    }

    fn base(&self, config: &Path) -> Command {
        let mut command = command(&self.binary);
        command
            .current_dir(&self.work_dir)
            .arg("--directory")
            .arg(&self.work_dir)
            .arg("--config")
            .arg(config);
        command
    }
}

/// Runs `binary` without the console window that Windows would open for it.
fn command(binary: &Path) -> Command {
    #[cfg_attr(not(windows), expect(unused_mut, reason = "changed on Windows only"))]
    let mut command = Command::new(binary);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(command: &Command) -> Vec<&str> {
        command
            .get_args()
            .map(|arg| arg.to_str().expect("test arguments are UTF-8"))
            .collect()
    }

    #[test]
    fn run_exposes_only_the_local_controller() {
        let command = EngineCommand::new("/opt/karvon-proxy", "/data")
            .run(Path::new("config.yaml"), Path::new("/run/karvon.sock"));

        assert_eq!(
            args(&command)[..6],
            [
                "--directory",
                "/data",
                "--config",
                "config.yaml",
                "--controller-ipc",
                "/run/karvon.sock"
            ]
        );
        #[cfg(windows)]
        let pipe_access = ["--controller-pipe-sddl", PIPE_ACCESS];
        #[cfg(not(windows))]
        let pipe_access: [&str; 0] = [];
        assert_eq!(args(&command)[6..], pipe_access);
    }

    #[test]
    fn check_never_starts_the_engine() {
        let command =
            EngineCommand::new("/opt/karvon-proxy", "/data").check(Path::new("candidate.yaml"));

        assert!(args(&command).contains(&"--test-config"));
        assert!(!args(&command).contains(&"--controller-ipc"));
    }
}
