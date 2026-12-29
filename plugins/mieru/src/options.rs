//! The proxy entry from the user's config, with the names mihomo uses.

use std::ops::RangeInclusive;

use serde::{Deserialize, Deserializer, de::Error as _};

use crate::account::Account;
use crate::pattern::{PatternError, TrafficPattern};
use crate::random::{self, RandomError};
use crate::segment::Transport;

/// Why the options of a proxy were refused.
#[derive(Debug, thiserror::Error)]
pub enum OptionsError {
    /// An option is missing or has the wrong type.
    #[error("{0}")]
    Invalid(#[from] serde_json::Error),
    /// Neither `port` nor `port-range` is set, or both are.
    #[error("set either port or port-range")]
    PortChoice,
    /// `port` is zero.
    #[error("port must be between 1 and 65535")]
    Port,
    /// `port-range` is not two ports in ascending order.
    #[error("port-range must look like 2090-2099")]
    PortRange,
    /// `transport` is unknown.
    #[error("transport must be TCP or UDP")]
    Transport,
    /// `username` or `password` is empty.
    #[error("username and password must not be empty")]
    Credentials,
    /// `multiplexing` is unknown.
    #[error(
        "multiplexing must be MULTIPLEXING_OFF, MULTIPLEXING_LOW, MULTIPLEXING_MIDDLE or \
         MULTIPLEXING_HIGH"
    )]
    Multiplexing,
    /// `handshake-mode` is unknown.
    #[error("handshake-mode must be HANDSHAKE_STANDARD or HANDSHAKE_NO_WAIT")]
    HandshakeMode,
    /// `traffic-pattern` is not usable.
    #[error(transparent)]
    TrafficPattern(#[from] PatternError),
}

/// When the client starts to send data through a new connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handshake {
    /// Once the server has reached the target.
    Standard,
    /// At once, which saves a round trip.
    NoWait,
}

/// A checked proxy entry.
#[derive(Clone, Debug)]
pub struct Config {
    /// A domain name or an IP address.
    pub server: String,
    /// The ports the server listens on.
    pub ports: RangeInclusive<u16>,
    /// What carries the traffic to the server.
    pub transport: Transport,
    /// Whether to carry the client's UDP traffic.
    pub udp: bool,
    /// Who the user is on the server.
    pub account: Account,
    /// When data may follow the request.
    pub handshake: Handshake,
    /// How the traffic is shaped.
    pub pattern: TrafficPattern,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Options {
    server: String,
    port: Option<u16>,
    port_range: Option<String>,
    transport: String,
    #[serde(default)]
    udp: bool,
    #[serde(deserialize_with = "text_or_integer")]
    username: String,
    #[serde(deserialize_with = "text_or_integer")]
    password: String,
    multiplexing: Option<String>,
    handshake_mode: Option<String>,
    traffic_pattern: Option<String>,
}

impl Config {
    /// Reads and checks a proxy entry given as JSON.
    ///
    /// # Errors
    ///
    /// Fails if an option is missing, unknown to mieru or contradicts another one. The message
    /// never contains the password.
    pub fn parse(options: &str) -> Result<Self, OptionsError> {
        let options: Options = serde_json::from_str(options)?;
        check_multiplexing(options.multiplexing.as_deref())?;
        if options.username.is_empty() || options.password.is_empty() {
            return Err(OptionsError::Credentials);
        }
        Ok(Self {
            ports: ports(options.port, options.port_range.as_deref())?,
            transport: transport(&options.transport)?,
            udp: options.udp,
            account: Account::new(&options.username, &options.password),
            handshake: handshake(options.handshake_mode.as_deref())?,
            pattern: match options.traffic_pattern.as_deref() {
                None | Some("") => TrafficPattern::random()?,
                Some(encoded) => TrafficPattern::decode(encoded)?,
            },
            server: options.server,
        })
    }

    /// Chooses the server port of a new connection.
    ///
    /// # Errors
    ///
    /// Fails if the system has no random values.
    pub fn pick_port(&self) -> Result<u16, RandomError> {
        let (first, last) = (*self.ports.start(), *self.ports.end());
        let offset = random::up_to(u32::from(last.saturating_sub(first)))?;
        Ok(first.saturating_add(offset as u16))
    }
}

/// A password of digits is a number in YAML unless it is quoted. The error does not repeat the
/// value, which serde's own message would.
fn text_or_integer<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::String(text) => Ok(text),
        serde_json::Value::Number(number) if !number.is_f64() => Ok(number.to_string()),
        _ => Err(D::Error::custom(
            "username and password must be text; put them in quotes",
        )),
    }
}

fn ports(port: Option<u16>, range: Option<&str>) -> Result<RangeInclusive<u16>, OptionsError> {
    match (port, range.filter(|range| !range.is_empty())) {
        (Some(0), None) => Err(OptionsError::Port),
        (Some(port), None) => Ok(port..=port),
        (None, Some(range)) => parse_range(range).ok_or(OptionsError::PortRange),
        (Some(_), Some(_)) | (None, None) => Err(OptionsError::PortChoice),
    }
}

