//! `tls1.2_ticket_auth` and `tls1.2_ticket_fastauth`: look like a TLS 1.2 session that is resumed
//! with a ticket. The handshake messages carry signatures made with the server's password; the
//! stream then travels in application data records.
//!
//! `ticket_auth` sends no data before the server has answered. `ticket_fastauth` saves that round
//! trip by sending the whole of its handshake, and the data, at once.

use karvon_plugin_kit::{Open, Seal};

use super::{Hosts, MAX_REPLY, Obfs, ObfsConnection, ObfsMethod, ObfsOpen, ObfsSettings};
use crate::clock::unix_time;
use crate::error::{OpenError, SetupError};
use crate::frames::{FrameFormat, FrameReader};
use crate::{hash, random};

pub(super) const TICKET_AUTH: ObfsMethod = ObfsMethod {
    name: "tls1.2_ticket_auth",
    overhead: RECORD_HEADER as u16,
    new: |settings| TlsTicket::boxed(settings, Start::AfterReply),
};

pub(super) const TICKET_FASTAUTH: ObfsMethod = ObfsMethod {
    name: "tls1.2_ticket_fastauth",
    overhead: RECORD_HEADER as u16,
    new: |settings| TlsTicket::boxed(settings, Start::AtOnce),
};

/// When the client's data may go out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    AfterReply,
    AtOnce,
}

const VERSION: [u8; 2] = [3, 3];
const CHANGE_CIPHER_SPEC: u8 = 0x14;
const HANDSHAKE: u8 = 0x16;
const APPLICATION_DATA: u8 = 0x17;
/// Type, version and length ahead of each record.
const RECORD_HEADER: usize = 5;
/// Length of the signatures inside the handshake.
const SIGNATURE: usize = 10;

struct TlsTicket {
    start: Start,
    hosts: Hosts,
    signer: Signer,
}

/// Signs and checks handshake messages.
#[derive(Clone)]
struct Signer {
    /// The client's TLS session ID. It stays the same, as if one session were resumed over and
    /// over.
    session_id: [u8; 32],
    /// The server's key followed by the session ID.
    key: Vec<u8>,
}

impl Signer {
    fn new(key: &[u8], session_id: [u8; 32]) -> Self {
        Self {
            session_id,
            key: [key, &session_id].concat(),
        }
    }

    fn sign(&self, data: &[u8]) -> [u8; SIGNATURE] {
        let mut signature = [0; SIGNATURE];
        signature.copy_from_slice(&hash::hmac_sha1(&self.key, data)[..SIGNATURE]);
        signature
    }

    /// Checks data that ends with its own signature.
    fn check(&self, signed: &[u8]) -> Result<(), OpenError> {
        match signed.split_last_chunk() {
            Some((data, signature)) if self.sign(data) == *signature => Ok(()),
            _ => Err(OpenError::WrongSignature),
        }
    }
}

impl TlsTicket {
    fn boxed(settings: &ObfsSettings, start: Start) -> Result<Box<dyn Obfs>, SetupError> {
        let list = if settings.param.is_empty() {
            settings.host
        } else {
            settings.param
        };
        // Browsers send no name for an IP address.
        let is_address = list.ends_with(|c: char| c.is_ascii_digit());
        Ok(Box::new(Self {
            start,
            hosts: Hosts::new(if is_address { "" } else { list })?,
            signer: Signer::new(settings.key, random::array()),
        }))
    }
}

impl Obfs for TlsTicket {
    fn connect(&self) -> ObfsConnection {
        /// The ticket is a multiple of this long.
        const TICKET_BLOCK: usize = 16;
        let ticket = random::bytes(TICKET_BLOCK * (8 + random::below(17)));
        let hello = client_hello(
            &self.signer,
            unix_time(),
            random::array(),
            self.hosts.pick(),
            &ticket,
        );
        let finished = finished(&self.signer, random::array());
        let (hello, answer) = match self.start {
            Start::AfterReply => (hello, Some(finished)),
            Start::AtOnce => ([hello, finished].concat(), None),
        };
        ObfsConnection {
            hello,
            answer,
            seal: Box::new(Records),
            open: Box::new(Reply::Handshake {
                signer: self.signer.clone(),
                received: Vec::new(),
            }),
        }
    }
}

