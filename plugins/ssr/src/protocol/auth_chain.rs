//! `auth_chain_a` and `auth_chain_b`: add RC4 encryption and padding whose size both sides work
//! out from the hash of the frame before, so that nothing on the wire tells it apart from data.
//! The two differ only in the sizes of the padding.

use std::rc::Rc;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use karvon_plugin_kit::Seal;
use rc4::{Rc4, StreamCipher};

use super::identity::{ConnectionIds, Stamp, User};
use super::{Protocol, ProtocolConnection, ProtocolMethod, ProtocolSettings};
use crate::error::OpenError;
use crate::frames::{FrameFormat, FrameReader};
use crate::hash::{self, MD5_LEN};
use crate::{cipher, random};

pub(super) const AUTH_CHAIN_A: ProtocolMethod = ProtocolMethod {
    name: "auth_chain_a",
    new: |settings| Box::new(AuthChain::new("auth_chain_a", settings, Rc::new(SizesA))),
};

pub(super) const AUTH_CHAIN_B: ProtocolMethod = ProtocolMethod {
    name: "auth_chain_b",
    new: |settings| {
        let sizes = SizesB::new(settings.key, overhead(settings));
        Box::new(AuthChain::new("auth_chain_b", settings, Rc::new(sizes)))
    },
};

/// Most data in one frame.
const MAX_DATA: usize = 2800;
/// Data and padding of a frame must be shorter than this.
const MAX_BODY: usize = 4096;
/// The length ahead of the data and the checksum after it.
const FRAME_ENDS: usize = 2;
/// Length of the sign-in message without the request.
const SIGN_IN_LEN: usize = 36;

/// Bytes the protocol and obfs layers add to a frame, as the server counts them.
fn overhead(settings: &ProtocolSettings) -> u16 {
    4 + settings.obfs_overhead
}

struct AuthChain {
    /// The protocol's name, which is also its salt.
    name: &'static str,
    key: Vec<u8>,
    user: User,
    overhead: u16,
    sizes: Rc<dyn PaddingSizes>,
    ids: ConnectionIds,
}

impl AuthChain {
    fn new(name: &'static str, settings: &ProtocolSettings, sizes: Rc<dyn PaddingSizes>) -> Self {
        Self {
            name,
            key: settings.key.to_vec(),
            user: User::from_param(settings.param, settings.key, <[u8]>::to_vec),
            overhead: overhead(settings),
            sizes,
            ids: ConnectionIds::default(),
        }
    }

    /// Builds the message that proves that the client knows the password, and the starting points
    /// for both directions.
    fn sign_in(&self, iv: &[u8], check: [u8; 4], stamp: Stamp) -> ([u8; SIGN_IN_LEN], Chains) {
        let client_hash = hash::hmac_md5(&[iv, &self.key].concat(), &check);
        let stamp = stamp.encrypt(&self.user.key, self.name, [self.overhead, 0]);

        let mut message = [0; SIGN_IN_LEN];
        message[..4].copy_from_slice(&check);
        message[4..12].copy_from_slice(&client_hash[..8]);
        message[12..16].copy_from_slice(&masked(self.user.id, &client_hash[8..12]));
        message[16..32].copy_from_slice(&stamp);
        let server_hash = hash::hmac_md5(&self.user.key, &message[12..32]);
        message[32..].copy_from_slice(&server_hash[..4]);

        let chain = |hash| Chain {
            user_key: self.user.key.clone(),
            sizes: self.sizes.clone(),
            rc4: self.rc4(&client_hash),
            hash,
            number: 1,
        };
        let chains = Chains {
            client: chain(client_hash),
            server: chain(server_hash),
        };
        (message, chains)
    }

    /// Returns the cipher for data that `hash` belongs to.
    fn rc4(&self, hash: &[u8; MD5_LEN]) -> Rc4 {
        let password = format!(
            "{}{}",
            STANDARD.encode(&self.user.key),
            STANDARD.encode(hash)
        );
        let key = hash::derive_key(password.as_bytes(), MD5_LEN);
        let key = key
            .first_chunk()
            .expect("the key was made with this length");
        cipher::rc4(key)
    }
}

