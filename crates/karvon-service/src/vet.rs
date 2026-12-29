//! Decides what the app may ask of an engine that has all rights.
//!
//! The app runs with the rights of the user, so any program of this user could speak in its name.
//! None of them may gain more than TUN: no files of others, no code of their own.

use std::collections::BTreeMap;

use karvon_protocol::Question;
use serde_json::{Map, Value, json};
use thiserror::Error;

use crate::tun;

/// What a config may contain. The rest could open the engine's own interface to others, open more
/// ports, or name files.
const KEYS: [&str; 16] = [
    "allow-lan",
    "asn-mmdb-download-url",
    "bind-address",
    "dns",
    "geosite-download-url",
    "hosts",
    "ipv6",
    "log-level",
    "mmdb-download-url",
    "mode",
    "profile",
    "proxies",
    "proxy-groups",
    "rule-providers",
    "rules",
    "unified-delay",
];

/// Lower ports belong to the system.
const FIRST_FREE_PORT: u16 = 1024;

/// Why a config is not used.
#[derive(Debug, Error)]
pub(crate) enum VetError {
    #[error("the config is not a JSON object")]
    Unreadable,
    #[error("port {0} belongs to the system")]
    SystemPort(u16),
}

/// Builds the engine's config from what the app sent. `plugins` are the helper's own, by node
/// type.
pub(crate) fn config(
    text: &str,
    port: u16,
    plugins: &BTreeMap<String, String>,
) -> Result<String, VetError> {
    if port < FIRST_FREE_PORT {
        return Err(VetError::SystemPort(port));
    }
    let Ok(Value::Object(mut sent)) = serde_json::from_str(text) else {
        return Err(VetError::Unreadable);
    };
    let plugins = own_plugins(sent.get("plugins"), plugins);
    sent.retain(|key, _| KEYS.contains(&key.as_str()));
    if let Some(Value::Object(dns)) = sent.get_mut("dns") {
        dns.shift_remove("listen");
    }
    if let Some(Value::Object(providers)) = sent.get_mut("rule-providers") {
        keep_in_own_folder(providers);
    }
    if let Some(Value::Array(nodes)) = sent.get_mut("proxies") {
        nodes.iter_mut().for_each(without_code);
    }
    if let Some(ipv6) = sent.get_mut("ipv6")
        && !tun::has_ipv6()
    {
        // The engine would give the card an address that the system refuses.
        *ipv6 = json!(false);
    }
    sent.insert("mixed-port".into(), json!(port));
    sent.insert("plugins".into(), plugins);
    sent.insert("tun".into(), tun::section());
    Ok(Value::Object(sent).to_string())
}

/// Whether the engine may get this request. Others could replace its config, or the engine itself.
pub(crate) fn is_allowed(question: &Question) -> bool {
    let path = question
        .path
        .split_once('?')
        .map_or(question.path.as_str(), |(path, _)| path);
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    match (question.method.as_str(), parts.as_slice()) {
        ("GET", ["version" | "proxies" | "configs"] | ["proxies" | "group", _, "delay"])
        | ("PUT", ["proxies", _]) => true,
        ("PATCH", ["configs"]) => changes_only_mode(&question.body),
        _ => false,
    }
}

fn changes_only_mode(body: &str) -> bool {
    matches!(
        serde_json::from_str(body),
        Ok(Value::Object(change)) if change.keys().eq(["mode"])
    )
}

/// Answers with the helper's plugins for the node types the config needs.
fn own_plugins(wanted: Option<&Value>, own: &BTreeMap<String, String>) -> Value {
    let wanted = wanted.and_then(Value::as_object).into_iter().flatten();
    let used = wanted.filter_map(|(kind, _)| {
        let path = own.get(kind)?;
        Some((kind.clone(), json!({"path": path})))
    });
    Value::Object(used.collect())
}

/// The engine writes the lists it downloads to files. They must not replace one of its own.
fn keep_in_own_folder(providers: &mut Map<String, Value>) {
    providers.retain(|_, provider| {
        let kind = provider.get("type").and_then(Value::as_str);
        matches!(kind, Some("http" | "inline"))
    });
    for (index, provider) in providers.values_mut().enumerate() {
        provider["path"] = json!(format!("rule-providers/{index}"));
    }
}

