//! The TLS disguise: the first bytes travel in the session ticket of a ClientHello, and the first
//! answer follows a ServerHello as if it were its encrypted end. Everything after that is wrapped
//! into records of application data.

use std::time::{SystemTime, UNIX_EPOCH};

use karvon_plugin_kit::{Open, Seal};

use super::ObfsError;
use crate::cipher::{SetupError, random};

/// The most TLS allows in one record.
const MAX_RECORD: usize = 16 * 1024;
const RECORD_HEADER_SIZE: usize = 5;

const CHANGE_CIPHER_SPEC: u8 = 0x14;
const HANDSHAKE: u8 = 0x16;
const APPLICATION_DATA: u8 = 0x17;

const CLIENT_HELLO: u8 = 1;
const VERSION_1_0: [u8; 2] = [3, 1];
const VERSION_1_2: [u8; 2] = [3, 3];

const EXTENSION_SERVER_NAME: u16 = 0;
const EXTENSION_SESSION_TICKET: u16 = 0x23;

/// The rest of what simple-obfs offers. A server ignores it, but it has to look the same.
const CIPHER_SUITES: [u8; 56] = [
    0xc0, 0x2c, 0xc0, 0x30, 0x00, 0x9f, 0xcc, 0xa9, 0xcc, 0xa8, 0xcc, 0xaa, 0xc0, 0x2b, 0xc0, 0x2f,
    0x00, 0x9e, 0xc0, 0x24, 0xc0, 0x28, 0x00, 0x6b, 0xc0, 0x23, 0xc0, 0x27, 0x00, 0x67, 0xc0, 0x0a,
    0xc0, 0x14, 0x00, 0x39, 0xc0, 0x09, 0xc0, 0x13, 0x00, 0x33, 0x00, 0x9d, 0x00, 0x9c, 0x00, 0x3d,
    0x00, 0x3c, 0x00, 0x35, 0x00, 0x2f, 0x00, 0xff,
];
const NO_COMPRESSION: [u8; 2] = [1, 0];
#[rustfmt::skip]
const LAST_EXTENSIONS: [u8; 66] = [
    // Point formats
    0x00, 0x0b, 0x00, 0x04, 0x03, 0x01, 0x00, 0x02,
    // Groups
    0x00, 0x0a, 0x00, 0x0a, 0x00, 0x08, 0x00, 0x1d, 0x00, 0x17, 0x00, 0x19, 0x00, 0x18,
    // Signature algorithms
    0x00, 0x0d, 0x00, 0x20, 0x00, 0x1e, 0x06, 0x01, 0x06, 0x02, 0x06, 0x03, 0x05, 0x01, 0x05, 0x02,
    0x05, 0x03, 0x04, 0x01, 0x04, 0x02, 0x04, 0x03, 0x03, 0x01, 0x03, 0x02, 0x03, 0x03, 0x02, 0x01,
    0x02, 0x02, 0x02, 0x03,
    // Encrypt then MAC, and extended master secret
    0x00, 0x16, 0x00, 0x00, 0x00, 0x17, 0x00, 0x00,
];

#[derive(Debug)]
pub struct TlsWriter {
    /// Taken when it is sent.
    hello: Option<ClientHello>,
}

impl TlsWriter {
    pub fn new(host: &str) -> Result<Self, SetupError> {
        Ok(Self {
            hello: Some(ClientHello {
                host: host.to_owned(),
                random: random()?,
                session_id: random()?,
            }),
        })
    }
}

impl Seal for TlsWriter {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        for data in plain.chunks(MAX_RECORD) {
            match self.hello.take() {
                Some(hello) => hello.write(data, unix_time(), wire),
                None => {
                    wire.push(APPLICATION_DATA);
                    wire.extend_from_slice(&VERSION_1_2);
                    push_prefixed(wire, |wire| wire.extend_from_slice(data));
                }
            }
        }
    }
}

#[derive(Debug)]
struct ClientHello {
    host: String,
    random: [u8; 28],
    session_id: [u8; 32],
}

impl ClientHello {
    fn write(&self, ticket: &[u8], time: u32, wire: &mut Vec<u8>) {
        wire.push(HANDSHAKE);
        wire.extend_from_slice(&VERSION_1_0);
        push_prefixed(wire, |wire| {
            // The length has 3 bytes here, of which the first stays 0.
            wire.extend_from_slice(&[CLIENT_HELLO, 0]);
            push_prefixed(wire, |wire| self.write_body(ticket, time, wire));
        });
    }

    fn write_body(&self, ticket: &[u8], time: u32, wire: &mut Vec<u8>) {
        wire.extend_from_slice(&VERSION_1_2);
        wire.extend_from_slice(&time.to_be_bytes());
        wire.extend_from_slice(&self.random);
        wire.push(32); // Length of the session ID.
        wire.extend_from_slice(&self.session_id);
        push_prefixed(wire, |wire| wire.extend_from_slice(&CIPHER_SUITES));
        wire.extend_from_slice(&NO_COMPRESSION);
        push_prefixed(wire, |wire| {
            wire.extend_from_slice(&EXTENSION_SESSION_TICKET.to_be_bytes());
            push_prefixed(wire, |wire| wire.extend_from_slice(ticket));
            wire.extend_from_slice(&EXTENSION_SERVER_NAME.to_be_bytes());
            push_prefixed(wire, |wire| {
                push_prefixed(wire, |wire| {
                    wire.push(0); // A host name.
                    push_prefixed(wire, |wire| wire.extend_from_slice(self.host.as_bytes()));
                });
            });
            wire.extend_from_slice(&LAST_EXTENSIONS);
        });
    }
}

