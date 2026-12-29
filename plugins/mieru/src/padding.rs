//! Meaningless bytes between and after the encrypted parts, which hide their lengths.
//!
//! Ported from `pkg/protocol/padding.go` of mieru (GPL-3.0).

use sha2::{Digest, Sha256};

use crate::pattern::PaddingPattern;
use crate::random::{self, RandomError};

/// The shortest run of text in a session's padding, before a part that depends on the user.
const MIN_TEXT_RUN: usize = 24;
const TEXT_RUN_CHOICES: usize = 17;
/// The share of the rarer bit that uneven padding aims for. Random data has 0.5.
const RARER_BIT_SHARE: f64 = 0.325;

/// How the segments that open and close sessions are padded. They are the easiest to recognise,
/// so their padding changes how random the whole segment looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionStyle {
    /// Contains at least this many printable characters in a row.
    Text(usize),
    /// Has many more zeros than ones, or the other way round.
    Uneven,
}

#[derive(Clone, Debug)]
pub(crate) struct Padding {
    limits: PaddingPattern,
    session_style: SessionStyle,
}

impl Padding {
    /// The style follows from the user's name, so it stays the same for one user.
    pub(crate) fn new(username: &str, limits: PaddingPattern) -> Self {
        let hash = Sha256::digest(username.as_bytes());
        let session_style = if hash[0].is_multiple_of(2) {
            SessionStyle::Text(MIN_TEXT_RUN + usize::from(hash[1]) % TEXT_RUN_CHOICES)
        } else {
            SessionStyle::Uneven
        };
        Self {
            limits,
            session_style,
        }
    }

    /// Returns the end of a segment that opens or closes a session. `len` is the length of the
    /// segment so far and `room` how much may follow.
    pub(crate) fn session(&self, len: usize, room: usize) -> Result<Vec<u8>, RandomError> {
        let max = room.min(usize::from(self.limits.max_end));
        match self.session_style {
            SessionStyle::Text(run) => text(run.min(max), max),
            SessionStyle::Uneven => uneven(len, max),
        }
    }

    pub(crate) fn middle(&self, room: usize) -> Result<Vec<u8>, RandomError> {
        plain(room.min(usize::from(self.limits.max_middle)))
    }

    pub(crate) fn end(&self, room: usize) -> Result<Vec<u8>, RandomError> {
        plain(room.min(usize::from(self.limits.max_end)))
    }
}

fn plain(max: usize) -> Result<Vec<u8>, RandomError> {
    if max == 0 {
        return Ok(Vec::new());
    }
    random::bytes(random::mostly_small_up_to(max as u32)? as usize)
}

/// Returns random bytes of which `run` in a row are printable.
fn text(run: usize, max: usize) -> Result<Vec<u8>, RandomError> {
    let extra = random::mostly_small_up_to((max - run) as u32)? as usize;
    let mut padding = random::bytes(run + extra)?;
    let start = random::up_to(extra as u32)? as usize;
    random::fill_printable(&mut padding[start..start + run])?;
    Ok(padding)
}

/// Returns bytes that make one of the two bits rarer in a segment of `len` random bytes.
fn uneven(len: usize, max: usize) -> Result<Vec<u8>, RandomError> {
    // The real segment is not encrypted yet; other random bytes are just as even.
    let segment = random::bytes(len)?;
    let ones: usize = segment.iter().map(|b| b.count_ones() as usize).sum();
    let bits = len * 8;
    let zeros_are_rarer = bits - ones <= ones;
    let rarer = ones.min(bits - ones);

    let needed_bits = (rarer as f64 / RARER_BIT_SHARE) as usize;
    let needed = needed_bits.saturating_sub(bits).div_ceil(8);
    let padding_len = if needed >= max {
        max
    } else {
        needed + random::mostly_small_up_to((max - needed) as u32)? as usize
    };
    let allowed = (((len + padding_len) * 8) as f64 * RARER_BIT_SHARE) as usize;
    let flips = allowed.saturating_sub(rarer).min(padding_len * 8);

    let mut padding = vec![if zeros_are_rarer { 0xff } else { 0 }; padding_len];
    for place in random::bytes(flips * 2)?.as_chunks().0 {
        let bit = usize::from(u16::from_be_bytes(*place)) % (padding_len * 8);
        let mask = 1 << (bit % 8);
        if zeros_are_rarer {
            padding[bit / 8] &= !mask;
        } else {
            padding[bit / 8] |= mask;
        }
    }
    Ok(padding)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: PaddingPattern = PaddingPattern {
        max_middle: 40,
        max_end: 200,
    };

    fn with_style(session_style: SessionStyle) -> Padding {
        Padding {
            limits: LIMITS,
            session_style,
        }
    }

    #[test]
    fn stays_within_the_limits() {
        for style in [SessionStyle::Text(30), SessionStyle::Uneven] {
            let padding = with_style(style);
            for room in [0, 1, 10, 29, 30, 31, 199, 200, 201, 5000] {
                for _ in 0..20 {
                    let session = padding.session(72, room).unwrap();
                    assert!(session.len() <= room.min(200));
                    assert!(padding.middle(room).unwrap().len() <= room.min(40));
                    assert!(padding.end(room).unwrap().len() <= room.min(200));
                }
            }
        }
    }

    #[test]
    fn text_has_a_printable_run() {
        let padding = with_style(SessionStyle::Text(30));
        for _ in 0..50 {
            let bytes = padding.session(72, 200).unwrap();
            let printable = |window: &[u8]| window.iter().all(|b| (b' '..=b'~').contains(b));
            assert!(bytes.windows(30).any(printable));
        }
    }

    #[test]
    fn uneven_padding_reaches_the_wanted_share() {
        let padding = with_style(SessionStyle::Uneven);
        for _ in 0..50 {
            let bytes = padding.session(72, 200).unwrap();
            let ones: u32 = bytes.iter().map(|b| b.count_ones()).sum();
            let ones = f64::from(ones) / (bytes.len() * 8) as f64;
            assert!(
                !(0.35..=0.65).contains(&ones),
                "{ones} of the bits are ones"
            );
        }
    }

    #[test]
    fn the_style_depends_on_the_user() {
        let styles: Vec<_> = (0..40)
            .map(|n| Padding::new(&format!("user{n}"), LIMITS).session_style)
            .collect();
        assert!(styles.contains(&SessionStyle::Uneven));
        assert!(
            styles
                .iter()
                .any(|s| matches!(s, SessionStyle::Text(24..=40)))
        );
        assert_eq!(
            Padding::new("user", LIMITS).session_style,
            Padding::new("user", LIMITS).session_style
        );
    }
}
