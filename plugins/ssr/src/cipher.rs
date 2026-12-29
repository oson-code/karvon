//! The encryption layer: the stream ciphers of the first Shadowsocks versions.
//!
//! Each direction starts with a random IV and is then one endless keystream. Nothing here notices
//! changed data; that is the protocol layer's part.

use std::rc::Rc;

use aes::{Aes128, Aes192, Aes256};
use cfb_mode::{BufDecryptor, BufEncryptor, Decryptor};
use chacha20::{ChaCha20, ChaCha20Legacy, R20, hchacha};
use ctr::Ctr128BE;
use ctr::cipher::{
    Block, BlockCipherEncrypt, BlockModeDecrypt, InnerIvInit, KeyInit, KeyIvInit, StreamCipher,
};
use rc4::Rc4;

use crate::error::{OpenError, SetupError};
use crate::{hash, random};

/// Encrypts or decrypts one direction of a connection.
pub trait Transform {
    /// Changes the next bytes of the stream in place.
    ///
    /// # Errors
    ///
    /// Fails, leaving `data` as it was, once the cipher cannot go on safely.
    fn apply(&mut self, data: &mut [u8]) -> Result<(), CipherExhaustedError>;
}

/// The cipher's counter has run out; going on would repeat the keystream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CipherExhaustedError;

impl From<CipherExhaustedError> for OpenError {
    fn from(_: CipherExhaustedError) -> Self {
        Self::CipherExhausted
    }
}

type NewTransform = fn(key: &[u8], iv: &[u8]) -> Box<dyn Transform>;

/// A cipher that can be chosen by name.
pub struct CipherMethod {
    name: &'static str,
    key_len: usize,
    iv_len: usize,
    encryptor: NewTransform,
    decryptor: NewTransform,
}

/// The ciphers mihomo accepts for SSR. `dummy` is its other name for `none`.
const METHODS: &[CipherMethod] = &[
    CipherMethod::symmetric("none", 16, 0, no_encryption),
    CipherMethod::symmetric("dummy", 16, 0, no_encryption),
    CipherMethod::symmetric("rc4-md5", 16, 16, rc4_md5),
    CipherMethod::symmetric("aes-128-ctr", 16, 16, keystream::<Ctr128BE<Aes128>>),
    CipherMethod::symmetric("aes-192-ctr", 24, 16, keystream::<Ctr128BE<Aes192>>),
    CipherMethod::symmetric("aes-256-ctr", 32, 16, keystream::<Ctr128BE<Aes256>>),
    CipherMethod::cfb::<Aes128>("aes-128-cfb", 16),
    CipherMethod::cfb::<Aes192>("aes-192-cfb", 24),
    CipherMethod::cfb::<Aes256>("aes-256-cfb", 32),
    CipherMethod::symmetric("chacha20", 32, 8, keystream::<ChaCha20Legacy>),
    CipherMethod::symmetric("chacha20-ietf", 32, 12, keystream::<ChaCha20>),
    CipherMethod::symmetric("xchacha20", 32, 24, xchacha20),
];

impl CipherMethod {
    /// A cipher that encrypts and decrypts in the same way.
    const fn symmetric(
        name: &'static str,
        key_len: usize,
        iv_len: usize,
        new: NewTransform,
    ) -> Self {
        Self {
            name,
            key_len,
            iv_len,
            encryptor: new,
            decryptor: new,
        }
    }

