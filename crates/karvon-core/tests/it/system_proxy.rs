//! Checks that the user's own proxy settings always come back.

use std::{fs, path::PathBuf};

use karvon_core::system_proxy::{
    Desktop, DesktopProxy, SystemDesktop, SystemProxy, SystemProxyError,
};

use crate::common::{FakeDesktop, TempDir};

const PORT: u16 = 7890;

struct Setup {
    desktop: FakeDesktop,
    dir: TempDir,
}

impl Setup {
    fn new(settings: DesktopProxy) -> Self {
        let desktop = FakeDesktop::default();
        desktop.set(settings);
        let dir = TempDir::new();
        Self { desktop, dir }
    }

    /// A new run of the app on the same desktop.
    fn app(&self) -> SystemProxy<FakeDesktop> {
        SystemProxy::new(self.desktop.clone(), self.file())
    }

    fn file(&self) -> PathBuf {
        self.dir.path().join("system-proxy.json")
    }

    fn shown(&self) -> DesktopProxy {
        self.desktop.get()
    }
}

fn office() -> DesktopProxy {
    DesktopProxy {
        enabled: true,
        host: "proxy.office.example".into(),
        port: 8080,
        bypass: "*.office.example".into(),
        script: None,
    }
}

/// Settings a user may have before starting Karvon.
fn usual_settings() -> [DesktopProxy; 4] {
    [
        DesktopProxy::default(),
        office(),
        DesktopProxy {
            enabled: false,
            ..office()
        },
        DesktopProxy {
            enabled: false,
            script: Some("http://office.example/proxy.pac".into()),
            ..office()
        },
    ]
}

#[test]
fn the_users_settings_come_back() {
    for before in usual_settings() {
        let setup = Setup::new(before.clone());
        let app = setup.app();
        app.turn_on(PORT).expect("accepted");
        let on = setup.shown();
        assert!(on.enabled && on.script.is_none());
        assert_eq!((on.host.as_str(), on.port), ("127.0.0.1", PORT));

        app.turn_off().expect("accepted");
        assert_eq!(setup.shown(), before);
        assert!(!setup.file().exists());
        app.turn_off().expect("nothing to do");
    }
}

#[test]
fn a_crash_does_not_lose_them() {
    for before in usual_settings() {
        let setup = Setup::new(before.clone());
        setup.app().turn_on(PORT).expect("accepted");
        // The app is gone without turning the proxy off.
        setup.app().recover().expect("accepted");
        assert_eq!(setup.shown(), before);
    }
}

#[test]
fn turning_on_twice_does_not_remember_karvon_as_the_users_setting() {
    let setup = Setup::new(office());
    let app = setup.app();
    app.turn_on(PORT).expect("accepted");
    app.turn_on(PORT + 1).expect("another port");
    assert_eq!(setup.shown().port, PORT + 1);
    app.turn_off().expect("accepted");
    assert_eq!(setup.shown(), office());

    // Karvon's address without its file: the user cannot have wanted it for themselves.
    app.turn_on(PORT).expect("accepted");
    fs::remove_file(setup.file()).expect("the file");
    app.turn_on(PORT).expect("accepted");
    app.turn_off().expect("accepted");
    assert!(!setup.shown().enabled);
}

#[test]
fn changes_made_meanwhile_are_left_alone() {
    let setup = Setup::new(DesktopProxy::default());
    let app = setup.app();
    app.turn_on(PORT).expect("accepted");
    setup.desktop.set(office());
    app.turn_off().expect("nothing to restore");
    assert_eq!(setup.shown(), office());
    assert!(!setup.file().exists());
}

#[test]
fn a_desktop_that_ignores_the_change_is_noticed() {
    let mut setup = Setup::new(office());
    setup.desktop.ignores_changes = true;
    let error = setup.app().turn_on(PORT);
    assert!(matches!(error, Err(SystemProxyError::Ignored)), "{error:?}");
    assert_eq!(setup.shown(), office());
    assert!(!setup.file().exists(), "there is nothing to restore later");
}

/// Changes the real settings of this computer for a moment, so it only runs where that is asked
/// for: on GitHub, and in `scripts/proofs/system-proxy.sh`.
#[test]
fn the_real_desktop_works() {
    if std::env::var("KARVON_TEST_SYSTEM_PROXY").as_deref() != Ok("1") {
        return;
    }
    let dir = TempDir::new();
    let app = SystemProxy::new(SystemDesktop, dir.path().join("system-proxy.json"));
    let original = SystemDesktop.read().expect("a supported desktop");
    let mut failures = Vec::new();
    for before in usual_settings() {
        if before.host.is_empty() {
            continue;
        }
        SystemDesktop.write(&before).expect("accepted");
        let before = SystemDesktop.read().expect("readable");
        app.turn_on(PORT).expect("accepted");
        let on = SystemDesktop.read().expect("readable");
        app.turn_off().expect("accepted");
        let after = SystemDesktop.read().expect("readable");

        let works = on.enabled && on.port == PORT && on.script.is_none();
        // Windows forgets addresses that are switched off (T-012).
        let restored = after == before || (cfg!(windows) && !before.enabled && !after.enabled);
        if !(works && restored) {
            failures.push(format!("before {before:#?}\non {on:#?}\nafter {after:#?}"));
        }
    }
    SystemDesktop.write(&original).expect("accepted");
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
