//! Runs the real engine the way the app does.

use std::{
    io::{Read as _, Write as _},
    net::{Ipv4Addr, TcpListener, TcpStream},
    time::Duration,
};

use crate::common::{TempDir, engine_binary, free_port};
use karvon_core::{
    config::Mode,
    engine::{ControllerError, RunningEngine, Sidecar, StartError},
};
use serde_json::json;

/// A name that has to be escaped in a path, next to one that has not.
const NODE: &str = "🇺🇿 a b/ж?";

fn config(port: u16) -> String {
    json!({
        "mixed-port": port,
        "bind-address": "127.0.0.1",
        "profile": {"store-selected": true},
        "proxies": [{"name": NODE, "type": "socks5", "server": "127.0.0.1", "port": 1}],
        "proxy-groups": [{"name": "Main/1", "type": "select", "proxies": [NODE, "DIRECT"]}],
        "rules": ["MATCH,Main/1"],
    })
    .to_string()
}

fn sidecar(dir: &TempDir) -> Sidecar {
    Sidecar::new(engine_binary(), dir.path()).expect("a folder for the engine")
}

async fn start(sidecar: &Sidecar, port: u16) -> RunningEngine {
    let started = sidecar.start(&config(port), port).await;
    started.expect("the engine starts")
}

fn is_open(port: u16) -> bool {
    TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok()
}

#[tokio::test]
#[ignore = "needs the engine binary"]
async fn the_engine_runs_until_it_is_stopped() {
    let (dir, port) = (TempDir::new(), free_port());
    let engine = start(&sidecar(&dir), port).await;

    assert!(is_open(port), "the port has to be open once start returns");
    let version = engine.controller().version().await.expect("an answer");
    assert!(version.starts_with(|first: char| first.is_ascii_digit()));

    let controller = engine.controller().clone();
    engine.stop().await.expect("the engine stops");
    assert!(!is_open(port));
    let error = controller.version().await.expect_err("nobody answers");
    assert!(
        matches!(error, ControllerError::Unreachable(_)),
        "{error:?}"
    );
}

#[tokio::test]
#[ignore = "needs the engine binary"]
async fn nodes_can_be_chosen_and_the_choice_is_remembered() {
    let (dir, port) = (TempDir::new(), free_port());
    let sidecar = sidecar(&dir);
    let engine = start(&sidecar, port).await;
    let controller = engine.controller();

    let group = controller.proxies().await.expect("an answer")["Main/1"].clone();
    assert_eq!(group.all, Some(vec![NODE.into(), "DIRECT".into()]));
    assert_eq!(group.now.as_deref(), Some(NODE));

    controller
        .select("Main/1", "DIRECT")
        .await
        .expect("a member");
    let error = controller.select("Main/1", "nobody").await;
    assert!(
        matches!(&error, Err(ControllerError::Refused { status: 400, message }) if message.contains("nobody")),
        "{error:?}"
    );
    engine.stop().await.expect("the engine stops");

    let engine = start(&sidecar, port).await;
    let proxies = engine.controller().proxies().await.expect("an answer");
    assert_eq!(proxies["Main/1"].now.as_deref(), Some("DIRECT"));
    engine.stop().await.expect("the engine stops");
}

/// Windows always ends the engine like this, also when the user quits.
#[tokio::test]
#[ignore = "needs the engine binary"]
async fn a_choice_is_remembered_even_if_the_engine_is_killed() {
    let (dir, port) = (TempDir::new(), free_port());
    let sidecar = sidecar(&dir);
    let engine = start(&sidecar, port).await;
    let choice = engine.controller().select("Main/1", "DIRECT").await;
    choice.expect("a member");
    drop(engine);

    let engine = start(&sidecar, port).await;
    let proxies = engine.controller().proxies().await.expect("an answer");
    assert_eq!(proxies["Main/1"].now.as_deref(), Some("DIRECT"));
    engine.stop().await.expect("the engine stops");
}

#[tokio::test]
#[ignore = "needs the engine binary"]
async fn delay_and_mode_work() {
    let (dir, port) = (TempDir::new(), free_port());
    let engine = start(&sidecar(&dir), port).await;
    let controller = engine.controller();
    let website = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a free port");
    let url = format!("http://{}/a?b=c&d", website.local_addr().expect("bound"));
    std::thread::spawn(move || {
        for client in website.incoming() {
            let mut client = client.expect("a connection");
            let _ = client.read(&mut [0; 4096]);
            let _ = client.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
        }
    });

    let limit = Duration::from_secs(2);
    let delay = controller.delay("DIRECT", &url, limit).await;
    assert!(
        delay.as_ref().is_ok_and(|delay| *delay < limit),
        "{delay:?}"
    );
    let error = controller.delay(NODE, &url, limit).await;
    assert!(
        matches!(error, Err(ControllerError::Refused { .. })),
        "{error:?}"
    );

    controller.set_mode(Mode::Global).await.expect("an answer");
    engine.stop().await.expect("the engine stops");
}

#[tokio::test]
#[ignore = "needs the engine binary"]
async fn a_port_of_another_program_is_an_error() {
    let dir = TempDir::new();
    let other = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a free port");
    let port = other.local_addr().expect("bound").port();

    let error = sidecar(&dir).start(&config(port), port).await;
    assert!(
        matches!(error, Err(StartError::PortTaken(taken)) if taken == port),
        "{error:?}"
    );
}

#[tokio::test]
#[ignore = "needs the engine binary"]
async fn a_refused_config_comes_with_the_reason() {
    let (dir, port) = (TempDir::new(), free_port());
    let sidecar = sidecar(&dir);
    let bad = r#"{"rules": ["MATCH,Nowhere"]}"#;

    let complaint = sidecar.complaint(bad).expect("the engine starts");
    assert!(complaint.is_some_and(|text| text.contains("Nowhere")));
    assert_eq!(
        sidecar.complaint(&config(port)).expect("the engine starts"),
        None
    );
    let error = sidecar.start(bad, port).await;
    assert!(
        matches!(&error, Err(StartError::Exited { log }) if log.contains("Nowhere")),
        "{error:?}"
    );
}

#[tokio::test]
#[ignore = "needs the engine binary"]
async fn an_engine_of_a_crashed_app_is_stopped() {
    let (dir, port) = (TempDir::new(), free_port());
    let mut lost = start(&sidecar(&dir), port).await;

    // The next run of the app: it knows nothing about the engine above.
    let next = tokio::task::spawn_blocking({
        let path = dir.path().to_owned();
        move || Sidecar::new(engine_binary(), path)
    });
    lost.exited().await.expect("the engine ends");
    let sidecar = next
        .await
        .expect("no panic")
        .expect("the old engine is stopped");
    let engine = start(&sidecar, port).await;
    engine.stop().await.expect("the engine stops");
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "needs the engine binary"]
async fn other_users_cannot_reach_the_engine() {
    use std::os::unix::fs::PermissionsExt as _;

    let (dir, port) = (TempDir::new(), free_port());
    let engine = start(&sidecar(&dir), port).await;
    let mode = dir
        .path()
        .metadata()
        .expect("the folder")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    engine.stop().await.expect("the engine stops");
}
