use serde::{Deserialize, Serialize};

/// How the engine picks a route.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Follow the profile's rules.
    #[default]
    Rule,
    /// Send everything through one chosen node.
    Global,
    /// Send nothing through a proxy.
    Direct,
}

impl Mode {
    /// The engine's name for this mode.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Rule => "rule",
            Self::Global => "global",
            Self::Direct => "direct",
        }
    }
}
