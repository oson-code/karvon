use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};

use super::error::SessionError;
use crate::{
    config::{Mode, Settings},
    engine::files,
};

/// What the user chose, whatever the profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Choices {
    pub(super) port: u16,
    pub(super) mode: Mode,
}

impl Default for Choices {
    fn default() -> Self {
        let Settings {
            mixed_port, mode, ..
        } = Settings::default();
        Self {
            port: mixed_port,
            mode,
        }
    }
}

/// The user's choices and the file that keeps them.
#[derive(Debug)]
pub(super) struct Preferences {
    file: PathBuf,
    choices: Choices,
}

impl Preferences {
    /// Reads `file`. A missing or damaged one gives the defaults: nothing in it is hard to redo.
    pub(super) fn open(file: PathBuf) -> Self {
        let text = fs::read_to_string(&file).unwrap_or_default();
        let choices = serde_json::from_str(&text).unwrap_or_default();
        Self { file, choices }
    }

    pub(super) fn choices(&self) -> Choices {
        self.choices
    }

    pub(super) fn set_mode(&mut self, mode: Mode) -> Result<(), SessionError> {
        let choices = Choices {
            mode,
            ..self.choices
        };
        let text = serde_json::to_string_pretty(&choices).map_err(std::io::Error::from)?;
        files::write(&self.file, &text)?;
        self.choices = choices;
        Ok(())
    }
}