/// Appends what `write` appends, with its length in 2 bytes before it.
fn push_prefixed(wire: &mut Vec<u8>, write: impl FnOnce(&mut Vec<u8>)) {
    let start = wire.len();
    wire.extend_from_slice(&[0; 2]);
    write(wire);
    let length = u16::try_from(wire.len() - start - 2)
        .expect("a record holds at most 16 KiB of data, a host name and fixed fields");
    wire[start..start + 2].copy_from_slice(&length.to_be_bytes());
}

/// A wrong clock does no harm: servers do not look at the time.
fn unix_time() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| time.as_secs().try_into().ok())
        .unwrap_or_default()
}

/// What the server's next record has to be.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Expected {
    #[default]
    ServerHello,
    ChangeCipherSpec,
    Data,
}

#[derive(Debug, Default)]
pub struct TlsReader {
    expected: Expected,
    /// The start of a record header whose end has not arrived yet.
    partial_header: Vec<u8>,
    /// How much of the current record is still to come.
    left: usize,
    /// Whether the current record carries data.
    has_data: bool,
}

impl Open for TlsReader {
    type Error = ObfsError;

    fn open(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<(), ObfsError> {
        let mut rest = wire;
        while !rest.is_empty() {
            let missing = match self.left {
                0 => RECORD_HEADER_SIZE - self.partial_header.len(),
                left => left,
            };
            let (part, after) = rest.split_at(missing.min(rest.len()));
            rest = after;
            if self.left > 0 {
                self.left -= part.len();
                if self.has_data {
                    plain.extend_from_slice(part);
                }
                continue;
            }
            self.partial_header.extend_from_slice(part);
            if let &[kind, major, _, high, low] = self.partial_header.as_slice() {
                self.start_record(kind, major)?;
                self.left = usize::from(u16::from_be_bytes([high, low]));
                self.partial_header.clear();
            }
        }
        Ok(())
    }
}

impl TlsReader {
    fn start_record(&mut self, kind: u8, major: u8) -> Result<(), ObfsError> {
        if major != VERSION_1_2[0] {
            return Err(ObfsError::NotTls);
        }
        self.has_data = self.expected == Expected::Data;
        self.expected = match (self.expected, kind) {
            (Expected::ServerHello, HANDSHAKE) => Expected::ChangeCipherSpec,
            (Expected::ChangeCipherSpec, CHANGE_CIPHER_SPEC)
            // The first data pretends to be the end of the handshake.
            | (Expected::Data, HANDSHAKE | APPLICATION_DATA) => Expected::Data,
            _ => return Err(ObfsError::NotTls),
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_the_first_bytes_in_the_session_ticket() {
        let hello = ClientHello {
            host: "bing.com".into(),
            random: [0xaa; 28],
            session_id: [0xbb; 32],
        };
        let mut wire = Vec::new();
        hello.write(b"first", 0x0102_0304, &mut wire);

        // Lengths and offsets as in simple-obfs: 212, 208 and 79 bytes besides ticket and host.
        let variable = b"first".len() + b"bing.com".len();
        let length =
            |offset: usize| usize::from(u16::from_be_bytes([wire[offset], wire[offset + 1]]));
        assert_eq!(wire[..3], [0x16, 3, 1]);
        assert_eq!(length(3), 212 + variable);
        assert_eq!(wire.len(), 5 + 212 + variable);
        assert_eq!(wire[5..7], [1, 0]);
        assert_eq!(length(7), 208 + variable);
        assert_eq!(wire[9..15], [3, 3, 1, 2, 3, 4]);
        assert_eq!(length(136), 79 + variable);
        assert_eq!(wire[138..147], *b"\x00\x23\x00\x05first");
        assert_eq!(
            wire[147..164],
            *b"\x00\x00\x00\x0d\x00\x0b\x00\x00\x08bing.com"
        );
    }

    #[test]
    fn wraps_later_bytes_into_records() {
        let mut writer = TlsWriter::new("bing.com").unwrap();
        writer.seal(b"first", &mut Vec::new());
        let mut wire = Vec::new();
        writer.seal(&[7; MAX_RECORD + 1], &mut wire);
        assert_eq!(wire[..5], [0x17, 3, 3, 0x40, 0]);
        assert_eq!(wire[5 + MAX_RECORD..], [0x17, 3, 3, 0, 1, 7]);
    }

    fn server_reply() -> Vec<u8> {
        let mut reply = vec![0x16, 3, 1, 0, 91];
        reply.extend([2; 91]);
        reply.extend([0x14, 3, 3, 0, 1, 1]);
        reply.extend(b"\x16\x03\x03\x00\x05first\x17\x03\x03\x00\x00\x17\x03\x03\x00\x04more");
        reply
    }

    #[test]
    fn reads_the_answer_cut_at_every_byte() {
        let reply = server_reply();
        for cut in 0..=reply.len() {
            let mut reader = TlsReader::default();
            let mut plain = Vec::new();
            reader.open(&reply[..cut], &mut plain).unwrap();
            reader.open(&reply[cut..], &mut plain).unwrap();
            assert_eq!(plain, b"firstmore", "cut at {cut}");
        }
    }

    #[test]
    fn refuses_answers_that_are_not_the_disguise() {
        let mut out_of_order = server_reply();
        out_of_order.drain(..96);
        for wire in [
            &b"HTTP/1.1 400 Bad Request\r\n\r\n"[..],
            b"\x15\x03\x03\x00\x02\x02\x28", // A real TLS server reports an error.
            &out_of_order,
        ] {
            let mut plain = Vec::new();
            assert_eq!(
                TlsReader::default().open(wire, &mut plain),
                Err(ObfsError::NotTls)
            );
            assert!(plain.is_empty());
        }
    }
}