impl Protocol for AuthChain {
    fn connect(&self, iv: &[u8], request: &[u8]) -> ProtocolConnection {
        let (message, chains) = self.sign_in(iv, random::array(), self.ids.next());
        let mut first = message.to_vec();
        let mut seal = Sealer(chains.client);
        seal.append_frame(&mut first, request);
        ProtocolConnection {
            first,
            seal: Box::new(seal),
            open: Box::new(FrameReader::new(Frames(chains.server))),
        }
    }

    fn seal_packet(&self, plain: &[u8]) -> Vec<u8> {
        let salt: [u8; 3] = random::array();
        let hash = hash::hmac_md5(&self.key, &salt);

        let mut packet = plain.to_vec();
        self.rc4(&hash).apply_keystream(&mut packet);
        packet.extend_from_slice(&random::bytes(packet_padding_len(&hash)));
        packet.extend_from_slice(&salt);
        packet.extend_from_slice(&masked(self.user.id, &hash[..4]));
        packet.push(hash::hmac_md5(&self.user.key, &packet)[0]);
        packet
    }

    fn open_packet(&self, packet: &[u8]) -> Result<Vec<u8>, OpenError> {
        let (checksum, signed) = packet.split_last().ok_or(OpenError::PacketTooShort)?;
        let (body, salt) = signed
            .split_last_chunk::<7>()
            .ok_or(OpenError::PacketTooShort)?;
        if hash::hmac_md5(&self.user.key, signed)[0] != *checksum {
            return Err(OpenError::WrongChecksum);
        }
        let hash = hash::hmac_md5(&self.key, salt);
        let mut plain = body
            .len()
            .checked_sub(packet_padding_len(&hash))
            .and_then(|length| body.get(..length))
            .ok_or(OpenError::InvalidPadding)?
            .to_vec();
        self.rc4(&hash).apply_keystream(&mut plain);
        Ok(plain)
    }
}

/// Hides the user's ID behind four bytes of a hash.
fn masked(id: [u8; 4], mask: &[u8]) -> [u8; 4] {
    let mut masked = id;
    for (byte, mask) in masked.iter_mut().zip(mask) {
        *byte ^= mask;
    }
    masked
}

fn packet_padding_len(hash: &[u8; MD5_LEN]) -> usize {
    (XorShift128Plus::new(hash).next() % 127) as usize
}

struct Chains {
    client: Chain,
    server: Chain,
}

/// One direction of a connection, where each frame depends on the one before.
struct Chain {
    user_key: Vec<u8>,
    sizes: Rc<dyn PaddingSizes>,
    rc4: Rc4,
    /// Hash of the last frame.
    hash: [u8; MD5_LEN],
    /// Number of the next frame.
    number: u32,
}

/// The padding of one frame.
struct Padding {
    len: usize,
    /// How much of it comes before the data.
    before: usize,
}

impl Chain {
    fn padding(&self, data_len: u16) -> Padding {
        /// A prime from the reference implementation.
        const SPREAD: u64 = 8_589_934_609;
        let mut random = XorShift128Plus::with_length(&self.hash, data_len);
        let len = self.sizes.next(usize::from(data_len), &mut random);
        let before = if data_len > 0 && len > 0 {
            (random.next() % SPREAD % len as u64) as usize
        } else {
            0
        };
        Padding { len, before }
    }

    /// Hides or reveals the length of a frame's data.
    fn mask_length(&self, length: u16) -> u16 {
        length ^ u16::from_le_bytes([self.hash[14], self.hash[15]])
    }

    fn frame_hash(&self, frame: &[u8]) -> [u8; MD5_LEN] {
        let key = [&self.user_key[..], &self.number.to_le_bytes()].concat();
        hash::hmac_md5(&key, frame)
    }

    fn advance(&mut self, hash: [u8; MD5_LEN]) {
        self.hash = hash;
        self.number = self.number.wrapping_add(1);
    }
}

struct Sealer(Chain);

impl Sealer {
    fn append_frame(&mut self, wire: &mut Vec<u8>, data: &[u8]) {
        let chain = &mut self.0;
        let data_len = u16::try_from(data.len()).expect("frames are shorter than 64 KB");
        let padding = chain.padding(data_len);

        let start = wire.len();
        wire.extend_from_slice(&chain.mask_length(data_len).to_le_bytes());
        wire.extend_from_slice(&random::bytes(padding.before));
        let data_start = wire.len();
        wire.extend_from_slice(data);
        chain.rc4.apply_keystream(&mut wire[data_start..]);
        wire.extend_from_slice(&random::bytes(padding.len - padding.before));

        let hash = chain.frame_hash(&wire[start..]);
        wire.extend_from_slice(&hash[..FRAME_ENDS]);
        chain.advance(hash);
    }
}

