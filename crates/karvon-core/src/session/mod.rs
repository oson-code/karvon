//! The running app without its window: the active profile, the engine and the system proxy.
//!
//! One task owns all three, so that no two changes can get in each other's way. [`Session`] sends
//! it requests and shows what it does.

mod actor;
mod compile;
mod error;
mod groups;
mod preferences;
mod runner;
mod status;

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime},
};

use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{self, MissedTickBehavior},
};

use self::{
    actor::{Action, Actor, Request, State},
    runner::Runners,
};
use crate::{
    config::Mode,
    engine::{Controller, ControllerError, Sidecar, files, plugins},
    helper::Helper,
    profiles::{self, Link, ProfileId, Profiles},
    system_proxy::{Desktop, SystemProxy},
};

pub use error::{Problem, SessionError};
pub use groups::{Group, Member};
pub use status::{EngineState, ProfileInfo, Status, TunState};

/// Answers with an empty page from almost anywhere. Other clients test with it as well, so the
/// numbers can be compared.
const TEST_URL: &str = "https://www.gstatic.com/generate_204";
const TEST_LIMIT: Duration = Duration::from_secs(5);

/// How often to look for subscriptions that are due.
const UPDATE_CHECK: Duration = Duration::from_secs(10 * 60);

/// Where the app keeps its files.
#[derive(Debug, Clone)]
pub struct Folders {
    /// The engine's executable.
    pub engine: PathBuf,
    /// The program of the privileged helper.
    pub helper: PathBuf,
    /// The bundled plugins, one `.wasm` file for each node type.
    pub plugins: PathBuf,
    /// Everything that belongs to this user.
    pub data: PathBuf,
}

/// Controls the running app. Cloning it gives another handle to the same session.
#[derive(Debug, Clone)]
pub struct Session {
    requests: mpsc::Sender<Request>,
    state: watch::Receiver<State>,
    helper: Helper,
}

impl Session {
    /// Opens the user's data, puts back what a crash may have left behind, and starts the engine
    /// with the active profile. Has to be called inside a Tokio runtime.
    ///
    /// The engine starts in the background; [`Session::status`] says how it went.
    ///
    /// # Errors
    ///
    /// Fails if the user's data cannot be read, or if an old engine cannot be stopped.
    pub fn open<D>(folders: &Folders, desktop: D) -> Result<Self, SessionError>
    where
        D: Desktop + Send + Sync + 'static,
    {
        files::create_private_dir(&folders.data)?;
        let proxy = SystemProxy::new(desktop, folders.data.join("system-proxy.json"));
        // The desktop may not be supported at all. Turning the proxy on says so.
        let _ = proxy.recover();
        let work_dir = folders.data.join("engine");
        let sidecar = Sidecar::new(&folders.engine, &work_dir)?;
        let helper = Helper {
            address: karvon_protocol::address().to_owned(),
            program: folders.helper.clone(),
            plugins: folders.plugins.clone(),
        };
        let runners = Runners {
            sidecar: Arc::new(sidecar),
            helper: helper.clone(),
        };
        let actor = Actor::new(
            runners,
            plugins::install(&folders.plugins, &work_dir)?,
            Profiles::open(folders.data.join("profiles"))?,
            folders.data.join("preferences.json"),
            Arc::new(proxy),
        );
        let state = actor.watch();
        let (requests, receiver) = mpsc::channel(16);
        tokio::spawn(actor.run(receiver));
        let session = Self {
            requests,
            state,
            helper,
        };
        tokio::spawn(session.clone().keep_updated());
        Ok(session)
    }

    /// What the app is doing at the moment.
    #[must_use]
    pub fn status(&self) -> Status {
        self.state.borrow().status()
    }

    /// Waits for the next change of [`Session::status`]. Returns `None` after the session closed.
    pub async fn next_status(&mut self) -> Option<Status> {
        self.state.changed().await.ok()?;
        Some(self.state.borrow_and_update().status())
    }

