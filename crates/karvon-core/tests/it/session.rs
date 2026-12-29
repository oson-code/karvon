//! Uses the app as its window does, with the real engine and a desktop made for the test.

use std::{
    env::consts::EXE_EXTENSION,
    fs,
    net::{Ipv4Addr, TcpListener},
    time::Duration,
};

use karvon_core::{
    config::{Mode, Notice},
    session::{EngineState, Folders, Session, SessionError, Status},
    system_proxy::DesktopProxy,
};
use tokio::time;

use crate::common::{FakeDesktop, TempDir, engine_binary, free_port, ok, serve, tauri_dir};

const TWO_GROUPS: &str = "
proxies:
  - {name: n1, type: socks5, server: 127.0.0.1, port: 1}
  - {name: n2, type: http, server: 127.0.0.1, port: 1}
proxy-groups:
  - {name: Zone, type: select, proxies: [Auto, n1, n2]}
  - {name: Auto, type: url-test, proxies: [n1, n2], url: 'http://127.0.0.1:1/', interval: 300}
rules: ['MATCH,Zone']
";

const ONE_GROUP: &str = "
proxies: [{name: other, type: socks5, server: 127.0.0.1, port: 1}]
proxy-groups: [{name: Main, type: select, proxies: [other]}]
rules: ['MATCH,Main']
";

/// The engine accepts the node, but not the address range for DNS.
const BROKEN: &str = "
proxies: [{name: n1, type: socks5, server: 127.0.0.1, port: 1}]
dns: {enable: true, enhanced-mode: fake-ip, fake-ip-range: nonsense, nameserver: [1.1.1.1]}
rules: ['MATCH,n1']
";

/// A computer with Karvon on it.
struct Computer {
    dir: TempDir,
    desktop: FakeDesktop,
    port: u16,
}

