//! `auth_aes128_md5` and `auth_aes128_sha1`: sign in with an encrypted stamp and protect each
//! frame with a numbered HMAC. The two differ only in the hash.

use std::rc::Rc;

use karvon_plugin_kit::Seal;

use super::identity::{ConnectionIds, Stamp, User};
use super::{Protocol, ProtocolConnection, ProtocolMethod, ProtocolSettings};
use crate::error::OpenError;
use crate::frames::{FrameFormat, FrameReader, append_padding, skip_padding};
use crate::{hash, random};

pub(super) const AUTH_AES128_MD5: ProtocolMethod = ProtocolMethod {
    name: MD5.name,
    new: |settings| Box::new(AuthAes128::new(&MD5, settings)),
};

pub(super) const AUTH_AES128_SHA1: ProtocolMethod = ProtocolMethod {
    name: SHA1.name,
    new: |settings| Box::new(AuthAes128::new(&SHA1, settings)),
};

/// The hash that tells the two protocols apart.
struct Flavor {
    /// The protocol's name, which is also its salt.
    name: &'static str,
    mac: fn(key: &[u8], data: &[u8]) -> Vec<u8>,
    user_key: fn(password: &[u8]) -> Vec<u8>,
}

static MD5: Flavor = Flavor {
    name: "auth_aes128_md5",
    mac: |key, data| hash::hmac_md5(key, data).to_vec(),
    user_key: |password| hash::md5(&[password]).to_vec(),
};

static SHA1: Flavor = Flavor {
    name: "auth_aes128_sha1",
    mac: |key, data| hash::hmac_sha1(key, data).to_vec(),
    user_key: |password| hash::sha1(password).to_vec(),
};

/// Bytes a frame adds to its data at least: length, its MAC, one byte of padding, MAC.
const OVERHEAD: usize = 9;
/// Most data in one frame.
const MAX_DATA: usize = 8100;
/// Frames must be shorter than this.
const MAX_FRAME: usize = 8192;
/// Length of the MAC at the end of frames and packets.
const MAC_LEN: usize = 4;
/// Data in a full TCP segment, which padding tries to fill.
const SEGMENT: usize = 1460;
/// How much the server's reference implementation reads at once; more means a bulk transfer.
const BULK_READ: usize = 32 * 1024;

struct AuthAes128 {
    flavor: &'static Flavor,
    key: Vec<u8>,
    user_id: [u8; 4],
    user_key: Rc<[u8]>,
    /// Reads at least this long are bulk data, whose size needs no hiding.
    bulk: usize,
    ids: ConnectionIds,
}

impl AuthAes128 {
    fn new(flavor: &'static Flavor, settings: &ProtocolSettings) -> Self {
        let user = User::from_param(settings.param, settings.key, flavor.user_key);
        Self {
            flavor,
            key: settings.key.to_vec(),
            user_id: user.id,
            user_key: user.key.into(),
            bulk: BULK_READ - OVERHEAD - usize::from(settings.obfs_overhead),
            ids: ConnectionIds::default(),
        }
    }

    /// Builds the first message, which proves that the client knows the password.
    fn sign_in(&self, iv: &[u8], check: u8, stamp: Stamp, padding: &[u8], data: &[u8]) -> Vec<u8> {
        let mac = self.flavor.mac;
        let mac_key = [iv, &self.key].concat();
        let length = 1 + 6 + 4 + 16 + 4 + padding.len() + data.len() + MAC_LEN;
        let numbers = [length, padding.len()]
            .map(|number| u16::try_from(number).expect("the request is short"));

        let mut message = vec![check];
        message.extend_from_slice(&mac(&mac_key, &[check])[..6]);
        message.extend_from_slice(&self.user_id);
        message.extend_from_slice(&stamp.encrypt(&self.user_key, self.flavor.name, numbers));
        let signature = mac(&mac_key, &message[7..]);
        message.extend_from_slice(&signature[..4]);
        message.extend_from_slice(padding);
        message.extend_from_slice(data);
        let signature = mac(&self.user_key, &message);
        message.extend_from_slice(&signature[..MAC_LEN]);
        message
    }

    fn numbering(&self) -> Numbering {
        Numbering {
            flavor: self.flavor,
            user_key: self.user_key.clone(),
            next: 1,
        }
    }
}

impl Protocol for AuthAes128 {
    fn connect(&self, iv: &[u8], request: &[u8]) -> ProtocolConnection {
        let limit = if request.len() > 400 { 512 } else { 1024 };
        let padding = random::bytes(random::below(limit));
        let [check] = random::array();
        ProtocolConnection {
            first: self.sign_in(iv, check, self.ids.next(), &padding, request),
            seal: Box::new(Sealer {
                numbering: self.numbering(),
                bulk: self.bulk,
            }),
            open: Box::new(FrameReader::new(Frames(self.numbering()))),
        }
    }

    fn seal_packet(&self, plain: &[u8]) -> Vec<u8> {
        let mut packet = [plain, &self.user_id].concat();
        let mac = (self.flavor.mac)(&self.user_key, &packet);
        packet.extend_from_slice(&mac[..MAC_LEN]);
        packet
    }