impl Seal for Sealer {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        for data in plain.chunks(MAX_DATA) {
            self.append_frame(wire, data);
        }
    }
}

struct Frames(Chain);

impl FrameFormat for Frames {
    fn read(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<Option<usize>, OpenError> {
        let chain = &mut self.0;
        let Some(length) = wire.first_chunk::<FRAME_ENDS>() else {
            return Ok(None);
        };
        let data_len = chain.mask_length(u16::from_le_bytes(*length));
        let padding = chain.padding(data_len);
        let data_len = usize::from(data_len);
        let body = data_len + padding.len;
        if body >= MAX_BODY {
            // The length is not protected on its own, so a wrong password shows up here first.
            return Err(OpenError::InvalidLength);
        }
        let length = FRAME_ENDS + body + FRAME_ENDS;
        let Some((signed, checksum)) = wire
            .get(..length)
            .and_then(|frame| frame.split_last_chunk::<FRAME_ENDS>())
        else {
            return Ok(None);
        };
        let hash = chain.frame_hash(signed);
        if !hash.starts_with(checksum) {
            return Err(OpenError::WrongChecksum);
        }

        let data_start = FRAME_ENDS + padding.before;
        let mut data = signed
            .get(data_start..data_start + data_len)
            .ok_or(OpenError::InvalidPadding)?
            .to_vec();
        chain.rc4.apply_keystream(&mut data);
        // The first frame starts with the server's TCP segment size, which is of no use here.
        let skipped = if chain.number == 1 { 2 } else { 0 };
        plain.extend_from_slice(data.get(skipped..).ok_or(OpenError::InvalidLength)?);
        chain.advance(hash);
        Ok(Some(length))
    }
}

/// Picks the size of a frame's padding. Both sides must come to the same result.
trait PaddingSizes {
    fn next(&self, data_len: usize, random: &mut XorShift128Plus) -> usize;
}

struct SizesA;

impl PaddingSizes for SizesA {
    fn next(&self, data_len: usize, random: &mut XorShift128Plus) -> usize {
        match data_len {
            1441.. => 0,
            _ => by_data_len(data_len, random),
        }
    }
}

/// Smaller data gets more padding.
fn by_data_len(data_len: usize, random: &mut XorShift128Plus) -> usize {
    let limit = match data_len {
        1301.. => 31,
        901.. => 127,
        401.. => 521,
        _ => 1021,
    };
    (random.next() % limit) as usize
}

/// Fills frames up to one of the sizes that belong to the server's password.
struct SizesB {
    overhead: usize,
    first: Vec<usize>,
    second: Vec<usize>,
}

impl SizesB {
    fn new(key: &[u8], overhead: u16) -> Self {
        let mut random = XorShift128Plus::new(key);
        let mut sizes = |spread: u64, least: u64| {
            let count = random.next() % spread + least;
            let mut sizes: Vec<usize> = (0..count)
                .map(|_| (random.next() % 2340 % 2040 % 1440) as usize)
                .collect();
            sizes.sort_unstable();
            sizes
        };
        Self {
            overhead: usize::from(overhead),
            first: sizes(8, 4),
            second: sizes(16, 8),
        }
    }
}

impl PaddingSizes for SizesB {
    fn next(&self, data_len: usize, random: &mut XorShift128Plus) -> usize {
        if data_len >= 1440 {
            return 0;
        }
        let used = data_len + self.overhead;
        let mut pick = |sizes: &[usize]| {
            let fitting = sizes.partition_point(|size| *size < used);
            fitting + (random.next() % sizes.len() as u64) as usize
        };

        if let Some(size) = self.first.get(pick(&self.first)) {
            return size - used;
        }
        let at = pick(&self.second);
        if let Some(size) = self.second.get(at) {
            return size - used;
        }
        let fitting = self.second.partition_point(|size| *size < used);
        if at < fitting + self.second.len() - 1 {
            return 0;
        }
        by_data_len(data_len, random)
    }
}

/// The generator both sides use to agree on padding. It keeps nothing secret.
struct XorShift128Plus(u64, u64);

impl XorShift128Plus {
    /// Starts from up to 16 bytes of `seed`.
    fn new(seed: &[u8]) -> Self {
        let mut state = [0; 16];
        for (byte, seed) in state.iter_mut().zip(seed) {
            *byte = *seed;
        }
        let state = u128::from_le_bytes(state);
        Self(state as u64, (state >> 64) as u64)
    }

