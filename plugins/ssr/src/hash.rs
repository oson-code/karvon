//! The hashes the SSR layers are built from.

use hmac::{EagerHash, Hmac, KeyInit, Mac};
use md5::{Digest, Md5};
use sha1::Sha1;

/// Length of an MD5 hash.
pub const MD5_LEN: usize = 16;

pub fn md5(parts: &[&[u8]]) -> [u8; MD5_LEN] {
    let mut hash = Md5::new();
    for part in parts {
        hash.update(part);
    }
    hash.finalize().into()
}

pub fn sha1(data: &[u8]) -> [u8; 20] {
    Sha1::digest(data).into()
}

pub fn hmac_md5(key: &[u8], data: &[u8]) -> [u8; MD5_LEN] {
    hmac::<Md5>(key, data).finalize().into_bytes().into()
}

pub fn hmac_sha1(key: &[u8], data: &[u8]) -> [u8; 20] {
    hmac::<Sha1>(key, data).finalize().into_bytes().into()
}

fn hmac<D: EagerHash>(key: &[u8], data: &[u8]) -> Hmac<D> {
    let mut mac = Hmac::<D>::new_from_slice(key).expect("HMAC takes keys of any length");
    mac.update(data);
    mac
}

/// Turns a password into a key of `len` bytes, as Shadowsocks has always done it.
pub fn derive_key(password: &[u8], len: usize) -> Vec<u8> {
    let mut key: Vec<u8> = Vec::with_capacity(len + MD5_LEN);
    let mut previous = Vec::new();
    while key.len() < len {
        previous = md5(&[&previous, password]).to_vec();
        key.extend_from_slice(&previous);
    }
    key.truncate(len);
    key
}

#[cfg(test)]
mod tests {
    use hex_literal::hex;

    use super::*;

    #[test]
    fn matches_the_rfc_2202_vectors() {
        let data = b"what do ya want for nothing?";
        assert_eq!(
            hmac_md5(b"Jefe", data),
            hex!("750c783e6ab0b503eaa86e310a5db738")
        );
        assert_eq!(
            hmac_sha1(b"Jefe", data),
            hex!("effcdf6ae5eb2fa2d27416d5f184df9c259a7c79")
        );
    }

    #[test]
    fn hashes_all_parts() {
        assert_eq!(
            md5(&[b"mess", b"age digest"]),
            hex!("f96b697d7cb7938d525a2f31aaf161d0")
        );
        assert_eq!(
            sha1(b"abc"),
            hex!("a9993e364706816aba3e25717850c26c9cd0d89d")
        );
    }

    #[test]
    fn derives_the_same_key_as_the_reference() {
        assert_eq!(
            derive_key(b"foobar", 32),
            hex!("3858f62230ac3c915f300c664312c63f568378529614d22ddb49237d2f60bfdf")
        );
        assert_eq!(derive_key(b"foobar", 16).len(), 16);
    }
}
