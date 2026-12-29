//! Cutting traffic into encrypted frames, and putting it back together.
//!
//! Each direction starts with a random salt, from which its key is derived. Then follow frames of a
//! sealed header and, unless the frame is empty, a sealed payload. An empty frame ends a request.
//!
//! - Versions 1 to 3: the header is the payload length in 2 bytes.
//! - Version 4: the header is `4, 0, 0`, the padding length and the payload length in 2 bytes each.
//!   Padding stands before the payload and swaps every other byte with it.

use std::{
    ops::Range,
    time::{Duration, Instant},
};

use thiserror::Error;

use crate::cipher::{Cipher, Forged, Psk, SALT_SIZE, SetupError, TAG_SIZE, Version, random};

/// The most a frame can carry.
pub const MAX_PAYLOAD: usize = 0x3fff;

const LENGTH_HEADER_SIZE: usize = 2;
const PADDED_HEADER_SIZE: usize = 7;
const PADDED_HEADER_MARK: u8 = 4;

/// Version 4 sizes its first frames to fill one network packet of this size.
const PACKET_SIZE: usize = 1460;
const FRAME_OVERHEAD: usize = PADDED_HEADER_SIZE + TAG_SIZE + TAG_SIZE;
const FULL_PACKET_PAYLOAD: usize = PACKET_SIZE - FRAME_OVERHEAD;
/// After this long without traffic the frames start small again.
const IDLE_RESET: Duration = Duration::from_secs(30);

const MIN_PADDING: usize = 0x100;
/// One random byte decides how much more padding there is.
const MAX_PADDING: usize = MIN_PADDING + u8::MAX as usize;

/// Why the server's data cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FrameError {
    #[error("the server uses another psk or another Snell version")]
    WrongKey,
    #[error("a frame was damaged on the way")]
    Damaged,
    #[error("a frame has an invalid header")]
    InvalidHeader,
    #[error(transparent)]
    Setup(#[from] SetupError),
}

/// A payload that does not fit into one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("{0} bytes do not fit into one Snell frame")]
pub struct TooLong(usize);

/// Seals what the client sends.
#[derive(Debug)]
pub struct FrameWriter {
    cipher: Cipher,
    /// Taken when it is sent, together with the first frame.
    salt: Option<[u8; SALT_SIZE]>,
    size: FrameSize,
    layout: Layout,
}

#[derive(Debug)]
enum Layout {
    Length,
    /// The padding is taken by the first frame that has a payload.
    Padded(Option<Padding>),
}

impl FrameWriter {
    /// Prepares a direction with a new random salt.
    ///
    /// # Errors
    ///
    /// Fails if the system cannot provide random numbers or memory.
    pub fn new(version: Version, psk: &Psk) -> Result<Self, SetupError> {
        let salt = random()?;
        let (size, layout) = match version {
            Version::V1 | Version::V2 | Version::V3 => (FrameSize::Fixed, Layout::Length),
            Version::V4 => {
                let padding = Padding::new()?;
                let size = FrameSize::growing(padding.length);
                (size, Layout::Padded(Some(padding)))
            }
        };
        Ok(Self {
            cipher: Cipher::new(version, psk, &salt)?,
            salt: Some(salt),
            size,
            layout,
        })
    }

    /// Appends `data` to `wire`, in as many frames as it takes.
    pub fn write(&mut self, data: &[u8], wire: &mut Vec<u8>) {
        if data.is_empty() {
            return;
        }
        let size = self.size.next(Instant::now());
        for payload in data.chunks(size) {
            self.append(payload, wire);
        }
    }

    /// Appends `packet` to `wire` in a frame of its own, which keeps its boundaries.
    ///
    /// # Errors
    ///
    /// Fails if `packet` is longer than [`MAX_PAYLOAD`].
    pub fn write_packet(&mut self, packet: &[u8], wire: &mut Vec<u8>) -> Result<(), TooLong> {
        if packet.len() > MAX_PAYLOAD {
            return Err(TooLong(packet.len()));
        }
        self.append(packet, wire);
        Ok(())
    }

    /// Appends the sign that nothing more follows, if the version has a useful one.
    ///
    /// Version 4 servers pass it on to the target and still deliver its answer. Before version 4,
    /// open-snell drops the rest of the answer, so there is no sign.
    pub fn finish(&mut self, wire: &mut Vec<u8>) {
        if matches!(self.layout, Layout::Padded(_)) {
            self.append(&[], wire);
        }
    }

