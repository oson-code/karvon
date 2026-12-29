use tauri::{
    AppHandle, Manager as _, Wry,
    image::Image,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
};

use crate::locale::Locale;

const OPEN: &str = "open";
const QUIT: &str = "quit";

/// Every translated text in the tray menu.
#[cfg(test)]
pub(crate) const TEXT_KEYS: [&str; 6] = [
    "tray.open",
    "tray.quit",
    "status.off",
    "status.proxy",
    "status.tun",
    "status.problem",
];

// TODO(task T-003): the tray does not follow the engine yet
//   What:      the icon and status line always show "off"; nothing calls `Tray::show`.
//   Why:       the tray says nothing about whether traffic is proxied.
//   Done when: starting, stopping or crashing the engine changes the icon and the status line.
/// What the tray icon tells the user at a glance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "milestone 1 connects the running engine to the tray"
    )
)]
pub(crate) enum TrayState {
    Off,
    Proxy,
    Tun,
    Problem,
}

impl TrayState {
    fn text_key(self) -> &'static str {
        match self {
            Self::Off => "status.off",
            Self::Proxy => "status.proxy",
            Self::Tun => "status.tun",
            Self::Problem => "status.problem",
        }
    }

    fn icon(self) -> tauri::Result<Image<'static>> {
        // TODO(task T-005): Windows does not use its light and dark tray icons
        //   What:      the light and dark icon sets are rendered but the coloured one is always shown.
        //   Why:       the icon does not match the other icons on a Windows taskbar.
        //   Done when: the set follows the taskbar theme, and Settings offers the style choice.
        // macOS recolours template images itself. Other systems ignore the template flag and
        // show the coloured set, which is readable on both light and dark panels.
        macro_rules! icon {
            ($state:literal) => {
                if cfg!(target_os = "macos") {
                    include_bytes!(concat!("../icons/tray/", $state, "-template.png")).as_slice()
                } else {
                    include_bytes!(concat!("../icons/tray/", $state, "-colour.png")).as_slice()
                }
            };
        }
        Image::from_bytes(match self {
            Self::Off => icon!("off"),
            Self::Proxy => icon!("proxy"),
            Self::Tun => icon!("tun"),
            Self::Problem => icon!("problem"),
        })
    }
}

/// The tray icon and the menu items whose texts change while the app runs.
pub(crate) struct Tray {
    icon: TrayIcon,
    status: MenuItem<Wry>,
    open: MenuItem<Wry>,
    quit: MenuItem<Wry>,
}

impl Tray {
    /// Shows the tray icon in its "off" state.
    pub(crate) fn create(app: &AppHandle) -> tauri::Result<Self> {
        let locale = Locale::fallback();
        let state = TrayState::Off;
        let status = MenuItem::new(app, locale.text(state.text_key()), false, None::<&str>)?;
        let open = MenuItem::with_id(app, OPEN, locale.text("tray.open"), true, None::<&str>)?;
        let quit = MenuItem::with_id(app, QUIT, locale.text("tray.quit"), true, None::<&str>)?;
        let line = PredefinedMenuItem::separator(app)?;
        let menu = Menu::with_items(app, &[&status, &line, &open, &quit])?;

        let icon = TrayIconBuilder::with_id("main")
            .icon_templated(state.icon()?)
            .menu(&menu)
            .show_menu_on_left_click(!cfg!(windows))
            .on_menu_event(handle_menu)
            .on_tray_icon_event(|tray, event| {
                if cfg!(windows) && is_left_click(&event) {
                    show_window(tray.app_handle());
                }
            })
            .build(app)?;
        Ok(Self {
            icon,
            status,
            open,
            quit,
        })
    }

    /// Switches the menu to another language, in place: Linux cannot replace a menu.
    pub(crate) fn translate(&self, locale: &Locale) -> tauri::Result<()> {
        self.status
            .set_text(locale.text(TrayState::Off.text_key()))?;
        self.open.set_text(locale.text("tray.open"))?;
        self.quit.set_text(locale.text("tray.quit"))
    }

    /// Shows `state` in the icon and in the menu's first line.
    #[expect(
        dead_code,
        reason = "milestone 1 connects the running engine to the tray"
    )]
    pub(crate) fn show(&self, state: TrayState, locale: &Locale) -> tauri::Result<()> {
        self.icon.set_icon_templated(Some(state.icon()?))?;
        self.status.set_text(locale.text(state.text_key()))
    }
}

fn handle_menu(app: &AppHandle, event: MenuEvent) {
    match event.id().as_ref() {
        OPEN => show_window(app),
        QUIT => app.exit(0),
        _ => {}
    }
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

/// Brings the main window to the front, whether it is hidden or minimized.
pub(crate) fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        // Each step fails only if the window was destroyed in the meantime.
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_has_its_own_icon() {
        let states = [
            TrayState::Off,
            TrayState::Proxy,
            TrayState::Tun,
            TrayState::Problem,
        ];
        let icons: Vec<Vec<u8>> = states
            .iter()
            .map(|state| state.icon().unwrap().rgba().to_vec())
            .collect();
        for (index, icon) in icons.iter().enumerate() {
            assert!(!icons[..index].contains(icon), "{:?}", states[index]);
        }
    }
}