/// The engine can be built to load a library that a node names. Ours is not, and stays harmless if
/// that changes.
fn without_code(node: &mut Value) {
    if let Value::Object(node) = node {
        node.shift_remove("cronet-lib-path");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vetted(sent: &Value) -> Value {
        let own = BTreeMap::from([("ssr".to_owned(), "plugins/ssr.wasm".to_owned())]);
        let config = config(&sent.to_string(), 7890, &own).unwrap();
        serde_json::from_str(&config).unwrap()
    }

    #[test]
    fn only_what_tun_needs_reaches_the_engine() {
        let vetted = vetted(&json!({
            "rules": ["MATCH,DIRECT"],
            "external-controller": "0.0.0.0:9090",
            "external-controller-ipc": "/tmp/open.sock",
            "external-ui": "/etc",
            "listeners": [{"type": "http", "port": 80}],
            "mixed-port": 22,
            "mmdb": "/etc/shadow",
            "port": 80,
            "proxy-providers": {"p": {"type": "file", "path": "/etc/shadow"}},
            "tun": {"enable": true, "device-id": "fd://3"},
            "dns": {"enable": true, "listen": "0.0.0.0:53"},
        }));

        let keys: Vec<&String> = vetted.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["rules", "dns", "mixed-port", "plugins", "tun"]);
        assert_eq!(vetted["mixed-port"], 7890);
        assert_eq!(vetted["dns"], json!({"enable": true}));
        assert_eq!(vetted["tun"], tun::section());
    }

    #[test]
    fn plugins_and_lists_stay_in_the_helpers_own_files() {
        let vetted = vetted(&json!({
            "plugins": {"ssr": {"path": "rule-providers/0"}, "evil": {"path": "rule-providers/0"}},
            "rule-providers": {
                "a": {"type": "http", "url": "http://example.com", "path": "plugins/ssr.wasm"},
                "b": {"type": "file", "path": "/etc/shadow"},
                "c": {"type": "inline", "payload": []},
            },
            "proxies": [{"name": "n", "type": "naive", "cronet-lib-path": "rule-providers/0"}],
        }));

        assert_eq!(
            vetted["plugins"],
            json!({"ssr": {"path": "plugins/ssr.wasm"}})
        );
        let providers = vetted["rule-providers"].as_object().unwrap();
        let paths: Vec<&Value> = providers.values().map(|list| &list["path"]).collect();
        assert_eq!(paths, ["rule-providers/0", "rule-providers/1"]);
        assert!(!providers.contains_key("b"));
        assert_eq!(vetted["proxies"], json!([{"name": "n", "type": "naive"}]));
    }

    #[test]
    fn a_config_needs_a_free_port_and_an_object() {
        let config = |text, port| config(text, port, &BTreeMap::new());
        assert!(matches!(config("{}", 1023), Err(VetError::SystemPort(_))));
        assert!(matches!(config("[]", 7890), Err(VetError::Unreadable)));
        assert!(matches!(
            config("rules: []", 7890),
            Err(VetError::Unreadable)
        ));
    }

    #[test]
    fn only_the_apps_own_requests_are_passed_on() {
        let is_allowed = |method: &str, path: &str, body: &str| {
            is_allowed(&Question {
                method: method.into(),
                path: path.into(),
                body: body.into(),
            })
        };
        for (method, path, body) in [
            ("GET", "/version", ""),
            ("GET", "/proxies", ""),
            ("GET", "/configs", ""),
            ("GET", "/group/Main%2F1/delay?url=http&timeout=5", ""),
            ("PUT", "/proxies/Main", r#"{"name": "n1"}"#),
            ("PATCH", "/configs", r#"{"mode": "global"}"#),
        ] {
            assert!(is_allowed(method, path, body), "{method} {path} {body}");
        }
        for (method, path, body) in [
            ("POST", "/upgrade", ""),
            ("POST", "/restart", ""),
            ("PUT", "/configs", r#"{"path": "/tmp/own.yaml"}"#),
            ("PATCH", "/configs", r#"{"mode": "global", "port": 80}"#),
            ("PATCH", "/configs", r#"{"allow-lan": true}"#),
            ("PATCH", "/configs", ""),
            ("GET", "/proxies/../upgrade", ""),
            ("GET", "//version", ""),
            ("GET", "http://engine/upgrade", ""),
            ("get", "/version", ""),
            ("DELETE", "/proxies/Main", ""),
        ] {
            assert!(!is_allowed(method, path, body), "{method} {path} {body}");
        }
    }
}