    const fn cfb<C>(name: &'static str, key_len: usize) -> Self
    where
        C: BlockCipherEncrypt + KeyInit + Clone + 'static,
    {
        Self {
            name,
            key_len,
            iv_len: 16,
            encryptor: cfb_encryptor::<C>,
            decryptor: cfb_decryptor::<C>,
        }
    }
}

struct Keystream<C>(C);

impl<C: StreamCipher> Transform for Keystream<C> {
    fn apply(&mut self, data: &mut [u8]) -> Result<(), CipherExhaustedError> {
        self.0
            .try_apply_keystream(data)
            .map_err(|_| CipherExhaustedError)
    }
}

struct NoEncryption;

impl Transform for NoEncryption {
    fn apply(&mut self, _data: &mut [u8]) -> Result<(), CipherExhaustedError> {
        Ok(())
    }
}

struct CfbEncryptor<C: BlockCipherEncrypt>(BufEncryptor<C>);

impl<C: BlockCipherEncrypt> Transform for CfbEncryptor<C> {
    fn apply(&mut self, data: &mut [u8]) -> Result<(), CipherExhaustedError> {
        self.0.encrypt(data);
        Ok(())
    }
}

/// Decrypts long runs of blocks together. The software AES of a WebAssembly build does four blocks
/// in the time of one, which [`BufDecryptor`] makes no use of.
struct CfbDecryptor<C: BlockCipherEncrypt> {
    block_cipher: C,
    /// Decrypts what does not fill whole blocks, and knows how far into a block the stream is.
    edges: BufDecryptor<C>,
}

impl<C: BlockCipherEncrypt + Clone> Transform for CfbDecryptor<C> {
    fn apply(&mut self, data: &mut [u8]) -> Result<(), CipherExhaustedError> {
        let block_len = C::block_size();
        let (_, position) = self.edges.get_state();
        // Up to the end of the first whole block, which is the IV for the run that follows it.
        let head_len = (block_len - position) % block_len + block_len;
        if data.len() < head_len + block_len {
            self.edges.decrypt(data);
            return Ok(());
        }
        let (head, rest) = data.split_at_mut(head_len);
        let (run, tail) = Block::<C>::slice_as_chunks_mut(rest);
        let iv = Block::<C>::try_from(&head[head_len - block_len..]).expect(RIGHT_LENGTHS);
        let next_iv = run.last().expect("there is at least one block").clone();

        self.edges.decrypt(head);
        Decryptor::inner_iv_init(self.block_cipher.clone(), &iv).decrypt_blocks(run);
        self.edges = BufDecryptor::inner_iv_init(self.block_cipher.clone(), &next_iv);
        self.edges.decrypt(tail);
        Ok(())
    }
}

/// Why building a cipher cannot fail: keys and IVs are always made with the registry's lengths.
const RIGHT_LENGTHS: &str = "the registry holds the lengths this cipher needs";

fn no_encryption(_key: &[u8], _iv: &[u8]) -> Box<dyn Transform> {
    Box::new(NoEncryption)
}

fn keystream<C>(key: &[u8], iv: &[u8]) -> Box<dyn Transform>
where
    C: StreamCipher + KeyIvInit + 'static,
{
    Box::new(Keystream(C::new_from_slices(key, iv).expect(RIGHT_LENGTHS)))
}

fn rc4_md5(key: &[u8], iv: &[u8]) -> Box<dyn Transform> {
    Box::new(Keystream(rc4(&hash::md5(&[key, iv]))))
}

/// XChaCha20 with the 64-bit counter that libsodium uses.
fn xchacha20(key: &[u8], iv: &[u8]) -> Box<dyn Transform> {
    let (subkey_nonce, nonce) = iv.split_first_chunk::<16>().expect(RIGHT_LENGTHS);
    let key = key.try_into().expect(RIGHT_LENGTHS);
    keystream::<ChaCha20Legacy>(&hchacha::<R20>(key, subkey_nonce.into()), nonce)
}

fn cfb_encryptor<C>(key: &[u8], iv: &[u8]) -> Box<dyn Transform>
where
    C: BlockCipherEncrypt + KeyInit + 'static,
{
    let block_cipher = C::new_from_slice(key).expect(RIGHT_LENGTHS);
    let stream = BufEncryptor::inner_iv_slice_init(block_cipher, iv).expect(RIGHT_LENGTHS);
    Box::new(CfbEncryptor(stream))
}

fn cfb_decryptor<C>(key: &[u8], iv: &[u8]) -> Box<dyn Transform>
where
    C: BlockCipherEncrypt + KeyInit + Clone + 'static,
{
    let block_cipher = C::new_from_slice(key).expect(RIGHT_LENGTHS);
    let edges = BufDecryptor::inner_iv_slice_init(block_cipher.clone(), iv).expect(RIGHT_LENGTHS);
    Box::new(CfbDecryptor {
        block_cipher,
        edges,
    })
}

/// RC4, which the protocol layer uses as well.
pub fn rc4(key: &[u8; hash::MD5_LEN]) -> Rc4 {
    Rc4::new_from_slice(key).expect("RC4 takes keys of up to 256 bytes")
}

/// A cipher together with the key made from the user's password.
pub struct Cipher {
    method: &'static CipherMethod,
    key: Vec<u8>,
}

impl Cipher {
    /// Picks the cipher called `name`; upper and lower case are the same.
    ///
    /// # Errors
    ///
    /// Fails if there is no such cipher.
    pub fn new(name: &str, password: &str) -> Result<Self, SetupError> {
        let method = METHODS
            .iter()
            .find(|method| method.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| unknown_method(name))?;
        Ok(Self {
            method,
            key: hash::derive_key(password.as_bytes(), method.key_len),
        })
    }

    pub fn key(&self) -> &[u8] {
        &self.key
    }

