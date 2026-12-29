//! mihomo reads `port: "443"` and `password: 12345` alike; the engine is stricter.

use serde_json::{Map, Number, Value};

const TEXTS: [&str; 26] = [
    "auth",
    "auth-str",
    "auth_str",
    "cipher",
    "client-fingerprint",
    "fingerprint",
    "host",
    "name",
    "obfs",
    "obfs-param",
    "obfs-password",
    "password",
    "path",
    "pre-shared-key",
    "private-key",
    "private-key-passphrase",
    "protocol-param",
    "psk",
    "public-key",
    "server",
    "servername",
    "short-id",
    "sni",
    "token",
    "username",
    "uuid",
];
const NUMBERS: [&str; 4] = ["alterId", "mtu", "port", "version"];
const FLAGS: [&str; 5] = ["disable-sni", "skip-cert-verify", "tfo", "tls", "udp"];

/// Gives the well-known fields of a node, at any depth, the type the engine expects.
pub(super) fn node(section: &mut Map<String, Value>) {
    texts(section, &TEXTS);
    numbers(section, &NUMBERS);
    flags(section, &FLAGS);
    for value in section.values_mut() {
        if let Value::Object(nested) = value {
            node(nested);
        }
    }
}

pub(super) fn numbers(section: &mut Map<String, Value>, keys: &[&str]) {
    each(section, keys, |value| {
        let number = value.as_str()?.trim().parse::<u64>().ok()?;
        Some(Value::Number(Number::from(number)))
    });
}

fn texts(section: &mut Map<String, Value>, keys: &[&str]) {
    each(section, keys, |value| match value {
        Value::Number(_) | Value::Bool(_) => Some(Value::String(value.to_string())),
        _ => None,
    });
}

fn flags(section: &mut Map<String, Value>, keys: &[&str]) {
    each(section, keys, |value| match value.as_str()? {
        "true" | "yes" | "on" => Some(Value::Bool(true)),
        "false" | "no" | "off" => Some(Value::Bool(false)),
        _ => None,
    });
}

fn each(
    section: &mut Map<String, Value>,
    keys: &[&str],
    convert: impl Fn(&Value) -> Option<Value>,
) {
    for key in keys {
        if let Some(value) = section.get_mut(*key)
            && let Some(converted) = convert(value)
        {
            *value = converted;
        }
    }
}
