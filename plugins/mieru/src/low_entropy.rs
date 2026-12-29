//! Spreads encrypted bytes over more bits, so that they look less random.
//!
//! Every 8 bytes on the wire carry 4 to 7 bytes of data. A mask says which bits are data; all
//! other bits have the same value. The mask can rotate from one 8-byte chunk to the next.
//!
//! Ported from `pkg/protocol/low_entropy.go` of mieru (GPL-3.0).

use crate::random::{self, RandomError};

const CHUNK_LEN: usize = 8;

/// How much of the wire carries data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Half,
    FiveEighths,
    ThreeQuarters,
    SevenEighths,
}

impl Mode {
    pub(crate) fn from_wire(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::Half),
            2 => Some(Self::FiveEighths),
            3 => Some(Self::ThreeQuarters),
            4 => Some(Self::SevenEighths),
            _ => None,
        }
    }

    pub(crate) fn to_wire(self) -> u8 {
        match self {
            Self::Half => 1,
            Self::FiveEighths => 2,
            Self::ThreeQuarters => 3,
            Self::SevenEighths => 4,
        }
    }

    /// Returns how many bytes of data a chunk carries.
    const fn data_per_chunk(self) -> usize {
        match self {
            Self::Half => 4,
            Self::FiveEighths => 5,
            Self::ThreeQuarters => 6,
            Self::SevenEighths => 7,
        }
    }

    /// Returns how many bits of one half of the mask are set.
    const fn half_mask_ones(self) -> u32 {
        self.data_per_chunk() as u32 * 4
    }

    /// Returns the length on the wire of `len` bytes.
    pub(crate) const fn encoded_len(self, len: usize) -> usize {
        len.div_ceil(self.data_per_chunk()) * CHUNK_LEN
    }

    /// Returns how many bytes fit into `room` bytes on the wire.
    pub(crate) const fn data_len(self, room: usize) -> usize {
        room / CHUNK_LEN * self.data_per_chunk()
    }
}

/// How the mask turns from one chunk to the next, as sent on the wire: up to 15 bits to the
/// right in the lower half of the byte, or up to 15 to the left in the upper half.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rotation(u8);

impl Rotation {
    pub(crate) fn from_wire(byte: u8) -> Option<Self> {
        (byte <= 15 || byte.is_multiple_of(16)).then_some(Self(byte))
    }

    pub(crate) fn to_wire(self) -> u8 {
        self.0
    }

    fn next(self, mask: u64) -> u64 {
        if self.0 <= 15 {
            mask.rotate_right(u32::from(self.0))
        } else {
            mask.rotate_left(u32::from(self.0 / 16))
        }
    }
}

/// The value of the bits that carry no data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Filler {
    Zeros,
    Ones,
}

/// Everything the receiver needs to find the data again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Spreading {
    pub(crate) mode: Mode,
    pub(crate) rotation: Rotation,
    half_mask: u32,
}

impl Spreading {
    /// Chooses a new mask.
    pub(crate) fn random(mode: Mode, rotation: Rotation) -> Result<Self, RandomError> {
        let mut half_mask = 0_u32;
        while half_mask.count_ones() < mode.half_mask_ones() {
            half_mask |= 1 << random::up_to(u32::BITS - 1)?;
        }
        Ok(Self {
            mode,
            rotation,
            half_mask,
        })
    }

    /// Accepts the values from the server unless they contradict each other.
    pub(crate) fn from_wire(mode: u8, half_mask: u32, rotation: u8) -> Option<Self> {
        let mode = Mode::from_wire(mode)?;
        (half_mask.count_ones() == mode.half_mask_ones()).then_some(Self {
            mode,
            rotation: Rotation::from_wire(rotation)?,
            half_mask,
        })
    }

    pub(crate) fn half_mask(&self) -> u32 {
        self.half_mask
    }

    /// Returns the masks of all chunks, one after another.
    fn masks(&self) -> impl Iterator<Item = u64> {
        let first = u64::from(self.half_mask) << 32 | u64::from(self.half_mask);
        let rotation = self.rotation;
        std::iter::successors(Some(first), move |mask| Some(rotation.next(*mask)))
    }

    pub(crate) fn encode(&self, data: &[u8], filler: Filler) -> Vec<u8> {
        let mut encoded = Vec::with_capacity(self.mode.encoded_len(data.len()));
        for (piece, mask) in data.chunks(self.mode.data_per_chunk()).zip(self.masks()) {
            let mut chunk = deposit(number(piece), mask);
            if filler == Filler::Ones {
                chunk |= !data_mask(piece.len(), mask);
            }
            encoded.extend_from_slice(&chunk.to_be_bytes());
        }
        encoded
    }

