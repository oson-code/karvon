use tauri::{AppHandle, Emitter as _, Manager as _, WebviewWindow};

use crate::tray;

/// Asks the window whether to quit or to minimize.
const CLOSE_ASKED: &str = "close-asked";

/// Brings the main window to the front, whether it is hidden or minimized.
pub(crate) fn show(app: &AppHandle) {
    if let Some(window) = main(app) {
        // Each step fails only if the window was destroyed in the meantime.
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Hides the window. Where the system shows no tray icon, nothing could bring it back, so the
/// user is asked instead.
pub(crate) async fn close(app: AppHandle) {
    if tray::is_visible().await {
        if let Some(window) = main(&app) {
            let _ = window.hide();
        }
    } else {
        let _ = app.emit(CLOSE_ASKED, ());
    }
}

pub(crate) fn main(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}
