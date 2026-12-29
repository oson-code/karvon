//! Checks adapted configs with the real engine.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    net::{IpAddr, TcpStream, UdpSocket},
    path::PathBuf,
    process::Stdio,
    thread,
    time::Duration,
};

use crate::common::{TempDir, engine_binary, free_port, tauri_dir};
use karvon_core::{
    config::{self, Notice, Prepared, Section, Settings, Source},
    engine::EngineCommand,
};
use serde_json::{Value, json};

const PROFILE: &str = include_str!("fixtures/mihomo.yaml");

struct Engine {
    command: EngineCommand,
    dir: TempDir,
}

impl Engine {
    /// Prepares a private working directory for the engine built for this system.
    fn new() -> Self {
        let dir = TempDir::new();
        fs::create_dir(dir.path().join("plugins")).expect("a new folder");
        fs::copy(
            tauri_dir().join("plugins/http.wasm"),
            dir.path().join("plugins/http.wasm"),
        )
        .expect("the plugins are built");
        Self {
            command: EngineCommand::new(engine_binary(), dir.path()),
            dir,
        }
    }

    /// Windows has named pipes, which are not files, where other systems have sockets.
    fn controller(&self) -> PathBuf {
        if cfg!(windows) {
            format!(r"\\.\pipe\karvon-test-{}", std::process::id()).into()
        } else {
            self.dir.path().join("control.sock")
        }
    }

    /// Returns the engine's complaint about `config`, or `None` if it accepts it.
    fn complaint(&self, config: &str) -> io::Result<Option<String>> {
        let file = self.dir.path().join("candidate.json");
        fs::write(&file, config)?;
        let output = self.command.check(&file).output()?;
        let text = [output.stdout, output.stderr].concat();
        Ok((!output.status.success()).then(|| String::from_utf8_lossy(&text).into_owned()))
    }
}

fn section(value: Value) -> Section {
    match value {
        Value::Object(section) => section,
        other => panic!("not a mapping: {other}"),
    }
}

fn prepare(profile: &str, rejected: &BTreeSet<String>) -> Prepared {
    let nodes = [
        json!({"name": "HK 01", "type": "ss", "server": "a.example.com", "port": 1, "cipher": "aes-128-gcm", "password": "x"}),
        json!({"name": "FR 01", "type": "ss", "server": "b.example.com", "port": 1, "cipher": "aes-128-gcm", "password": "x"}),
        json!({"name": "US 02", "type": "trojan", "server": "c.example.com", "port": 1, "password": "x"}),
    ];
    let provider_nodes = BTreeMap::from([("extra".into(), nodes.map(section).to_vec())]);
    let plugins = BTreeMap::from([("http".into(), "plugins/http.wasm".into())]);
    let source = Source {
        profile,
        overrides: &["prepend-rules: ['DOMAIN,own.example.com,DIRECT']"],
        provider_nodes: &provider_nodes,
        plugins: &plugins,
        rejected,
    };
    config::prepare(source, &Settings::default()).expect("a valid profile")
}

fn group(config: &Value, name: &str) -> Value {
    let groups = config["proxy-groups"].as_array().expect("groups");
    let found = groups.iter().find(|group| group["name"] == name);
    found.unwrap_or_else(|| panic!("no group {name}")).clone()
}

#[test]
fn a_mihomo_profile_keeps_everything_that_can_work() {
    let prepared = prepare(PROFILE, &BTreeSet::new());
    let config: Value = serde_json::from_str(&prepared.to_json()).expect("JSON");

    let nodes: Vec<&str> = prepared
        .nodes()
        .filter_map(|node| node["name"].as_str())
        .collect();
    assert_eq!(
        nodes,
        [
            "HK 01",
            "JP 01",
            "US 01",
            "SG office",
            "KR 01",
            "Behind HK",
            "[X] HK 01",
            "[X] US 02"
        ]
    );
    assert_eq!(config["proxies"][0]["port"], 443);
    assert_eq!(config["proxies"][0]["password"], "123456");
    assert_eq!(config["proxies"][2]["reality-opts"]["short-id"], "1e5");
    assert_eq!(
        config["plugins"],
        json!({"http": {"path": "plugins/http.wasm"}})
    );

    // The first pattern's matches come first, and "US 02" is ruled out by the second one.
    assert_eq!(
        group(&config, "Auto")["proxies"],
        json!(["HK 01", "Behind HK", "[X] HK 01", "US 01"])
    );
    assert_eq!(
        group(&config, "Media")["proxies"],
        json!(["Auto", "JP 01", "DIRECT", "REJECT"])
    );
    assert_eq!(group(&config, "Backup")["interval"], 300);
    assert_eq!(
        group(&config, "Spread")["proxies"],
        json!(["[X] HK 01", "[X] US 02"])
    );
    assert_eq!(group(&config, "Empty")["proxies"], json!(["REJECT"]));
}

