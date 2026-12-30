//! Answers the app, and runs the engine for it.

use std::{collections::BTreeMap, io, sync::Arc, time::Duration};

use anyhow::Context as _;
use karvon_engine::{Controller, RunningEngine, Sidecar, StartError, plugins};
use karvon_protocol::{Event, Failure, Greeting, Question, Reply, Request, VERSION, read, write};
use tokio::{
    io::{AsyncRead, AsyncReadExt as _, AsyncWrite},
    sync::{Mutex, watch},
    time,
};

use crate::{
    network::{self, EngineDns},
    setup::Folders,
    system::{self, Listener, Owner, Stream},
    vet,
};

/// How long a client may take to say what it wants.
const REQUEST_LIMIT: Duration = Duration::from_secs(10);

/// How long to wait for the engine of another connection, which may be about to end.
const TURN_LIMIT: Duration = Duration::from_secs(8);

/// The slowest request is a latency test, which has a shorter limit of its own.
const ANSWER_LIMIT: Duration = Duration::from_secs(60);

/// How long the engine may take to stop when the system shuts down.
const CLOSE_LIMIT: Duration = Duration::from_secs(5);

/// Answers the app of `owner` until `asked_to_stop` is done, then stops the engine.
pub(crate) async fn run(
    owner: Owner,
    asked_to_stop: impl Future<Output = ()>,
) -> anyhow::Result<()> {
    let folders = Folders::find().context("finding the helper's folders")?;
    let work_dir = folders.state.join("engine");
    // This also stops an engine that a crashed helper left behind.
    let sidecar = Sidecar::new(folders.engine(), &work_dir).context("preparing the engine")?;
    let plugins = plugins::install(&folders.plugins(), &work_dir).context("copying the plugins")?;
    network::clean_up().await;
    let address = karvon_protocol::address();
    let listener = Listener::open(address, &owner).context("opening the connection")?;
    let server = Arc::new(Server::new(owner, sidecar, plugins));
    tokio::select! {
        () = Arc::clone(&server).serve(listener) => {}
        () = asked_to_stop => {}
    }
    // Whatever is left then ends with the service.
    let _ = time::timeout(CLOSE_LIMIT, server.close()).await;
    Ok(())
}

/// Runs the engine for one user.
#[derive(Debug)]
struct Server {
    /// The only user it listens to.
    owner: Owner,
    sidecar: Sidecar,
    /// The helper's own plugins, by node type.
    plugins: BTreeMap<String, String>,
    /// Held by the connection whose engine runs.
    turn: Mutex<()>,
    running: watch::Sender<Option<Controller>>,
    closing: watch::Sender<bool>,
}

impl Server {
    fn new(owner: Owner, sidecar: Sidecar, plugins: BTreeMap<String, String>) -> Self {
        Self {
            owner,
            sidecar,
            plugins,
            turn: Mutex::default(),
            running: watch::Sender::default(),
            closing: watch::Sender::default(),
        }
    }

    /// Answers every connection until [`Self::close`] is called.
    async fn serve(self: Arc<Self>, listener: Listener) {
        loop {
            let stream = tokio::select! {
                stream = listener.accept() => stream,
                () = self.closed() => return,
            };
            match stream {
                Ok(stream) => {
                    let server = Arc::clone(&self);
                    tokio::spawn(async move {
                        // The client is gone; nobody is left to tell.
                        let _ = server.answer(stream).await;
                    });
                }
                // Too many open files, for example. Trying again at once would keep a core busy.
                Err(_) => time::sleep(Duration::from_millis(100)).await,
            }
        }
    }

    /// Stops the engine and waits until it is gone.
    async fn close(&self) {
        self.closing.send_replace(true);
        let _ = self.turn.lock().await;
    }

    async fn closed(&self) {
        let mut closing = self.closing.subscribe();
        // The sender lives as long as `self`.
        let _ = closing.wait_for(|closing| *closing).await;
    }

