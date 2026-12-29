//! Downloads and keeps profiles, with a web server on this computer.

use std::{
    fs,
    time::{Duration, SystemTime},
};

use crate::common::{TempDir, free_port, ok, serve};
use karvon_core::profiles::{
    DownloadError, Link, Profiles, StoreError, Subscription, Usage, download,
};

const PROFILE: &str = "proxies:\n  - {name: Я, type: socks5, server: a.example.com, port: 1}\n";

fn link(address: &str) -> Link {
    address.parse().expect("a link")
}

fn subscription(text: &str) -> Subscription {
    Subscription {
        text: text.into(),
        ..Subscription::default()
    }
}

#[tokio::test]
async fn a_subscription_comes_with_what_the_server_says_about_it() {
    let headers = "Subscription-Userinfo: upload=1; download=2; total=10; expire=1900000000\r\nProfile-Update-Interval: 12\r\nProfile-Title: Мой VPN\r\n";
    let (address, requests) = serve(ok(headers, PROFILE));

    let got = download(&link(&address), None).await.expect("a profile");
    assert_eq!(
        got,
        Subscription {
            text: PROFILE.into(),
            name: Some("Мой VPN".into()),
            usage: Some(Usage {
                used: 3,
                total: Some(10),
                expires: Some(1_900_000_000)
            }),
            update_interval: Some(Duration::from_secs(12 * 3600)),
            ..Subscription::default()
        }
    );
    let request = requests.recv().expect("a request").to_lowercase();
    assert!(
        request.contains("user-agent: clash.meta karvon/"),
        "{request}"
    );
}

#[tokio::test]
async fn answers_that_are_no_profile_are_refused() {
    for (answer, expected) in [
        (
            ok("", "<html>Log in</html>"),
            "did not send a Clash profile",
        ),
        (ok("", "dmxlc3M6Ly9hYmM="), "did not send a Clash profile"),
        (ok("", "proxies: []"), "contains no servers"),
        (ok("", "rules: ['MATCH,DIRECT']"), "contains no servers"),
        (
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n".into(),
            "403 Forbidden",
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 999999999\r\n\r\n".into(),
            "cannot be reached",
        ),
    ] {
        let (address, _requests) = serve(answer);
        let error = download(&link(&address), None).await.expect_err(expected);
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[tokio::test]
async fn too_large_answers_end_early() {
    let body = format!("proxies: [] #{}", "x".repeat(33 * 1024 * 1024));
    let (address, _requests) = serve(ok("", &body));
    let error = download(&link(&address), None).await;
    assert!(matches!(error, Err(DownloadError::TooLarge)), "{error:?}");
}

#[tokio::test]
async fn no_error_shows_the_link() {
    let address = format!("http://127.0.0.1:{}/s3cret?token=s3cret", free_port());
    let error = download(&link(&address), None)
        .await
        .expect_err("nobody answers");
    assert!(matches!(error, DownloadError::Unreachable(_)), "{error:?}");
    assert!(
        !format!("{error} {error:?}").contains("s3cret"),
        "{error:?}"
    );
}

#[tokio::test]
async fn the_engine_helps_when_the_server_cannot_be_reached() {
    // This server plays the engine: it answers for a host that does not exist.
    let (engine, requests) = serve(ok("", PROFILE));
    let port = link(&engine).to_owned();
    let port = String::from(port)
        .split([':', '/'])
        .nth(4)
        .and_then(|port| port.parse().ok());

    let got = download(&link("http://sub.karvon.invalid/x"), port).await;
    assert_eq!(got.expect("a profile").text, PROFILE);
    let request = requests.recv().expect("a request");
    assert!(
        request.starts_with("GET http://sub.karvon.invalid/x "),
        "{request}"
    );
}

#[test]
fn profiles_survive_a_restart() {
    let dir = TempDir::new();
    let mut profiles = Profiles::open(dir.path()).expect("an empty folder");
    assert!(profiles.active().is_none());

    let first = profiles
        .subscribe(
            link("https://sub.example.com/s3cret"),
            subscription(PROFILE),
        )
        .expect("saved");
    let second = profiles
        .import("From a file".into(), subscription("a: 1"))
        .expect("saved");
    assert_eq!(profiles.active().map(|profile| profile.id), Some(first));
    profiles.activate(second).expect("saved");
    profiles.rename(first, "Work".into()).expect("saved");

    let mut profiles = Profiles::open(dir.path()).expect("a saved list");
    let names: Vec<&str> = profiles
        .list()
        .iter()
        .map(|profile| profile.name.as_str())
        .collect();
    assert_eq!(names, ["Work", "From a file"]);
    assert_eq!(profiles.active().map(|profile| profile.id), Some(second));
    assert_eq!(profiles.text(first).expect("its file"), PROFILE);

    let newer = Subscription {
        name: Some("The server's name".into()),
        update_interval: Some(Duration::from_secs(3600)),
        ..subscription("b: 2")
    };
    profiles.update(first, newer).expect("saved");
    assert_eq!(profiles.text(first).expect("its file"), "b: 2");
    let updated = &profiles.list()[0];
    assert_eq!(updated.name, "Work");
    assert!(!updated.is_due(SystemTime::now()));
    assert!(updated.is_due(SystemTime::now() + Duration::from_secs(3601)));
}

#[test]
fn a_removed_profile_leaves_nothing_and_its_id_is_not_used_again() {
    let dir = TempDir::new();
    let mut profiles = Profiles::open(dir.path()).expect("an empty folder");
    let first = profiles
        .import("A".into(), subscription("a: 1"))
        .expect("saved");
    profiles.remove(first).expect("removed");

    assert!(profiles.active().is_none());
    assert!(matches!(profiles.text(first), Err(StoreError::Unknown)));
    assert!(matches!(profiles.remove(first), Err(StoreError::Unknown)));
    assert!(matches!(profiles.activate(first), Err(StoreError::Unknown)));
    let files = fs::read_dir(dir.path()).expect("the folder").count();
    assert_eq!(files, 1, "only the list is left");
    assert_ne!(
        profiles
            .import("B".into(), subscription("b: 1"))
            .expect("saved"),
        first
    );
}

#[test]
fn a_damaged_list_is_reported_and_kept() {
    let dir = TempDir::new();
    let file = dir.path().join("profiles.json");
    fs::write(&file, "{\"next_id\": 3").expect("a writable folder");
    let error = Profiles::open(dir.path());
    assert!(matches!(error, Err(StoreError::Damaged(_))), "{error:?}");
    assert_eq!(
        fs::read_to_string(&file).expect("still there"),
        "{\"next_id\": 3"
    );
}