    fn append(&mut self, payload: &[u8], wire: &mut Vec<u8>) {
        if let Some(salt) = self.salt.take() {
            wire.extend_from_slice(&salt);
        }
        let padding = match &mut self.layout {
            Layout::Padded(padding) if !payload.is_empty() => padding.take(),
            _ => None,
        };

        let header_start = wire.len();
        let payload_size = u16_from(payload.len());
        match self.layout {
            Layout::Length => {}
            Layout::Padded(_) => {
                let padding_size = u16_from(padding.as_ref().map_or(0, |padding| padding.length));
                wire.extend_from_slice(&[PADDED_HEADER_MARK, 0, 0]);
                wire.extend_from_slice(&padding_size.to_be_bytes());
            }
        }
        wire.extend_from_slice(&payload_size.to_be_bytes());
        self.cipher.seal(wire, header_start);
        if payload.is_empty() {
            return;
        }

        let padding_start = wire.len();
        let padding_size = padding.as_ref().map_or(0, |padding| padding.length);
        wire.resize(padding_start + padding_size, 0);
        let payload_start = wire.len();
        wire.extend_from_slice(payload);
        self.cipher.seal(wire, payload_start);
        if let Some(padding) = padding {
            let (space, sealed) = wire[padding_start..].split_at_mut(padding_size);
            padding.fill(space, sealed);
            swap_every_other_byte(space, sealed);
        }
    }
}

/// Opens what the server sends.
#[derive(Debug)]
pub struct FrameReader {
    version: Version,
    psk: Psk,
    /// Known once the server's salt has arrived.
    cipher: Option<Cipher>,
    /// The sizes of padding and payload, once their header has arrived.
    body: Option<(usize, usize)>,
    /// The padding of the first frame.
    first_padding: Option<usize>,
    received: Vec<u8>,
    /// How much of `received` has been read.
    used: usize,
}

impl FrameReader {
    /// Waits for the server's salt.
    #[must_use]
    pub fn new(version: Version, psk: Psk) -> Self {
        Self {
            version,
            psk,
            cipher: None,
            body: None,
            first_padding: None,
            received: Vec::new(),
            used: 0,
        }
    }

    /// Adds the next bytes from the server, cut at any point.
    pub fn push(&mut self, wire: &[u8]) {
        self.received.drain(..self.used);
        self.used = 0;
        self.received.extend_from_slice(wire);
    }

    /// Returns the payload of the next complete frame, or `None` until more bytes are pushed.
    ///
    /// # Errors
    ///
    /// Fails if the data is not valid. Nothing more can be read then.
    pub fn next_frame(&mut self) -> Result<Option<&[u8]>, FrameError> {
        while let Some(block) = self.next_block() {
            let Some(cipher) = &mut self.cipher else {
                let salt = &self.received[block];
                self.cipher = Some(Cipher::new(self.version, &self.psk, salt)?);
                continue;
            };
            let Some((padding_size, payload_size)) = self.body.take() else {
                let is_first = cipher.is_fresh();
                let header =
                    cipher
                        .open(&mut self.received[block])
                        .map_err(|Forged| match is_first {
                            true => FrameError::WrongKey,
                            false => FrameError::Damaged,
                        })?;
                let body = parse_header(self.version, header)?;
                if body == (0, 0) {
                    return Ok(Some(&[]));
                }
                self.first_padding.get_or_insert(body.0);
                self.body = Some(body);
                continue;
            };
            let payload = block.start + padding_size..block.start + padding_size + payload_size;
            let (padding, sealed) = self.received[block].split_at_mut(padding_size);
            swap_every_other_byte(padding, sealed);
            cipher.open(sealed).map_err(|Forged| FrameError::Damaged)?;
            return Ok(Some(&self.received[payload]));
        }
        Ok(None)
    }

    /// How much the server puts into each frame, as far as its first frame tells.
    #[must_use]
    pub fn server_frame_size(&self) -> FrameSize {
        match self.version {
            Version::V1 | Version::V2 | Version::V3 => FrameSize::Fixed,
            Version::V4 => FrameSize::growing(self.first_padding.unwrap_or_default()),
        }
    }

