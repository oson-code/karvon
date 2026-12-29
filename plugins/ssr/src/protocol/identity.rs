//! Who the client is, as the `auth_*` protocols tell the server.

use std::cell::Cell;

use aes::Aes128;
use aes::cipher::{BlockCipherEncrypt, KeyInit};
use base64::{Engine as _, engine::general_purpose::STANDARD};

use crate::clock::unix_time;
use crate::{hash, random};

/// The user of a server that has several.
pub struct User {
    pub id: [u8; 4],
    pub key: Vec<u8>,
}

impl User {
    /// Reads `user ID:user password`. Anything else means that the server has one user, who signs
    /// in with the server's own `key` and any ID.
    pub fn from_param(param: &str, key: &[u8], user_key: fn(&[u8]) -> Vec<u8>) -> Self {
        named_user(param).map_or_else(
            || Self {
                id: random::array(),
                key: key.to_vec(),
            },
            |(id, password)| Self {
                id: id.to_le_bytes(),
                key: user_key(password.as_bytes()),
            },
        )
    }
}

/// Splits `user ID:user password`; anything after a second colon does not count.
pub fn named_user(param: &str) -> Option<(u32, &str)> {
    let (id, rest) = param.split_once(':')?;
    let password = rest.split(':').next().filter(|text| !text.is_empty())?;
    Some((id.parse().ok()?, password))
}

/// Numbers one client's connections, so that the server can refuse replayed ones.
#[derive(Default)]
pub struct ConnectionIds {
    last: Cell<Option<([u8; 4], u32)>>,
}

impl ConnectionIds {
    /// Highest number before the client starts again under a new ID.
    const MAX: u32 = 0xff00_0000;

    /// Returns the stamp for a new connection.
    pub fn next(&self) -> Stamp {
        let (client_id, last) = self
            .last
            .get()
            .filter(|(_, number)| *number <= Self::MAX)
            .unwrap_or_else(|| {
                let start = u32::from_le_bytes(random::array()) & 0x00ff_ffff;
                (random::array(), start)
            });
        let connection_id = last + 1;
        self.last.set(Some((client_id, connection_id)));
        Stamp {
            time: unix_time(),
            client_id,
            connection_id,
        }
    }
}

/// Marks one connection as new.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub time: u32,
    pub client_id: [u8; 4],
    pub connection_id: u32,
}

impl Stamp {
    pub fn to_bytes(self) -> [u8; 12] {
        let mut bytes = [0; 12];
        bytes[..4].copy_from_slice(&self.time.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.client_id);
        bytes[8..].copy_from_slice(&self.connection_id.to_le_bytes());
        bytes
    }

    /// Encrypts the stamp and two numbers for the server. `salt` is the name of the protocol.
    pub fn encrypt(self, user_key: &[u8], salt: &str, numbers: [u16; 2]) -> [u8; 16] {
        let mut block = [0; 16];
        block[..12].copy_from_slice(&self.to_bytes());
        block[12..14].copy_from_slice(&numbers[0].to_le_bytes());
        block[14..].copy_from_slice(&numbers[1].to_le_bytes());

        let password = format!("{}{salt}", STANDARD.encode(user_key));
        let key = hash::derive_key(password.as_bytes(), 16);
        let cipher = Aes128::new_from_slice(&key).expect("the key was made with 16 bytes");
        // The protocol asks for CBC with a zero IV, which for one block is the bare cipher.
        cipher.encrypt_block((&mut block).into());
        block
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_named_user() {
        assert_eq!(named_user("12345:secret"), Some((12345, "secret")));
        assert_eq!(named_user("12345:secret:more"), Some((12345, "secret")));
        for other in ["", "32", "a:b", "12345:", "4294967296:x", "https://t.me/x"] {
            assert_eq!(named_user(other), None, "{other}");
        }
    }

    #[test]
    fn signs_in_as_the_server_owner_without_a_named_user() {
        let user = User::from_param("", b"server key", |_| unreachable!());
        assert_eq!(user.key, b"server key");
        let user = User::from_param("258:pw", b"server key", <[u8]>::to_vec);
        assert_eq!((user.id, user.key.as_slice()), ([2, 1, 0, 0], &b"pw"[..]));
    }

    #[test]
    fn counts_connections_under_one_client_id() {
        let ids = ConnectionIds::default();
        let first = ids.next();
        let second = ids.next();
        assert_eq!(first.client_id, second.client_id);
        assert_eq!(second.connection_id, first.connection_id + 1);
        assert!(first.time > 1_600_000_000);
    }

    #[test]
    fn starts_again_before_the_numbers_run_out() {
        let ids = ConnectionIds::default();
        ids.last.set(Some(([1, 2, 3, 4], ConnectionIds::MAX + 1)));
        let next = ids.next();
        assert!(next.connection_id <= 0x0100_0000);
    }
}
