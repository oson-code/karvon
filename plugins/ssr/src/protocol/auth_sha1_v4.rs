//! `auth_sha1_v4`: signs in with HMAC-SHA1 and frames the data with an Adler-32 checksum.
//!
//! The checksums need no key, so this protocol does not stop someone from changing the traffic. It
//! adds nothing to UDP.

use karvon_plugin_kit::Seal;

use super::identity::{ConnectionIds, Stamp};
use super::{Protocol, ProtocolConnection, ProtocolMethod};
use crate::error::OpenError;
use crate::frames::{FrameFormat, FrameReader, append_padding, skip_padding};
use crate::{hash, random};

pub(super) const AUTH_SHA1_V4: ProtocolMethod = ProtocolMethod {
    name: SALT,
    new: |settings| {
        Box::new(AuthSha1V4 {
            key: settings.key.to_vec(),
            ids: ConnectionIds::default(),
        })
    },
};

const SALT: &str = "auth_sha1_v4";
/// Most data in one frame.
const MAX_DATA: usize = 8100;
/// Frames must be shorter than this.
const MAX_FRAME: usize = 8192;
/// Length, checksum of the length, and one byte of padding ahead of the data; checksum after it.
const MIN_FRAME: usize = 9;

struct AuthSha1V4 {
    key: Vec<u8>,
    ids: ConnectionIds,
}

impl Protocol for AuthSha1V4 {
    fn connect(&self, iv: &[u8], request: &[u8]) -> ProtocolConnection {
        let padding = padding(12 + request.len());
        ProtocolConnection {
            first: sign_in(&self.key, iv, self.ids.next(), &padding, request),
            seal: Box::new(Sealer),
            open: Box::new(FrameReader::new(Frames)),
        }
    }

    fn seal_packet(&self, plain: &[u8]) -> Vec<u8> {
        plain.to_vec()
    }

    fn open_packet(&self, packet: &[u8]) -> Result<Vec<u8>, OpenError> {
        Ok(packet.to_vec())
    }
}

/// Builds the first message, which proves that the client knows the password.
fn sign_in(key: &[u8], iv: &[u8], stamp: Stamp, padding: &[u8], request: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    append_padding(&mut body, padding, u16::to_be_bytes);
    body.extend_from_slice(&stamp.to_bytes());
    body.extend_from_slice(request);

    // Length, its checksum, and the signature.
    let length = frame_length(2 + 4 + body.len() + 10);
    let crc = crc32fast::hash(&[&length, SALT.as_bytes(), key].concat());
    let mut message = [&length[..], &crc.to_le_bytes(), &body].concat();
    let signature = hash::hmac_sha1(&[iv, key].concat(), &message);
    message.extend_from_slice(&signature[..10]);
    message
}

struct Sealer;

impl Seal for Sealer {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        for data in plain.chunks(MAX_DATA) {
            append_frame(wire, &padding(data.len()), data);
        }
    }
}

fn append_frame(wire: &mut Vec<u8>, padding: &[u8], data: &[u8]) {
    let start = wire.len();
    wire.extend_from_slice(&[0; 4]);
    append_padding(wire, padding, u16::to_be_bytes);
    wire.extend_from_slice(data);

    let length = frame_length(wire.len() - start + 4);
    wire[start..start + 2].copy_from_slice(&length);
    wire[start + 2..start + 4].copy_from_slice(&length_checksum(length));
    let checksum = adler2::adler32_slice(&wire[start..]);
    wire.extend_from_slice(&checksum.to_le_bytes());
}

fn frame_length(length: usize) -> [u8; 2] {
    u16::try_from(length)
        .expect("frames are shorter than 64 KB")
        .to_be_bytes()
}

fn length_checksum(length: [u8; 2]) -> [u8; 2] {
    (crc32fast::hash(&length) as u16).to_le_bytes()
}

