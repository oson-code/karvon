use serde::Serialize;

use super::error::Problem;
use crate::{
    config::{Mode, Report},
    profiles::{Link, Profile, ProfileId, Usage},
};

/// Whether the engine runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum EngineState {
    /// There is no profile to run.
    #[default]
    Off,
    Starting,
    Running,
    /// It does not run, and nothing will change that by itself.
    Failed {
        problem: Problem,
    },
}

/// Whether every program goes through the engine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TunState {
    /// Karvon cannot do this on this system yet.
    Unsupported,
    #[default]
    Off,
    On,
}

/// A profile without its link, which only the app itself needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProfileInfo {
    pub id: ProfileId,
    pub name: String,
    /// The server that updates come from, if there is one.
    pub host: Option<String>,
    pub usage: Option<Usage>,
    /// When it was last downloaded or imported, in seconds since 1970.
    pub updated: u64,
}

impl From<&Profile> for ProfileInfo {
    fn from(profile: &Profile) -> Self {
        Self {
            id: profile.id,
            name: profile.name.clone(),
            host: profile
                .link
                .as_ref()
                .map(|link: &Link| link.host().to_owned()),
            usage: profile.usage,
            updated: profile.updated,
        }
    }
}

/// Everything the interface shows about the app itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    pub engine: EngineState,
    pub system_proxy: bool,
    pub tun: TunState,
    pub mode: Mode,
    /// The local port for programs that are set up by hand.
    pub port: u16,
    pub profiles: Vec<ProfileInfo>,
    pub active: Option<ProfileId>,
    /// What had to change in the active profile.
    pub report: Report,
}

impl Status {
    /// Whether the engine is ready to take traffic.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.engine == EngineState::Running
    }
}