fn parse_range(range: &str) -> Option<RangeInclusive<u16>> {
    let (first, last) = range.split_once('-')?;
    let first: u16 = first.trim().parse().ok()?;
    let last: u16 = last.trim().parse().ok()?;
    (1..=last).contains(&first).then_some(first..=last)
}

fn transport(name: &str) -> Result<Transport, OptionsError> {
    match name {
        "TCP" => Ok(Transport::Tcp),
        "UDP" => Ok(Transport::Udp),
        _ => Err(OptionsError::Transport),
    }
}

fn handshake(name: Option<&str>) -> Result<Handshake, OptionsError> {
    match name {
        None | Some("" | "HANDSHAKE_DEFAULT" | "HANDSHAKE_STANDARD") => Ok(Handshake::Standard),
        Some("HANDSHAKE_NO_WAIT") => Ok(Handshake::NoWait),
        Some(_) => Err(OptionsError::HandshakeMode),
    }
}

/// The level only says how many connections share one to the server, so it has no effect here:
/// see the crate's documentation. A wrong name is still a mistake worth reporting.
fn check_multiplexing(name: Option<&str>) -> Result<(), OptionsError> {
    match name {
        None
        | Some(
            ""
            | "MULTIPLEXING_DEFAULT"
            | "MULTIPLEXING_OFF"
            | "MULTIPLEXING_LOW"
            | "MULTIPLEXING_MIDDLE"
            | "MULTIPLEXING_HIGH",
        ) => Ok(()),
        Some(_) => Err(OptionsError::Multiplexing),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn parse(changes: Value) -> Result<Config, OptionsError> {
        let mut options = json!({
            "name": "home", "type": "mieru", "server": "example.com", "port": 2999,
            "transport": "TCP", "username": "user", "password": "hunter2"
        });
        for (name, value) in changes.as_object().unwrap() {
            match value {
                Value::Null => options.as_object_mut().unwrap().remove(name),
                _ => options
                    .as_object_mut()
                    .unwrap()
                    .insert(name.clone(), value.clone()),
            };
        }
        Config::parse(&options.to_string())
    }

    fn refusal(changes: Value) -> String {
        parse(changes).unwrap_err().to_string()
    }

    #[test]
    fn reads_the_example_of_mihomo() {
        let config = parse(json!({
            "udp": true, "multiplexing": "MULTIPLEXING_LOW",
            "handshake-mode": "HANDSHAKE_STANDARD", "traffic-pattern": ""
        }))
        .unwrap();
        assert_eq!(config.server, "example.com");
        assert_eq!(config.ports, 2999..=2999);
        assert_eq!(config.transport, Transport::Tcp);
        assert_eq!(config.handshake, Handshake::Standard);
        assert!(config.udp);
        assert!(!parse(json!({})).unwrap().udp);
    }

    #[test]
    fn picks_every_port_of_a_range() {
        let config = parse(json!({"port": null, "port-range": "2090-2092"})).unwrap();
        let mut seen: Vec<u16> = (0..200).map(|_| config.pick_port().unwrap()).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen, [2090, 2091, 2092]);
    }

    #[test]
    fn refuses_unclear_ports() {
        let both = json!({"port-range": "2090-2099"});
        assert_eq!(refusal(both), "set either port or port-range");
        let none = json!({"port": null});
        assert_eq!(refusal(none), "set either port or port-range");
        assert!(refusal(json!({"port": 0})).contains("between 1 and 65535"));
        for range in ["2099-2090", "0-5", "1-65536", "1", "-", "a-b", "1-2-3"] {
            let message = refusal(json!({"port": null, "port-range": range}));
            assert_eq!(message, "port-range must look like 2090-2099", "{range}");
        }
        assert!(parse(json!({"port": null, "port-range": "65535-65535"})).is_ok());
    }

    #[test]
    fn refuses_unknown_modes() {
        assert!(refusal(json!({"transport": "tcp"})).contains("TCP or UDP"));
        assert!(refusal(json!({"multiplexing": "LOW"})).contains("MULTIPLEXING_LOW"));
        assert!(refusal(json!({"handshake-mode": "FAST"})).contains("HANDSHAKE_NO_WAIT"));
        assert!(refusal(json!({"traffic-pattern": "?"})).contains("base64"));
        assert!(refusal(json!({"transport": null})).contains("transport"));
        let no_wait = parse(json!({"handshake-mode": "HANDSHAKE_NO_WAIT"})).unwrap();
        assert_eq!(no_wait.handshake, Handshake::NoWait);
    }

    #[test]
    fn a_password_of_digits_needs_no_quotes() {
        let digits = parse(json!({"password": 123_456})).unwrap();
        let quoted = parse(json!({"password": "123456"})).unwrap();
        let now = std::time::Duration::from_secs(1);
        assert_eq!(digits.account.key_at(now), quoted.account.key_at(now));
    }

    #[test]
    fn never_shows_the_password() {
        let config = parse(json!({})).unwrap();
        assert!(!format!("{config:?}").contains("hunter2"));
        for password in [json!(1234.5), json!(["1234.5"]), json!({"a": 1234.5})] {
            assert!(!refusal(json!({"password": password})).contains("1234.5"));
        }
        assert!(refusal(json!({"password": ""})).contains("must not be empty"));
        assert!(refusal(json!({"username": ""})).contains("must not be empty"));
    }
}
