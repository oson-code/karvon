//! `random_head`: both sides start with a few random bytes.
//!
//! The server's bytes have neither a length nor an end mark, so the client can only take
//! everything that arrives before it sends its data. If the network splits them, the part that
//! comes too late is read as data and the connection fails. That is how the protocol was designed.

use karvon_plugin_kit::{Open, Plain, Seal};

use super::{Obfs, ObfsConnection, ObfsMethod, ObfsOpen};
use crate::error::OpenError;
use crate::random;

pub(super) const RANDOM_HEAD: ObfsMethod = ObfsMethod {
    name: "random_head",
    overhead: 0,
    new: |_| Ok(Box::new(RandomHead)),
};

/// Fewest random bytes either side sends.
const MIN_HEAD: usize = 4;

struct RandomHead;

impl Obfs for RandomHead {
    fn connect(&self) -> ObfsConnection {
        ObfsConnection {
            hello: head(&random::bytes(MIN_HEAD + random::below(96))),
            answer: Some(Vec::new()),
            seal: Box::new(Unchanged),
            open: Box::new(Reply { received: 0 }),
        }
    }
}

/// Adds the checksum by which the server knows the head: it makes the CRC-32 of the whole
/// `0xffffffff`.
fn head(random: &[u8]) -> Vec<u8> {
    let checksum = !crc32fast::hash(random);
    [random, &checksum.to_le_bytes()].concat()
}

struct Unchanged;

impl Seal for Unchanged {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        Plain.seal(plain, wire);
    }
}

struct Reply {
    /// How much of the server's head has arrived.
    received: usize,
}

impl Open for Reply {
    type Error = OpenError;

    fn open(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<(), OpenError> {
        if self.has_replied() {
            plain.extend_from_slice(wire);
        } else {
            self.received += wire.len();
        }
        Ok(())
    }
}

impl ObfsOpen for Reply {
    fn has_replied(&self) -> bool {
        self.received >= MIN_HEAD
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_recognizes_the_head() {
        for _ in 0..200 {
            let hello = RandomHead.connect().hello;
            assert!((8..=103).contains(&hello.len()), "{}", hello.len());
            assert_eq!(crc32fast::hash(&hello), 0xffff_ffff);
        }
    }

    #[test]
    fn data_waits_for_the_reply_and_then_passes() {
        let mut connection = RandomHead.connect();
        assert_eq!(connection.answer, Some(Vec::new()));
        let mut plain = Vec::new();
        connection.open.open(b"abc", &mut plain).unwrap();
        assert!(!connection.open.has_replied());
        connection.open.open(b"defgh", &mut plain).unwrap();
        assert!(connection.open.has_replied());
        assert!(plain.is_empty());
        connection.open.open(b"data", &mut plain).unwrap();
        assert_eq!(plain, b"data");
    }
}
