//! The three layers put together: one proxy, its connections and its UDP packets.

use std::rc::Rc;

use karvon_plugin_kit::{Open, Seal};

use crate::address::Target;
use crate::cipher::{Cipher, StreamDecryptor, Transform};
use crate::error::{InvalidTargetError, OpenError, SetupError};
use crate::obfs::{Obfs, ObfsMethod, ObfsOpen, ObfsSettings};
use crate::options::Options;
use crate::protocol::{self, Protocol, ProtocolSettings};

/// A configured proxy.
pub struct Outbound {
    packets: PacketCodec,
    obfs: Box<dyn Obfs>,
}

impl Outbound {
    /// Sets the proxy up.
    ///
    /// # Errors
    ///
    /// Fails if a cipher, protocol or obfs is unknown or cannot work with the options.
    pub fn new(options: &Options) -> Result<Self, SetupError> {
        let cipher = Cipher::new(&options.cipher, &options.password)?;
        let obfs = ObfsMethod::find(&options.obfs)?;
        let protocol = protocol::new(
            &options.protocol,
            &ProtocolSettings {
                key: cipher.key(),
                param: &options.protocol_param,
                obfs_overhead: obfs.overhead,
            },
        )?;
        let obfs = obfs.create(&ObfsSettings {
            host: &options.server,
            port: options.port,
            key: cipher.key(),
            iv_len: cipher.iv_len(),
            param: &options.obfs_param,
        })?;
        Ok(Self {
            packets: PacketCodec {
                cipher: Rc::new(cipher),
                protocol: protocol.into(),
            },
            obfs,
        })
    }

    /// Prepares a connection to `target`.
    ///
    /// # Errors
    ///
    /// Fails if the target's name does not fit the protocol.
    pub fn connect(&self, target: &Target) -> Result<Session, InvalidTargetError> {
        let PacketCodec { cipher, protocol } = &self.packets;
        let request = target.to_bytes()?;
        let iv = cipher.random_iv();
        let protocol = protocol.connect(&iv, &request);
        let obfs = self.obfs.connect();
        let mut seal = SessionSeal {
            protocol: protocol.seal,
            cipher: cipher.encryptor(&iv),
            obfs: obfs.seal,
        };

        let (mut hello, mut request) = (obfs.hello, obfs.answer);
        seal.send(iv, &protocol.first, request.as_mut().unwrap_or(&mut hello));
        Ok(Session {
            hello,
            request,
            seal,
            open: SessionOpen {
                obfs: obfs.open,
                cipher: cipher.decryptor(),
                protocol: protocol.open,
            },
        })
    }

    /// Returns what turns UDP packets into their wire form and back.
    pub fn packets(&self) -> PacketCodec {
        self.packets.clone()
    }
}

/// A connection that is ready to start.
pub struct Session {
    /// What to send first. Empty if the obfs needs the client's data to start.
    pub hello: Vec<u8>,
    /// Set if the server has to reply before anything else goes out: then pass its data to `open`
    /// until [`SessionOpen::has_replied`], and send this.
    pub request: Option<Vec<u8>>,
    pub seal: SessionSeal,
    pub open: SessionOpen,
}

/// The client's direction: protocol, then cipher, then obfs.
pub struct SessionSeal {
    protocol: Box<dyn Seal>,
    cipher: Box<dyn Transform>,
    obfs: Box<dyn Seal>,
}

impl SessionSeal {
    /// Encrypts `framed` and appends what the server gets for it to `wire`, after `head`, which is
    /// not encrypted.
    fn send(&mut self, head: Vec<u8>, framed: &[u8], wire: &mut Vec<u8>) {
        let mut sealed = head;
        let start = sealed.len();
        sealed.extend_from_slice(framed);
        // Without a keystream nothing more can be sent. Only chacha20-ietf gets there, after
        // 256 GB, and the server cannot go on at that point either.
        if self.cipher.apply(&mut sealed[start..]).is_ok() {
            self.obfs.seal(&sealed, wire);
        }
    }
}

impl Seal for SessionSeal {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        let mut framed = Vec::with_capacity(plain.len() + 1024);
        self.protocol.seal(plain, &mut framed);
        self.send(Vec::new(), &framed, wire);
    }

    fn finish(&mut self, wire: &mut Vec<u8>) {
        self.obfs.finish(wire);
    }
}

/// The server's direction: obfs, then cipher, then protocol.
pub struct SessionOpen {
    obfs: Box<dyn ObfsOpen>,
    cipher: StreamDecryptor,
    protocol: Box<dyn Open<Error = OpenError>>,
}

impl SessionOpen {
    /// Whether the server has replied to the client's hello.
    pub fn has_replied(&self) -> bool {
        self.obfs.has_replied()
    }
}

impl Open for SessionOpen {
    type Error = OpenError;

    fn open(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<(), OpenError> {
        let mut data = Vec::with_capacity(wire.len());
        let result = self.obfs.open(wire, &mut data);
        self.cipher.open(&mut data)?;
        self.protocol.open(&data, plain)?;
        result
    }
}

/// Turns UDP packets into their wire form and back. Each packet stands on its own.
#[derive(Clone)]
pub struct PacketCodec {
    cipher: Rc<Cipher>,
    protocol: Rc<dyn Protocol>,
}

impl PacketCodec {
    /// Returns the packet that carries `data` to `target`.
    ///
    /// # Errors
    ///
    /// Fails if the target's name does not fit the protocol.
    pub fn seal(&self, target: &Target, data: &[u8]) -> Result<Vec<u8>, InvalidTargetError> {
        let mut plain = target.to_bytes()?;
        plain.extend_from_slice(data);
        Ok(self.cipher.seal_packet(&self.protocol.seal_packet(&plain)))
    }