/// Random padding that hides the size of small pieces of data.
fn padding(data_len: usize) -> Vec<u8> {
    let limit = match data_len {
        1201.. => 1,
        401.. => 256,
        _ => 512,
    };
    random::bytes(random::below(limit))
}

struct Frames;

impl FrameFormat for Frames {
    fn read(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<Option<usize>, OpenError> {
        let Some(([a, b, checksum @ ..], _)) = wire.split_first_chunk::<4>() else {
            return Ok(None);
        };
        if *checksum != length_checksum([*a, *b]) {
            return Err(OpenError::WrongChecksum);
        }
        let length = usize::from(u16::from_be_bytes([*a, *b]));
        if !(MIN_FRAME..MAX_FRAME).contains(&length) {
            return Err(OpenError::InvalidLength);
        }
        let Some(frame) = wire.get(..length) else {
            return Ok(None);
        };
        let (signed, checksum) = frame.split_at(length - 4);
        if checksum != adler2::adler32_slice(signed).to_le_bytes() {
            return Err(OpenError::WrongChecksum);
        }
        plain.extend_from_slice(skip_padding(&signed[4..], u16::from_be_bytes)?);
        Ok(Some(length))
    }
}

#[cfg(test)]
mod tests {
    //! The expected bytes were made by the original Python implementation.

    use hex_literal::hex;
    use karvon_plugin_kit::Open;

    use super::*;
    use crate::frames::testing::{assert_opens, assert_rejects_changes};

    /// The key for the password `secret`.
    const KEY: [u8; 32] = hex!("5ebe2294ecd0e0f08eab7690d2a6ee6926ae5cc854e36b6bdfca366848dea6bb");
    const REQUEST: &[u8] = b"\x01\x01\x02\x03\x04\x01\xbb";
    /// An empty frame, and one with 130 bytes of padding.
    const REPLY: &[u8] = &hex!(
        "000ef83f06a0a1a2a3a47604991300a23bd0ff0085a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2"
        "b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9da"
        "dbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102"
        "030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202168656c6c6f2066726f"
        "6d2074686520736572766572335b55e4"
    );
    const STAMP: Stamp = Stamp {
        time: 1_700_000_000,
        client_id: [1, 2, 3, 4],
        connection_id: 0x10,
    };

    fn client_iv() -> [u8; 16] {
        std::array::from_fn(|index| index as u8)
    }

    #[test]
    fn signs_in_like_the_reference() {
        let expected = hex!(
            "0029feedbbcc06a0a1a2a3a400f153650102030410000000010102030401bb4e69af832b41b57347"
            "fd"
        );
        let padding = hex!("a0a1a2a3a4");
        assert_eq!(
            sign_in(&KEY, &client_iv(), STAMP, &padding, REQUEST),
            expected
        );
    }

    #[test]
    fn reads_the_frames_of_the_reference_wherever_they_are_cut() {
        assert_opens(|| FrameReader::new(Frames), REPLY, b"hello from the server");
    }

    #[test]
    fn rejects_changed_frames() {
        assert_rejects_changes(|| FrameReader::new(Frames), REPLY, b"hello from the server");
    }

    #[test]
    fn rejects_lengths_outside_the_limits() {
        for length in [0, 8, 8192, 0xffff] {
            let length = u16::to_be_bytes(length);
            let wire = [length, length_checksum(length)].concat();
            let result = FrameReader::new(Frames).open(&wire, &mut Vec::new());
            assert_eq!(result, Err(OpenError::InvalidLength));
        }
    }

    #[test]
    fn data_survives_a_round_trip() {
        for size in [1, 400, 401, 1201, 8100, 8101, 65_536] {
            let data = random::bytes(size);
            let mut wire = Vec::new();
            Sealer.seal(&data, &mut wire);
            let mut plain = Vec::new();
            FrameReader::new(Frames).open(&wire, &mut plain).unwrap();
            assert_eq!(plain, data, "{size} bytes");
        }
    }
}
