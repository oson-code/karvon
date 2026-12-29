//! The tray icon and its menu, which control the app while the window is closed.

mod action;
mod entries;
mod menu;
mod state;

use std::{fmt, sync::Mutex};

use karvon_core::session::{Group, Status};
use tauri::{
    AppHandle, Manager as _,
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
};

use self::{action::Action, entries::View, menu::TrayMenu, state::TrayState};
use crate::{locale::Locale, window};

#[cfg(test)]
pub(crate) use entries::TEXT_KEYS;

/// The tray icon, its menu and what they show.
pub(crate) struct Tray {
    icon: TrayIcon,
    /// Only the main thread uses this, so waiting for it never blocks.
    shown: Mutex<Shown>,
}

struct Shown {
    view: View,
    menu: TrayMenu,
}

impl fmt::Debug for Tray {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Tray").finish_non_exhaustive()
    }
}

impl Tray {
    /// Shows the tray icon in its "off" state.
    pub(crate) fn create(app: &AppHandle) -> tauri::Result<Self> {
        let view = View::default();
        let mut menu = TrayMenu::new(app)?;
        menu.show(view.entries())?;
        let icon = TrayIconBuilder::with_id("main")
            .icon_templated(view.state.icon()?)
            .menu(&menu.root)
            .show_menu_on_left_click(!cfg!(windows))
            .on_menu_event(|app, event| Action::run(event.id().as_ref(), app))
            .on_tray_icon_event(|tray, event| {
                if cfg!(windows) && is_left_click(&event) {
                    window::show(tray.app_handle());
                }
            })
            .build(app)?;
        let shown = Mutex::new(Shown { view, menu });
        Ok(Self { icon, shown })
    }

    fn change(&self, change: impl FnOnce(&mut View)) -> tauri::Result<()> {
        let mut shown = self.shown.lock().expect("lock poisoned");
        let old_state = shown.view.state;
        change(&mut shown.view);
        let state = shown.view.state;
        if state != old_state {
            self.icon.set_icon_templated(Some(state.icon()?))?;
        }
        let entries = shown.view.entries();
        shown.menu.show(entries)
    }
}

/// Switches the menu to another language.
pub(crate) fn translate(app: &AppHandle, locale: Locale) {
    change(app, |view| view.locale = locale);
}

/// Shows what the session is doing.
pub(crate) fn show(app: &AppHandle, status: Status, groups: Vec<Group>) {
    change(app, |view| {
        view.state = TrayState::of(&status);
        view.status = Some(status);
        view.groups = groups;
    });
}

/// Shows that there is no session.
pub(crate) fn show_problem(app: &AppHandle) {
    change(app, |view| view.state = TrayState::Problem);
}

/// Changes what the tray shows, on the thread that all menus belong to.
fn change(app: &AppHandle, change: impl FnOnce(&mut View) + Send + 'static) {
    let handle = app.clone();
    // Both steps fail only while the app is ending.
    let _ = app.run_on_main_thread(move || {
        let _ = handle.state::<Tray>().change(change);
    });
}

fn is_left_click(event: &TrayIconEvent) -> bool {
    matches!(
        event,
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        }
    )
}

/// Whether the desktop shows tray icons. macOS and Windows always do.
#[cfg(not(target_os = "linux"))]
pub(crate) async fn is_visible() -> bool {
    true
}

/// Whether the desktop shows tray icons. GNOME, for example, does not without an extension.
#[cfg(target_os = "linux")]
pub(crate) async fn is_visible() -> bool {
    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    let answer = async {
        let bus = zbus::Connection::session().await?;
        let watcher = zbus::Proxy::new(&bus, WATCHER, "/StatusNotifierWatcher", WATCHER).await?;
        watcher.get_property("IsStatusNotifierHostRegistered").await
    };
    let limit = std::time::Duration::from_secs(1);
    let answer: Result<zbus::Result<bool>, _> = tokio::time::timeout(limit, answer).await;
    matches!(answer, Ok(Ok(true)))
}