    /// Returns the `len` bytes of data in `encoded`, or `None` if it is not a valid encoding.
    pub(crate) fn decode(&self, encoded: &[u8], len: usize) -> Option<Vec<u8>> {
        if encoded.len() != self.mode.encoded_len(len) {
            return None;
        }
        let mut data = Vec::with_capacity(len);
        let mut filler = None;
        for (chunk, mask) in encoded.as_chunks().0.iter().zip(self.masks()) {
            let chunk = u64::from_be_bytes(*chunk);
            let data_len = self.mode.data_per_chunk().min(len - data.len());
            let unused = !data_mask(data_len, mask);
            let found = match chunk & unused {
                0 => Filler::Zeros,
                bits if bits == unused => Filler::Ones,
                _ => return None,
            };
            if *filler.get_or_insert(found) != found {
                return None;
            }
            let bytes = extract(chunk, mask).to_be_bytes();
            data.extend_from_slice(&bytes[CHUNK_LEN - data_len..]);
        }
        Some(data)
    }
}

/// Reads up to 8 bytes as one big-endian number.
fn number(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0, |number, byte| number << 8 | u64::from(*byte))
}

/// Returns the part of `mask` that carries `len` bytes of data.
fn data_mask(len: usize, mask: u64) -> u64 {
    deposit((1 << (len * 8)) - 1, mask)
}

/// Moves the lowest bits of `value` to the places where `mask` has ones.
fn deposit(mut value: u64, mut mask: u64) -> u64 {
    let mut result = 0;
    while mask != 0 {
        let lowest = mask.isolate_lowest_one();
        if value & 1 == 1 {
            result |= lowest;
        }
        value >>= 1;
        mask ^= lowest;
    }
    result
}

/// Collects the bits of `value` where `mask` has ones; the opposite of [`deposit`].
fn extract(value: u64, mut mask: u64) -> u64 {
    let mut result = 0;
    let mut place = 1;
    while mask != 0 {
        let lowest = mask.isolate_lowest_one();
        if value & lowest != 0 {
            result |= place;
        }
        place <<= 1;
        mask ^= lowest;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODES: [Mode; 4] = [
        Mode::Half,
        Mode::FiveEighths,
        Mode::ThreeQuarters,
        Mode::SevenEighths,
    ];

    /// The vector from the tests of the reference.
    #[test]
    fn matches_the_reference() {
        let spreading = Spreading::from_wire(1, 0x0f0f_0f0f, 0).unwrap();
        let data = [0x12, 0x34, 0x56, 0x78];
        let zeros = [1, 2, 3, 4, 5, 6, 7, 8];
        let ones = [0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8];
        assert_eq!(spreading.encode(&data, Filler::Zeros), zeros);
        assert_eq!(spreading.encode(&data, Filler::Ones), ones);
        assert_eq!(spreading.decode(&zeros, 4).unwrap(), data);
        assert_eq!(spreading.decode(&ones, 4).unwrap(), data);
    }

    #[test]
    fn every_mode_length_and_rotation_survives_a_round_trip() {
        let data: Vec<u8> = (0..200_u8).map(|n| n.wrapping_mul(73) ^ 0x5a).collect();
        for mode in MODES {
            for rotation in (0..=u8::MAX).filter_map(Rotation::from_wire) {
                let spreading = Spreading::random(mode, rotation).unwrap();
                for len in [1, 3, 4, 5, 6, 7, 8, 63, 200] {
                    for filler in [Filler::Zeros, Filler::Ones] {
                        let encoded = spreading.encode(&data[..len], filler);
                        assert_eq!(encoded.len(), mode.encoded_len(len));
                        assert_eq!(spreading.decode(&encoded, len).unwrap(), data[..len]);
                    }
                }
            }
        }
    }

    #[test]
    fn there_are_31_rotations() {
        let count = (0..=u8::MAX).filter_map(Rotation::from_wire).count();
        assert_eq!(count, 31);
    }

    #[test]
    fn the_room_and_the_encoded_length_agree() {
        for mode in MODES {
            for room in 8..200 {
                assert!(mode.encoded_len(mode.data_len(room)) <= room);
                assert!(mode.encoded_len(mode.data_len(room) + 1) > room);
            }
        }
    }

    #[test]
    fn refuses_what_the_reference_would_not_send() {
        assert_eq!(Spreading::from_wire(0, 0, 0), None);
        assert_eq!(Spreading::from_wire(5, 0xffff_ffff, 0), None);
        assert_eq!(Spreading::from_wire(1, 0x0f0f_0f0e, 0), None);
        assert_eq!(Spreading::from_wire(1, 0x0f0f_0f0f, 17), None);
        let spreading = Spreading::from_wire(1, 0x0f0f_0f0f, 0).unwrap();
        // A wrong length, a filler that is neither, and one that changes.
        assert_eq!(spreading.decode(&[1, 2, 3, 4, 5, 6, 7], 4), None);
        assert_eq!(spreading.decode(&[1, 2, 3, 4, 5, 6, 7, 8], 5), None);
        assert_eq!(spreading.decode(&[0xf1, 2, 3, 4, 5, 6, 7, 8], 4), None);
        let mut changing = [1_u8, 2, 3, 4, 5, 6, 7, 8].repeat(2);
        changing[8..].iter_mut().for_each(|b| *b |= 0xf0);
        assert_eq!(spreading.decode(&changing, 8), None);
    }
}
