use karvon_core::{
    config::Mode,
    profiles::ProfileId,
    session::{Problem, Session, SessionError, TunState},
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager as _};

use crate::{core::Core, interface, window};

/// What a click on a menu item does. It is the item's id, so a click can never hit another item
/// than the one the user saw.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Action {
    Open,
    Quit,
    Change(Change),
}

/// A change of the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Change {
    ToggleProxy,
    ToggleTun,
    Mode(Mode),
    Profile(ProfileId),
    Node { group: String, member: String },
}

impl Action {
    pub(super) fn id(&self) -> String {
        serde_json::to_string(self).expect("an action has only text and numbers")
    }

    pub(super) fn run(id: &str, app: &AppHandle) {
        match serde_json::from_str(id) {
            Ok(Self::Open) => window::show(app),
            Ok(Self::Quit) => app.exit(0),
            Ok(Self::Change(change)) => {
                tauri::async_runtime::spawn(change.apply(app.clone()));
            }
            // An item of the system, such as a separator.
            Err(_) => {}
        }
    }
}

impl Change {
    async fn apply(self, app: AppHandle) {
        let session = app.state::<Core>().session().cloned();
        let session = match session {
            Ok(session) => session,
            Err(problem) => return interface::report(&app, problem),
        };
        if let Err(error) = self.make(&session).await {
            interface::report(&app, Problem::from(&error));
        }
        // The system has already changed the check mark, whatever came of it.
        interface::refresh(&app, &session).await;
    }

    async fn make(self, session: &Session) -> Result<(), SessionError> {
        match self {
            Self::ToggleProxy if session.status().system_proxy => session.turn_proxy_off().await,
            Self::ToggleProxy => session.turn_proxy_on().await,
            Self::ToggleTun if session.status().tun == TunState::On => session.turn_tun_off().await,
            Self::ToggleTun => session.turn_tun_on().await,
            Self::Mode(mode) => session.set_mode(mode).await,
            Self::Profile(id) => session.activate(id).await,
            Self::Node { group, member } => session.select(&group, &member).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_brings_back_any_name() {
        let action = Action::Change(Change::Node {
            group: "🇺🇿 \"Tashkent\" & co".into(),
            member: "line\nbreak\\".into(),
        });
        assert_eq!(
            serde_json::from_str::<Action>(&action.id()).unwrap(),
            action
        );
    }
}
