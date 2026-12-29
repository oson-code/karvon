//! The Karvon desktop app: window, tray icon and the commands the interface calls.

mod commands;
mod error;
mod locale;
mod tray;

use anyhow::Context as _;
use tauri::{AppHandle, Manager as _, RunEvent, WindowEvent};

/// Starts the app and blocks until the user quits.
///
/// # Errors
///
/// Fails if the window system or the tray icon cannot be set up.
pub fn run() -> anyhow::Result<()> {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            commands::engine_version,
            commands::set_language
        ])
        .setup(|app| {
            let tray = tray::Tray::create(app.handle())?;
            app.manage(tray);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // TODO(task T-004): closing hides the window even when there is no tray
                //   What:      the window always hides on close, without checking that a tray exists.
                //   Why:       on GNOME without the AppIndicator extension Karvon becomes unreachable.
                //   Done when: without a tray, closing asks whether to quit or minimize.
                api.prevent_close();
                // Hiding fails only when the window is already gone.
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .context("setting up the Karvon window")?
        .run(handle_run_event);
    Ok(())
}

/// On macOS, a click on the Dock icon brings back a window that was closed to the tray.
fn handle_run_event(app: &AppHandle, event: RunEvent) {
    #[cfg(target_os = "macos")]
    if let RunEvent::Reopen {
        has_visible_windows: false,
        ..
    } = event
    {
        tray::show_window(app);
    }
    // Only macOS has a Dock.
    #[cfg(not(target_os = "macos"))]
    let _ = (app, event);
}
