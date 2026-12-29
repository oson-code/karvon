use std::{io, time::Duration};

use karvon_protocol::{Event, Request, Stream, read, write};
use tokio::{io::AsyncWriteExt as _, time};

use super::{Helper, HelperError};
use crate::engine::Controller;

/// How long the helper may take to stop the engine and put the network back.
const STOP_LIMIT: Duration = Duration::from_secs(6);

/// An engine that the helper runs with TUN. It ends when this is dropped, or when the app crashes;
/// prefer [`stop`](Self::stop), which waits for the network to be back to normal.
#[derive(Debug)]
pub struct HelperEngine {
    stream: Stream,
    controller: Controller,
    log: String,
}

impl Helper {
    /// Starts the engine with TUN and waits until traffic goes through it.
    ///
    /// # Errors
    ///
    /// Fails if the helper cannot be used, or if the engine does not start.
    pub async fn start(&self, config: String, port: u16) -> Result<HelperEngine, HelperError> {
        let mut stream = self.connect().await?;
        write(&mut stream, &Request::Run { config, port }).await?;
        match read(&mut stream).await? {
            Event::Running => Ok(HelperEngine {
                stream,
                controller: Controller::through_helper(self.address.clone()),
                log: String::new(),
            }),
            Event::Failed { failure, detail } => Err(HelperError::Failed { failure, detail }),
            Event::Ended { .. } | Event::Stopped => {
                Err(io::Error::from(io::ErrorKind::ConnectionAborted).into())
            }
        }
    }
}

impl HelperEngine {
    /// Reaches the engine while it runs.
    #[must_use]
    pub fn controller(&self) -> &Controller {
        &self.controller
    }

    /// What the engine wrote before it ended by itself.
    #[must_use]
    pub fn log(&self) -> &str {
        &self.log
    }

    /// Waits until the engine ends without being asked to, or until the helper is gone.
    pub async fn exited(&mut self) {
        if let Ok(Event::Ended { log }) = read(&mut self.stream).await {
            self.log = log;
        }
    }

    /// Stops the engine and waits until it is gone.
    ///
    /// # Errors
    ///
    /// Fails if the helper does not answer. The engine then ends together with the connection.
    pub async fn stop(mut self) -> io::Result<()> {
        self.stream.write_u8(0).await?;
        let stopped = async {
            while !matches!(
                read(&mut self.stream).await?,
                Event::Stopped | Event::Ended { .. }
            ) {}
            Ok(())
        };
        time::timeout(STOP_LIMIT, stopped).await?
    }
}
