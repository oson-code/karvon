//! The proxy's entry from the user's config, with the names mihomo uses.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, de::Error as _};
use serde_json::{Number, Value};

use crate::error::SetupError;
use crate::protocol::identity::named_user;

/// The options of a `type: ssr` proxy.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Options {
    pub server: String,
    #[serde(deserialize_with = "port")]
    pub port: u16,
    pub cipher: String,
    #[serde(deserialize_with = "text")]
    pub password: String,
    pub obfs: String,
    pub protocol: String,
    #[serde(default, deserialize_with = "text")]
    pub obfs_param: String,
    #[serde(default, deserialize_with = "text")]
    pub protocol_param: String,
    #[serde(default)]
    pub udp: bool,
    #[serde(flatten)]
    others: BTreeMap<String, Value>,
}

/// Tells whether an option is set to something we would have to act on.
type IsSet = fn(&Value) -> bool;

/// Options that change how the server is reached and that nobody would act on.
const UNSUPPORTED: &[(&str, IsSet)] = &[
    ("interface-name", |value| value != ""),
    ("routing-mark", |value| value != 0),
    ("ip-version", |value| value != "dual" && value != ""),
    ("smux", |value| value["enabled"] == true),
];

/// Options that belong to the engine.
const HANDLED_BY_ENGINE: &[&str] = &["name", "type", "dialer-proxy", "connect-via"];

impl Options {
    /// Reads the options from the JSON that the engine passes.
    ///
    /// # Errors
    ///
    /// Fails if an option is missing, malformed, or not supported.
    pub fn parse(json: &str) -> Result<Self, SetupError> {
        let options: Self = serde_json::from_str(json)
            .map_err(|error| SetupError::InvalidOptions(error.to_string()))?;
        for (name, is_set) in UNSUPPORTED {
            if options
                .others
                .get(*name)
                .is_some_and(|value| !value.is_null() && is_set(value))
            {
                return Err(SetupError::UnsupportedOption(name));
            }
        }
        Ok(options)
    }

    /// Describes what is in the options but has no effect, so that the user can be told.
    pub fn warnings(&self) -> Vec<String> {
        let ignored: Vec<&str> = self
            .others
            .iter()
            .filter(|(_, value)| !value.is_null() && **value != Value::Bool(false))
            .map(|(name, _)| name.as_str())
            .filter(|name| !HANDLED_BY_ENGINE.contains(name))
            .filter(|name| !UNSUPPORTED.iter().any(|(other, _)| name == other))
            .collect();
        let ignored = (!ignored.is_empty())
            .then(|| format!("options without effect: {}", ignored.join(", ")));
        let not_a_user =
            self.protocol_param.contains(':') && named_user(&self.protocol_param).is_none();
        let not_a_user = not_a_user.then(|| {
            "`protocol-param` is not `number:password`; signing in with the server's password"
                .into()
        });
        ignored.into_iter().chain(not_a_user).collect()
    }
}

/// YAML turns an unquoted `123456` into a number, also where a password or name is meant.
#[derive(Deserialize)]
#[serde(untagged)]
enum Scalar {
    Text(String),
    Number(Number),
}

fn text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    // The error of an untagged enum would not say what is wrong, and must not show the value.
    let scalar = Option::<Scalar>::deserialize(deserializer)
        .map_err(|_| D::Error::custom("a password or parameter is not a text"))?;
    Ok(match scalar {
        Some(Scalar::Text(text)) => text,
        Some(Scalar::Number(number)) => number.to_string(),
        None => String::new(),
    })
}

fn port<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u16, D::Error> {
    text(deserializer)?
        .parse()
        .ok()
        .filter(|port| *port != 0)
        .ok_or_else(|| D::Error::custom("`port` is not a number from 1 to 65535"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn entry(changes: Value) -> String {
        let mut entry = json!({
            "name": "node", "type": "ssr", "server": "proxy.example", "port": 8388,
            "cipher": "aes-256-cfb", "password": "secret",
            "obfs": "plain", "protocol": "origin",
        });
        let changes = changes.as_object().unwrap().clone();
        entry.as_object_mut().unwrap().extend(changes);
        entry.to_string()
    }

    fn parse(changes: Value) -> Options {
        Options::parse(&entry(changes)).ok().unwrap()
    }

    fn error(changes: Value) -> String {
        Options::parse(&entry(changes)).err().unwrap().to_string()
    }

    #[test]
    fn reads_the_names_mihomo_uses() {
        let options = parse(json!({
            "obfs-param": "a.example", "protocol-param": "1:pw", "udp": true,
            "dialer-proxy": "other",
        }));
        assert_eq!(options.server, "proxy.example");
        assert_eq!(options.port, 8388);
        assert_eq!(options.obfs_param, "a.example");
        assert_eq!(options.protocol_param, "1:pw");
        assert!(options.udp);
        assert_eq!(options.warnings(), Vec::<String>::new());
    }

    #[test]
    fn optional_values_may_be_missing_or_empty() {
        for changes in [
            json!({}),
            json!({ "obfs-param": null, "protocol-param": "" }),
        ] {
            let options = parse(changes);
            assert_eq!(options.obfs_param, "");
            assert_eq!(options.protocol_param, "");
            assert!(!options.udp);
        }
    }

    #[test]
    fn accepts_numbers_where_yaml_makes_them() {
        let options = parse(json!({ "password": 123456, "port": "443", "protocol-param": 32 }));
        assert_eq!(options.password, "123456");
        assert_eq!(options.port, 443);
        assert_eq!(options.protocol_param, "32");
    }

    #[test]
    fn says_what_is_wrong_without_showing_the_password() {
        assert!(error(json!({ "port": 0 })).contains("`port`"));
        assert!(error(json!({ "port": 70000 })).contains("`port`"));
        let message = error(json!({ "password": ["hunter2"] }));
        assert!(!message.contains("hunter2"), "{message}");
        let message = Options::parse(r#"{"server":"a","port":1,"cipher":"none","password":"p"}"#)
            .err()
            .unwrap();
        assert!(message.to_string().contains("obfs"), "{message}");
    }

    #[test]
    fn refuses_options_that_change_how_the_server_is_reached() {
        for changes in [
            json!({ "interface-name": "eth0" }),
            json!({ "routing-mark": 1 }),
            json!({ "ip-version": "ipv6" }),
            json!({ "smux": { "enabled": true } }),
        ] {
            let name = changes.as_object().unwrap().keys().next().unwrap().clone();
            assert!(error(changes).contains(&name), "{name}");
        }
        parse(json!({
            "interface-name": "", "routing-mark": 0, "ip-version": "dual",
            "smux": { "enabled": false },
        }));
    }

    #[test]
    fn warns_about_options_without_effect() {
        let options = parse(json!({ "tfo": true, "mptcp": false, "obfsparam": "x" }));
        assert_eq!(
            options.warnings(),
            ["options without effect: obfsparam, tfo"]
        );
        let options = parse(json!({ "protocol-param": "https://t.me/x" }));
        assert_eq!(options.warnings().len(), 1);
    }
}