    /// Starts from a frame's hash and the length of the next frame's data.
    fn with_length(hash: &[u8; MD5_LEN], length: u16) -> Self {
        let mut seed = *hash;
        seed[..2].copy_from_slice(&length.to_le_bytes());
        let mut random = Self::new(&seed);
        for _ in 0..4 {
            random.next();
        }
        random
    }

    fn next(&mut self) -> u64 {
        let Self(mut x, y) = *self;
        x ^= x << 23;
        x ^= y ^ (x >> 17) ^ (y >> 26);
        *self = Self(y, x);
        x.wrapping_add(y)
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
    const DATA: &[u8] = b"hello from the serverbye";

    struct Vector {
        name: &'static str,
        param: &'static str,
        check: [u8; 4],
        sign_in: [u8; SIGN_IN_LEN],
        /// Three frames: only the segment size, `hello from the server`, and `bye`.
        reply: &'static [u8],
        /// [`REQUEST`] and `pong`.
        packet_reply: [u8; 23],
    }

    const A: Vector = Vector {
        name: "auth_chain_a",
        param: "1234:userpass",
        check: hex!("a0000ecb"),
        sign_in: hex!("a0000ecbf89f934edb22aa244fa2e1b73ed652eaabdb1cdc0abd553fd49817f1a5322191"),
        reply: &hex!(
            "c3aca08d55a1a29757e9e7a0a1a2a3a4a5a65432be3aa94bd3a2c1d3403e4e29394f2c4d2fcdf2a7"
            "a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecf"
            "d0d1d2d3d4d5d6d7d8d9da55764158a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2e6d10ab3b4b5"
            "b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6bdb4"
        ),
        packet_reply: hex!("3431623f61bd646bd8e252a0000ecb000000000000018a"),
    };

    const B: Vector = Vector {
        name: "auth_chain_b",
        param: "",
        check: hex!("a000000b"),
        sign_in: hex!("a000000b4711894a4500a89f3472829f30a9fbbeda62a8ce3401baf0505bc9956ff44353"),
        reply: &hex!(
            "db72a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5"
            "c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebeced"
            "eeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c0d0e0f101112131415"
            "161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d"
            "3e3f404142434445464748494a4b4c4d4e4f505152535455565758595af46d5b5c5d5e5f60616263"
            "6465666768696a1939e880a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbc"
            "bdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4"
            "e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff000102030405060708090a0b0c"
            "0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f3031323334"
            "35363738393a3b3c3d3e3f404142434444012dd443e4c9aad6f5fdc68db6bdc257b591807e454647"
            "48494a4b4c4d4e4f505152535455565724d313eca0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3"
            "b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2087f39d3d4d5d6d7d8"
            "d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff00"
            "0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728"
            "292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f50"
            "5152535455565758595a5b5c5d5e5f60616263646566676869af3a"
        ),
        packet_reply: hex!("79393b67cdd7f6bda8ea0aa0004e1f00000000000001ff"),
    };

    const STAMP: Stamp = Stamp {
        time: 1_700_000_000,
        client_id: [1, 2, 3, 4],
        connection_id: 0x10,
    };

    fn client_iv() -> [u8; 16] {
        std::array::from_fn(|index| index as u8)
    }

    fn protocol(vector: &Vector) -> AuthChain {
        let settings = ProtocolSettings {
            key: &KEY,
            param: vector.param,
            obfs_overhead: 0,
        };
        let sizes: Rc<dyn PaddingSizes> = match vector.name {
            "auth_chain_a" => Rc::new(SizesA),
            _ => Rc::new(SizesB::new(&KEY, overhead(&settings))),
        };
        AuthChain::new(vector.name, &settings, sizes)
    }

    fn sign_in(vector: &Vector) -> ([u8; SIGN_IN_LEN], Chains) {
        protocol(vector).sign_in(&client_iv(), vector.check, STAMP)
    }

    #[test]
    fn signs_in_like_the_reference() {
        assert_eq!(sign_in(&A).0, A.sign_in);
        // Without a named user, the user's ID is random and changes what follows it.
        let (message, _) = sign_in(&B);
        assert_eq!(message[..12], B.sign_in[..12]);
        assert_eq!(message[16..32], B.sign_in[16..32]);
    }

    /// Reads what the reference sent after [`Vector::sign_in`].
    fn server_chain(vector: &Vector) -> Chain {
        let (_, mut chains) = sign_in(vector);
        chains.server.hash = hash::hmac_md5(&protocol(vector).user.key, &vector.sign_in[12..32]);
        chains.server
    }

    fn reader(vector: &Vector) -> FrameReader<Frames> {
        FrameReader::new(Frames(server_chain(vector)))
    }

    #[test]
    fn reads_the_frames_of_the_reference_wherever_they_are_cut() {
        for vector in [A, B] {
            assert_opens(|| reader(&vector), vector.reply, DATA);
        }
    }

    #[test]
    fn rejects_changed_frames() {
        for vector in [A, B] {
            assert_rejects_changes(|| reader(&vector), vector.reply, DATA);
        }
    }

    #[test]
    fn rejects_lengths_outside_the_limits() {
        for length in [4096_u16, 0xffff] {
            let wire = server_chain(&A).mask_length(length).to_le_bytes();
            let result = reader(&A).open(&wire, &mut Vec::new());
            assert_eq!(result, Err(OpenError::InvalidLength));
        }
    }

    #[test]
    fn works_out_the_same_sizes_as_the_reference() {
        let sizes = SizesB::new(&KEY, 4);
        assert_eq!(sizes.first, [209, 237, 249, 637, 792, 1064, 1359]);
        assert_eq!(
            sizes.second,
            [116, 148, 171, 661, 712, 817, 1025, 1370, 1406]
        );
    }

    #[test]
    fn reads_the_packets_of_the_reference() {
        for vector in [A, B] {
            let plain = protocol(&vector).open_packet(&vector.packet_reply);
            assert_eq!(plain, Ok([REQUEST, b"pong"].concat()));
        }
    }

    #[test]
    fn rejects_short_packets_and_wrong_padding() {
        let protocol = protocol(&B);
        for cut in 0..8 {
            let result = protocol.open_packet(&B.packet_reply[..cut]);
            assert!(result.is_err());
        }
        // Signed correctly, but shorter than the padding it must have.
        let salt = (0..=255)
            .map(|byte| [byte, 0, 0])
            .find(|salt| packet_padding_len(&hash::hmac_md5(&KEY, salt)) > 0)
            .unwrap();
        let mut packet = [&salt[..], &[0; 4]].concat();
        packet.push(hash::hmac_md5(&KEY, &packet)[0]);
        assert_eq!(
            protocol.open_packet(&packet),
            Err(OpenError::InvalidPadding)
        );
    }

    #[test]
    fn packets_carry_the_user_and_the_data() {
        for _ in 0..200 {
            let protocol = protocol(&A);
            let packet = protocol.seal_packet(b"data");
            let (checksum, signed) = packet.split_last().unwrap();
            assert_eq!(*checksum, hash::hmac_md5(b"userpass", signed)[0]);
            let (body, salt_and_id) = signed.split_last_chunk::<7>().unwrap();
            let hash = hash::hmac_md5(&KEY, &salt_and_id[..3]);
            assert_eq!(masked(1234_u32.to_le_bytes(), &hash), salt_and_id[3..]);
            assert_eq!(body.len(), 4 + packet_padding_len(&hash));
        }
    }

    #[test]
    fn data_survives_a_round_trip() {
        for vector in [A, B] {
            for size in [1, 400, 1300, 1440, 1441, 2800, 2801, 65_536] {
                let (_, chains) = sign_in(&vector);
                let mut seal = Sealer(Chain {
                    number: 1,
                    ..chains.client
                });
                let (_, chains) = sign_in(&vector);
                let mut open = FrameReader::new(Frames(chains.client));
                // The server's first frame has two bytes that the client's does not.
                let data = random::bytes(size);
                let (mut wire, mut plain) = (Vec::new(), Vec::new());
                seal.seal(&[&[0, 0], &data[..]].concat(), &mut wire);
                open.open(&wire, &mut plain).unwrap();
                assert_eq!(plain, data, "{} with {size} bytes", vector.name);
            }
        }
    }
}