    fn open_packet(&self, packet: &[u8]) -> Result<Vec<u8>, OpenError> {
        let (plain, mac) = packet
            .split_last_chunk::<MAC_LEN>()
            .ok_or(OpenError::PacketTooShort)?;
        // Servers sign packets with their own key, whoever the user is.
        if !(self.flavor.mac)(&self.key, plain).starts_with(mac) {
            return Err(OpenError::WrongChecksum);
        }
        Ok(plain.to_vec())
    }
}

/// Counts the frames of one direction, so that none can be repeated or left out.
struct Numbering {
    flavor: &'static Flavor,
    user_key: Rc<[u8]>,
    next: u32,
}

impl Numbering {
    /// The key for the MACs of the next frame.
    fn key(&self) -> Vec<u8> {
        [&self.user_key[..], &self.next.to_le_bytes()].concat()
    }

    fn advance(&mut self) {
        self.next = self.next.wrapping_add(1);
    }
}

struct Sealer {
    numbering: Numbering,
    bulk: usize,
}

impl Sealer {
    fn append_frame(&mut self, wire: &mut Vec<u8>, padding: &[u8], data: &[u8]) {
        let mac = self.numbering.flavor.mac;
        let key = self.numbering.key();
        self.numbering.advance();

        let start = wire.len();
        wire.extend_from_slice(&[0; 4]);
        append_padding(wire, padding, u16::to_le_bytes);
        wire.extend_from_slice(data);

        let length = u16::try_from(wire.len() - start + MAC_LEN)
            .expect("frames are shorter than 64 KB")
            .to_le_bytes();
        wire[start..start + 2].copy_from_slice(&length);
        wire[start + 2..start + 4].copy_from_slice(&mac(&key, &length)[..2]);
        let signature = mac(&key, &wire[start..]);
        wire.extend_from_slice(&signature[..MAC_LEN]);
    }
}

impl Seal for Sealer {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        for data in plain.chunks(MAX_DATA) {
            let padding = if plain.len() >= self.bulk {
                Vec::new()
            } else {
                random::bytes(padding_len(data.len()))
            };
            self.append_frame(wire, &padding, data);
        }
    }
}

/// Picks a padding length that mostly fills up the last TCP segment.
fn padding_len(data_len: usize) -> usize {
    let used = data_len + OVERHEAD;
    if used >= 2 * SEGMENT {
        random::below(32)
    } else if used > SEGMENT {
        falling(2 * SEGMENT - used)
    } else if data_len > 900 {
        random::below((SEGMENT - used) as u16)
    } else {
        falling(SEGMENT - used)
    }
}

/// Returns a number below `limit`; small ones are more likely.
fn falling(limit: usize) -> usize {
    /// How strongly small numbers are preferred: 0 would be not at all.
    const SLOPE: f64 = -0.3;
    let a = 1.0 - SLOPE;
    let share = ((a * a + 4.0 * SLOPE * random::fraction()).sqrt() - a) / (2.0 * SLOPE);
    (share * limit as f64) as usize
}

struct Frames(Numbering);