    /// Adds the subscription behind `link`, a web address or a `clash://install-config` link.
    ///
    /// # Errors
    ///
    /// Fails if it cannot be downloaded, or if the engine refuses the profile.
    pub async fn subscribe(&self, link: &str) -> Result<(), SessionError> {
        let link: Link = link.parse()?;
        let subscription = profiles::download(&link, self.local_port()).await?;
        self.ask(Action::Subscribe(link, subscription)).await
    }

    /// Adds a profile from a file.
    ///
    /// # Errors
    ///
    /// Fails if the text is not a profile, or if the engine refuses it.
    pub async fn import(&self, name: String, text: String) -> Result<(), SessionError> {
        let subscription = profiles::complete(text, self.local_port()).await?;
        self.ask(Action::Import(name, subscription)).await
    }

    /// Downloads a subscription again. The old version stays if anything goes wrong.
    ///
    /// # Errors
    ///
    /// Fails if it cannot be downloaded, or if the engine refuses the new version.
    pub async fn update(&self, id: ProfileId) -> Result<(), SessionError> {
        let link = {
            let state = self.state.borrow();
            let profile = state.profiles.iter().find(|profile| profile.id == id);
            profile.and_then(|profile| profile.link.clone())
        };
        // TODO(debt T-016): server lists of a profile from a file stay as they were
        //   What:      the lists behind a profile's links are downloaded when it is added; without a
        //              subscription link there is no way to update them.
        //   Why:       old servers stop working, and the user has to add the file again.
        //   Done when: such a profile can be updated by hand, and by itself after the interval in the
        //              profile.
        let link = link.ok_or(SessionError::NoLink)?;
        let subscription = profiles::download(&link, self.local_port()).await?;
        self.ask(Action::Update(id, subscription)).await
    }

    /// Switches to another profile.
    ///
    /// # Errors
    ///
    /// Fails if the engine refuses it. The current profile stays in use then.
    pub async fn activate(&self, id: ProfileId) -> Result<(), SessionError> {
        self.ask(Action::Activate(id)).await
    }

    /// Gives a profile another name.
    ///
    /// # Errors
    ///
    /// Fails if there is no such profile, or if it cannot be saved.
    pub async fn rename(&self, id: ProfileId, name: String) -> Result<(), SessionError> {
        self.ask(Action::Rename(id, name)).await
    }

    /// Deletes a profile. Deleting the active one turns everything off.
    ///
    /// # Errors
    ///
    /// Fails if there is no such profile, or if it cannot be deleted.
    pub async fn remove(&self, id: ProfileId) -> Result<(), SessionError> {
        self.ask(Action::Remove(id)).await
    }

    /// Changes how the engine picks a route.
    ///
    /// # Errors
    ///
    /// Fails if the engine does not answer.
    pub async fn set_mode(&self, mode: Mode) -> Result<(), SessionError> {
        self.ask(Action::SetMode(mode)).await
    }

    /// Sends the desktop's traffic through the engine.
    ///
    /// # Errors
    ///
    /// Fails if the engine does not run, or if the system refuses.
    pub async fn turn_proxy_on(&self) -> Result<(), SessionError> {
        self.ask(Action::ProxyOn).await
    }

    /// Puts the user's own proxy settings back.
    ///
    /// # Errors
    ///
    /// Fails if the system refuses.
    pub async fn turn_proxy_off(&self) -> Result<(), SessionError> {
        self.ask(Action::ProxyOff).await
    }

    /// Sends the traffic of every program through the engine. The helper has to be installed.
    ///
    /// # Errors
    ///
    /// Fails if the engine does not run, if the helper has to be installed or updated first, or if
    /// the engine does not start with TUN. It keeps running without TUN then.
    pub async fn turn_tun_on(&self) -> Result<(), SessionError> {
        self.ask(Action::TunOn).await
    }