    pub fn iv_len(&self) -> usize {
        self.method.iv_len
    }

    pub fn random_iv(&self) -> Vec<u8> {
        random::bytes(self.method.iv_len)
    }

    /// Encrypts one direction. The server needs `iv` ahead of the encrypted data.
    pub fn encryptor(&self, iv: &[u8]) -> Box<dyn Transform> {
        (self.method.encryptor)(&self.key, iv)
    }

    /// Decrypts a stream that starts with its IV.
    pub fn decryptor(self: &Rc<Self>) -> StreamDecryptor {
        StreamDecryptor {
            cipher: self.clone(),
            iv: Vec::new(),
            transform: None,
        }
    }

    /// Encrypts one UDP packet, which gets an IV of its own.
    pub fn seal_packet(&self, plain: &[u8]) -> Vec<u8> {
        let mut packet = self.random_iv();
        let mut transform = self.encryptor(&packet);
        packet.extend_from_slice(plain);
        transform
            .apply(&mut packet[self.method.iv_len..])
            .expect("a packet is far shorter than a keystream");
        packet
    }

    /// Decrypts one UDP packet.
    ///
    /// # Errors
    ///
    /// Fails if the packet is shorter than an IV.
    pub fn open_packet(&self, packet: &[u8]) -> Result<Vec<u8>, OpenError> {
        let (iv, sealed) = packet
            .split_at_checked(self.method.iv_len)
            .ok_or(OpenError::PacketTooShort)?;
        let mut plain = sealed.to_vec();
        (self.method.decryptor)(&self.key, iv).apply(&mut plain)?;
        Ok(plain)
    }
}

/// Decrypts what the server sends. Its IV comes first and may arrive in pieces.
pub struct StreamDecryptor {
    cipher: Rc<Cipher>,
    iv: Vec<u8>,
    transform: Option<Box<dyn Transform>>,
}

impl StreamDecryptor {
    /// Decrypts the next bytes in place and leaves only the content in `data`.
    ///
    /// # Errors
    ///
    /// Fails once the cipher cannot go on safely.
    pub fn open(&mut self, data: &mut Vec<u8>) -> Result<(), OpenError> {
        let transform = match &mut self.transform {
            Some(transform) => transform,
            None => {
                let missing = self.cipher.iv_len() - self.iv.len();
                self.iv.extend(data.drain(..missing.min(data.len())));
                if self.iv.len() < self.cipher.iv_len() {
                    return Ok(());
                }
                let method = self.cipher.method;
                self.transform
                    .insert((method.decryptor)(&self.cipher.key, &self.iv))
            }
        };
        Ok(transform.apply(data)?)
    }
}

fn unknown_method(name: &str) -> SetupError {
    let supported: Vec<&str> = METHODS.iter().map(|method| method.name).collect();
    SetupError::UnknownMethod {
        layer: "cipher",
        name: name.into(),
        supported: supported.join(", "),
    }
}

#[cfg(test)]
mod tests {
    use hex_literal::hex;

    use super::*;

