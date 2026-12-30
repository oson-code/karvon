#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use tokio::time;

use super::{Helper, HelperError};

/// How long the new service may take to listen.
#[cfg(unix)]
const START_LIMIT: Duration = Duration::from_secs(10);

/// Waits until the helper that was just installed answers.
#[cfg(unix)]
async fn wait_until_ready(helper: &Helper) -> Result<(), HelperError> {
    let answers = async {
        while helper.check().await.is_err() {
            time::sleep(Duration::from_millis(50)).await;
        }
    };
    match time::timeout(START_LIMIT, answers).await {
        Ok(()) => Ok(()),
        Err(_) => helper.check().await,
    }
}

impl Helper {
    /// Installs the helper, or updates it. The system asks for an administrator's password.
    ///
    /// # Errors
    ///
    /// Fails if the user does not allow it, or if this system cannot run it.
    pub async fn install(&self) -> Result<(), HelperError> {
        system::install(self).await
    }

    /// Removes the helper. The system asks for an administrator's password.
    ///
    /// # Errors
    ///
    /// Fails if the user does not allow it.
    pub async fn uninstall(&self) -> Result<(), HelperError> {
        system::uninstall(self).await
    }
}

#[cfg(target_os = "linux")]
mod system {
    use std::{
        ffi::{OsStr, OsString},
        fs, io,
        path::Path,
        process::{Output, Stdio},
    };

    use tokio::process::Command;

    use super::{Helper, HelperError, wait_until_ready};

    /// Programs that ask for an administrator's password, in the order to try them. Newer systems
    /// may only have the second one.
    const ASKING: [(&str, &[&str]); 2] = [("pkexec", &["--disable-internal-agent"]), ("run0", &[])];

    /// `pkexec` ends with this if the user closes the question.
    const DISMISSED: i32 = 126;

    pub(super) async fn install(helper: &Helper) -> Result<(), HelperError> {
        let owner = rustix::process::getuid().as_raw().to_string();
        // An AppImage is a file system that only its user can read, not even an administrator.
        let unpacked = match std::env::var_os("APPIMAGE") {
            Some(_) => Some(Unpacked::new(helper)?),
            None => None,
        };
        let helper = unpacked
            .as_ref()
            .map_or(helper, |unpacked| &unpacked.helper);
        let args = ["install", "--owner", &owner, "--plugins"].map(OsStr::new);
        let args = [&args[..], &[helper.plugins.as_os_str()]].concat();
        ask(&helper.program, &args).await?;
        wait_until_ready(helper).await
    }

    pub(super) async fn uninstall(helper: &Helper) -> Result<(), HelperError> {
        ask(&helper.program, &[OsStr::new("uninstall")]).await
    }

    /// Runs the helper's program as an administrator, if the user agrees.
    async fn ask(program: &Path, args: &[&OsStr]) -> Result<(), HelperError> {
        for (asking, options) in ASKING {
            let output = Command::new(asking)
                .args(options)
                .arg(program)
                .args(args)
                .stdin(Stdio::null())
                .output()
                .await;
            match output {
                Ok(output) => return read(&output),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        let mut command = vec![OsString::from("sudo"), program.into()];
        command.extend(args.iter().map(OsString::from));
        let command = command.join(OsStr::new(" "));
        Err(HelperError::Setup(format!(
            "this system has neither pkexec nor run0; run this in a terminal: {}",
            command.display()
        )))
    }

    fn read(output: &Output) -> Result<(), HelperError> {
        if output.status.success() {
            return Ok(());
        }
        if output.status.code() == Some(DISMISSED) {
            return Err(HelperError::NotAllowed);
        }
        let complaint = String::from_utf8_lossy(&output.stderr);
        Err(HelperError::Setup(match complaint.trim() {
            "" => output.status.to_string(),
            complaint => complaint.to_owned(),
        }))
    }

    /// Copies of the bundled files that every user can read, deleted with this.
    struct Unpacked {
        helper: Helper,
        folder: std::path::PathBuf,
    }

    impl Unpacked {
        fn new(helper: &Helper) -> io::Result<Self> {
            let runtime = std::env::var_os("XDG_RUNTIME_DIR");
            let base = runtime.map_or_else(std::env::temp_dir, Into::into);
            let folder = base.join(format!("karvon-helper-{}", std::process::id()));
            // Fails if it exists already: someone else may have made it.
            fs::create_dir(&folder)?;
            let unpacked = Self {
                helper: Helper {
                    address: helper.address.clone(),
                    program: folder.join("karvon-service"),
                    plugins: folder.join("plugins"),
                },
                folder,
            };
            fs::create_dir(&unpacked.helper.plugins)?;
            let engine = helper.program.with_file_name("karvon-proxy");
            fs::copy(&helper.program, &unpacked.helper.program)?;
            fs::copy(engine, unpacked.folder.join("karvon-proxy"))?;
            for plugin in fs::read_dir(&helper.plugins)? {
                let plugin = plugin?;
                fs::copy(
                    plugin.path(),
                    unpacked.helper.plugins.join(plugin.file_name()),
                )?;
            }
            Ok(unpacked)
        }
    }

    impl Drop for Unpacked {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::{ffi::OsStr, process::Stdio};

    use tokio::process::Command;

    use super::{Helper, HelperError, wait_until_ready};

    /// Shows macOS's own question for a password, then runs what follows as an administrator.
    const ASK: &str = r#"on run arguments
    set command to ""
    repeat with argument in arguments
        set command to command & quoted form of argument & " "
    end repeat
    do shell script command with prompt "Karvon needs this for TUN." with administrator privileges
end run"#;

    /// What macOS says if the user closes the question.
    const DISMISSED: &str = "(-128)";

    pub(super) async fn install(helper: &Helper) -> Result<(), HelperError> {
        let owner = rustix::process::getuid().as_raw().to_string();
        let args = ["install", "--owner", &owner, "--plugins"].map(OsStr::new);
        let args = [&args[..], &[helper.plugins.as_os_str()]].concat();
        ask(helper, &args).await?;
        wait_until_ready(helper).await
    }

    pub(super) async fn uninstall(helper: &Helper) -> Result<(), HelperError> {
        ask(helper, &[OsStr::new("uninstall")]).await
    }

    /// Runs the helper's program as an administrator, if the user agrees.
    async fn ask(helper: &Helper, args: &[&OsStr]) -> Result<(), HelperError> {
        let output = Command::new("/usr/bin/osascript")
            .args(["-e", ASK])
            .arg(&helper.program)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .await?;
        if output.status.success() {
            return Ok(());
        }
        let complaint = String::from_utf8_lossy(&output.stderr);
        if complaint.contains(DISMISSED) {
            return Err(HelperError::NotAllowed);
        }
        Err(HelperError::Setup(complaint.trim().to_owned()))
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod system {
    use super::{Helper, HelperError};

    pub(super) async fn install(_: &Helper) -> Result<(), HelperError> {
        Err(HelperError::Unsupported)
    }

    pub(super) async fn uninstall(_: &Helper) -> Result<(), HelperError> {
        Err(HelperError::Unsupported)
    }
}