    /// Goes back to an engine that only programs with proxy settings use.
    ///
    /// # Errors
    ///
    /// Fails if that engine does not start.
    pub async fn turn_tun_off(&self) -> Result<(), SessionError> {
        self.ask(Action::TunOff).await
    }

    /// Installs or updates the privileged helper. The system asks for an administrator's password.
    ///
    /// # Errors
    ///
    /// Fails if the user does not allow it, or if this system cannot run it.
    pub async fn install_helper(&self) -> Result<(), SessionError> {
        self.turn_tun_off().await?;
        Ok(self.helper.install().await?)
    }

    /// Removes the privileged helper. The system asks for an administrator's password.
    ///
    /// # Errors
    ///
    /// Fails if the user does not allow it.
    pub async fn remove_helper(&self) -> Result<(), SessionError> {
        self.turn_tun_off().await?;
        Ok(self.helper.uninstall().await?)
    }

    /// Whether the privileged helper is installed, whatever its version.
    pub async fn has_helper(&self) -> bool {
        self.helper.is_installed().await
    }

    /// Starts the engine again after it failed.
    ///
    /// # Errors
    ///
    /// Fails if the engine still does not start.
    pub async fn retry(&self) -> Result<(), SessionError> {
        self.ask(Action::Retry).await
    }

    /// Turns everything off and waits until that is done. The session cannot be used afterwards.
    pub async fn close(&self) {
        // An error means that it is closed already.
        let _ = self.ask(Action::Close).await;
    }

    /// The groups of the active profile with their nodes, in the profile's order.
    ///
    /// # Errors
    ///
    /// Fails if the engine does not run.
    pub async fn groups(&self) -> Result<Vec<Group>, SessionError> {
        let proxies = self.controller()?.proxies().await?;
        let state = self.state.borrow();
        Ok(groups::collect(&proxies, &state.group_names, state.mode))
    }

    /// Makes `group` use `member`. A group that tests its nodes stays with it from then on, so
    /// offer this only for [`Group::selectable`] ones.
    ///
    /// # Errors
    ///
    /// Fails if the engine does not run, or if the group has no such member.
    pub async fn select(&self, group: &str, member: &str) -> Result<(), SessionError> {
        Ok(self.controller()?.select(group, member).await?)
    }

    /// Measures the latency of every node in `group`. [`Session::groups`] has the results, also
    /// if no node answered.
    ///
    /// # Errors
    ///
    /// Fails if the engine does not run.
    pub async fn test(&self, group: &str) -> Result<(), SessionError> {
        let controller = self.controller()?;
        match controller.test_group(group, TEST_URL, TEST_LIMIT).await {
            Ok(()) | Err(ControllerError::Refused { .. }) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn controller(&self) -> Result<Controller, SessionError> {
        let controller = self.state.borrow().controller.clone();
        controller.ok_or(SessionError::NotRunning)
    }

    /// The engine's port, for downloads that do not work without it.
    fn local_port(&self) -> Option<u16> {
        let state = self.state.borrow();
        state.controller.as_ref().map(|_| state.port)
    }

    async fn ask(&self, action: Action) -> Result<(), SessionError> {
        let (reply, answer) = oneshot::channel();
        let request = Request { action, reply };
        self.requests
            .send(request)
            .await
            .map_err(|_| SessionError::Closed)?;
        answer.await.map_err(|_| SessionError::Closed)?
    }

    /// Updates subscriptions as often as their servers ask for it.
    async fn keep_updated(self) {
        let mut clock = time::interval(UPDATE_CHECK);
        clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
        while !self.requests.is_closed() {
            clock.tick().await;
            let due: Vec<ProfileId> = {
                let now = SystemTime::now();
                let state = self.state.borrow();
                let due = state.profiles.iter().filter(|profile| profile.is_due(now));
                due.map(|profile| profile.id).collect()
            };
            for id in due {
                // The old version stays in use, and the next round tries again.
                let _ = self.update(id).await;
            }
        }
    }
}
