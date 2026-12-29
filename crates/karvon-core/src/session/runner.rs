use std::{io, sync::Arc};

use super::{compile::Compiled, error::SessionError};
use crate::{
    config::Traffic,
    engine::{Controller, RunningEngine, Sidecar},
    helper::{Helper, HelperEngine},
};

/// The two ways to run the engine. Only one of them is used at a time.
#[derive(Debug, Clone)]
pub(super) struct Runners {
    /// With the rights of the user.
    pub(super) sidecar: Arc<Sidecar>,
    /// With TUN.
    pub(super) helper: Helper,
}

impl Runners {
    /// Starts the engine and waits until it takes traffic.
    pub(super) async fn start(&self, compiled: &Compiled) -> Result<Engine, SessionError> {
        let Compiled { config, port, .. } = compiled;
        match compiled.traffic {
            Traffic::LocalPort => {
                let engine = self.sidecar.start(config, *port).await?;
                Ok(Engine::Own(Box::new(engine)))
            }
            Traffic::Tun => {
                let engine = self.helper.start(config.clone(), *port).await?;
                Ok(Engine::Helper(engine))
            }
        }
    }
}

/// A running engine, whoever runs it.
#[derive(Debug)]
pub(super) enum Engine {
    // Much larger than the other one.
    Own(Box<RunningEngine>),
    Helper(HelperEngine),
}

impl Engine {
    pub(super) fn controller(&self) -> &Controller {
        match self {
            Self::Own(engine) => engine.controller(),
            Self::Helper(engine) => engine.controller(),
        }
    }

    /// The last lines the engine wrote before it ended.
    pub(super) fn log(&self) -> String {
        match self {
            Self::Own(engine) => engine.log(),
            Self::Helper(engine) => engine.log().to_owned(),
        }
    }

    /// Waits until the engine ends although nobody asked it to.
    pub(super) async fn exited(&mut self) {
        match self {
            // An error also means that there is no engine to rely on.
            Self::Own(engine) => drop(engine.exited().await),
            Self::Helper(engine) => engine.exited().await,
        }
    }

    pub(super) async fn stop(self) -> io::Result<()> {
        match self {
            Self::Own(engine) => engine.stop().await,
            Self::Helper(engine) => engine.stop().await,
        }
    }
}