    /// Takes the bytes of the next part off `received`, if all of them have arrived.
    fn next_block(&mut self) -> Option<Range<usize>> {
        let size = match (&self.cipher, self.body) {
            (None, _) => SALT_SIZE,
            (Some(_), None) => header_size(self.version) + TAG_SIZE,
            (Some(_), Some((padding, payload))) => padding + payload + TAG_SIZE,
        };
        let block = self.used..self.used + size;
        if block.end > self.received.len() {
            return None;
        }
        self.used = block.end;
        Some(block)
    }
}

fn header_size(version: Version) -> usize {
    match version {
        Version::V1 | Version::V2 | Version::V3 => LENGTH_HEADER_SIZE,
        Version::V4 => PADDED_HEADER_SIZE,
    }
}

/// Returns the sizes of padding and payload.
fn parse_header(version: Version, header: &[u8]) -> Result<(usize, usize), FrameError> {
    let (padding, payload) = match (version, header) {
        // The upper two bits are reserved in the Shadowsocks format this comes from.
        (Version::V1 | Version::V2 | Version::V3, &[high, low]) => (
            0,
            usize::from(u16::from_be_bytes([high, low])) & MAX_PAYLOAD,
        ),
        (Version::V4, &[PADDED_HEADER_MARK, _, _, a, b, c, d]) => (
            usize::from(u16::from_be_bytes([a, b])),
            usize::from(u16::from_be_bytes([c, d])),
        ),
        _ => return Err(FrameError::InvalidHeader),
    };
    let only_padding = payload == 0 && padding > 0;
    if only_padding || padding > MAX_PAYLOAD || payload > MAX_PAYLOAD {
        return Err(FrameError::InvalidHeader);
    }
    Ok((padding, payload))
}

fn u16_from(size: usize) -> u16 {
    u16::try_from(size).expect("payload and padding are at most 16 KiB")
}

/// Mixes padding and sealed payload. Doing it twice restores both.
fn swap_every_other_byte(padding: &mut [u8], sealed: &mut [u8]) {
    for (a, b) in padding.iter_mut().zip(sealed).step_by(2) {
        std::mem::swap(a, b);
    }
}

/// How much of one write goes into each of its frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameSize {
    /// As much as fits.
    Fixed,
    /// Little at first, so that the other side can start to read before much has arrived, then more
    /// with each write. The official server and Surge do this in version 4.
    Growing {
        next: usize,
        last_write: Option<Instant>,
    },
}

impl FrameSize {
    /// Starts with a frame that fills one network packet, together with the salt and `padding`.
    #[must_use]
    pub fn growing(padding: usize) -> Self {
        Self::Growing {
            next: FULL_PACKET_PAYLOAD
                .saturating_sub(SALT_SIZE + padding)
                .max(1),
            last_write: None,
        }
    }

    /// Returns the size for a write that happens at `now`.
    pub fn next(&mut self, now: Instant) -> usize {
        let Self::Growing { next, last_write } = self else {
            return MAX_PAYLOAD;
        };
        let is_idle = last_write.is_some_and(|last| now.duration_since(last) > IDLE_RESET);
        let size = if is_idle { FULL_PACKET_PAYLOAD } else { *next };
        *last_write = Some(now);
        *next = (size + FULL_PACKET_PAYLOAD).min(MAX_PAYLOAD);
        size
    }
}

/// The padding of the first frame. Encrypted data has as many ones as zeros, which some firewalls
/// block when they see it in the first packet, so this shifts the balance.
struct Padding {
    length: usize,
    /// One random byte for each bit of the padding.
    noise: Vec<u8>,
    /// Varies the balance, so that it is no mark of its own.
    jitter: u8,
}

impl Padding {
    fn new() -> Result<Self, SetupError> {
        let [extra, jitter] = random()?;
        let mut noise = vec![0; 8 * MAX_PADDING];
        getrandom::fill(&mut noise)?;
        Ok(Self {
            length: MIN_PADDING + usize::from(extra),
            noise,
            jitter,
        })
    }

