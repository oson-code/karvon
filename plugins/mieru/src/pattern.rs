//! Traffic patterns: how the client shapes its traffic to look unlike mieru.
//!
//! A user copies the pattern from their server's operator, as base64 of a protobuf message.
//! What the pattern leaves open follows from its seed, with the same rules as the official
//! client, so both behave alike for one pattern.
//!
//! Ported from `apis/trafficpattern/config.go` of mieru (GPL-3.0).

use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use sha2::{Digest, Sha256};

use crate::low_entropy::{Mode, Rotation};
use crate::protobuf::{Fields, Malformed, Value};
use crate::random::{self, RandomError};

const MAX_FRAGMENT_LEN: i32 = 1024;
const MAX_FRAGMENTS: i32 = 16;
const MAX_FRAGMENT_PAUSE_MS: i32 = 100;
const MAX_NONCE_PREFIX: i32 = 12;
const MAX_PADDING: i32 = 255;

/// Bounds for values that follow from the seed instead of the pattern.
const IMPLICIT_FRAGMENT_LEN: i32 = 64;
const IMPLICIT_FRAGMENTS: i32 = 8;
const IMPLICIT_MIN_NONCE_PREFIX: i32 = 6;
const IMPLICIT_MIDDLE_PADDING_OFFSET: i32 = 128;
const ROTATION_CHOICES: i32 = 31;

/// Why a traffic pattern was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PatternError {
    /// The text is not base64.
    #[error("traffic-pattern is not valid base64")]
    Base64,
    /// The decoded bytes are not a traffic pattern.
    #[error("traffic-pattern is damaged or not a mieru traffic pattern")]
    Malformed,
    /// The pattern has a setting that newer mieru versions may have added.
    #[error("traffic-pattern has a setting that is not supported")]
    Unknown,
    /// A value of the pattern is not allowed.
    #[error("traffic-pattern: {field} cannot be {value}")]
    Invalid {
        /// The name mieru uses for the setting.
        field: &'static str,
        /// The value from the pattern.
        value: i32,
    },
    /// A fixed nonce prefix is not hexadecimal or is too long.
    #[error("traffic-pattern: customHexStrings must be hexadecimal, 12 bytes each at most")]
    NoncePrefix,
    /// Choosing a pattern needs random values.
    #[error(transparent)]
    Random(#[from] RandomError),
}

impl From<Malformed> for PatternError {
    fn from(_: Malformed) -> Self {
        Self::Malformed
    }
}

/// How the client shapes its traffic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrafficPattern {
    pub(crate) fragments: Option<FragmentPattern>,
    pub(crate) nonce: NoncePattern,
    pub(crate) padding: PaddingPattern,
    pub(crate) low_entropy: Option<LowEntropyPattern>,
}

impl TrafficPattern {
    /// Reads the pattern from a user's config.
    ///
    /// # Errors
    ///
    /// Fails if the text is not a traffic pattern or asks for something mieru does not allow.
    pub fn decode(encoded: &str) -> Result<Self, PatternError> {
        let message = BASE64_STANDARD
            .decode(encoded)
            .map_err(|_| PatternError::Base64)?;
        let written = Written::read(&message)?;
        written.validate()?;
        written.complete()
    }

    /// Chooses the pattern of a client whose user did not set one.
    ///
    /// # Errors
    ///
    /// Fails if the system has no random values.
    pub fn random() -> Result<Self, PatternError> {
        Written::default().complete()
    }
}

/// Splitting writes into small TCP segments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FragmentPattern {
    pub(crate) target: FragmentTarget,
    /// The lengths of a fragment; zero leaves the choice to the client.
    pub(crate) min_len: u16,
    pub(crate) max_len: u16,
    pub(crate) max_fragments: usize,
    pub(crate) max_pause: Duration,
}

/// Which writes are split.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FragmentTarget {
    /// Those that open or close a session.
    Sessions,
    FirstWrite,
}

/// How nonces begin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NoncePattern {
    pub(crate) prefix: NoncePrefix,
    /// Over UDP, whether every packet's nonce is shaped rather than only the first one.
    pub(crate) every_packet: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoncePrefix {
    Random,
    Printable(LengthRange),
    /// Only letters and digits that are common in web traffic.
    Common(LengthRange),
    /// One of these.
    Fixed(Vec<Vec<u8>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LengthRange {
    pub(crate) min: u8,
    pub(crate) max: u8,
}

impl LengthRange {
    pub(crate) fn pick(self) -> Result<usize, RandomError> {
        // A pattern may only set the maximum, below the minimum its seed gives.
        let min = self.min.min(self.max);
        let extra = random::up_to(u32::from(self.max - min))?;
        Ok(usize::from(min) + extra as usize)
    }
}

/// The largest paddings of a segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PaddingPattern {
    pub(crate) max_middle: u8,
    pub(crate) max_end: u8,
}

/// Spreading the encrypted bytes, so that they look less random.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LowEntropyPattern {
    pub(crate) mode: Mode,
    pub(crate) rotation: Rotation,
}