impl FrameFormat for Frames {
    fn read(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<Option<usize>, OpenError> {
        let Some(([a, b, checksum @ ..], _)) = wire.split_first_chunk::<4>() else {
            return Ok(None);
        };
        let mac = self.0.flavor.mac;
        let key = self.0.key();
        if !mac(&key, &[*a, *b]).starts_with(checksum) {
            return Err(OpenError::WrongChecksum);
        }
        let length = usize::from(u16::from_le_bytes([*a, *b]));
        if !(OVERHEAD..MAX_FRAME).contains(&length) {
            return Err(OpenError::InvalidLength);
        }
        let Some(frame) = wire.get(..length) else {
            return Ok(None);
        };
        let (signed, checksum) = frame.split_at(length - MAC_LEN);
        if !mac(&key, signed).starts_with(checksum) {
            return Err(OpenError::WrongChecksum);
        }
        plain.extend_from_slice(skip_padding(&signed[4..], u16::from_le_bytes)?);
        self.0.advance();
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
    const DATA: &[u8] = b"hello from the server";

    struct Vector {
        flavor: &'static Flavor,
        sign_in: [u8; 47],
        /// An empty frame, and one with [`DATA`] behind long padding.
        reply: &'static [u8],
        /// [`REQUEST`] and `ping`.
        packet: [u8; 19],
        /// [`REQUEST`] and `pong`.
        packet_reply: [u8; 15],
    }

    const MD5: Vector = Vector {
        flavor: &super::MD5,
        sign_in: hex!(
            "a002eda030e85fd204000003cae92a31c12acec924be19d34dbeb90dfe3c82a0a1a2a3a401010203"
            "0401bb0b437ea8"
        ),
        reply: &hex!(
            "0e0097cc06a0a1a2a3a4fecaea68b0007653ff9300a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2"
            "b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9da"
            "dbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102"
            "030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a"
            "2b2c2d2e2f68656c6c6f2066726f6d20746865207365727665722ec18c26"
        ),
        packet: hex!("010102030401bb70696e67d2040000d7075d0f"),
        packet_reply: hex!("010102030401bb706f6e67552335d4"),
    };

    const SHA1: Vector = Vector {
        flavor: &super::SHA1,
        sign_in: hex!(
            "a04d9f71f4595ad2040000a8ca8c63927b79bb17b12264005e6030195ce891a0a1a2a3a401010203"
            "0401bbd8dd8b86"
        ),
        reply: &hex!(
            "0e005cf506a0a1a2a3a4dc9a752db0004b86ff9300a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2"
            "b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9da"
            "dbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102"
            "030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a"
            "2b2c2d2e2f68656c6c6f2066726f6d207468652073657276657205059c53"
        ),
        packet: hex!("010102030401bb70696e67d2040000c2da220a"),
        packet_reply: hex!("010102030401bb706f6e67435bddd1"),
    };

    const STAMP: Stamp = Stamp {
        time: 1_700_000_000,
        client_id: [1, 2, 3, 4],
        connection_id: 0x10,
    };

    fn client_iv() -> [u8; 16] {
        std::array::from_fn(|index| index as u8)
    }

    /// The protocol for user 1234 with the password `userpass`.
    fn protocol(vector: &Vector) -> AuthAes128 {
        let settings = ProtocolSettings {
            key: &KEY,
            param: "1234:userpass",
            obfs_overhead: 0,
        };
        AuthAes128::new(vector.flavor, &settings)
    }

    #[test]
    fn signs_in_like_the_reference() {
        for vector in [MD5, SHA1] {
            let padding = hex!("a0a1a2a3a4");
            let message = protocol(&vector).sign_in(&client_iv(), 0xa0, STAMP, &padding, REQUEST);
            assert_eq!(message, vector.sign_in, "{}", vector.flavor.name);
        }
    }

    #[test]
    fn reads_the_frames_of_the_reference_wherever_they_are_cut() {
        for vector in [MD5, SHA1] {
            let protocol = protocol(&vector);
            let new = || FrameReader::new(Frames(protocol.numbering()));
            assert_opens(new, vector.reply, DATA);
            assert_rejects_changes(new, vector.reply, DATA);
        }
    }

    #[test]
    fn rejects_repeated_frames() {
        let protocol = protocol(&MD5);
        let first = usize::from(MD5.reply[0]);
        let repeated = [&MD5.reply[..first], &MD5.reply[..first]].concat();
        let result = FrameReader::new(Frames(protocol.numbering())).open(&repeated, &mut vec![]);
        assert_eq!(result, Err(OpenError::WrongChecksum));
    }

    #[test]
    fn rejects_lengths_outside_the_limits() {
        let numbering = protocol(&MD5).numbering();
        for length in [0, 8, 8192, 0xffff] {
            let length = u16::to_le_bytes(length);
            let mac = hash::hmac_md5(&numbering.key(), &length);
            let wire = [&length[..], &mac[..2]].concat();
            let mut frames = FrameReader::new(Frames(protocol(&MD5).numbering()));
            let result = frames.open(&wire, &mut Vec::new());
            assert_eq!(result, Err(OpenError::InvalidLength));
        }
    }

    #[test]
    fn packets_match_the_reference() {
        for vector in [MD5, SHA1] {
            let protocol = protocol(&vector);
            let packet = protocol.seal_packet(&[REQUEST, b"ping"].concat());
            assert_eq!(packet, vector.packet, "{}", vector.flavor.name);
            let reply = protocol.open_packet(&vector.packet_reply).unwrap();
            assert_eq!(reply, [REQUEST, b"pong"].concat());
        }
    }

    #[test]
    fn rejects_changed_and_short_packets() {
        let protocol = protocol(&SHA1);
        for at in 0..SHA1.packet_reply.len() {
            let mut packet = SHA1.packet_reply;
            packet[at] ^= 1;
            assert_eq!(protocol.open_packet(&packet), Err(OpenError::WrongChecksum));
            assert!(protocol.open_packet(&SHA1.packet_reply[..at]).is_err());
        }
    }

    #[test]
    fn data_survives_a_round_trip() {
        let protocol = protocol(&MD5);
        for size in [
            1, 900, 901, 1451, 1452, 2911, 2912, 8101, 32_758, 32_759, 65_536,
        ] {
            let data = random::bytes(size);
            let connection = protocol.connect(&client_iv(), REQUEST);
            let (mut seal, mut open) = (connection.seal, connection.open);
            let (mut wire, mut plain) = (Vec::new(), Vec::new());
            seal.seal(&data, &mut wire);
            open.open(&wire, &mut plain).unwrap();
            assert_eq!(plain, data, "{size} bytes");
        }
    }

    #[test]
    fn padding_stays_within_its_segment() {
        for data_len in 1..=MAX_DATA {
            let used = data_len + OVERHEAD + padding_len(data_len);
            let limit = (data_len + OVERHEAD).next_multiple_of(SEGMENT);
            assert!(
                used <= limit.max(data_len + OVERHEAD + 31),
                "{data_len} bytes grew to {used}"
            );
        }
    }
}