    /// Fills `space` so that it has 1.6 or 0.4 times as many ones as zeros, `sealed` included.
    fn fill(&self, space: &mut [u8], sealed: &[u8]) {
        let threshold = self.threshold(space.len(), sealed);
        for (byte, noise) in space.iter_mut().zip(self.noise.as_chunks::<8>().0) {
            *byte = noise.iter().fold(0, |bits, noise| {
                (bits << 1) | u8::from(f64::from(*noise) < threshold)
            });
        }
    }

    /// Below which noise value a bit of the padding becomes a one, out of 256.
    fn threshold(&self, space: usize, sealed: &[u8]) -> f64 {
        const EVEN: f64 = 128.0;
        let ones = count(sealed.iter().map(|byte| byte.count_ones()).sum());
        let sealed_bits = count(8 * u32::from(u16_from(sealed.len())));
        let space_bits = count(8 * u32::from(u16_from(space)));

        let zeros = sealed_bits - ones;
        if ones <= 0.5 * zeros || ones >= 1.6 * zeros {
            return EVEN; // Out of balance already.
        }
        let base = if ones > zeros { 0.4 } else { 1.6 };
        let ratio = base + f64::from(self.jitter) / 2560.0;
        let wanted = (sealed_bits + space_bits) * ratio / (ratio + 1.0) - ones;
        let share = wanted / space_bits;
        if (0.0..=1.0).contains(&share) {
            256.0 * share
        } else {
            EVEN // A long payload outweighs any padding.
        }
    }
}

impl std::fmt::Debug for Padding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Padding")
            .field("length", &self.length)
            .finish_non_exhaustive()
    }
}

