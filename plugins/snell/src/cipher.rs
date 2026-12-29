//! Key derivation and the authenticated encryption of one direction.

use std::fmt;

use aes_gcm::{
    Aes128Gcm,
    aead::{AeadInOut, KeyInit},
};
use argon2::{Algorithm, Argon2, Params};
use chacha20poly1305::ChaCha20Poly1305;
use thiserror::Error;

/// Length of the random salt each direction starts with.
pub const SALT_SIZE: usize = 16;
/// How much longer sealed data is than its content.
pub const TAG_SIZE: usize = 16;

/// Argon2id settings every Snell version uses: 8 KiB, 3 passes, 1 lane.
const MEMORY_KIB: u32 = 8;
const PASSES: u32 = 3;
const LANES: u32 = 1;
const DERIVED_SIZE: usize = 32;
/// AES-128 takes only the first half of the derived bytes.
const AES_KEY_SIZE: usize = 16;

/// Which wire format to speak.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Version {
    /// ChaCha20-Poly1305 in length-prefixed frames.
    V1,
    /// Like version 1, with AES-128-GCM.
    V2,
    /// Like version 2, and carries UDP.
    V3,
    /// AES-128-GCM in frames that can hold padding.
    V4,
}

impl Version {
    /// Whether servers of this version relay UDP.
    #[must_use]
    pub fn carries_udp(self) -> bool {
        self >= Self::V3
    }
}

/// Why no session could be prepared.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SetupError {
    #[error("the system has no random numbers: {0}")]
    Random(#[from] getrandom::Error),
    #[error("cannot derive a key from the psk: {0}")]
    Key(#[from] argon2::Error),
}

/// The secret shared with the server.
#[derive(Clone, PartialEq, Eq)]
pub struct Psk(Vec<u8>);

impl Psk {
    /// Uses the bytes of `text` as they are.
    #[must_use]
    pub fn new(text: &str) -> Self {
        Self(text.as_bytes().to_vec())
    }
}

impl fmt::Debug for Psk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Psk(..)")
    }
}

/// Sealed data that does not match its key, its position or its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the data does not match its key")]
pub struct Forged;

/// Seals or opens the data of one direction, in order.
pub struct Cipher {
    algorithm: Aead,
    /// The nonce of the next operation, sent as a little-endian number.
    counter: u64,
}

enum Aead {
    // The expanded AES key is many times larger than the ChaCha20 key.
    Aes(Box<Aes128Gcm>),
    ChaCha(ChaCha20Poly1305),
}

impl Cipher {
    /// Derives the key for the direction that starts with `salt`.
    ///
    /// # Errors
    ///
    /// Fails if Argon2 cannot run, for example without memory.
    pub fn new(version: Version, psk: &Psk, salt: &[u8]) -> Result<Self, SetupError> {
        let key = derive_key(psk, salt)?;
        let algorithm = match version {
            Version::V1 => Aead::ChaCha(ChaCha20Poly1305::new(&key.into())),
            Version::V2 | Version::V3 | Version::V4 => {
                let mut half = [0; AES_KEY_SIZE];
                half.copy_from_slice(&key[..AES_KEY_SIZE]);
                Aead::Aes(Box::new(Aes128Gcm::new(&half.into())))
            }
        };
        Ok(Self {
            algorithm,
            counter: 0,
        })
    }

    /// Whether nothing has been sealed or opened yet.
    #[must_use]
    pub fn is_fresh(&self) -> bool {
        self.counter == 0
    }

    /// Encrypts everything in `buffer` from `start` on, and appends the tag.
    ///
    /// # Panics
    ///
    /// Panics if `start` is beyond the end, or for more than the 64 GiB AES-GCM can seal at once.
    pub fn seal(&mut self, buffer: &mut Vec<u8>, start: usize) {
        let nonce = self.next_nonce().into();
        let data = (&mut buffer[start..]).into();
        let tag = match &self.algorithm {
            Aead::Aes(aes) => aes.encrypt_inout_detached(&nonce, &[], data),
            Aead::ChaCha(chacha) => chacha.encrypt_inout_detached(&nonce, &[], data),
        }
        .expect("a frame is far below the size limit of the ciphers");
        buffer.extend_from_slice(&tag);
    }

    /// Decrypts `sealed` in place and returns the content, which is [`TAG_SIZE`] shorter.
    ///
    /// # Errors
    ///
    /// Fails if `sealed` was not made with this key at this position.
    pub fn open<'a>(&mut self, sealed: &'a mut [u8]) -> Result<&'a [u8], Forged> {
        let nonce = self.next_nonce().into();
        let (data, tag) = sealed.split_last_chunk_mut::<TAG_SIZE>().ok_or(Forged)?;
        let tag = (*tag).into();
        match &self.algorithm {
            Aead::Aes(aes) => aes.decrypt_inout_detached(&nonce, &[], (&mut *data).into(), &tag),
            Aead::ChaCha(chacha) => {
                chacha.decrypt_inout_detached(&nonce, &[], (&mut *data).into(), &tag)
            }
        }
        .map_err(|_| Forged)?;
        Ok(data)
    }

    fn next_nonce(&mut self) -> [u8; 12] {
        let mut nonce = [0; 12];
        nonce[..8].copy_from_slice(&self.counter.to_le_bytes());
        self.counter += 1;
        nonce
    }
}

impl fmt::Debug for Cipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cipher")
            .field("counter", &self.counter)
            .finish_non_exhaustive()
    }
}

/// Returns `N` bytes from the system's random number generator.
///
/// # Errors
///
/// Fails if the system has none.
pub fn random<const N: usize>() -> Result<[u8; N], SetupError> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes)?;
    Ok(bytes)
}

fn derive_key(psk: &Psk, salt: &[u8]) -> Result<[u8; DERIVED_SIZE], SetupError> {
    let params = Params::new(MEMORY_KIB, PASSES, LANES, Some(DERIVED_SIZE))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut key = [0; DERIVED_SIZE];
    argon2.hash_password_into(&psk.0, salt, &mut key)?;
    Ok(key)
}
