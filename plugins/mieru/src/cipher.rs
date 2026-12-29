//! XChaCha20-Poly1305 with the key of one connection.

use std::fmt;

use chacha20poly1305::aead::inout::InOutBuf;
use chacha20poly1305::{AeadInOut, KeyInit, Tag, XChaCha20Poly1305, XNonce};

use crate::account::KEY_LEN;
use crate::nonce::Nonce;

/// Encryption makes every part of a segment this much longer.
pub(crate) const TAG_LEN: usize = 16;

/// The data was changed, or encrypted with another key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Forged;

#[derive(Clone)]
pub(crate) struct Cipher(XChaCha20Poly1305);

impl fmt::Debug for Cipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cipher").finish_non_exhaustive()
    }
}

impl Cipher {
    pub(crate) fn new(key: &[u8; KEY_LEN]) -> Self {
        Self(XChaCha20Poly1305::new(key.into()))
    }

    /// Encrypts what `buffer` holds from `start` on, and appends the tag.
    pub(crate) fn seal(&self, nonce: &Nonce, buffer: &mut Vec<u8>, start: usize) {
        let part = InOutBuf::from(&mut buffer[start..]);
        let tag = self
            .0
            .encrypt_inout_detached(&XNonce::from(*nonce), &[], part)
            .expect("a segment is far below the 256 GB one nonce can encrypt");
        buffer.extend_from_slice(&tag);
    }

    /// Decrypts `part`, whose last bytes are the tag, in place. Returns the plain bytes.
    pub(crate) fn open<'a>(
        &self,
        nonce: &Nonce,
        part: &'a mut [u8],
    ) -> Result<&'a mut [u8], Forged> {
        let len = part.len().checked_sub(TAG_LEN).ok_or(Forged)?;
        let (data, tag) = part.split_at_mut(len);
        let tag = Tag::try_from(&*tag).map_err(|_| Forged)?;
        self.0
            .decrypt_inout_detached(&XNonce::from(*nonce), &[], InOutBuf::from(&mut *data), &tag)
            .map_err(|_| Forged)?;
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seals_only_the_end_of_the_buffer() {
        let cipher = Cipher::new(&[7; KEY_LEN]);
        let nonce = [9; 24];
        let mut buffer = b"clear|secret".to_vec();
        cipher.seal(&nonce, &mut buffer, 6);
        assert_eq!(buffer.len(), 12 + TAG_LEN);
        assert!(buffer.starts_with(b"clear|"));
        assert_ne!(buffer[6..12], *b"secret");
        assert_eq!(cipher.open(&nonce, &mut buffer[6..]).unwrap(), b"secret");
    }

    #[test]
    fn refuses_changed_or_cut_data() {
        let cipher = Cipher::new(&[7; KEY_LEN]);
        let nonce = [9; 24];
        let mut sealed = b"secret".to_vec();
        cipher.seal(&nonce, &mut sealed, 0);
        for at in 0..sealed.len() {
            let mut changed = sealed.clone();
            changed[at] ^= 1;
            assert_eq!(cipher.open(&nonce, &mut changed), Err(Forged));
        }
        for len in 0..sealed.len() {
            let mut cut = sealed[..len].to_vec();
            assert_eq!(cipher.open(&nonce, &mut cut), Err(Forged));
        }
    }
}
