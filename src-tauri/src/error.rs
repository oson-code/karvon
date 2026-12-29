use serde::{Serialize, Serializer};
use thiserror::Error;

/// Why a command called by the interface failed.
#[derive(Debug, Error)]
pub(crate) enum CommandError {
    #[error("the engine could not be started: {0}")]
    Engine(#[from] std::io::Error),
    #[error("unknown language: {0}")]
    UnknownLanguage(String),
    #[error(transparent)]
    Window(#[from] tauri::Error),
}

impl Serialize for CommandError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}
