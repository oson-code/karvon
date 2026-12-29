//! Ends engines without the app that started them, and asks an engine to stop.

use std::{
    ffi::{OsStr, OsString},
    io,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate, Signal, System, UpdateKind};

/// How long an engine may take to close its connections.
pub(crate) const STOP_LIMIT: Duration = Duration::from_secs(3);

/// Stops engines that still use `work_dir` because the app crashed before it could stop them.
/// They would keep the port that a new engine needs.
///
/// # Errors
///
/// Fails if the system does not list its processes, or if an engine cannot be ended.
pub(crate) fn stop_leftovers(work_dir: &Path) -> io::Result<()> {
    let start = Instant::now();
    loop {
        let system = list(ProcessesToUpdate::All)?;
        let leftovers: Vec<&Process> = system
            .processes()
            .values()
            .filter(|process| uses(process.cmd(), work_dir))
            .collect();
        if leftovers.is_empty() {
            return Ok(());
        }
        if start.elapsed() > STOP_LIMIT * 2 {
            return Err(io::Error::other("an old engine cannot be stopped"));
        }
        for process in leftovers {
            if start.elapsed() > STOP_LIMIT {
                process.kill();
            } else {
                ask_to_stop(process);
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Asks the engine `pid` to close its connections and exit.
///
/// # Errors
///
/// Fails if the system does not list its processes.
pub(crate) fn stop(pid: u32) -> io::Result<()> {
    let pid = Pid::from_u32(pid);
    if let Some(process) = list(ProcessesToUpdate::Some(&[pid]))?.process(pid) {
        ask_to_stop(process);
    }
    Ok(())
}

fn list(processes: ProcessesToUpdate<'_>) -> io::Result<System> {
    let mut system = System::new().map_err(|error| io::Error::other(error.to_string()))?;
    let details = ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always);
    system.refresh_processes_specifics(processes, false, details);
    Ok(system)
}

fn ask_to_stop(process: &Process) {
    // Windows has no polite way that works without a console window.
    if process.kill_with(Signal::Term).is_none() {
        process.kill();
    }
}

/// Recognises our engine by the folder it was started with, which no other program has.
fn uses(command: &[OsString], work_dir: &Path) -> bool {
    command
        .windows(2)
        .any(|pair| pair[0] == OsStr::new("--directory") && Path::new(&pair[1]) == work_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_engine_in_the_same_folder_is_a_leftover() {
        let command = [
            "karvon-proxy",
            "--directory",
            "/data/engine",
            "--config",
            "c",
        ];
        let command = command.map(OsString::from);

        assert!(uses(&command, Path::new("/data/engine")));
        assert!(!uses(&command, Path::new("/data")));
        assert!(!uses(&command[2..], Path::new("/data/engine")));
    }
}