fn count(bits: u32) -> f64 {
    f64::from(bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERSIONS: [Version; 4] = [Version::V1, Version::V2, Version::V3, Version::V4];

    fn psk() -> Psk {
        Psk::new("secret")
    }

    /// Reads every frame that `parts` complete, and why reading stopped if it did.
    fn read_all(version: Version, parts: &[&[u8]]) -> (Vec<Vec<u8>>, Option<FrameError>) {
        let mut reader = FrameReader::new(version, psk());
        let mut frames = Vec::new();
        for part in parts {
            reader.push(part);
            loop {
                match reader.next_frame() {
                    Ok(Some(frame)) => frames.push(frame.to_vec()),
                    Ok(None) => break,
                    Err(error) => return (frames, Some(error)),
                }
            }
        }
        (frames, None)
    }

    fn sealed(version: Version, writes: &[&[u8]]) -> Vec<u8> {
        let mut writer = FrameWriter::new(version, &psk()).unwrap();
        let mut wire = Vec::new();
        for data in writes {
            writer.write(data, &mut wire);
        }
        wire
    }

    #[test]
    fn reads_frames_cut_at_every_byte() {
        for version in VERSIONS {
            let wire = sealed(version, &[b"first", b"", b"second"]);
            for cut in 0..=wire.len() {
                let (frames, error) = read_all(version, &[&wire[..cut], &wire[cut..]]);
                assert_eq!(error, None, "{version:?} cut at {cut}");
                assert_eq!(frames, [&b"first"[..], b"second"]);
            }
        }
    }

    #[test]
    fn splits_long_writes() {
        let data: Vec<u8> = (0..100_000u32).map(|n| n.to_le_bytes()[0]).collect();
        for version in VERSIONS {
            let (frames, error) = read_all(version, &[&sealed(version, &[&data, &data])]);
            assert_eq!(error, None);
            assert_eq!(frames.concat(), [&data[..], &data[..]].concat());
        }
    }

    #[test]
    fn never_delivers_changed_data() {
        for version in VERSIONS {
            let wire = sealed(version, &[b"first", b"second"]);
            for position in 0..wire.len() {
                let mut changed = wire.clone();
                changed[position] ^= 1;
                let (frames, _) = read_all(version, &[&changed]);
                // Bytes of the padding are not protected, but they carry nothing either.
                let expected = [&b"first"[..], b"second"];
                assert!(
                    expected.starts_with(&frames.iter().map(Vec::as_slice).collect::<Vec<_>>())
                );
            }
        }
    }

    #[test]
    fn tells_a_wrong_key_from_damage() {
        for version in VERSIONS {
            let mut wire = sealed(version, &[b"first", b"second"]);
            let mut reader = FrameReader::new(version, Psk::new("other"));
            reader.push(&wire);
            assert_eq!(reader.next_frame(), Err(FrameError::WrongKey));

            let last = wire.len() - 1;
            wire[last] ^= 1;
            let (frames, error) = read_all(version, &[&wire]);
            assert_eq!(frames, [b"first"]);
            assert_eq!(error, Some(FrameError::Damaged));
        }
    }

    #[test]
    fn checks_lengths_from_the_server() {
        let v4 = |header: &[u8]| parse_header(Version::V4, header);
        assert_eq!(v4(&[4, 0, 0, 1, 0, 0, 9]), Ok((256, 9)));
        assert_eq!(v4(&[4, 0, 0, 0, 0, 0, 0]), Ok((0, 0)));
        for invalid in [
            [3, 0, 0, 0, 0, 0, 9],
            [4, 0, 0, 0, 1, 0, 0],
            [4, 0, 0, 0, 0, 0x40, 0],
            [4, 0, 0, 0xff, 0xff, 0, 9],
        ] {
            assert_eq!(v4(&invalid), Err(FrameError::InvalidHeader));
        }
        assert_eq!(
            parse_header(Version::V3, &[0xff, 0xff]),
            Ok((0, MAX_PAYLOAD))
        );
    }

    #[test]
    fn keeps_a_packet_in_one_frame() {
        for version in VERSIONS {
            let mut writer = FrameWriter::new(version, &psk()).unwrap();
            let mut wire = Vec::new();
            let longest = vec![7; MAX_PAYLOAD];
            writer.write_packet(b"request", &mut wire).unwrap();
            writer.write_packet(&longest, &mut wire).unwrap();
            assert_eq!(
                writer.write_packet(&[7; MAX_PAYLOAD + 1], &mut wire),
                Err(TooLong(MAX_PAYLOAD + 1))
            );
            let (frames, _) = read_all(version, &[&wire]);
            assert_eq!(frames, [b"request".to_vec(), longest]);
        }
    }

    #[test]
    fn only_version_4_marks_the_end() {
        for version in VERSIONS {
            let mut writer = FrameWriter::new(version, &psk()).unwrap();
            let mut wire = Vec::new();
            writer.write(b"x", &mut wire);
            writer.finish(&mut wire);
            let (frames, _) = read_all(version, &[&wire]);
            let has_end = frames.last().is_some_and(Vec::is_empty);
            assert_eq!(has_end, version == Version::V4);
        }
    }

    #[test]
    fn the_first_frame_fills_one_network_packet() {
        let wire = sealed(Version::V4, &[&[0; 5000]]);
        let mut reader = FrameReader::new(Version::V4, psk());
        reader.push(&wire);
        let first = reader.next_frame().unwrap().unwrap().len();
        let padding = reader.first_padding.unwrap();
        assert!((MIN_PADDING..=MAX_PADDING).contains(&padding));
        assert_eq!(SALT_SIZE + FRAME_OVERHEAD + padding + first, PACKET_SIZE);
    }

    #[test]
    fn frames_grow_with_each_write_until_a_pause() {
        let start = Instant::now();
        let mut size = FrameSize::growing(300);
        assert_eq!(size.next(start), 1105);
        assert_eq!(size.next(start), 1105 + 1421);
        for _ in 0..20 {
            size.next(start);
        }
        assert_eq!(size.next(start + IDLE_RESET), MAX_PAYLOAD);
        assert_eq!(size.next(start + IDLE_RESET * 3), 1421);
        assert_eq!(size.next(start + IDLE_RESET * 3), 2842);
    }

    #[test]
    fn padding_shifts_the_balance_of_ones_and_zeros() {
        for _ in 0..50 {
            let wire = sealed(Version::V4, &[b"a short request"]);
            let body = &wire[SALT_SIZE + PADDED_HEADER_SIZE + TAG_SIZE..];
            let ones: u32 = body.iter().map(|byte| byte.count_ones()).sum();
            let share = f64::from(ones) / count(8 * u32::from(u16_from(body.len())));
            // Encrypted data has 0.5. The ratios 0.4 and 1.6 are shares of 0.29 and 0.62.
            assert!(!(0.38..=0.57).contains(&share), "share of ones: {share}");
        }
    }

    #[test]
    fn debug_output_hides_the_psk() {
        let reader = FrameReader::new(Version::V4, Psk::new("hunter2"));
        assert!(!format!("{reader:?}").contains("hunter2"));
    }
}
