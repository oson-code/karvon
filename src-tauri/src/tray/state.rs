use karvon_core::session::{EngineState, Status};
use tauri::image::Image;

/// What the tray icon tells the user at a glance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum TrayState {
    #[default]
    Off,
    Proxy,
    #[cfg_attr(not(test), expect(dead_code, reason = "milestone 2 adds TUN"))]
    Tun,
    Problem,
}

impl TrayState {
    pub(super) fn of(status: &Status) -> Self {
        match status.engine {
            EngineState::Failed { .. } => Self::Problem,
            _ if status.system_proxy => Self::Proxy,
            _ => Self::Off,
        }
    }

    pub(super) fn text_key(self) -> &'static str {
        match self {
            Self::Off => "status.off",
            Self::Proxy => "status.proxy",
            Self::Tun => "status.tun",
            Self::Problem => "status.problem",
        }
    }

    pub(super) fn icon(self) -> tauri::Result<Image<'static>> {
        // TODO(task T-005): Windows does not use its light and dark tray icons
        //   What:      the light and dark icon sets are rendered but the coloured one is always shown.
        //   Why:       the icon does not match the other icons on a Windows taskbar.
        //   Done when: the set follows the taskbar theme, and Settings offers the style choice.
        // macOS recolours template images itself. Other systems ignore the template flag and
        // show the coloured set, which is readable on both light and dark panels.
        macro_rules! icon {
            ($state:literal) => {
                if cfg!(target_os = "macos") {
                    include_bytes!(concat!("../../icons/tray/", $state, "-template.png")).as_slice()
                } else {
                    include_bytes!(concat!("../../icons/tray/", $state, "-colour.png")).as_slice()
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
