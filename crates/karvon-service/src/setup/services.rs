use std::{
    ffi::OsString,
    fs, io, thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, ensure};
use windows::Win32::UI::Shell::FOLDERID_ProgramFiles;
use windows_service::{
    Error,
    service::{
        Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceErrorControl,
        ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceStartType,
        ServiceState, ServiceType,
    },
    service_manager::{ServiceManager, ServiceManagerAccess},
};

use super::Folders;
use crate::windows::{Owner, SERVICE, known_folder};

/// What Windows answers if there is no such service.
const UNKNOWN: i32 = 1060;

const PAUSE: Duration = Duration::from_millis(100);
/// The old helper needs a moment to stop the engine.
const STOP_LIMIT: Duration = Duration::from_secs(10);

/// How soon Windows starts the helper again after a crash, so that it can stop the engine. The last
/// one is for all that follow.
const RESTARTS: [Duration; 3] = [
    Duration::from_millis(200),
    Duration::from_millis(200),
    Duration::from_secs(5),
];
const FORGET_CRASHES: Duration = Duration::from_secs(60 * 60);

pub(super) fn folders() -> io::Result<Folders> {
    let programs = known_folder(&FOLDERID_ProgramFiles)?.join("Karvon Helper");
    let state = programs.join("data");
    Ok(Folders { programs, state })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "other systems can lack what the helper needs"
)]
pub(super) fn check() -> anyhow::Result<()> {
    Ok(())
}

/// Stops the helper and waits until its programs can be replaced.
pub(super) fn stop(folders: &Folders) -> anyhow::Result<()> {
    let start = Instant::now();
    if let Some(service) = open(ServiceAccess::STOP | ServiceAccess::QUERY_STATUS)? {
        while service.query_status()?.current_state != ServiceState::Stopped {
            ensure!(start.elapsed() < STOP_LIMIT, "the old helper does not stop");
            // Refused while it starts or stops, so this tries again.
            let _ = service.stop();
            thread::sleep(PAUSE);
        }
    }
    while is_used(folders)? {
        ensure!(start.elapsed() < STOP_LIMIT, "the old helper still runs");
        thread::sleep(PAUSE);
    }
    Ok(())
}

pub(super) fn start(owner: &Owner, folders: &Folders) -> anyhow::Result<()> {
    let service = describe(owner, folders).context("describing the service to Windows")?;
    service.start::<OsString>(&[])?;
    Ok(())
}

pub(super) fn remove(folders: &Folders) -> anyhow::Result<()> {
    stop(folders)?;
    if let Some(service) = open(ServiceAccess::DELETE)? {
        service.delete()?;
    }
    Ok(())
}

fn describe(owner: &Owner, folders: &Folders) -> windows_service::Result<Service> {
    // START is for the restarts.
    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START;
    let info = ServiceInfo {
        name: SERVICE.into(),
        display_name: "Karvon Helper".into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: folders.helper(),
        launch_arguments: ["run", "--owner", &owner.to_string()]
            .map(OsString::from)
            .to_vec(),
        dependencies: Vec::new(),
        // The system itself: only it may add a network card.
        account_name: None,
        account_password: None,
    };
    let service = if let Some(service) = open(access)? {
        service.change_config(&info)?;
        service
    } else {
        manager(ServiceManagerAccess::CREATE_SERVICE)?.create_service(&info, access)?
    };
    service.set_description("Sends the traffic of all programs through Karvon while TUN is on.")?;
    let restarts = RESTARTS.map(|delay| ServiceAction {
        action_type: ServiceActionType::Restart,
        delay,
    });
    service.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(FORGET_CRASHES),
        reboot_msg: None,
        command: None,
        actions: Some(restarts.to_vec()),
    })?;
    service.set_failure_actions_on_non_crash_failures(true)?;
    Ok(service)
}

/// Finds the service, if there is one.
fn open(access: ServiceAccess) -> windows_service::Result<Option<Service>> {
    match manager(ServiceManagerAccess::CONNECT)?.open_service(SERVICE, access) {
        Ok(service) => Ok(Some(service)),
        Err(Error::Winapi(error)) if error.raw_os_error() == Some(UNKNOWN) => Ok(None),
        Err(error) => Err(error),
    }
}

fn manager(access: ServiceManagerAccess) -> windows_service::Result<ServiceManager> {
    ServiceManager::local_computer(None::<&str>, access)
}

/// Windows says that a service has stopped a moment before its program ends.
fn is_used(folders: &Folders) -> io::Result<bool> {
    /// What Windows answers if a program that runs should be changed.
    const IN_USE: i32 = 32;

    for program in [folders.helper(), folders.engine()] {
        match fs::OpenOptions::new().write(true).open(program) {
            Err(error) if error.raw_os_error() == Some(IN_USE) => return Ok(true),
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(false)
}
