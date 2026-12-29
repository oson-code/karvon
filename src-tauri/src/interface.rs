//! Keeps the window and the tray up to date.

use karvon_core::session::{Problem, Session};
use tauri::{AppHandle, Emitter as _, Manager as _};

use crate::{core::Core, tray, window};

/// Sent to the window with the new [`karvon_core::session::Status`].
const STATUS: &str = "status";

/// Sent to the window with a [`Problem`] that did not start there.
const PROBLEM: &str = "problem";

/// Shows every change until the session ends.
pub(crate) async fn follow(app: AppHandle) {
    let session = app.state::<Core>().session().cloned();
    let mut session = match session {
        Ok(session) => session,
        Err(_) => {
            // The window asks for the reason itself.
            tray::show_problem(&app);
            return;
        }
    };
    refresh(&app, &session).await;
    while session.next_status().await.is_some() {
        refresh(&app, &session).await;
    }
}

/// Shows the current state, whether it changed or not.
pub(crate) async fn refresh(app: &AppHandle, session: &Session) {
    let status = session.status();
    // This fails only while the app is ending.
    let _ = app.emit(STATUS, &status);
    // Without a running engine there is nothing to choose from.
    let groups = session.groups().await.unwrap_or_default();
    tray::show(app, status, groups);
}

/// Opens the window to explain why something chosen in the tray did not work.
pub(crate) fn report(app: &AppHandle, problem: Problem) {
    window::show(app);
    let _ = app.emit(PROBLEM, problem);
}