/// What the message says, before the gaps are filled.
#[derive(Debug, Default)]
struct Written {
    seed: Option<i32>,
    unlock_all: bool,
    fragment: WrittenFragment,
    nonce: WrittenNonce,
    max_middle_padding: Option<i32>,
    max_end_padding: Option<i32>,
    low_entropy_mode: Option<i32>,
    low_entropy_rotation: Option<i32>,
}

#[derive(Debug, Default)]
struct WrittenFragment {
    enable: Option<bool>,
    max_pause_ms: Option<i32>,
    target: Option<i32>,
    min_len: Option<i32>,
    max_len: Option<i32>,
    max_fragments: Option<i32>,
}

#[derive(Debug, Default)]
struct WrittenNonce {
    kind: Option<i32>,
    every_packet: Option<bool>,
    min_len: Option<i32>,
    max_len: Option<i32>,
    fixed: Vec<Vec<u8>>,
}

impl Written {
    fn read(message: &[u8]) -> Result<Self, PatternError> {
        let mut pattern = Self::default();
        for field in Fields::new(message) {
            match field? {
                (1, Value::Number(n)) => pattern.seed = Some(int32(n)),
                (2, Value::Number(n)) => pattern.unlock_all = n != 0,
                (3, Value::Bytes(nested)) => pattern.fragment.read(nested)?,
                (4, Value::Bytes(nested)) => pattern.nonce.read(nested)?,
                (5, Value::Bytes(nested)) => pattern.read_padding(nested)?,
                (6, Value::Bytes(nested)) => pattern.read_low_entropy(nested)?,
                // Ignoring a setting would make the traffic look different from what was asked.
                _ => return Err(PatternError::Unknown),
            }
        }
        Ok(pattern)
    }

    fn read_padding(&mut self, message: &[u8]) -> Result<(), PatternError> {
        for field in Fields::new(message) {
            match field? {
                (1, Value::Number(n)) => self.max_middle_padding = Some(int32(n)),
                (2, Value::Number(n)) => self.max_end_padding = Some(int32(n)),
                _ => return Err(PatternError::Unknown),
            }
        }
        Ok(())
    }