#[test]
fn rules_never_send_blocked_traffic_directly() {
    let prepared = prepare(PROFILE, &BTreeSet::new());
    let config: Value = serde_json::from_str(&prepared.to_json()).expect("JSON");
    let rules: Vec<&str> = config["rules"]
        .as_array()
        .expect("rules")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        rules,
        [
            "DOMAIN,own.example.com,DIRECT",
            "DOMAIN-SUFFIX,example.com,Media",
            r"DOMAIN-REGEX,^.*\.img.\.example\.net$,Auto",
            r"DOMAIN-REGEX,^a{1,3}\.example\.com$,Auto",
            "DOMAIN,old.example.com,REJECT",
            "RULE-SET,ads,REJECT",
            "IP-CIDR,192.0.2.0/24,DIRECT,no-resolve",
            "SRC-IP-CIDR,10.0.0.0/8,DIRECT",
            "IP-CIDR6,2001:db8::/32,DIRECT,no-resolve",
            "DOMAIN-KEYWORD,tracker,REJECT",
            "DST-PORT,8000-9000,Auto",
            "SRC-PORT,5353,DIRECT",
            "NETWORK,udp,Spread",
            "PROCESS-NAME,curl,Backup",
            "AND,((DOMAIN-SUFFIX,example.org),(NETWORK,udp)),REJECT",
            "MATCH,Media",
        ]
    );
}

#[test]
fn the_app_decides_ports_and_access() {
    let prepared = prepare(PROFILE, &BTreeSet::new());
    let config: Value = serde_json::from_str(&prepared.to_json()).expect("JSON");
    assert_eq!(config["allow-lan"], false);
    assert_eq!(config["bind-address"], "127.0.0.1");
    for key in [
        "port",
        "socks-port",
        "external-controller",
        "secret",
        "sniffer",
    ] {
        assert!(config.get(key).is_none(), "{key} was kept");
    }
    assert_eq!(config["rule-providers"]["ads"]["path"], "rule-providers/0");
    assert_eq!(
        config["dns"]["nameserver"],
        json!(["https://dns.example.com/dns-query#Auto", "system"])
    );
    assert!(config["dns"].get("listen").is_none());
}

#[test]
fn every_change_is_reported() {
    let prepared = prepare(PROFILE, &BTreeSet::new());
    let codes: Vec<Value> = prepared
        .report()
        .notices()
        .iter()
        .map(|notice| serde_json::to_value(notice).expect("JSON"))
        .collect();
    let expected = json!([
        {"code": "node-unsupported", "node": "Old", "kind": "made-up"},
        {"code": "node-name-taken", "node": "HK 01"},
        {"code": "node-name-taken", "node": "Media"},
        {"code": "provider-missing", "provider": "missing"},
        {"code": "node-unreachable", "node": "Behind old", "through": "Old"},
        {"code": "group-empty", "group": "Empty"},
        {"code": "group-unsupported", "group": "Odd", "kind": "ssid"},
        {"code": "rule-blocked", "rule": "DOMAIN,old.example.com,Old", "target": "Old"},
        {"code": "rule-provider-missing", "rule": "RULE-SET,nothing,REJECT"},
        {"code": "rule-unsupported", "rule": "AND,((DSCP,4),(NETWORK,udp)),REJECT"},
        {"code": "rule-unsupported", "rule": "SUB-RULE,(NETWORK,tcp),sub"},
        {"code": "rule-unsupported", "rule": "UID,1000,DIRECT"},
        {"code": "dns-server-unsupported", "server": "quic://dns.example.com"},
        {"code": "dns-server-unsupported", "server": "1.1.1.1#Gone"},
        {"code": "setting-ignored", "setting": "dns.nameserver-policy: geosite:cn"},
        {"code": "setting-ignored", "setting": "dns.direct-nameserver"},
        {"code": "setting-ignored", "setting": "geodata-mode"},
        {"code": "setting-ignored", "setting": "sniffer"},
        {"code": "setting-ignored", "setting": "base"},
    ]);
    assert_eq!(Value::Array(codes), expected);
}