impl Computer {
    fn new() -> Self {
        let computer = Self {
            dir: TempDir::new(),
            desktop: FakeDesktop::default(),
            port: free_port(),
        };
        let data = computer.folders().data;
        fs::create_dir_all(&data).expect("a writable folder");
        let preferences = format!(r#"{{"port": {}}}"#, computer.port);
        fs::write(data.join("preferences.json"), preferences).expect("a writable folder");
        fs::copy(engine_binary(), computer.folders().engine).expect("a copy of the engine");
        computer
    }

    fn folders(&self) -> Folders {
        Folders {
            engine: self
                .dir
                .path()
                .join("karvon-proxy")
                .with_extension(EXE_EXTENSION),
            helper: self.dir.path().join("karvon-service"),
            plugins: tauri_dir().join("plugins"),
            data: self.dir.path().join("data"),
        }
    }

    fn open(&self) -> Session {
        Session::open(&self.folders(), self.desktop.clone()).expect("the app starts")
    }

    /// Ends the engine the way a crash does.
    #[cfg(unix)]
    fn kill_engine(&self) {
        let engine = self.folders().data.join("engine");
        let status = std::process::Command::new("pkill")
            .args(["-KILL", "-f"])
            .arg(format!("directory {}", engine.display()))
            .status()
            .expect("pkill");
        assert!(status.success(), "no engine was running");
    }
}

/// Waits until the app shows what a test is waiting for.
async fn until(session: &Session, what: impl Fn(&Status) -> bool) -> Status {
    let mut session = session.clone();
    let wait = async {
        let mut status = session.status();
        while !what(&status) {
            status = session.next_status().await.expect("the app is open");
        }
        status
    };
    let status = time::timeout(Duration::from_secs(10), wait).await;
    status.unwrap_or_else(|_| panic!("still waiting: {:#?}", session.status()))
}

fn runs(status: &Status) -> bool {
    status.engine == EngineState::Running
}

async fn group_names(session: &Session) -> Vec<String> {
    let groups = session.groups().await.expect("the engine answers");
    groups.into_iter().map(|group| group.name).collect()
}

#[tokio::test]
#[ignore = "needs the engine binary"]
async fn from_the_first_link_to_a_chosen_node() {
    let computer = Computer::new();
    let session = computer.open();
    assert_eq!(session.status().engine, EngineState::Off);
    assert!(matches!(
        session.turn_proxy_on().await,
        Err(SessionError::NotRunning)
    ));

    let (address, _requests) = serve(ok("Profile-Title: My VPN\r\n", TWO_GROUPS));
    session.subscribe(&address).await.expect("a profile");
    let status = session.status();
    assert!(runs(&status));
    assert_eq!(status.port, computer.port);
    assert_eq!(status.profiles[0].name, "My VPN");
    assert_eq!(status.active, Some(status.profiles[0].id));
    let shown = serde_json::to_string(&status).expect("JSON");
    assert!(!shown.contains("s3cret"), "{shown}");

    let groups = session.groups().await.expect("the engine answers");
    assert_eq!(
        (groups[0].name.as_str(), groups[1].name.as_str()),
        ("Zone", "Auto")
    );
    session.select("Zone", "n2").await.expect("a member");
    let groups = session.groups().await.expect("the engine answers");
    assert_eq!(groups[0].now.as_deref(), Some("n2"));
    assert!(session.select("Zone", "nobody").await.is_err());

    // Nothing answers behind these nodes, which is a result as well.
    session.test("Zone").await.expect("tested");
    let groups = session.groups().await.expect("the engine answers");
    assert_eq!(groups[0].members[1].delay, Some(0));

    session.set_mode(Mode::Global).await.expect("changed");
    assert_eq!(group_names(&session).await, ["GLOBAL", "Zone", "Auto"]);
    session.close().await;
}

#[tokio::test]
#[ignore = "needs the engine binary"]
async fn the_system_proxy_follows_the_app() {
    let computer = Computer::new();
    let office = DesktopProxy {
        enabled: true,
        host: "proxy.office.example".into(),
        port: 8080,
        ..DesktopProxy::default()
    };
    computer.desktop.set(office.clone());
    let session = computer.open();
    let (address, _requests) = serve(ok("", TWO_GROUPS));
    session.subscribe(&address).await.expect("a profile");
    session.set_mode(Mode::Direct).await.expect("changed");

    session.turn_proxy_on().await.expect("accepted");
    assert!(session.status().system_proxy);
    assert_eq!(computer.desktop.get().port, computer.port);
    session.turn_proxy_off().await.expect("accepted");
    assert_eq!(computer.desktop.get(), office);

    session.turn_proxy_on().await.expect("accepted");
    session.close().await;
    assert_eq!(
        computer.desktop.get(),
        office,
        "closing puts everything back"
    );
    assert!(matches!(session.retry().await, Err(SessionError::Closed)));

    let session = computer.open();
    let status = until(&session, runs).await;
    assert_eq!(status.mode, Mode::Direct, "choices are remembered");
    assert!(!status.system_proxy);
    session.close().await;
}

#[tokio::test]
#[ignore = "needs the engine binary"]
async fn profiles_are_switched_and_removed() {
    let computer = Computer::new();
    let session = computer.open();
    session
        .import("One".into(), TWO_GROUPS.into())
        .await
        .expect("a profile");
    session
        .import("Two".into(), ONE_GROUP.into())
        .await
        .expect("a profile");
    session.turn_proxy_on().await.expect("accepted");
    let [one, two] = [0, 1].map(|index| session.status().profiles[index].id);
    assert_eq!(
        group_names(&session).await,
        ["Zone", "Auto"],
        "the first stays active"
    );

    session.activate(two).await.expect("accepted");
    assert_eq!(group_names(&session).await, ["Main"]);
    let status = session.status();
    assert!(
        status.system_proxy && status.port == computer.port,
        "the proxy stays on"
    );

    session.remove(one).await.expect("removed");
    assert!(runs(&session.status()));
    session.remove(two).await.expect("removed");
    let status = session.status();
    assert_eq!(
        (&status.engine, status.system_proxy),
        (&EngineState::Off, false)
    );
    assert!(!computer.desktop.get().enabled);
    session.close().await;
}

#[tokio::test]
#[ignore = "needs the engine binary"]
async fn a_bad_profile_never_replaces_a_good_one() {
    let computer = Computer::new();
    let session = computer.open();
    session
        .import("Good".into(), ONE_GROUP.into())
        .await
        .expect("a profile");

    let error = session.import("Bad".into(), BROKEN.into()).await;
    assert!(matches!(error, Err(SessionError::Refused(_))), "{error:?}");
    let error = session
        .import("Page".into(), "<html>".into())
        .await
        .expect_err("no profile");
    assert_eq!(error.code(), "no-profile");
    let status = session.status();
    assert!(runs(&status) && status.profiles.len() == 1);
    assert_eq!(group_names(&session).await, ["Main"]);
    let error = session.update(status.profiles[0].id).await;
    assert!(matches!(error, Err(SessionError::NoLink)), "{error:?}");
    session.close().await;
}

#[tokio::test]
#[ignore = "needs the engine binary"]
async fn nodes_behind_other_links_are_downloaded_too() {
    let (nodes, _requests) = serve(ok(
        "",
        "proxies: [{name: far, type: socks5, server: 127.0.0.1, port: 1}]",
    ));
    let profile = format!(
        "proxy-providers:\n  P: {{type: http, url: '{nodes}', interval: 3600}}\n  Q: {{type: http, url: 'http://127.0.0.1:{}/', interval: 3600}}\nproxy-groups: [{{name: Main, type: select, use: [P, Q]}}]\nrules: ['MATCH,Main']\n",
        free_port()
    );
    let computer = Computer::new();
    let session = computer.open();
    session
        .import("P".into(), profile)
        .await
        .expect("a profile");

    let groups = session.groups().await.expect("the engine answers");
    assert_eq!(groups[0].members[0].name, "far");
    let missing = Notice::ProviderMissing {
        provider: "Q".into(),
    };
    assert!(session.status().report.notices().contains(&missing));
    session.close().await;

    // The nodes are kept: the next start needs no download.
    let session = computer.open();
    until(&session, runs).await;
    assert_eq!(
        session.groups().await.expect("an answer")[0].members[0].name,
        "far"
    );
    session.close().await;
}

#[tokio::test]
#[ignore = "needs the engine binary"]
async fn another_port_is_used_if_the_usual_one_is_taken() {
    let computer = Computer::new();
    let _other = TcpListener::bind((Ipv4Addr::LOCALHOST, computer.port)).expect("still free");
    let session = computer.open();
    session
        .import("One".into(), ONE_GROUP.into())
        .await
        .expect("a profile");
    let status = session.status();
    assert!(runs(&status) && status.port > computer.port, "{status:?}");
    session.close().await;
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "needs the engine binary"]
async fn the_engine_comes_back_after_a_crash() {
    let computer = Computer::new();
    let session = computer.open();
    session
        .import("One".into(), ONE_GROUP.into())
        .await
        .expect("a profile");
    session.turn_proxy_on().await.expect("accepted");
    session.set_mode(Mode::Global).await.expect("changed");

    computer.kill_engine();
    until(&session, |status| status.engine == EngineState::Starting).await;
    let status = until(&session, runs).await;
    assert!(status.system_proxy && status.port == computer.port);
    assert_eq!(
        group_names(&session).await,
        ["GLOBAL", "Main"],
        "the mode is kept"
    );
    session.close().await;
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "needs the engine binary"]
async fn nobody_stays_offline_if_the_engine_cannot_come_back() {
    let computer = Computer::new();
    let session = computer.open();
    session
        .import("One".into(), ONE_GROUP.into())
        .await
        .expect("a profile");
    session.turn_proxy_on().await.expect("accepted");

    let engine = computer.folders().engine;
    fs::remove_file(&engine).expect("the copy");
    computer.kill_engine();
    let failed = |status: &Status| matches!(status.engine, EngineState::Failed { .. });
    let status = until(&session, failed).await;
    assert!(!status.system_proxy);
    assert!(!computer.desktop.get().enabled);

    fs::copy(engine_binary(), &engine).expect("a copy of the engine");
    session.retry().await.expect("the engine starts again");
    assert!(runs(&session.status()));
    session.close().await;
}