    async fn answer(&self, mut stream: Stream) -> io::Result<()> {
        if !system::is_from(&stream, &self.owner)? {
            return write(&mut stream, &Greeting::Stranger).await;
        }
        let version = VERSION.to_owned();
        write(&mut stream, &Greeting::Welcome { version }).await?;
        match time::timeout(REQUEST_LIMIT, read(&mut stream)).await?? {
            Request::Run { config, port } => self.run(stream, &config, port).await,
            Request::Ask(question) => write(&mut stream, &self.ask(question).await).await,
        }
    }

    // --- the engine ------------------------------------------------------------------------------

    async fn run(&self, mut stream: Stream, config: &str, port: u16) -> io::Result<()> {
        let Ok(_turn) = time::timeout(TURN_LIMIT, self.turn.lock()).await else {
            return fail(&mut stream, Failure::Busy, "another engine runs").await;
        };
        let config = match vet::config(config, port, &self.plugins) {
            Ok(config) => config,
            Err(error) => return fail(&mut stream, Failure::Config, error).await,
        };
        let started = tokio::select! {
            started = self.start(&config, port) => started,
            // Dropping the start kills the engine.
            () = self.not_wanted(&mut stream) => {
                network::clean_up().await;
                return write(&mut stream, &Event::Stopped).await;
            }
        };
        let last = match started {
            // The system asks the engine for names until it is gone.
            Ok((engine, _dns)) => self.keep(engine, &mut stream).await,
            Err(error) => {
                let (failure, detail) = explain(&error);
                Event::Failed { failure, detail }
            }
        };
        network::clean_up().await;
        write(&mut stream, &last).await
    }

    async fn start(
        &self,
        config: &str,
        port: u16,
    ) -> Result<(RunningEngine, EngineDns), StartError> {
        let engine = self.sidecar.start(config, port).await?;
        match EngineDns::set().await {
            Ok(dns) => Ok((engine, dns)),
            Err(error) => {
                engine.stop().await?;
                Err(error.into())
            }
        }
    }

    /// Waits until the engine ends or is not wanted any more, and says which it was.
    async fn keep(&self, mut engine: RunningEngine, stream: &mut Stream) -> Event {
        let controller = engine.controller().clone();
        self.running.send_replace(Some(controller));
        // If the client is gone already, the next line notices.
        let _ = write(stream, &Event::Running).await;
        let has_ended = tokio::select! {
            _ = engine.exited() => true,
            () = self.not_wanted(stream) => false,
        };
        self.running.send_replace(None);
        if has_ended {
            return Event::Ended { log: engine.log() };
        }
        // If this fails, the engine is killed when it is dropped.
        let _ = engine.stop().await;
        Event::Stopped
    }

    /// Waits until the client ends its side of the connection, by itself or by crashing, or until
    /// the helper has to close.
    async fn not_wanted(&self, stream: &mut (impl AsyncRead + Unpin)) {
        tokio::select! {
            _ = stream.read_u8() => {}
            () = self.closed() => {}
        }
    }

    async fn ask(&self, question: Question) -> Reply {
        let refuse = |status, message: &str| Reply {
            status,
            body: message.to_owned(),
        };
        if !vet::is_allowed(&question) {
            return refuse(403, "the helper does not pass this on");
        }
        let controller = self.running.borrow().clone();
        let Some(controller) = controller else {
            return refuse(503, "the engine is not running");
        };
        match time::timeout(ANSWER_LIMIT, controller.pass_on(question)).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(error)) => refuse(502, &error.to_string()),
            Err(_) => refuse(504, "the engine did not answer in time"),
        }
    }
}

async fn fail(
    stream: &mut (impl AsyncWrite + Unpin + Send),
    failure: Failure,
    detail: impl ToString + Send,
) -> io::Result<()> {
    let detail = detail.to_string();
    write(stream, &Event::Failed { failure, detail }).await
}

fn explain(error: &StartError) -> (Failure, String) {
    let failure = match error {
        StartError::PortTaken(_) => Failure::PortTaken,
        _ => Failure::Engine,
    };
    let detail = match error {
        StartError::Io(cause) => format!("{error}: {cause}"),
        _ => error.to_string(),
    };
    (failure, detail)
}
