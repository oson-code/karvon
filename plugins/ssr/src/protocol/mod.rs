//! The protocol layer: signs the client in and protects the data against changes.

mod auth_aes128;
mod auth_chain;
mod auth_sha1_v4;
pub(crate) mod identity;
mod origin;

use karvon_plugin_kit::{Open, Seal};

use crate::error::{OpenError, SetupError};

/// What a protocol needs to know about its proxy.
pub struct ProtocolSettings<'a> {
    /// The key made from the server's password.
    pub key: &'a [u8],
    /// The `protocol-param` option: `user ID:user password` on servers with several users.
    pub param: &'a str,
    /// Bytes the obfs layer adds to each packet. The `auth_chain` protocols need the exact value.
    pub obfs_overhead: u16,
}

/// A protocol that can be chosen by name.
struct ProtocolMethod {
    name: &'static str,
    new: fn(&ProtocolSettings) -> Box<dyn Protocol>,
}

const METHODS: &[ProtocolMethod] = &[
    origin::ORIGIN,
    auth_sha1_v4::AUTH_SHA1_V4,
    auth_aes128::AUTH_AES128_MD5,
    auth_aes128::AUTH_AES128_SHA1,
    auth_chain::AUTH_CHAIN_A,
    auth_chain::AUTH_CHAIN_B,
];

/// One proxy's protocol. It lives as long as the proxy, because servers follow a client's
/// connection numbers.
pub trait Protocol {
    /// Starts a connection. `iv` is the one the client's encryption uses, and `request` the
    /// address of the target.
    fn connect(&self, iv: &[u8], request: &[u8]) -> ProtocolConnection;

    /// Returns the protected form of one UDP packet.
    fn seal_packet(&self, plain: &[u8]) -> Vec<u8>;

    /// Checks one UDP packet from the server and returns its content.
    ///
    /// # Errors
    ///
    /// Fails if the packet is not from the server or was changed.
    fn open_packet(&self, packet: &[u8]) -> Result<Vec<u8>, OpenError>;
}

/// The protocol layer of one connection.
pub struct ProtocolConnection {
    /// The request with the sign-in data, which has to be sent first.
    pub first: Vec<u8>,
    pub seal: Box<dyn Seal>,
    pub open: Box<dyn Open<Error = OpenError>>,
}

/// Sets up the protocol called `name`; upper and lower case are the same.
///
/// # Errors
///
/// Fails if there is no such protocol.
pub fn new(name: &str, settings: &ProtocolSettings) -> Result<Box<dyn Protocol>, SetupError> {
    let method = METHODS
        .iter()
        .find(|method| method.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| unknown_method(name))?;
    Ok((method.new)(settings))
}

fn unknown_method(name: &str) -> SetupError {
    let supported: Vec<&str> = METHODS.iter().map(|method| method.name).collect();
    SetupError::UnknownMethod {
        layer: "protocol",
        name: name.into(),
        supported: supported.join(", "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST: &[u8] = b"\x01\x01\x02\x03\x04\x01\xbb";

    fn protocol(name: &str) -> Box<dyn Protocol> {
        let settings = ProtocolSettings {
            key: b"0123456789abcdef",
            param: "",
            obfs_overhead: 0,
        };
        new(name, &settings).unwrap()
    }

    #[test]
    fn names_are_unique_and_found_in_any_case() {
        for (index, method) in METHODS.iter().enumerate() {
            assert!(METHODS[..index].iter().all(|m| m.name != method.name));
            protocol(&method.name.to_ascii_uppercase());
        }
    }

    #[test]
    fn unknown_names_list_what_exists() {
        let settings = ProtocolSettings {
            key: b"",
            param: "",
            obfs_overhead: 0,
        };
        let error = new("auth_chain_z", &settings).err().unwrap().to_string();
        assert!(error.contains("`auth_chain_z`"), "{error}");
        assert!(error.contains("auth_chain_b"), "{error}");
    }

    #[test]
    fn sealing_nothing_sends_nothing() {
        for method in METHODS {
            let mut connection = protocol(method.name).connect(&[1; 16], REQUEST);
            let mut wire = Vec::new();
            connection.seal.seal(b"", &mut wire);
            assert!(wire.is_empty(), "{}", method.name);
        }
    }

    #[test]
    fn random_server_data_never_panics() {
        for method in METHODS {
            let protocol = protocol(method.name);
            for size in (0..600).chain([4000, 9000, 70_000]) {
                let data = crate::random::bytes(size);
                let mut open = protocol.connect(&[1; 16], REQUEST).open;
                // Only the lack of a panic matters.
                let _ = open.open(&data, &mut Vec::new());
                let _ = protocol.open_packet(&data);
            }
        }
    }
}