#[test]
#[ignore = "needs the engine binary"]
fn the_engine_refuses_the_original_and_accepts_the_adapted_profile() {
    let engine = Engine::new();
    let original = engine.complaint(PROFILE).expect("the engine starts");
    assert!(original.is_some(), "this profile no longer tests anything");

    let adapted = prepare(PROFILE, &BTreeSet::new()).to_json();
    assert_eq!(engine.complaint(&adapted).expect("the engine starts"), None);
}

#[test]
#[ignore = "needs the engine binary"]
fn nodes_the_engine_refuses_are_found_and_left_out() {
    let engine = Engine::new();
    let good = |index: u32| {
        format!(
            "  - {{name: n{index}, type: ss, server: a.example.com, port: 1, cipher: aes-128-gcm, password: x}}\n"
        )
    };
    let profile = format!(
        "proxies:\n{}  - {{name: bad port, type: ss, server: a.example.com, port: 70000, cipher: aes-128-gcm, password: x}}\n{}  - {{name: no port, type: trojan, server: a.example.com, password: x}}\nproxy-groups: [{{name: All, type: select, include-all: true}}]\nrules: ['MATCH,All']\n",
        (0..60).map(good).collect::<String>(),
        (60..100).map(good).collect::<String>(),
    );
    let first = prepare(&profile, &BTreeSet::new());
    assert!(
        engine
            .complaint(&first.to_json())
            .expect("the engine starts")
            .is_some()
    );

    let mut questions = 0;
    let rejected = config::find_rejected_nodes(&first, |config| {
        questions += 1;
        engine
            .complaint(config)
            .map(|complaint| complaint.is_none())
    })
    .expect("the engine starts");
    assert_eq!(
        rejected,
        BTreeSet::from(["bad port".into(), "no port".into()])
    );
    assert!(questions < 40, "{questions} questions for two bad nodes");

    let second = prepare(&profile, &rejected);
    assert_eq!(
        engine
            .complaint(&second.to_json())
            .expect("the engine starts"),
        None
    );
    assert!(second.report().notices().contains(&Notice::NodeRejected {
        node: "no port".into()
    }));
}

#[test]
#[ignore = "needs the engine binary"]
fn the_running_engine_listens_on_this_computer_only() {
    let engine = Engine::new();
    let file = engine.dir.path().join("config.json");
    let port = free_port();
    let settings = Settings {
        mixed_port: port,
        ..Settings::default()
    };
    let source = Source {
        profile: "rules: ['MATCH,DIRECT']",
        overrides: &[],
        provider_nodes: &BTreeMap::new(),
        plugins: &BTreeMap::new(),
        rejected: &BTreeSet::new(),
    };
    let config = config::prepare(source, &settings).expect("a valid profile");
    fs::write(&file, config.to_json()).expect("a writable folder");
    let mut child = engine
        .command
        .run(&file, &engine.controller())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the engine starts");

    let listening = (0..100).any(|_| {
        thread::sleep(Duration::from_millis(50));
        TcpStream::connect(("127.0.0.1", port)).is_ok()
    });
    let elsewhere = other_local_address().map(|ip| TcpStream::connect((ip, port)).is_ok());
    child.kill().expect("the engine is running");
    child.wait().expect("the engine is a child of this test");
    assert!(listening, "the engine never opened its port");
    assert_ne!(elsewhere, Some(true), "other computers could connect");
}

/// The address other computers would use. Choosing a route sends nothing.
fn other_local_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback()).then_some(ip)
}
