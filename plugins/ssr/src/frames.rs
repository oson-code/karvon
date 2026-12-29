//! Reading a stream that arrives cut at any point.

use karvon_plugin_kit::Open;

use crate::error::OpenError;

/// How one frame of a stream is read.
pub trait FrameFormat {
    /// Reads the frame at the start of `wire` and appends its content to `plain`.
    ///
    /// Returns how many bytes the frame takes up, or `None`, with nothing appended, while its end
    /// is still missing. Must return an error rather than wait for an endless frame.
    fn read(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<Option<usize>, OpenError>;
}

/// Keeps incomplete frames until the rest arrives.
pub struct FrameReader<F> {
    format: F,
    pending: Vec<u8>,
}

impl<F> FrameReader<F> {
    pub fn new(format: F) -> Self {
        Self {
            format,
            pending: Vec::new(),
        }
    }
}

impl<F: FrameFormat> Open for FrameReader<F> {
    type Error = OpenError;

    fn open(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<(), OpenError> {
        self.pending.extend_from_slice(wire);
        let mut rest = self.pending.as_slice();
        while let Some(length) = self.format.read(rest, plain)? {
            rest = rest.get(length..).unwrap_or_default();
        }
        let done = self.pending.len() - rest.len();
        self.pending.drain(..done);
        Ok(())
    }
}

/// Reads the padding that starts `frame` in the `auth_sha1_v4` and `auth_aes128` protocols, and
/// returns what follows it. `long` reads the two-byte form of the length.
pub fn skip_padding(frame: &[u8], long: fn([u8; 2]) -> u16) -> Result<&[u8], OpenError> {
    let length = match frame {
        [0xff, a, b, ..] => usize::from(long([*a, *b])),
        [length, ..] => usize::from(*length),
        [] => return Err(OpenError::InvalidPadding),
    };
    frame.get(length..).ok_or(OpenError::InvalidPadding)
}

/// Appends padding with `content` in the form [`skip_padding`] reads.
pub fn append_padding(wire: &mut Vec<u8>, content: &[u8], long: fn(u16) -> [u8; 2]) {
    /// Longest padding whose length fits the one-byte form, which counts itself.
    const MAX_SHORT: usize = 127;
    let length = u16::try_from(content.len()).expect("padding is shorter than a frame");
    if content.len() <= MAX_SHORT {
        wire.push(length as u8 + 1);
    } else {
        wire.push(0xff);
        wire.extend_from_slice(&long(length + 3));
    }
    wire.extend_from_slice(content);
}

#[cfg(test)]
pub mod testing {
    use super::*;

    /// Checks that `wire` gives `plain` however it is cut: in one piece, byte by byte, and in two
    /// pieces split at every point.
    pub fn assert_opens<O: Open<Error = OpenError>>(
        new: impl Fn() -> O,
        wire: &[u8],
        plain: &[u8],
    ) {
        let open_all = |pieces: &[&[u8]]| {
            let mut open = new();
            let mut out = Vec::new();
            for piece in pieces {
                open.open(piece, &mut out).expect("the data is valid");
            }
            out
        };
        assert_eq!(open_all(&[wire]), plain);
        assert_eq!(open_all(&wire.chunks(1).collect::<Vec<_>>()), plain);
        for cut in 0..wire.len() {
            let (first, second) = wire.split_at(cut);
            assert_eq!(open_all(&[first, second]), plain, "cut at {cut}");
        }
    }

    /// Checks that no single changed bit lets anything but a correct start of `plain` through.
    pub fn assert_rejects_changes<O: Open<Error = OpenError>>(
        new: impl Fn() -> O,
        wire: &[u8],
        plain: &[u8],
    ) {
        for at in 0..wire.len() {
            let mut changed = wire.to_vec();
            changed[at] ^= 1 << (at % 8);
            let mut out = Vec::new();
            let result = new().open(&changed, &mut out);
            assert!(plain.starts_with(&out), "byte {at} let wrong data through");
            assert!(
                result.is_err() || out.len() < plain.len(),
                "a change to byte {at} went unnoticed"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_survives_a_round_trip_at_every_size() {
        for size in [0, 1, 126, 127, 128, 254, 255, 511, 1500] {
            let mut frame = Vec::new();
            append_padding(&mut frame, &vec![7; size], u16::to_be_bytes);
            frame.extend_from_slice(b"data");
            assert_eq!(
                skip_padding(&frame, u16::from_be_bytes),
                Ok(&b"data"[..]),
                "{size} bytes"
            );
        }
    }

    #[test]
    fn rejects_padding_longer_than_the_frame() {
        for frame in [&b""[..], &[9, 0, 0], &[0xff], &[0xff, 9], &[0xff, 0, 9]] {
            assert_eq!(
                skip_padding(frame, u16::from_be_bytes),
                Err(OpenError::InvalidPadding),
                "{frame:?}"
            );
        }
    }
}