    fn read_low_entropy(&mut self, message: &[u8]) -> Result<(), PatternError> {
        for field in Fields::new(message) {
            match field? {
                (1, Value::Number(n)) => self.low_entropy_mode = Some(int32(n)),
                (2, Value::Number(n)) => self.low_entropy_rotation = Some(int32(n)),
                _ => return Err(PatternError::Unknown),
            }
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), PatternError> {
        self.fragment.validate()?;
        self.nonce.validate()?;
        check("maxMiddlePaddingLen", self.max_middle_padding, MAX_PADDING)?;
        check("maxEndPaddingLen", self.max_end_padding, MAX_PADDING)
    }

    fn complete(&self) -> Result<TrafficPattern, PatternError> {
        let seed = Seed {
            number: match self.seed {
                Some(seed) => i64::from(seed),
                None => i64::from(random::up_to(i32::MAX as u32)?),
            },
            unlock_all: self.unlock_all,
        };
        Ok(TrafficPattern {
            fragments: self.fragment.complete(&seed),
            nonce: self.nonce.complete(&seed)?,
            padding: self.complete_padding(&seed),
            low_entropy: self.complete_low_entropy(&seed)?,
        })
    }

    fn complete_padding(&self, seed: &Seed) -> PaddingPattern {
        let max_middle = self.max_middle_padding.unwrap_or_else(|| {
            let chosen = seed.below(MAX_PADDING + 1, "padding.maxMiddlePaddingLen");
            (chosen - IMPLICIT_MIDDLE_PADDING_OFFSET).max(0)
        });
        let max_end = self.max_end_padding.unwrap_or_else(|| {
            if seed.unlock_all {
                seed.below(MAX_PADDING + 1, "padding.maxEndPaddingLen")
            } else {
                MAX_PADDING
            }
        });
        PaddingPattern {
            max_middle: byte(max_middle),
            max_end: byte(max_end),
        }
    }

    fn complete_low_entropy(&self, seed: &Seed) -> Result<Option<LowEntropyPattern>, PatternError> {
        const MODES: i32 = 4;
        let rotation = self.low_entropy_rotation.unwrap_or_else(|| {
            let chosen = seed.below(ROTATION_CHOICES, "lowEntropy.maskRotation");
            // No rotation and 15 to the right, then 15 to the left in the upper half of the byte.
            if chosen <= 15 {
                chosen
            } else {
                (chosen - 15) * 16
            }
        });
        let rotation = u8::try_from(rotation)
            .ok()
            .and_then(Rotation::from_wire)
            .ok_or(PatternError::Invalid {
                field: "maskRotation",
                value: rotation,
            })?;
        let mode = match self.low_entropy_mode {
            Some(mode) => mode,
            None if seed.unlock_all => seed.below(MODES, "lowEntropy.mode"),
            None => 0,
        };
        let mode = match mode {
            0 => return Ok(None),
            1 => Mode::Half,
            2 => Mode::FiveEighths,
            // The densest mode is deprecated; the official client also replaces it.
            3 | 4 => Mode::ThreeQuarters,
            value => {
                return Err(PatternError::Invalid {
                    field: "lowEntropy.mode",
                    value,
                });
            }
        };
        Ok(Some(LowEntropyPattern { mode, rotation }))
    }
}

impl WrittenFragment {
    fn read(&mut self, message: &[u8]) -> Result<(), PatternError> {
        for field in Fields::new(message) {
            match field? {
                (1, Value::Number(n)) => self.enable = Some(n != 0),
                (2, Value::Number(n)) => self.max_pause_ms = Some(int32(n)),
                (3, Value::Number(n)) => self.target = Some(int32(n)),
                (4, Value::Number(n)) => self.min_len = Some(int32(n)),
                (5, Value::Number(n)) => self.max_len = Some(int32(n)),
                (6, Value::Number(n)) => self.max_fragments = Some(int32(n)),
                _ => return Err(PatternError::Unknown),
            }
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), PatternError> {
        check("maxSleepMs", self.max_pause_ms, MAX_FRAGMENT_PAUSE_MS)?;
        check("target", self.target, 1)?;
        check("tcpFragment.minLen", self.min_len, MAX_FRAGMENT_LEN)?;
        check("tcpFragment.maxLen", self.max_len, MAX_FRAGMENT_LEN)?;
        check("maxFragments", self.max_fragments, MAX_FRAGMENTS)?;
        if self.max_fragments == Some(1) {
            return Err(PatternError::Invalid {
                field: "maxFragments",
                value: 1,
            });
        }
        match (self.min_len, self.max_len) {
            // Zero stands for "not set" here.
            (Some(min), Some(max)) if max > 0 && min > max => Err(PatternError::Invalid {
                field: "tcpFragment.minLen",
                value: min,
            }),
            _ => Ok(()),
        }
    }

    fn complete(&self, seed: &Seed) -> Option<FragmentPattern> {
        let enabled = self
            .enable
            .unwrap_or_else(|| seed.unlock_all && seed.below(2, "tcpFragment.enable") == 1);
        if !enabled {
            return None;
        }
        let min_len = self.min_len.unwrap_or_else(|| self.implicit_min_len(seed));
        let max_len = self
            .max_len
            .unwrap_or_else(|| Self::implicit_max_len(min_len, seed));
        let max_pause_ms = self.max_pause_ms.unwrap_or_else(|| {
            if seed.unlock_all {
                seed.below(MAX_FRAGMENT_PAUSE_MS, "tcpFragment.maxSleepMs") + 1
            } else {
                0
            }
        });
        let target = self
            .target
            .unwrap_or_else(|| seed.below(2, "tcpFragment.target"));
        let max_fragments = self
            .max_fragments
            .unwrap_or_else(|| Self::implicit_max_fragments(seed));
        Some(FragmentPattern {
            target: match target {
                1 => FragmentTarget::FirstWrite,
                _ => FragmentTarget::Sessions,
            },
            min_len: min_len.unsigned_abs() as u16,
            max_len: max_len.unsigned_abs() as u16,
            max_fragments: match max_fragments {
                0 => MAX_FRAGMENTS as usize,
                n => n.unsigned_abs() as usize,
            },
            max_pause: Duration::from_millis(u64::from(max_pause_ms.unsigned_abs())),
        })
    }

    fn implicit_min_len(&self, seed: &Seed) -> i32 {
        if !seed.unlock_all {
            return 0;
        }
        let upper = match self.max_len {
            Some(max) if max > 0 => max.min(IMPLICIT_FRAGMENT_LEN),
            _ => IMPLICIT_FRAGMENT_LEN,
        };
        seed.below(upper + 1, "tcpFragment.minLen")
    }

    fn implicit_max_len(min_len: i32, seed: &Seed) -> i32 {
        if !seed.unlock_all {
            return 0;
        }
        let upper = (min_len * 2).clamp(IMPLICIT_FRAGMENT_LEN, MAX_FRAGMENT_LEN);
        min_len + seed.below(upper - min_len + 1, "tcpFragment.maxLen")
    }

    fn implicit_max_fragments(seed: &Seed) -> i32 {
        if !seed.unlock_all {
            return 0;
        }
        match seed.below(IMPLICIT_FRAGMENTS, "tcpFragment.maxFragments") {
            0 => 0,
            // One fragment would mean no splitting, so the choices are 0 and from 2 on.
            n => n + 1,
        }
    }
}

impl WrittenNonce {
    fn read(&mut self, message: &[u8]) -> Result<(), PatternError> {
        for field in Fields::new(message) {
            match field? {
                (1, Value::Number(n)) => self.kind = Some(int32(n)),
                (2, Value::Number(n)) => self.every_packet = Some(n != 0),
                (3, Value::Number(n)) => self.min_len = Some(int32(n)),
                (4, Value::Number(n)) => self.max_len = Some(int32(n)),
                (5, Value::Bytes(text)) => {
                    self.fixed
                        .push(decode_hex(text).ok_or(PatternError::NoncePrefix)?);
                }
                _ => return Err(PatternError::Unknown),
            }
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), PatternError> {
        check("nonce.type", self.kind, 3)?;
        check("nonce.minLen", self.min_len, MAX_NONCE_PREFIX)?;
        check("nonce.maxLen", self.max_len, MAX_NONCE_PREFIX)?;
        if self
            .fixed
            .iter()
            .any(|p| p.len() > MAX_NONCE_PREFIX as usize)
        {
            return Err(PatternError::NoncePrefix);
        }
        match (self.min_len, self.max_len) {
            (Some(min), Some(max)) if min > max => Err(PatternError::Invalid {
                field: "nonce.minLen",
                value: min,
            }),
            _ => Ok(()),
        }
    }

    fn complete(&self, seed: &Seed) -> Result<NoncePattern, PatternError> {
        let kind = self.kind.unwrap_or_else(|| {
            if seed.unlock_all {
                seed.below(3, "nonce.type")
            } else {
                seed.below(2, "nonce.type") + 1
            }
        });
        let every_packet = self
            .every_packet
            .unwrap_or_else(|| seed.below(2, "nonce.applyToAllUDPPacket") == 1);
        let min = self.min_len.unwrap_or_else(|| {
            let least = if seed.unlock_all {
                0
            } else {
                IMPLICIT_MIN_NONCE_PREFIX
            };
            least + seed.below(MAX_NONCE_PREFIX + 1 - least, "nonce.minLen")
        });
        let max = self
            .max_len
            .unwrap_or_else(|| min + seed.below(MAX_NONCE_PREFIX + 1 - min, "nonce.maxLen"));
        let range = LengthRange {
            min: byte(min),
            max: byte(max),
        };
        let prefix = match kind {
            0 => NoncePrefix::Random,
            1 => NoncePrefix::Printable(range),
            2 => NoncePrefix::Common(range),
            3 => NoncePrefix::Fixed(self.fixed.clone()),
            value => {
                return Err(PatternError::Invalid {
                    field: "nonce.type",
                    value,
                });
            }
        };
        Ok(NoncePattern {
            prefix,
            every_packet,
        })
    }
}

/// Fills the gaps of a pattern in a repeatable way.
#[derive(Debug)]
struct Seed {
    number: i64,
    /// Lets the seed also choose settings that are more unusual.
    unlock_all: bool,
}

impl Seed {
    /// Returns the number in `0..limit` that this seed gives for `field`.
    fn below(&self, limit: i32, field: &str) -> i32 {
        let hash = Sha256::digest(format!("{}:{field}", self.number));
        let number = i32::from_be_bytes([hash[0] & 0x7f, hash[1], hash[2], hash[3]]);
        number.checked_rem(limit).unwrap_or(0)
    }
}

fn check(field: &'static str, value: Option<i32>, max: i32) -> Result<(), PatternError> {
    match value {
        Some(value) if !(0..=max).contains(&value) => Err(PatternError::Invalid { field, value }),
        _ => Ok(()),
    }
}

/// Protobuf sends negative numbers as 64 bits; only the lower half matters.
fn int32(number: u64) -> i32 {
    number as i32
}

/// Narrows a value that was checked before.
fn byte(value: i32) -> u8 {
    value.clamp(0, i32::from(u8::MAX)) as u8
}

fn decode_hex(text: &[u8]) -> Option<Vec<u8>> {
    let (pairs, []) = text.as_chunks() else {
        return None;
    };
    let digit = |c: u8| char::from(c).to_digit(16);
    pairs
        .iter()
        .map(|[high, low]| Some((digit(*high)? << 4 | digit(*low)?) as u8))
        .collect()
}

#[cfg(test)]
mod tests;