    /// Name, and the first and last block of [`plain`] encrypted with the password `secret` and
    /// the IV 0, 1, 2 and so on. Made by the original Python implementation, xchacha20 with
    /// libsodium.
    type Vector = (&'static str, [u8; 16], [u8; 16]);

    const VECTORS: &[Vector] = &[
        (
            "none",
            hex!("00070e151c232a31383f464d545b6269"),
            hex!("e8eff6fd040b121920272e353c434a51"),
        ),
        (
            "rc4-md5",
            hex!("62120e7d06592d2971abf41b26693939"),
            hex!("c63a1cbadca07410c06aaa7921f2e289"),
        ),
        (
            "aes-128-ctr",
            hex!("d0a2e192cc7743434a8db2d77876731b"),
            hex!("df6059e065d5fc63df1a39cac6750d58"),
        ),
        (
            "aes-192-ctr",
            hex!("47b2a20338b8c2a82f0afc9baa43bc8d"),
            hex!("3cb45ca08d3856ce766fce0b38862080"),
        ),
        (
            "aes-256-ctr",
            hex!("db168967890aeeb65f12cb56044de669"),
            hex!("aa1b90940050d43e3967ef8ace347a48"),
        ),
        (
            "aes-128-cfb",
            hex!("d0a2e192cc7743434a8db2d77876731b"),
            hex!("a2153c4d6d40e80033ad36ff3bd7b5da"),
        ),
        (
            "aes-192-cfb",
            hex!("47b2a20338b8c2a82f0afc9baa43bc8d"),
            hex!("744ab066ba070880235f55158bdc2f2e"),
        ),
        (
            "aes-256-cfb",
            hex!("db168967890aeeb65f12cb56044de669"),
            hex!("90a599daccc53450e88c195c1b8b3fba"),
        ),
        (
            "chacha20",
            hex!("686cbe18598e89c1eeaf714134104f8c"),
            hex!("f415f6b54828ba970671a765aa9e151e"),
        ),
        (
            "chacha20-ietf",
            hex!("405fee8dc33d88491dfb2a537d6124f8"),
            hex!("3eab26d227aa73dbad9fe05c1addc742"),
        ),
        (
            "xchacha20",
            hex!("e34e89c7f6c6c4e0c65c7909e79b43c7"),
            hex!("daaf71e0ad9327867fe61104484ef649"),
        ),
    ];

    fn plain() -> Vec<u8> {
        (0..1000).map(|index| (index * 7) as u8).collect()
    }

    fn cipher(name: &str) -> Rc<Cipher> {
        Rc::new(Cipher::new(name, "secret").unwrap())
    }

    /// Returns [`plain`] as the server would send it: the IV, then the encrypted data.
    fn sealed(cipher: &Cipher) -> Vec<u8> {
        let iv: Vec<u8> = (0..cipher.iv_len() as u8).collect();
        let mut data = plain();
        cipher.encryptor(&iv).apply(&mut data).unwrap();
        [iv, data].concat()
    }

    #[test]
    fn encrypts_like_the_reference() {
        for (name, first, last) in VECTORS {
            let cipher = cipher(name);
            let sealed = sealed(&cipher);
            assert_eq!(sealed[cipher.iv_len()..][..16], *first, "{name}");
            assert_eq!(sealed[sealed.len() - 16..], *last, "{name}");
        }
    }

    #[test]
    fn every_cipher_has_a_vector() {
        for method in METHODS.iter().filter(|method| method.name != "dummy") {
            assert!(VECTORS.iter().any(|vector| vector.0 == method.name));
        }
    }

    #[test]
    fn decrypts_a_stream_wherever_it_is_cut() {
        for method in METHODS {
            let cipher = cipher(method.name);
            let sealed = sealed(&cipher);
            for size in [1, 7, 16, 17, 64, 333, 2000] {
                let mut decryptor = cipher.decryptor();
                let mut opened = Vec::new();
                for piece in sealed.chunks(size) {
                    let mut data = piece.to_vec();
                    decryptor.open(&mut data).unwrap();
                    opened.extend(data);
                }
                assert_eq!(opened, plain(), "{} in pieces of {size}", method.name);
            }
        }
    }

    #[test]
    fn encrypts_the_same_in_pieces() {
        for method in METHODS {
            let cipher = cipher(method.name);
            let iv: Vec<u8> = (0..cipher.iv_len() as u8).collect();
            let mut encryptor = cipher.encryptor(&iv);
            let mut data = plain();
            for piece in data.chunks_mut(13) {
                encryptor.apply(piece).unwrap();
            }
            assert_eq!([iv, data].concat(), sealed(&cipher), "{}", method.name);
        }
    }

    #[test]
    fn packets_survive_a_round_trip_and_differ() {
        for method in METHODS {
            let cipher = cipher(method.name);
            let packet = cipher.seal_packet(b"data");
            assert_eq!(cipher.open_packet(&packet).unwrap(), b"data");
            if cipher.iv_len() > 0 {
                assert_ne!(packet, cipher.seal_packet(b"data"));
                let cut = &packet[..cipher.iv_len() - 1];
                assert_eq!(cipher.open_packet(cut), Err(OpenError::PacketTooShort));
            }
        }
    }

    #[test]
    fn stops_before_the_keystream_repeats() {
        use ctr::cipher::StreamCipherSeek;

        let mut stream = ChaCha20::new(&[0; 32].into(), &[0; 12].into());
        stream.seek((1_u64 << 38) - 64);
        let mut stream = Keystream(stream);
        let mut data = [0; 128];
        assert_eq!(stream.apply(&mut data), Err(CipherExhaustedError));
        assert_eq!(data, [0; 128], "failing must not send anything");
    }

    #[test]
    fn names_are_unique_and_found_in_any_case() {
        for (index, method) in METHODS.iter().enumerate() {
            assert!(METHODS[..index].iter().all(|m| m.name != method.name));
            assert_eq!(
                cipher(&method.name.to_ascii_uppercase()).iv_len(),
                method.iv_len
            );
        }
        let error = Cipher::new("aes-256-gcm", "").err().unwrap().to_string();
        assert!(error.contains("aes-256-cfb"), "{error}");
    }
}