fn client_hello(
    signer: &Signer,
    time: u32,
    random: [u8; 18],
    host: &str,
    ticket: &[u8],
) -> Vec<u8> {
    const CIPHER_SUITES: &[u8] = &[
        0x00, 0x1c, 0xc0, 0x2b, 0xc0, 0x2f, 0xcc, 0xa9, 0xcc, 0xa8, 0xcc, 0x14, 0xcc, 0x13, 0xc0,
        0x0a, 0xc0, 0x14, 0xc0, 0x09, 0xc0, 0x13, 0x00, 0x9c, 0x00, 0x35, 0x00, 0x2f, 0x00, 0x0a,
    ];
    const COMPRESSION: &[u8] = &[1, 0];
    const RENEGOTIATION: &[u8] = &[0xff, 0x01, 0x00, 0x01, 0x00];
    const SERVER_NAME: [u8; 2] = [0x00, 0x00];
    const EXTENDED_MASTER_SECRET: &[u8] = &[0x00, 0x17, 0x00, 0x00];
    const SESSION_TICKET: [u8; 2] = [0x00, 0x23];
    const SIGNATURE_ALGORITHMS: &[u8] = &[
        0x00, 0x0d, 0x00, 0x16, 0x00, 0x14, 0x06, 0x01, 0x06, 0x03, 0x05, 0x01, 0x05, 0x03, 0x04,
        0x01, 0x04, 0x03, 0x03, 0x01, 0x03, 0x03, 0x02, 0x01, 0x02, 0x03,
    ];
    const STATUS_REQUEST: &[u8] = &[0x00, 0x05, 0x00, 0x05, 0x01, 0x00, 0x00, 0x00, 0x00];
    const CERTIFICATE_TIMESTAMP: &[u8] = &[0x00, 0x12, 0x00, 0x00];
    const CHANNEL_ID: &[u8] = &[0x75, 0x50, 0x00, 0x00];
    const POINT_FORMATS: &[u8] = &[0x00, 0x0b, 0x00, 0x02, 0x01, 0x00];
    const CURVES: &[u8] = &[0x00, 0x0a, 0x00, 0x06, 0x00, 0x04, 0x00, 0x17, 0x00, 0x18];

    let name = [&[0][..], &with_length(host.as_bytes())].concat();
    let extensions = [
        RENEGOTIATION,
        &SERVER_NAME,
        &with_length(&with_length(&name)),
        EXTENDED_MASTER_SECRET,
        &SESSION_TICKET,
        &with_length(ticket),
        SIGNATURE_ALGORITHMS,
        STATUS_REQUEST,
        CERTIFICATE_TIMESTAMP,
        CHANNEL_ID,
        POINT_FORMATS,
        CURVES,
    ]
    .concat();

    let stamp = [&time.to_be_bytes()[..], &random].concat();
    let body = [
        &VERSION[..],
        &stamp,
        &signer.sign(&stamp),
        &[32],
        &signer.session_id,
        CIPHER_SUITES,
        COMPRESSION,
        &with_length(&extensions),
    ]
    .concat();
    let message = [&[1, 0][..], &with_length(&body)].concat();
    [&[HANDSHAKE, 3, 1][..], &with_length(&message)].concat()
}

/// The client's last handshake messages. They do not depend on the server's reply.
fn finished(signer: &Signer, random: [u8; 22]) -> Vec<u8> {
    let mut messages = Vec::new();
    append_record(&mut messages, CHANGE_CIPHER_SPEC, &[1]);
    messages.extend_from_slice(&[HANDSHAKE, 3, 3, 0, 32]);
    messages.extend_from_slice(&random);
    let signature = signer.sign(&messages);
    messages.extend_from_slice(&signature);
    messages
}

fn append_record(wire: &mut Vec<u8>, kind: u8, content: &[u8]) {
    wire.push(kind);
    wire.extend_from_slice(&VERSION);
    wire.extend_from_slice(&with_length(content));
}

fn with_length(content: &[u8]) -> Vec<u8> {
    let length = u16::try_from(content.len()).expect("handshakes and records are shorter");
    [&length.to_be_bytes()[..], content].concat()
}

/// The client's direction: application data records of varying size.
struct Records;

impl Seal for Records {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        /// Data up to this long goes into one record.
        const MAX_WHOLE: usize = 2048;
        let mut rest = plain;
        while !rest.is_empty() {
            let size = if rest.len() > MAX_WHOLE {
                rest.len().min(100 + random::below(4096))
            } else {
                rest.len()
            };
            let (record, others) = rest.split_at(size);
            append_record(wire, APPLICATION_DATA, record);
            rest = others;
        }
    }
}

/// The server's direction.
enum Reply {
    /// What has arrived of the server's handshake.
    Handshake {
        signer: Signer,
        received: Vec<u8>,
    },
    Data(FrameReader<ApplicationData>),
}

impl Open for Reply {
    type Error = OpenError;

