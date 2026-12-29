//! The Karvon desktop app: window, tray icon and the commands the interface calls.

mod commands;
mod core;
mod interface;
mod locale;
mod tray;
mod window;

use anyhow::Context as _;
use tauri::{AppHandle, Manager as _, RunEvent, WindowEvent};

use crate::{core::Core, tray::Tray};

/// Starts the app and blocks until the user quits.
///
/// # Errors
///
/// Fails if the window system or the tray icon cannot be set up.
pub fn run() -> anyhow::Result<()> {
    tauri::Builder::default()
        // Two copies would stop each other's engine, so the second one only shows the first.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            window::show(app);
        }))
        .invoke_handler(tauri::generate_handler![
            commands::status,
            commands::groups,
            commands::subscribe,
            commands::import_profile,
            commands::update_profile,
            commands::activate_profile,
            commands::rename_profile,
            commands::remove_profile,
            commands::set_mode,
            commands::turn_proxy_on,
            commands::turn_proxy_off,
            commands::turn_tun_on,
            commands::turn_tun_off,
            commands::has_helper,
            commands::install_helper,
            commands::remove_helper,
            commands::retry,
            commands::select,
            commands::test_group,
            commands::engine_version,
            commands::added_languages,
            commands::set_language,
            commands::minimize,
            commands::quit,
        ])
        .setup(|app| {
            let app = app.handle();
            app.manage(Tray::create(app)?);
            app.manage(Core::open(app));
            tauri::async_runtime::spawn(interface::follow(app.clone()));
            #[cfg(unix)]
            tauri::async_runtime::spawn(quit_on_signal(app.clone()));
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                tauri::async_runtime::spawn(window::close(window.app_handle().clone()));
            }
        })
        .build(tauri::generate_context!())
        .context("setting up the Karvon window")?
        .run(handle_run_event);
    Ok(())
}

fn handle_run_event(app: &AppHandle, event: RunEvent) {
    match event {
        RunEvent::Exit => app.state::<Core>().close(),
        // On macOS, a click on the Dock icon brings back a window that was closed to the tray.
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } => window::show(app),
        _ => {}
    }
}

/// Quits properly when the system ends the app, for example when the user logs out.
#[cfg(unix)]
async fn quit_on_signal(app: AppHandle) {
    use tokio::signal::unix::{SignalKind, signal};

    let kinds = [
        SignalKind::terminate(),
        SignalKind::interrupt(),
        SignalKind::hangup(),
    ];
    // Without the handlers the system ends the app at once, and the next start cleans up.
    let [Ok(mut terminate), Ok(mut interrupt), Ok(mut hangup)] = kinds.map(signal) else {
        return;
    };
    tokio::select! {
        _ = terminate.recv() => {}
        _ = interrupt.recv() => {}
        _ = hangup.recv() => {}
    }
    app.exit(0);
}
