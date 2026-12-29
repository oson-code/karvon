//! The nonces that start a connection, or every packet over UDP.

use sha2::{Digest, Sha256};

use crate::pattern::{NoncePattern, NoncePrefix};
use crate::random::{self, RandomError};

pub(crate) const NONCE_LEN: usize = 24;

/// The last bytes of a nonce tell the server which user is connecting, so that it does not have
/// to try every user's key.
const USER_HINT_LEN: usize = 4;
/// How much of the nonce the hint is computed from.
const HINT_SOURCE_LEN: usize = 16;

/// Characters for prefixes that should look like text.
const COMMON_CHARACTERS: &[u8; 64] =
    b"WKYu29q87rl6ifoVgGGyiAN7JwYx8sgTSAebhHsySEeTfZKzWDOzhX6D1xneQlx0";

pub(crate) type Nonce = [u8; NONCE_LEN];

/// How often the traffic pattern shapes a new nonce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shaping {
    Always,
    OnlyNext,
    Never,
}

/// Makes nonces for one user.
#[derive(Clone, Debug)]
pub(crate) struct NonceSource {
    username: String,
    prefix: NoncePrefix,
    shaping: Shaping,
}

impl NonceSource {
    /// Shapes only the first nonce, unless `pattern` wants all of them shaped.
    pub(crate) fn new(username: &str, pattern: &NoncePattern) -> Self {
        Self {
            username: username.to_owned(),
            prefix: pattern.prefix.clone(),
            shaping: if pattern.every_packet {
                Shaping::Always
            } else {
                Shaping::OnlyNext
            },
        }
    }

    pub(crate) fn next(&mut self) -> Result<Nonce, RandomError> {
        let mut nonce = [0; NONCE_LEN];
        random::fill(&mut nonce)?;
        if self.shaping != Shaping::Never {
            shape(&mut nonce, &self.prefix)?;
        }
        if self.shaping == Shaping::OnlyNext {
            self.shaping = Shaping::Never;
        }
        self.add_user_hint(&mut nonce);
        Ok(nonce)
    }

    fn add_user_hint(&self, nonce: &mut Nonce) {
        let (rest, hint) = nonce.split_at_mut(NONCE_LEN - USER_HINT_LEN);
        let mut hash = Sha256::new();
        hash.update(self.username.as_bytes());
        hash.update(&rest[..HINT_SOURCE_LEN]);
        hint.copy_from_slice(&hash.finalize()[..USER_HINT_LEN]);
    }
}

/// Moves to the next nonce of a TCP connection, which sends only its first one.
pub(crate) fn advance(nonce: &mut Nonce) {
    for byte in nonce.iter_mut().rev() {
        *byte = byte.wrapping_add(1);
        if *byte != 0 {
            return;
        }
    }
}

fn shape(nonce: &mut Nonce, prefix: &NoncePrefix) -> Result<(), RandomError> {
    match prefix {
        NoncePrefix::Random => {}
        NoncePrefix::Printable(len) => {
            let len = len.pick()?;
            random::fill_printable(&mut nonce[..len.min(NONCE_LEN)])?;
        }
        NoncePrefix::Common(len) => {
            let len = len.pick()?;
            for byte in nonce.iter_mut().take(len) {
                *byte = COMMON_CHARACTERS[usize::from(*byte) % COMMON_CHARACTERS.len()];
            }
        }
        NoncePrefix::Fixed(choices) => {
            let Some(last) = choices.len().checked_sub(1) else {
                return Ok(());
            };
            let choice = &choices[random::up_to(last as u32)? as usize];
            for (byte, fixed) in nonce.iter_mut().zip(choice) {
                *byte = *fixed;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pattern::LengthRange;

    fn source(prefix: NoncePrefix, every_packet: bool) -> NonceSource {
        NonceSource::new(
            "user",
            &NoncePattern {
                prefix,
                every_packet,
            },
        )
    }

    fn is_printable(bytes: &[u8]) -> bool {
        bytes.iter().all(|b| (b' '..=b'~').contains(b))
    }

    #[test]
    fn the_end_identifies_the_user() {
        let nonce = source(NoncePrefix::Random, true).next().unwrap();
        let mut hash = Sha256::new();
        hash.update(b"user");
        hash.update(&nonce[..16]);
        assert_eq!(nonce[20..], hash.finalize()[..4]);
    }

    #[test]
    fn advancing_carries_from_the_last_byte() {
        let mut nonce = [0; NONCE_LEN];
        nonce[23] = 0xfe;
        advance(&mut nonce);
        assert_eq!(nonce[22..], [0, 0xff]);
        advance(&mut nonce);
        assert_eq!(nonce[22..], [1, 0]);
        let mut last = [0xff; NONCE_LEN];
        advance(&mut last);
        assert_eq!(last, [0; NONCE_LEN]);
    }

    #[test]
    fn prefixes_follow_the_pattern() {
        let range = LengthRange { min: 12, max: 12 };
        for _ in 0..50 {
            let nonce = source(NoncePrefix::Printable(range), true).next().unwrap();
            assert!(is_printable(&nonce[..12]));
            let nonce = source(NoncePrefix::Common(range), true).next().unwrap();
            assert!(nonce[..12].iter().all(|b| COMMON_CHARACTERS.contains(b)));
        }
        let fixed = NoncePrefix::Fixed(vec![vec![1, 2, 3]]);
        assert_eq!(source(fixed, true).next().unwrap()[..3], [1, 2, 3]);
        source(NoncePrefix::Fixed(Vec::new()), true).next().unwrap();
    }

    #[test]
    fn only_the_first_nonce_is_shaped_unless_all_should_be() {
        let fixed = NoncePrefix::Fixed(vec![vec![7; 12]]);
        let mut first_only = source(fixed.clone(), false);
        assert_eq!(first_only.next().unwrap()[..12], [7; 12]);
        assert_ne!(first_only.next().unwrap()[..12], [7; 12]);
        let mut all = source(fixed, true);
        for _ in 0..3 {
            assert_eq!(all.next().unwrap()[..12], [7; 12]);
        }
    }
}
