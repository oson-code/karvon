//! The proxy entry from the user's config, with the names mihomo uses.

use serde::Deserialize;
use thiserror::Error;

use crate::{
    cipher::{Psk, Version},
    obfs::{HostName, HostNameError, Obfs},
};

/// What mihomo pretends to talk to unless the config names a host.
const DEFAULT_OBFS_HOST: &str = "bing.com";

/// A proxy entry that has been checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub server: String,
    pub port: u16,
    pub version: Version,
    pub psk: Psk,
    pub udp: bool,
    pub obfs: Obfs,
    /// The user asked for connections that carry several requests, which only saves time.
    pub wants_reuse: bool,
}

/// Why a proxy entry cannot be used.
#[derive(Debug, Error)]
pub enum OptionsError {
    // Serde's own message would quote a psk that is not text.
    #[error("psk is missing or is not text; put it in quotes")]
    Psk,
    #[error("Snell version {0} is not supported; use 1 to 5")]
    Version(u64),
    #[error("Snell versions 1 and 2 cannot carry UDP; use version 3 or later, or remove udp")]
    UdpVersion,
    #[error("obfs mode {0} is not supported for Snell; use http or tls")]
    ObfsMode(String),
    #[error("{0} is only for Snell version 6, which is not supported")]
    Version6Only(&'static str),
    #[error(transparent)]
    ObfsHost(#[from] HostNameError),
    #[error("invalid Snell options: {0}")]
    Format(#[from] serde_json::Error),
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Entry {
    server: String,
    port: u16,
    #[serde(default)]
    psk: serde_json::Value,
    #[serde(default)]
    version: u64,
    #[serde(default)]
    udp: bool,
    #[serde(default)]
    reuse: bool,
    #[serde(default)]
    obfs_opts: ObfsEntry,
    userkey: Option<String>,
    mode: Option<String>,
}

#[derive(Deserialize, Default)]
struct ObfsEntry {
    #[serde(default)]
    mode: String,
    host: Option<String>,
}

impl Settings {
    /// Reads the entry from its JSON form.
    ///
    /// # Errors
    ///
    /// Fails if something is missing, wrong or not supported.
    pub fn parse(json: &str) -> Result<Self, OptionsError> {
        let entry: Entry = serde_json::from_str(json)?;
        refuse_version_6_options(&entry)?;
        let version = parse_version(entry.version)?;
        if entry.udp && !version.carries_udp() {
            return Err(OptionsError::UdpVersion);
        }
        Ok(Self {
            version,
            psk: parse_psk(&entry.psk)?,
            udp: entry.udp,
            obfs: parse_obfs(entry.obfs_opts, entry.port)?,
            wants_reuse: entry.reuse,
            server: entry.server,
            port: entry.port,
        })
    }
}

fn refuse_version_6_options(entry: &Entry) -> Result<(), OptionsError> {
    let is_set = |value: &Option<String>| value.as_ref().is_some_and(|value| !value.is_empty());
    if is_set(&entry.userkey) {
        return Err(OptionsError::Version6Only("userkey"));
    }
    if is_set(&entry.mode) {
        return Err(OptionsError::Version6Only("mode"));
    }
    Ok(())
}

fn parse_version(number: u64) -> Result<Version, OptionsError> {
    match number {
        // Like mihomo, which treats a missing version as the first one.
        0 | 1 => Ok(Version::V1),
        2 => Ok(Version::V2),
        3 => Ok(Version::V3),
        // Version 5 servers accept version 4 clients. What they add is a mode for QUIC.
        4 | 5 => Ok(Version::V4),
        other => Err(OptionsError::Version(other)),
    }
}

fn parse_psk(value: &serde_json::Value) -> Result<Psk, OptionsError> {
    match value {
        serde_json::Value::String(text) if !text.is_empty() => Ok(Psk::new(text)),
        // YAML makes a number of digits without quotes. mihomo turns it back into text.
        serde_json::Value::Number(number) if number.is_u64() => Ok(Psk::new(&number.to_string())),
        _ => Err(OptionsError::Psk),
    }
}

fn parse_obfs(entry: ObfsEntry, port: u16) -> Result<Obfs, OptionsError> {
    let host = entry
        .host
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| DEFAULT_OBFS_HOST.to_owned());
    match entry.mode.as_str() {
        "" => Ok(Obfs::None),
        "http" => Ok(Obfs::Http {
            host: HostName::try_from(host)?,
            port,
        }),
        "tls" => Ok(Obfs::Tls {
            host: HostName::try_from(host)?,
        }),
        _ => Err(OptionsError::ObfsMode(entry.mode)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses an entry with a server, a port, a psk and these options.
    fn parse(options: &str) -> Result<Settings, String> {
        let json = format!(r#"{{"server": "a.b", "port": 8443, "psk": "hunter2" {options}}}"#);
        Settings::parse(&json).map_err(|error| error.to_string())
    }

    fn host(name: &str) -> HostName {
        HostName::try_from(name.to_owned()).unwrap()
    }

    #[test]
    fn uses_the_defaults_of_mihomo() {
        let expected = Settings {
            server: "a.b".into(),
            port: 8443,
            version: Version::V1,
            psk: Psk::new("hunter2"),
            udp: false,
            obfs: Obfs::None,
            wants_reuse: false,
        };
        assert_eq!(parse(r#", "name": "x", "type": "snell""#), Ok(expected));
    }

    #[test]
    fn accepts_versions_1_to_5() {
        let version = |number| parse(&format!(r#", "version": {number}"#)).map(|s| s.version);
        assert_eq!(version(1), Ok(Version::V1));
        assert_eq!(version(3), Ok(Version::V3));
        assert_eq!(version(4), Ok(Version::V4));
        assert_eq!(version(5), Ok(Version::V4));
        assert!(
            version(6)
                .unwrap_err()
                .contains("version 6 is not supported")
        );
    }

    #[test]
    fn allows_udp_from_version_3() {
        assert!(parse(r#", "version": 3, "udp": true"#).unwrap().udp);
        for options in [r#", "version": 2, "udp": true"#, r#", "udp": true"#] {
            assert!(parse(options).unwrap_err().contains("cannot carry UDP"));
        }
    }

    #[test]
    fn reads_the_disguise() {
        let obfs = |options: &str| parse(&format!(r#", "obfs-opts": {options}"#)).map(|s| s.obfs);
        assert_eq!(
            obfs(r#"{"mode": "http"}"#),
            Ok(Obfs::Http {
                host: host("bing.com"),
                port: 8443
            })
        );
        assert_eq!(
            obfs(r#"{"mode": "tls", "host": "c.d"}"#),
            Ok(Obfs::Tls { host: host("c.d") })
        );
        assert_eq!(obfs("{}"), Ok(Obfs::None));
        for mode in ["shadow-tls", "restls", "jls", "HTTP"] {
            let error = obfs(&format!(r#"{{"mode": "{mode}"}}"#)).unwrap_err();
            assert!(error.contains("not supported"), "{error}");
        }
        assert!(obfs(r#"{"mode": "http", "host": "a\r\nb"}"#).is_err());
    }

    #[test]
    fn refuses_options_of_version_6() {
        for option in ["userkey", "mode"] {
            let error = parse(&format!(r#", "version": 4, "{option}": "x""#)).unwrap_err();
            assert!(error.contains("only for Snell version 6"), "{error}");
        }
    }

    #[test]
    fn needs_a_psk_and_never_repeats_it() {
        let psk = |value: &str| {
            Settings::parse(&format!(r#"{{"server": "a", "port": 1, "psk": {value}}}"#))
                .map(|settings| settings.psk)
                .map_err(|error| error.to_string())
        };
        assert_eq!(psk("123456"), Ok(Psk::new("123456")));
        for invalid in [r#""""#, "null", "1234.5", "[987654]", "true"] {
            let error = psk(invalid).unwrap_err();
            assert_eq!(error, "psk is missing or is not text; put it in quotes");
        }
        assert!(!format!("{:?}", parse("")).contains("hunter2"));
    }
}
