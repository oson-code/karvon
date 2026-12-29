use std::{
    collections::BTreeMap,
    future,
    net::{Ipv4Addr, TcpListener},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use tokio::{
    sync::{mpsc, oneshot, watch},
    task,
    time::{self, Instant},
};

use super::{
    compile::{Compiled, compile},
    error::{Problem, SessionError},
    groups,
    preferences::Preferences,
    runner::{Engine, Runners},
    status::{EngineState, ProfileInfo, Status, TunState},
};
use crate::{
    config::{Mode, Report, Section, Settings, Traffic},
    engine::Controller,
    helper::Helper,
    profiles::{Link, Profile, ProfileId, Profiles, Subscription},
    system_proxy::{Desktop, SystemProxy, SystemProxyError},
};

/// How often a crashing engine is started again before Karvon gives up.
const CRASH_LIMIT: u32 = 5;

/// The first pause before a restart; each further one is twice as long.
const FIRST_PAUSE: Duration = Duration::from_millis(500);

/// An engine that ran this long was fine, so earlier crashes no longer count.
const STABLE_AFTER: Duration = Duration::from_secs(60);

/// How many ports to try if the preferred one is taken.
const PORT_CHOICES: u16 = 20;

/// Something to do, and where to say how it went.
#[derive(Debug)]
pub(super) struct Request {
    pub(super) action: Action,
    pub(super) reply: oneshot::Sender<Result<(), SessionError>>,
}

#[derive(Debug)]
pub(super) enum Action {
    Subscribe(Link, Subscription),
    Import(String, Subscription),
    Update(ProfileId, Subscription),
    Activate(ProfileId),
    Rename(ProfileId, String),
    Remove(ProfileId),
    SetMode(Mode),
    ProxyOn,
    ProxyOff,
    TunOn,
    TunOff,
    Retry,
    Close,
}

/// What everyone else can see of the actor.
#[derive(Debug, Clone)]
pub(super) struct State {
    pub(super) engine: EngineState,
    pub(super) controller: Option<Controller>,
    pub(super) system_proxy: bool,
    pub(super) traffic: Traffic,
    pub(super) mode: Mode,
    pub(super) port: u16,
    pub(super) profiles: Vec<Profile>,
    pub(super) active: Option<ProfileId>,
    pub(super) group_names: Vec<String>,
    pub(super) report: Report,
}

impl State {
    pub(super) fn status(&self) -> Status {
        Status {
            engine: self.engine.clone(),
            system_proxy: self.system_proxy,
            tun: match self.traffic {
                Traffic::Tun => TunState::On,
                Traffic::LocalPort if Helper::IS_SUPPORTED => TunState::Off,
                Traffic::LocalPort => TunState::Unsupported,
            },
            mode: self.mode,
            port: self.port,
            profiles: self.profiles.iter().map(ProfileInfo::from).collect(),
            active: self.active,
            report: self.report.clone(),
        }
    }
}

/// An engine and when it started.
#[derive(Debug)]
struct Running {
    engine: Engine,
    since: Instant,
}

/// The one task that changes anything.
#[derive(Debug)]
pub(super) struct Actor<D> {
    runners: Runners,
    plugins: Arc<BTreeMap<String, String>>,
    profiles: Profiles,
    preferences: Preferences,
    proxy: Arc<SystemProxy<D>>,
    proxy_is_on: bool,
    /// Whose traffic the engine should get.
    traffic: Traffic,
    engine_state: EngineState,
    running: Option<Running>,
    /// What the engine runs, or ran before a crash.
    compiled: Option<Compiled>,
    crashes: u32,
    restart_at: Option<Instant>,
    state: watch::Sender<State>,
}

impl<D: Desktop + Send + Sync + 'static> Actor<D> {
    pub(super) fn new(
        runners: Runners,
        plugins: BTreeMap<String, String>,
        profiles: Profiles,
        preferences: PathBuf,
        proxy: Arc<SystemProxy<D>>,
    ) -> Self {
        let preferences = Preferences::open(preferences);
        let choices = preferences.choices();
        let engine_state = match profiles.active() {
            Some(_) => EngineState::Starting,
            None => EngineState::Off,
        };
        let (state, _) = watch::channel(State {
            engine: engine_state.clone(),
            controller: None,
            system_proxy: false,
            traffic: Traffic::default(),
            mode: choices.mode,
            port: choices.port,
            profiles: profiles.list().to_vec(),
            active: profiles.active().map(|profile| profile.id),
            group_names: Vec::new(),
            report: Report::default(),
        });
        Self {
            runners,
            plugins: Arc::new(plugins),
            profiles,
            preferences,
            proxy,
            proxy_is_on: false,
            traffic: Traffic::default(),
            engine_state,
            running: None,
            compiled: None,
            crashes: 0,
            restart_at: None,
            state,
        }
    }

    pub(super) fn watch(&self) -> watch::Receiver<State> {
        self.state.subscribe()
    }

    /// Works until it is asked to close, or until nobody is left to ask.
    pub(super) async fn run(mut self, mut requests: mpsc::Receiver<Request>) {
        // A failure is part of the state, which `publish` shows.
        let _ = self.start_active().await;
        self.publish();
        loop {
            let ended = ended(self.running.as_mut());
            let pause = pause(self.restart_at);
            tokio::select! {
                request = requests.recv() => {
                    let Some(Request { action, reply }) = request else {
                        break;
                    };
                    if matches!(action, Action::Close) {
                        requests.close();
                        self.turn_off().await;
                        self.publish();
                        let _ = reply.send(Ok(()));
                        return;
                    }
                    let result = self.act(action).await;
                    self.publish();
                    // Whoever asked may be gone.
                    let _ = reply.send(result);
                }
                () = ended => {
                    self.crashed().await;
                    self.publish();
                }
                () = pause => {
                    self.restart().await;
                    self.publish();
                }
            }
        }
        self.turn_off().await;
    }

    async fn act(&mut self, action: Action) -> Result<(), SessionError> {
        match action {
            Action::Subscribe(link, subscription) => {
                let compiled = self.compile(&subscription).await?;
                let id = self.profiles.subscribe(link, subscription)?;
                self.use_if_active(id, compiled).await
            }
            Action::Import(name, subscription) => {
                let compiled = self.compile(&subscription).await?;
                let id = self.profiles.import(name, subscription)?;
                self.use_if_active(id, compiled).await
            }
            Action::Update(id, subscription) => self.update(id, subscription).await,
            Action::Activate(id) => {
                let compiled = self.compile(&self.stored(id)?).await?;
                self.profiles.activate(id)?;
                self.start(compiled).await
            }
            Action::Rename(id, name) => Ok(self.profiles.rename(id, name)?),
            Action::Remove(id) => self.remove(id).await,
            Action::SetMode(mode) => self.set_mode(mode).await,
            Action::ProxyOn => self.turn_proxy_on().await,
            Action::ProxyOff => self.turn_proxy_off().await,
            Action::TunOn => self.turn_tun_on().await,
            Action::TunOff => self.turn_tun_off().await,
            Action::Retry => {
                self.crashes = 0;
                self.start_active().await
            }
            Action::Close => Ok(()),
        }
    }

    async fn update(&mut self, id: ProfileId, new: Subscription) -> Result<(), SessionError> {
        // A provider that does not answer today keeps its nodes from last time.
        let mut provider_nodes = self.profiles.provider_nodes(id)?;
        provider_nodes.extend(new.provider_nodes);
        let new = Subscription {
            provider_nodes,
            ..new
        };
        let compiled = self.compile(&new).await?;
        self.profiles.update(id, new)?;
        self.use_if_active(id, compiled).await
    }

    async fn remove(&mut self, id: ProfileId) -> Result<(), SessionError> {
        let was_active = self.is_active(id);
        self.profiles.remove(id)?;
        if was_active {
            self.turn_off().await;
        }
        Ok(())
    }

    async fn set_mode(&mut self, mode: Mode) -> Result<(), SessionError> {
        if let Some(running) = &self.running {
            running.engine.controller().set_mode(mode).await?;
        }
        self.preferences.set_mode(mode)
    }

    async fn use_if_active(
        &mut self,
        id: ProfileId,
        compiled: Compiled,
    ) -> Result<(), SessionError> {
        if self.is_active(id) {
            self.start(compiled).await
        } else {
            Ok(())
        }
    }

    fn is_active(&self, id: ProfileId) -> bool {
        self.profiles
            .active()
            .is_some_and(|profile| profile.id == id)
    }

    fn stored(&self, id: ProfileId) -> Result<Subscription, SessionError> {
        Ok(Subscription {
            text: self.profiles.text(id)?,
            provider_nodes: self.profiles.provider_nodes(id)?,
            ..Subscription::default()
        })
    }

    // --- the engine ------------------------------------------------------------------------------

    /// Starts the active profile, if there is one. A failure ends up in the state as well.
    async fn start_active(&mut self) -> Result<(), SessionError> {
        let Some(id) = self.profiles.active().map(|profile| profile.id) else {
            return Ok(());
        };
        let compiled = match self.stored(id) {
            Ok(subscription) => self.compile(&subscription).await,
            Err(error) => Err(error),
        };
        match compiled {
            Ok(compiled) => self.start(compiled).await,
            Err(error) => {
                self.give_up(&error).await;
                Err(error)
            }
        }
    }

    /// Builds the config for a profile while the engine keeps running.
    async fn compile(&self, subscription: &Subscription) -> Result<Compiled, SessionError> {
        let choices = self.preferences.choices();
        let port = match &self.compiled {
            // The system proxy and the user's programs point at this port.
            Some(compiled) => compiled.port,
            None => free_port(choices.port),
        };
        let settings = Settings {
            mixed_port: port,
            traffic: self.traffic,
            mode: choices.mode,
            ..Settings::default()
        };
        let sidecar = Arc::clone(&self.runners.sidecar);
        let plugins = Arc::clone(&self.plugins);
        let text = subscription.text.clone();
        let nodes: BTreeMap<String, Vec<Section>> = subscription.provider_nodes.clone();
        blocking(move || compile(&sidecar, &plugins, &settings, &text, &nodes)).await
    }

    /// Replaces the running engine.
    async fn start(&mut self, compiled: Compiled) -> Result<(), SessionError> {
        self.engine_state = EngineState::Starting;
        self.publish();
        let chosen = match &self.compiled {
            // Each way to run the engine has a memory of its own.
            Some(old) if old.traffic != compiled.traffic => self.chosen_members().await,
            _ => Vec::new(),
        };
        self.stop_engine().await;
        let started = self.runners.start(&compiled).await;
        self.compiled = Some(compiled);
        match started {
            Ok(engine) => {
                for (group, member) in &chosen {
                    // The engine then uses the first member, as it does in a new profile.
                    let _ = engine.controller().select(group, member).await;
                }
                self.running = Some(Running {
                    engine,
                    since: Instant::now(),
                });
                self.engine_state = EngineState::Running;
                Ok(())
            }
            Err(error) => {
                self.give_up(&error).await;
                Err(error)
            }
        }
    }

    /// The groups the user chooses from, with the member in use. Empty without an engine.
    async fn chosen_members(&self) -> Vec<(String, String)> {
        let (Some(running), Some(compiled)) = (&self.running, &self.compiled) else {
            return Vec::new();
        };
        let Ok(proxies) = running.engine.controller().proxies().await else {
            return Vec::new();
        };
        let groups = groups::collect(&proxies, &compiled.group_names, Mode::Global);
        let chosen = groups.into_iter().filter(|group| group.selectable);
        chosen
            .filter_map(|group| Some((group.name, group.now?)))
            .collect()
    }

    async fn stop_engine(&mut self) {
        self.restart_at = None;
        if let Some(running) = self.running.take() {
            // If this fails, the engine is killed when it is dropped.
            let _ = running.engine.stop().await;
        }
    }

    /// Called when the engine ended although nobody asked it to.
    async fn crashed(&mut self) {
        let Some(running) = self.running.take() else {
            return;
        };
        if running.since.elapsed() > STABLE_AFTER {
            self.crashes = 0;
        }
        self.crashes += 1;
        if self.crashes > CRASH_LIMIT {
            let log = running.engine.log();
            let last = log.lines().last().unwrap_or_default().to_owned();
            self.give_up(&SessionError::Crashed(last)).await;
        } else {
            self.engine_state = EngineState::Starting;
            self.restart_at = Some(Instant::now() + FIRST_PAUSE * 2_u32.pow(self.crashes - 1));
        }
    }

    /// Builds the config anew, since the mode may have changed in the meantime.
    async fn restart(&mut self) {
        self.restart_at = None;
        // A failure is part of the state.
        let _ = self.start_active().await;
    }

    /// Without the engine nothing answers behind the system proxy, so that is turned off, too.
    async fn give_up(&mut self, error: &SessionError) {
        self.stop_engine().await;
        let mut problem = Problem::from(error);
        if let Err(error) = self.turn_proxy_off().await {
            problem = Problem::from(&error);
        }
        self.compiled = None;
        self.traffic = Traffic::LocalPort;
        self.engine_state = EngineState::Failed { problem };
    }

    async fn turn_off(&mut self) {
        // If this fails, the settings are put back at the next start.
        let _ = self.turn_proxy_off().await;
        self.stop_engine().await;
        self.compiled = None;
        self.traffic = Traffic::LocalPort;
        self.engine_state = EngineState::Off;
    }

    // --- TUN -------------------------------------------------------------------------------------

    async fn turn_tun_on(&mut self) -> Result<(), SessionError> {
        if self.running.is_none() {
            return Err(SessionError::NotRunning);
        }
        // Nothing changes until it is certain that the helper can do it.
        self.runners.helper.check().await?;
        let proxy_was_on = self.proxy_is_on;
        let result = self.switch(Traffic::Tun).await;
        if result.is_err() {
            // Back to how it was. If this fails, too, it is part of the state.
            let _ = self.start_active().await;
            if proxy_was_on {
                let _ = self.turn_proxy_on().await;
            }
        }
        result
    }

    async fn turn_tun_off(&mut self) -> Result<(), SessionError> {
        match self.traffic {
            Traffic::Tun => self.switch(Traffic::LocalPort).await,
            Traffic::LocalPort => Ok(()),
        }
    }

    /// Runs the active profile the other way.
    async fn switch(&mut self, traffic: Traffic) -> Result<(), SessionError> {
        if self.traffic == traffic {
            return Ok(());
        }
        self.traffic = traffic;
        self.start_active().await
    }

    // --- the system proxy ------------------------------------------------------------------------

    async fn turn_proxy_on(&mut self) -> Result<(), SessionError> {
        let port = match (&self.running, &self.compiled) {
            (Some(_), Some(compiled)) => compiled.port,
            _ => return Err(SessionError::NotRunning),
        };
        let proxy = Arc::clone(&self.proxy);
        blocking(move || proxy.turn_on(port)).await?;
        self.proxy_is_on = true;
        Ok(())
    }

    async fn turn_proxy_off(&mut self) -> Result<(), SessionError> {
        let proxy = Arc::clone(&self.proxy);
        let result: Result<(), SystemProxyError> = blocking(move || proxy.turn_off()).await;
        result?;
        self.proxy_is_on = false;
        Ok(())
    }

    fn publish(&self) {
        let choices = self.preferences.choices();
        let compiled = self.compiled.as_ref();
        let running = self.running.as_ref();
        self.state.send_replace(State {
            engine: self.engine_state.clone(),
            controller: running.map(|running| running.engine.controller().clone()),
            system_proxy: self.proxy_is_on,
            traffic: self.traffic,
            mode: choices.mode,
            port: compiled.map_or(choices.port, |compiled| compiled.port),
            profiles: self.profiles.list().to_vec(),
            active: self.profiles.active().map(|profile| profile.id),
            group_names: compiled.map_or_else(Vec::new, |compiled| compiled.group_names.clone()),
            report: compiled.map_or_else(Report::default, |compiled| compiled.report.clone()),
        });
    }
}

/// Waits until the engine ends by itself, or forever if there is none.
async fn ended(running: Option<&mut Running>) {
    match running {
        Some(running) => running.engine.exited().await,
        None => future::pending().await,
    }
}

/// Waits until `end`, or forever if there is none.
async fn pause(end: Option<Instant>) {
    match end {
        Some(end) => time::sleep_until(end).await,
        None => future::pending().await,
    }
}

/// Runs something slow without holding up the other tasks.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let result = task::spawn_blocking(work).await;
    result.expect("blocking work neither panics nor is cancelled")
}

/// Returns `preferred`, or the next free port if another program uses it.
fn free_port(preferred: u16) -> u16 {
    (preferred..=preferred.saturating_add(PORT_CHOICES))
        .find(|port| TcpListener::bind((Ipv4Addr::LOCALHOST, *port)).is_ok())
        // Starting the engine reports the problem.
        .unwrap_or(preferred)
}
