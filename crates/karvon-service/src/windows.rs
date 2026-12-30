use std::{
    ffi::OsString,
    fmt, fs, io,
    os::windows::ffi::OsStringExt as _,
    path::{Path, PathBuf},
    str::FromStr,
    sync::{Arc, OnceLock},
    time::Duration,
};

use anyhow::{Context as _, ensure};
use interprocess::os::windows::{
    named_pipe::{
        PipeListenerOptions, pipe_mode,
        tokio::{DuplexPipeStream, PipeListener},
    },
    security_descriptor::SecurityDescriptor,
};
use tokio::sync::Notify;
use widestring::U16CString;
use windows::{
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{IsUserAnAdmin, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    },
    core::GUID,
};
use windows_service::{
    define_windows_service,
    service::{
        ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
        ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult, ServiceStatusHandle},
    service_dispatcher,
};

use crate::{server, setup};

/// What Windows calls the service.
pub(crate) const SERVICE: &str = "KarvonHelper";

/// How long Windows should wait for the engine to stop.
const STOP_HINT: Duration = Duration::from_secs(8);

/// Nothing went wrong.
const DONE: ServiceExitCode = ServiceExitCode::Win32(0);

/// The user the helper works for, as a security identifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Owner(String);

impl FromStr for Owner {
    type Err = anyhow::Error;

    fn from_str(id: &str) -> anyhow::Result<Self> {
        // It becomes part of the rule for who may connect, so nothing else may slip in. Users of
        // a computer or a company have identifiers that start with one of these.
        let numbers = ["S-1-5-21-", "S-1-12-1-"]
            .iter()
            .find_map(|start| id.strip_prefix(start));
        let is_user = numbers.is_some_and(|numbers| {
            numbers
                .split('-')
                .all(|number| number.parse::<u32>().is_ok())
        });
        ensure!(is_user, "{id} is not the identifier of a user");
        Ok(Self(id.to_owned()))
    }
}

impl fmt::Display for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

pub(crate) fn check_rights() -> anyhow::Result<()> {
    // SAFETY: it takes nothing and only looks at this process.
    let is_administrator = unsafe { IsUserAnAdmin() }.as_bool();
    ensure!(is_administrator, "only an administrator can do this");
    Ok(())
}

/// Finds a folder of the system. Unlike the variables of the environment, no program can change
/// what this answers.
pub(crate) fn known_folder(id: &GUID) -> io::Result<PathBuf> {
    // SAFETY: the system returns a text that ends with a zero, or an error. It is copied before it
    // is freed, which the caller has to do.
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let copy = OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.as_ptr().cast()));
        Ok(copy.into())
    }
}

// --- the service ---------------------------------------------------------------------------------

/// Windows calls [`work`] without a way to pass this on.
static OWNER: OnceLock<Owner> = OnceLock::new();

define_windows_service!(entry, work);

/// Works for `owner` until Windows ends the service. Only Windows itself can start this.
pub(crate) fn run(owner: Owner) -> anyhow::Result<()> {
    OWNER.get_or_init(|| owner);
    service_dispatcher::start(SERVICE, entry).context("only Windows can start the service")
}

fn work(_: Vec<OsString>) {
    // Nobody is left to tell if Windows does not listen.
    let _ = report_work();
}

fn report_work() -> windows_service::Result<()> {
    let stop = Arc::new(Notify::new());
    let asked = Arc::clone(&stop);
    let windows = service_control_handler::register(SERVICE, move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            asked.notify_one();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    windows.set_service_status(status(ServiceState::Running, DONE))?;
    let code = match serve(windows, &stop) {
        Ok(()) => DONE,
        Err(error) => {
            write_down(&error);
            ServiceExitCode::ServiceSpecific(1)
        }
    };
    windows.set_service_status(status(ServiceState::Stopped, code))
}

#[tokio::main(flavor = "current_thread")]
async fn serve(windows: ServiceStatusHandle, stop: &Notify) -> anyhow::Result<()> {
    let owner = OWNER.get().context("the service has no owner")?;
    let asked_to_stop = async {
        stop.notified().await;
        let _ = windows.set_service_status(status(ServiceState::StopPending, DONE));
    };
    server::run(owner.clone(), asked_to_stop).await
}

fn status(state: ServiceState, exit_code: ServiceExitCode) -> ServiceStatus {
    let is_running = state == ServiceState::Running;
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: if is_running {
            ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
        } else {
            ServiceControlAccept::empty()
        },
        exit_code,
        checkpoint: 0,
        wait_hint: if state == ServiceState::StopPending {
            STOP_HINT
        } else {
            Duration::ZERO
        },
        process_id: None,
    }
}

/// Keeps the reason, because a service has no window and no output.
fn write_down(error: &anyhow::Error) {
    if let Ok(folders) = setup::Folders::find() {
        let _ = fs::write(folders.state.join("error.txt"), format!("{error:?}"));
    }
}

// --- the connections -----------------------------------------------------------------------------

pub(crate) type Stream = DuplexPipeStream<pipe_mode::Bytes>;

/// Where the app connects.
#[derive(Debug)]
pub(crate) struct Listener(PipeListener<pipe_mode::Bytes, pipe_mode::Bytes>);

impl Listener {
    /// Opens a pipe that only `owner` and the system itself can use.
    pub(crate) fn open(address: &Path, owner: &Owner) -> io::Result<Self> {
        let access = format!("D:P(A;;GA;;;SY)(A;;GRGW;;;{owner})");
        let access = U16CString::from_str(access).map_err(io::Error::other)?;
        let access = SecurityDescriptor::deserialize(&access)?;
        PipeListenerOptions::new()
            .path(address)
            .security_descriptor(Some(access))
            .create_tokio_duplex()
            .map(Self)
    }

    pub(crate) async fn accept(&self) -> io::Result<Stream> {
        self.0.accept().await
    }
}

/// Whether `owner` is at the other end. Windows has refused everyone else already.
#[expect(clippy::unnecessary_wraps, reason = "other systems have to ask")]
pub(crate) fn is_from(_stream: &Stream, _owner: &Owner) -> io::Result<bool> {
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_identifier_of_a_user_is_an_owner() {
        for id in ["S-1-5-21-1-2-3-1001", "S-1-12-1-4294967295-2-3-4"] {
            assert_eq!(id.parse::<Owner>().unwrap().to_string(), id);
        }
        for id in [
            "",
            "WD",
            "S-1-1-0",
            "S-1-5-18",
            "S-1-5-21-",
            "S-1-5-21-1)(A;;GA;;;WD",
        ] {
            assert!(id.parse::<Owner>().is_err(), "{id}");
        }
    }
}