    fn open(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<(), OpenError> {
        let (signer, received) = match self {
            Self::Data(records) => return records.open(wire, plain),
            Self::Handshake { signer, received } => (signer, received),
        };
        received.extend_from_slice(wire);
        let Some(length) = handshake_len(received)? else {
            return if received.len() > MAX_REPLY {
                Err(OpenError::ReplyTooLong(MAX_REPLY))
            } else {
                Ok(())
            };
        };
        let (handshake, data) = received.split_at(length);
        check_handshake(signer, handshake)?;
        let mut records = FrameReader::new(ApplicationData);
        let result = records.open(data, plain);
        *self = Self::Data(records);
        result
    }
}

impl ObfsOpen for Reply {
    fn has_replied(&self) -> bool {
        matches!(self, Self::Data(_))
    }
}

/// Returns how long the server's handshake is: up to the first handshake message after the change
/// to encrypted ones. `None` means that its end has not arrived.
fn handshake_len(received: &[u8]) -> Result<Option<usize>, OpenError> {
    let mut encrypted = false;
    let mut rest = received;
    while let Some((record, others)) = split_record(rest)? {
        rest = others;
        match record.kind {
            HANDSHAKE if encrypted => return Ok(Some(received.len() - rest.len())),
            HANDSHAKE => {}
            CHANGE_CIPHER_SPEC if record.content == [1] => encrypted = true,
            _ => return Err(OpenError::UnexpectedReply),
        }
    }
    Ok(None)
}

/// Checks both signatures of the server's handshake: the one in its hello and the one over
/// everything.
fn check_handshake(signer: &Signer, handshake: &[u8]) -> Result<(), OpenError> {
    /// Where the server's random value starts: after the record header, the message's type and
    /// length, and the version.
    const RANDOM: usize = RECORD_HEADER + 4 + 2;
    let random = handshake
        .get(RANDOM..RANDOM + 32)
        .ok_or(OpenError::UnexpectedReply)?;
    signer.check(random)?;
    signer.check(handshake)
}

struct Record<'a> {
    kind: u8,
    content: &'a [u8],
}

/// Splits the first record off what follows it. `None` means that its end has not arrived.
fn split_record(wire: &[u8]) -> Result<Option<(Record<'_>, &[u8])>, OpenError> {
    // An answer that is not TLS at all, such as an error page, is noticed at once.
    if wire
        .iter()
        .skip(1)
        .zip(VERSION)
        .any(|(byte, version)| *byte != version)
        || wire
            .first()
            .is_some_and(|kind| !(CHANGE_CIPHER_SPEC..=APPLICATION_DATA).contains(kind))
    {
        return Err(OpenError::UnexpectedReply);
    }
    let Some(([kind, _, _, length @ ..], rest)) = wire.split_first_chunk::<RECORD_HEADER>() else {
        return Ok(None);
    };
    let length = usize::from(u16::from_be_bytes(*length));
    Ok(rest.split_at_checked(length).map(|(content, others)| {
        let record = Record {
            kind: *kind,
            content,
        };
        (record, others)
    }))
}

struct ApplicationData;

