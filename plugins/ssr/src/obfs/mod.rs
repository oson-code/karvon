//! The obfs layer: makes the encrypted stream look like something else. UDP goes without it.

mod http;
mod plain;
mod random_head;
mod tls_ticket;

use karvon_plugin_kit::{Open, Seal};

use crate::error::{OpenError, SetupError};
use crate::random;

/// Longest host name that `obfs-param` may hold.
const MAX_HOST: usize = 255;
/// Longest reply we accept before the server's data starts.
const MAX_REPLY: usize = 16 * 1024;

/// What an obfs layer needs to know about its proxy.
pub struct ObfsSettings<'a> {
    /// The server's host name or address, which stands in for a missing `param`.
    pub host: &'a str,
    pub port: u16,
    /// The key made from the server's password.
    pub key: &'a [u8],
    pub iv_len: usize,
    /// The `obfs-param` option.
    pub param: &'a str,
}

/// An obfs that can be chosen by name.
pub struct ObfsMethod {
    name: &'static str,
    /// Bytes it adds to each packet, which some protocols have to know.
    pub overhead: u16,
    new: fn(&ObfsSettings) -> Result<Box<dyn Obfs>, SetupError>,
}

const METHODS: &[ObfsMethod] = &[
    plain::PLAIN,
    http::HTTP_SIMPLE,
    http::HTTP_POST,
    random_head::RANDOM_HEAD,
    tls_ticket::TICKET_AUTH,
    tls_ticket::TICKET_FASTAUTH,
];

/// One proxy's obfs.
pub trait Obfs {
    fn connect(&self) -> ObfsConnection;
}

/// The obfs layer of one connection.
pub struct ObfsConnection {
    /// Has to be sent before anything else.
    pub hello: Vec<u8>,
    /// Set if the client's data has to wait for the server's reply to `hello`. Goes out right
    /// after that reply, ahead of the data.
    pub answer: Option<Vec<u8>>,
    pub seal: Box<dyn Seal>,
    pub open: Box<dyn ObfsOpen>,
}

/// Removes the disguise from what the server sends.
pub trait ObfsOpen: Open<Error = OpenError> {
    /// Whether the server has replied to the client's hello.
    fn has_replied(&self) -> bool;
}

impl ObfsMethod {
    /// Finds the obfs called `name`; upper and lower case are the same.
    ///
    /// # Errors
    ///
    /// Fails if there is no such obfs.
    pub fn find(name: &str) -> Result<&'static Self, SetupError> {
        METHODS
            .iter()
            .find(|method| method.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| unknown_method(name))
    }

    /// Sets the obfs up for one proxy.
    ///
    /// # Errors
    ///
    /// Fails if `settings` do not work with this obfs.
    pub fn create(&self, settings: &ObfsSettings) -> Result<Box<dyn Obfs>, SetupError> {
        (self.new)(settings)
    }
}

fn unknown_method(name: &str) -> SetupError {
    let supported: Vec<&str> = METHODS.iter().map(|method| method.name).collect();
    SetupError::UnknownMethod {
        layer: "obfs",
        name: name.into(),
        supported: supported.join(", "),
    }
}

/// The host names a connection may claim to go to.
struct Hosts(Vec<String>);

impl Hosts {
    /// Reads a list separated by commas.
    fn new(list: &str) -> Result<Self, SetupError> {
        let hosts: Vec<String> = list.split(',').map(str::to_owned).collect();
        if hosts.iter().any(|host| host.len() > MAX_HOST) {
            return Err(SetupError::HostTooLong(MAX_HOST));
        }
        Ok(Self(hosts))
    }

    fn pick(&self) -> &str {
        random::pick(&self.0).map_or("", String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn settings(param: &str) -> ObfsSettings<'_> {
        ObfsSettings {
            host: "proxy.example",
            port: 8388,
            key: b"0123456789abcdef",
            iv_len: 16,
            param,
        }
    }

    #[test]
    fn names_are_unique_and_found_in_any_case() {
        for (index, method) in METHODS.iter().enumerate() {
            assert!(METHODS[..index].iter().all(|m| m.name != method.name));
            let found = ObfsMethod::find(&method.name.to_ascii_uppercase()).unwrap();
            assert_eq!(found.name, method.name);
        }
        let error = ObfsMethod::find("simple_obfs_http").err().unwrap();
        assert!(error.to_string().contains("tls1.2_ticket_auth"), "{error}");
    }

    #[test]
    fn sealing_nothing_sends_nothing() {
        for method in METHODS {
            let mut connection = method.create(&settings("")).unwrap().connect();
            let mut wire = Vec::new();
            connection.seal.seal(b"", &mut wire);
            assert!(wire.is_empty(), "{}", method.name);
        }
    }

    #[test]
    fn random_server_data_never_panics() {
        for method in METHODS {
            let obfs = method.create(&settings("")).unwrap();
            for size in (0..200).chain([20_000, 70_000]) {
                // Only the lack of a panic matters.
                let _ = obfs
                    .connect()
                    .open
                    .open(&random::bytes(size), &mut Vec::new());
            }
        }
    }

    #[test]
    fn refuses_host_names_that_do_not_fit() {
        let long = format!("a.example,{}", "a".repeat(256));
        for name in ["http_simple", "http_post", "tls1.2_ticket_auth"] {
            let result = ObfsMethod::find(name).unwrap().create(&settings(&long));
            assert_eq!(result.err(), Some(SetupError::HostTooLong(255)), "{name}");
        }
    }
}
