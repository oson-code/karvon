use std::{error::Error, io};

use karvon_protocol::Failure;
use serde::Serialize;
use thiserror::Error;

use crate::{
    config::YamlError,
    engine::{ControllerError, StartError},
    helper::HelperError,
    profiles::{DownloadError, LinkError, StoreError},
    system_proxy::SystemProxyError,
};

/// Why the app could not do what it was asked.
#[derive(Debug, Error)]
pub enum SessionError {
    #[error("this link cannot be used")]
    Link(#[from] LinkError),
    #[error("the profile was not downloaded")]
    Download(#[from] DownloadError),
    #[error("the profile cannot be read")]
    Profile(#[from] YamlError),
    /// The engine refuses the profile for a reason other than a single node.
    #[error("the engine refuses the profile: {0}")]
    Refused(String),
    #[error("the profiles cannot be read or saved")]
    Store(#[from] StoreError),
    #[error("a file cannot be read or saved")]
    Io(#[from] io::Error),
    #[error("the engine does not start")]
    Start(#[from] StartError),
    /// It was started again several times; `0` is the last thing it wrote.
    #[error("the engine stops again and again: {0}")]
    Crashed(String),
    #[error("the engine did not do it")]
    Engine(#[from] ControllerError),
    #[error("the system proxy was not changed")]
    SystemProxy(#[from] SystemProxyError),
    #[error("the helper cannot do it")]
    Helper(#[from] HelperError),
    #[error("the engine is not running")]
    NotRunning,
    #[error("this profile has no link to update it from")]
    NoLink,
    #[error("the app is closing")]
    Closed,
}

impl SessionError {
    /// A name for the interface to find a translated text by.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Link(_) => "link",
            Self::Download(DownloadError::Unreachable(_)) => "unreachable",
            Self::Download(DownloadError::Status(_)) => "server-refused",
            Self::Download(DownloadError::NotAProfile(_) | DownloadError::NoNodes) => "no-profile",
            Self::Download(_) => "download",
            Self::Profile(_) | Self::Refused(_) => "profile-refused",
            Self::Store(_) | Self::Io(_) => "files",
            Self::Start(StartError::PortTaken(_)) => "port-taken",
            Self::Start(_) | Self::Crashed(_) => "engine",
            Self::Engine(_) => "engine-answer",
            Self::SystemProxy(_) => "system-proxy",
            Self::Helper(error) => helper_code(error),
            Self::NotRunning => "not-running",
            Self::NoLink => "no-link",
            Self::Closed => "closed",
        }
    }
}

fn helper_code(error: &HelperError) -> &'static str {
    match error {
        HelperError::Unsupported => "tun-unsupported",
        HelperError::Missing(_) => "helper-missing",
        HelperError::Outdated(_) => "helper-outdated",
        HelperError::Foreign => "helper-foreign",
        HelperError::NotAllowed => "helper-not-allowed",
        HelperError::Setup(_) => "helper-setup",
        HelperError::Broken(_) => "helper",
        HelperError::Failed { failure, .. } => match failure {
            Failure::PortTaken => "port-taken",
            Failure::Config => "profile-refused",
            Failure::Busy | Failure::Engine => "engine",
        },
    }
}

/// An error in the form the interface gets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub code: &'static str,
    /// The technical reason in English, for people who want to know more.
    pub detail: String,
}

impl From<&SessionError> for Problem {
    fn from(error: &SessionError) -> Self {
        let mut detail = error.to_string();
        let mut source = error.source();
        while let Some(cause) = source {
            let text = cause.to_string();
            // Some errors repeat what is behind them.
            if !detail.ends_with(&text) {
                detail = format!("{detail}: {text}");
            }
            source = cause.source();
        }
        Self {
            code: error.code(),
            detail,
        }
    }
}