impl FrameFormat for ApplicationData {
    fn read(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<Option<usize>, OpenError> {
        match split_record(wire)? {
            Some((record, _)) if record.kind == APPLICATION_DATA => {
                plain.extend_from_slice(record.content);
                Ok(Some(RECORD_HEADER + record.content.len()))
            }
            Some(_) => Err(OpenError::UnexpectedReply),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    //! The expected bytes were made by the original Python implementation.

    use hex_literal::hex;

    use super::super::tests::settings;
    use super::*;
    use crate::frames::testing::{assert_opens, assert_rejects_changes};

    const TIME: u32 = 1_700_000_000;
    const DATA: &[u8] = b"hello from the server";
    /// The server's handshake with a new ticket, and one record with [`DATA`].
    const REPLY: &[u8] = &hex!(
        "16030300510200004d03036553f100a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b14b1c694e3f5aa7"
        "68fecc20000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1fc02f0000"
        "05ff01000100160303004404000040a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8"
        "b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedf14"
        "03030001011603030020a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5cb2cc0c73ff7ed68"
        "8bb8170303001568656c6c6f2066726f6d2074686520736572766572"
    );
    const REPLY_WITHOUT_TICKET: &[u8] = &hex!(
        "16030300510200004d03036553f100a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b14b1c694e3f5aa7"
        "68fecc20000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1fc02f0000"
        "05ff010001001403030001011603030028a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6"
        "b7b8b9babbbcbd2fad4a04b90ac3c17c2d"
    );

    fn signer() -> Signer {
        let key = hex!("5ebe2294ecd0e0f08eab7690d2a6ee6926ae5cc854e36b6bdfca366848dea6bb");
        Signer::new(&key, counting(0))
    }

    /// Returns bytes that count up from `first`.
    fn counting<const N: usize>(first: u8) -> [u8; N] {
        std::array::from_fn(|index| first + index as u8)
    }

    fn reply() -> Reply {
        Reply::Handshake {
            signer: signer(),
            received: Vec::new(),
        }
    }

    #[test]
    fn writes_the_same_handshake_as_the_reference() {
        let ticket: [u8; 128] = counting(0);
        let hello = client_hello(&signer(), TIME, counting(0xa0), "cdn.example", &ticket);
        let expected = hex!(
            "16030101450100014103036553f100a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b14b1c694e3f5aa7"
            "68fecc20000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f001cc02b"
            "c02fcca9cca8cc14cc13c00ac014c009c013009c0035002f000a010000dcff010001000000001000"
            "0e00000b63646e2e6578616d706c650017000000230080000102030405060708090a0b0c0d0e0f10"
            "1112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738"
            "393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f60"
            "6162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f000d00160014060106"
            "03050105030401040303010303020102030005000501000000000012000075500000000b00020100"
            "000a0006000400170018"
        );
        assert_eq!(hello, expected);

        let expected = hex!(
            "1403030001011603030020a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5cb52766309fa77"
            "384d3b"
        );
        assert_eq!(finished(&signer(), counting(0xa0)), expected);
    }

    #[test]
    fn reads_the_reply_of_the_reference_wherever_it_is_cut() {
        assert_opens(reply, REPLY, DATA);
        let mut wire = REPLY_WITHOUT_TICKET.to_vec();
        append_record(&mut wire, APPLICATION_DATA, DATA);
        assert_opens(reply, &wire, DATA);
    }

    #[test]
    fn knows_when_the_server_has_replied() {
        let handshake = REPLY.len() - RECORD_HEADER - DATA.len();
        let mut open = reply();
        open.open(&REPLY[..handshake - 1], &mut Vec::new()).unwrap();
        assert!(!open.has_replied());
        open.open(&REPLY[handshake - 1..handshake], &mut Vec::new())
            .unwrap();
        assert!(open.has_replied());
    }

    #[test]
    fn rejects_a_changed_handshake() {
        assert_rejects_changes(reply, REPLY_WITHOUT_TICKET, b"never");
        for at in 0..REPLY_WITHOUT_TICKET.len() {
            let mut wire = REPLY_WITHOUT_TICKET.to_vec();
            wire[at] ^= 1;
            let mut open = reply();
            let _ = open.open(&wire, &mut Vec::new());
            assert!(!open.has_replied(), "a change to byte {at} went unnoticed");
        }
    }

    #[test]
    fn rejects_a_server_with_another_password() {
        let mut open = Reply::Handshake {
            signer: Signer::new(b"another key", counting(0)),
            received: Vec::new(),
        };
        let result = open.open(REPLY, &mut Vec::new());
        assert_eq!(result, Err(OpenError::WrongSignature));
    }

    #[test]
    fn rejects_replies_that_are_not_tls_or_do_not_end() {
        let result = reply().open(b"HTTP/1.1 400 Bad Request\r\n", &mut Vec::new());
        assert_eq!(result, Err(OpenError::UnexpectedReply));
        let mut endless = Vec::new();
        append_record(&mut endless, HANDSHAKE, &vec![0; MAX_REPLY]);
        let result = reply().open(&endless, &mut Vec::new());
        assert_eq!(result, Err(OpenError::ReplyTooLong(MAX_REPLY)));
    }

    #[test]
    fn data_survives_a_round_trip_in_records() {
        for size in [1, 2048, 2049, 70_000] {
            let data = random::bytes(size);
            let mut wire = Vec::new();
            Records.seal(&data, &mut wire);
            let mut plain = Vec::new();
            FrameReader::new(ApplicationData)
                .open(&wire, &mut plain)
                .unwrap();
            assert_eq!(plain, data, "{size} bytes");
        }
    }

    #[test]
    fn only_fastauth_sends_everything_at_once() {
        let connect = |method: &ObfsMethod| method.create(&settings("")).unwrap().connect();
        let waiting = connect(&TICKET_AUTH);
        assert_eq!(waiting.answer.map(|answer| answer.len()), Some(43));
        let at_once = connect(&TICKET_FASTAUTH);
        assert_eq!(at_once.answer, None);
        assert_eq!(
            at_once.hello[at_once.hello.len() - 43..][..6],
            [20, 3, 3, 0, 1, 1]
        );
    }

    #[test]
    fn names_the_host_from_the_options_but_never_an_address() {
        let hello = |param| {
            let obfs = TICKET_AUTH.create(&settings(param)).unwrap();
            String::from_utf8_lossy(&obfs.connect().hello).into_owned()
        };
        assert!(hello("").contains("proxy.example"));
        assert!(hello("cdn.example").contains("cdn.example"));
        assert!(!hello("192.0.2.1").contains("192.0.2.1"));
    }
}