    /// Reads a packet from the server; returns who sent it and its data.
    ///
    /// # Errors
    ///
    /// Fails if the packet is not from the server or was changed.
    pub fn open(&self, packet: &[u8]) -> Result<(Target, Vec<u8>), OpenError> {
        let plain = self.cipher.open_packet(packet)?;
        let plain = self.protocol.open_packet(&plain)?;
        let (source, data) = Target::split_from(&plain)?;
        Ok((source, data.to_vec()))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const CIPHERS: &[&str] = &["none", "rc4-md5", "aes-256-cfb", "chacha20-ietf"];
    const PROTOCOLS: &[&str] = &[
        "origin",
        "auth_sha1_v4",
        "auth_aes128_md5",
        "auth_aes128_sha1",
        "auth_chain_a",
        "auth_chain_b",
    ];
    const WAITING: &[&str] = &["random_head", "tls1.2_ticket_auth"];
    const AT_ONCE: &[&str] = &[
        "plain",
        "http_simple",
        "http_post",
        "tls1.2_ticket_fastauth",
    ];

    fn outbound(cipher: &str, protocol: &str, obfs: &str) -> Outbound {
        let entry = json!({
            "server": "proxy.example", "port": 8388, "password": "secret",
            "cipher": cipher, "protocol": protocol, "obfs": obfs,
        });
        let options = Options::parse(&entry.to_string()).ok().unwrap();
        Outbound::new(&options).ok().unwrap()
    }

    fn target() -> Target {
        Target {
            host: "target.example".into(),
            port: 443,
        }
    }

    #[test]
    fn every_combination_starts_a_connection() {
        for cipher in CIPHERS {
            for protocol in PROTOCOLS {
                for obfs in AT_ONCE {
                    let outbound = outbound(cipher, protocol, obfs);
                    let session = outbound.connect(&target()).unwrap();
                    assert!(!session.hello.is_empty(), "{cipher} {protocol} {obfs}");
                    assert_eq!(session.request, None);
                }
                for obfs in WAITING {
                    let outbound = outbound(cipher, protocol, obfs);
                    let session = outbound.connect(&target()).unwrap();
                    assert!(!session.hello.is_empty());
                    assert!(!session.open.has_replied(), "{obfs} must wait");
                    assert!(session.request.is_some_and(|request| !request.is_empty()));
                }
            }
        }
    }

    #[test]
    fn the_layers_are_applied_in_order() {
        let outbound = outbound("aes-256-cfb", "origin", "plain");
        let mut session = outbound.connect(&target()).unwrap();
        let mut wire = session.hello;
        session.seal.seal(b"data", &mut wire);

        // Both directions of `origin` over `plain` look the same.
        let mut plain = Vec::new();
        for byte in wire {
            session.open.open(&[byte], &mut plain).unwrap();
        }
        let request = [&target().to_bytes().unwrap()[..], b"data"].concat();
        assert_eq!(plain, request);
    }

    #[test]
    fn connections_do_not_repeat_themselves() {
        for protocol in PROTOCOLS {
            let outbound = outbound("aes-256-cfb", protocol, "plain");
            let first = outbound.connect(&target()).unwrap().hello;
            let second = outbound.connect(&target()).unwrap().hello;
            assert_ne!(first[..16], second[..16], "{protocol}");
        }
    }

    #[test]
    fn a_short_request_waits_for_data_the_http_server_accepts() {
        let outbound = outbound("none", "origin", "http_simple");
        let target = Target {
            host: "1.2.3.4".into(),
            port: 80,
        };
        let mut session = outbound.connect(&target).unwrap();
        assert!(session.hello.is_empty());
        let mut wire = Vec::new();
        session.seal.seal(b"GET / HTTP/1.1", &mut wire);
        assert!(wire.starts_with(b"GET /%01%01%02%03%04%00%50%47%45%54"));
    }

    #[test]
    fn refuses_targets_that_do_not_fit() {
        let outbound = outbound("none", "origin", "plain");
        let target = Target {
            host: "a".repeat(256),
            port: 1,
        };
        assert!(outbound.connect(&target).is_err());
        assert!(outbound.packets().seal(&target, b"").is_err());
    }

    #[test]
    fn packets_survive_a_round_trip() {
        // The other protocols write packets differently in each direction.
        for protocol in ["origin", "auth_sha1_v4"] {
            for cipher in CIPHERS {
                let codec = outbound(cipher, protocol, "tls1.2_ticket_auth").packets();
                let packet = codec.seal(&target(), b"data").unwrap();
                assert_eq!(codec.open(&packet), Ok((target(), b"data".to_vec())));
            }
        }
    }

    #[test]
    fn random_server_data_never_panics() {
        for cipher in CIPHERS {
            for protocol in PROTOCOLS {
                let outbound = outbound(cipher, protocol, "plain");
                for size in 0..200 {
                    let data = crate::random::bytes(size);
                    let mut open = outbound.connect(&target()).unwrap().open;
                    // Only the lack of a panic matters.
                    let _ = open.open(&data, &mut Vec::new());
                    let _ = outbound.packets().open(&data);
                }
            }
        }
    }

    #[test]
    fn says_which_methods_exist() {
        let entry = json!({
            "server": "proxy.example", "port": 8388, "password": "secret",
            "cipher": "aes-256-gcm", "protocol": "origin", "obfs": "plain",
        });
        let options = Options::parse(&entry.to_string()).ok().unwrap();
        let error = Outbound::new(&options).err().unwrap().to_string();
        assert!(
            error.contains("aes-256-gcm") && error.contains("rc4-md5"),
            "{error}"
        );
    }
}
