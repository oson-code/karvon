//! The "simple-obfs" disguises: the connection starts like a WebSocket or a TLS session.
//!
//! They only fool simple filters and protect nothing; the encryption is Snell's own.

mod http;
mod tls;

use karvon_plugin_kit::{Open, Plain, Seal};
use thiserror::Error;

use crate::cipher::SetupError;
use http::{HttpReader, HttpWriter};
use tls::{TlsReader, TlsWriter};

/// Longest host name in DNS.
const MAX_HOST: usize = 253;

/// What the connection pretends to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Obfs {
    /// Nothing: Snell's bytes are sent as they are.
    None,
    /// A WebSocket opened at `host`.
    Http { host: HostName, port: u16 },
    /// A TLS session with `host`.
    Tls { host: HostName },
}

/// A host name that is safe to put into a header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostName(String);

/// A host name that cannot be used for a disguise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the obfs host must be a plain host name of at most {MAX_HOST} characters")]
pub struct HostNameError;

impl TryFrom<String> for HostName {
    type Error = HostNameError;

    fn try_from(name: String) -> Result<Self, HostNameError> {
        let is_plain = name.bytes().all(|byte| byte.is_ascii_graphic());
        if name.is_empty() || name.len() > MAX_HOST || !is_plain {
            return Err(HostNameError);
        }
        Ok(Self(name))
    }
}

/// Why the server's side of the disguise is not valid.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ObfsError {
    #[error("the server did not accept the HTTP disguise: {0}")]
    NotUpgraded(String),
    #[error("the server's HTTP header is too long")]
    HeaderTooLong,
    #[error("the server did not answer with the TLS disguise")]
    NotTls,
}

impl Obfs {
    /// Prepares both directions of a new connection.
    ///
    /// # Errors
    ///
    /// Fails if the system has no random numbers.
    pub fn start(&self) -> Result<(ObfsWriter, ObfsReader), SetupError> {
        Ok(match self {
            Self::None => (ObfsWriter::Plain(Plain), ObfsReader::Plain(Plain)),
            Self::Http { host, port } => (
                ObfsWriter::Http(HttpWriter::new(&host.0, *port)?),
                ObfsReader::Http(HttpReader::default()),
            ),
            Self::Tls { host } => (
                ObfsWriter::Tls(TlsWriter::new(&host.0)?),
                ObfsReader::Tls(TlsReader::default()),
            ),
        })
    }
}

/// Puts the disguise on.
#[derive(Debug)]
pub enum ObfsWriter {
    Plain(Plain),
    Http(HttpWriter),
    Tls(TlsWriter),
}

impl Seal for ObfsWriter {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        match self {
            Self::Plain(plain_writer) => plain_writer.seal(plain, wire),
            Self::Http(http) => http.seal(plain, wire),
            Self::Tls(tls) => tls.seal(plain, wire),
        }
    }
}

/// Takes the disguise off.
#[derive(Debug)]
pub enum ObfsReader {
    Plain(Plain),
    Http(HttpReader),
    Tls(TlsReader),
}

impl Open for ObfsReader {
    type Error = ObfsError;

    fn open(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<(), ObfsError> {
        match self {
            Self::Plain(plain_reader) => plain_reader
                .open(wire, plain)
                .map_err(|never| match never {}),
            Self::Http(http) => http.open(wire, plain),
            Self::Tls(tls) => tls.open(wire, plain),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_hosts_that_would_break_the_header() {
        for host in [
            "",
            "a b",
            "a\r\nEvil: 1",
            "b\u{fc}cher.de",
            &"a".repeat(254),
        ] {
            assert_eq!(HostName::try_from(host.to_owned()), Err(HostNameError));
        }
        assert!(HostName::try_from("bing.com".to_owned()).is_ok());
    }
}
