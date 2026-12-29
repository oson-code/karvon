//! Segments, the unit both transports carry.
//!
//! ```text
//! [nonce] | metadata, tag | middle padding | payload, tag | end padding
//! ```
//!
//! TCP sends the nonce only once per direction and counts it up afterwards. Over UDP every
//! packet is one segment with its own nonce.
//!
//! The metadata also says when a segment was sent. The server checks this, the client does not:
//! the key, the session and the sequence number already rule out replays, and a slow program may
//! read a segment long after it was sent.

use crate::cipher::{Cipher, TAG_LEN};
use crate::low_entropy::{Filler, Spreading};
use crate::metadata::{Header, Kind, Layout, METADATA_LEN, Metadata, Spread};
use crate::nonce::{self, NONCE_LEN, Nonce, NonceSource};
use crate::padding::Padding;
use crate::pattern::{LowEntropyPattern, TrafficPattern};
use crate::random::{self, RandomError};

const SEALED_METADATA_LEN: usize = METADATA_LEN + TAG_LEN;
/// Everything in a packet that is neither payload nor padding.
const PACKET_OVERHEAD: usize = NONCE_LEN + SEALED_METADATA_LEN + TAG_LEN;
/// The packet size mihomo uses for mieru, IP and UDP headers not included.
const PACKET_LEN: usize = 1400;
/// The largest payload the reference puts into one TCP segment.
const MAX_STREAM_PAYLOAD: usize = 32 * 1024;

/// What carries the segments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// One TCP connection.
    Tcp,
    /// UDP packets, with a reliability layer on top.
    Udp,
}

/// A decrypted segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Segment {
    pub(crate) header: Header,
    pub(crate) payload: Vec<u8>,
}

/// The server sent something that is not a valid segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum SegmentError {
    #[error("the data cannot be decrypted")]
    Forged,
    #[error("a segment has invalid metadata")]
    Malformed,
}

/// Encrypts segments for one direction of a connection.
#[derive(Debug)]
pub(crate) struct Sealer {
    transport: Transport,
    cipher: Cipher,
    nonces: NonceSource,
    /// The nonce of the next encryption over TCP, once the first one was sent.
    next_nonce: Option<Nonce>,
    padding: Padding,
    low_entropy: Option<LowEntropyPattern>,
    filler: Filler,
}

/// The parts of a segment that are chosen rather than given.
struct Plan {
    layout: Layout,
    middle: Vec<u8>,
    end: Vec<u8>,
}

impl Sealer {
    pub(crate) fn new(
        transport: Transport,
        cipher: Cipher,
        username: &str,
        pattern: &TrafficPattern,
    ) -> Result<Self, RandomError> {
        Ok(Self {
            transport,
            cipher,
            nonces: NonceSource::new(username, &pattern.nonce),
            next_nonce: None,
            padding: Padding::new(username, pattern.padding),
            low_entropy: pattern.low_entropy,
            filler: if random::up_to(1)? == 0 {
                Filler::Zeros
            } else {
                Filler::Ones
            },
        })
    }

    /// Whether opening a session can carry data. Only data segments support low entropy.
    pub(crate) fn can_open_with_data(&self) -> bool {
        self.low_entropy.is_none()
    }

    /// Returns how much data fits into one segment.
    pub(crate) fn max_data(&self) -> usize {
        let (wire, limit) = match self.transport {
            Transport::Tcp => (usize::from(u16::MAX), MAX_STREAM_PAYLOAD),
            Transport::Udp => (PACKET_LEN - PACKET_OVERHEAD, usize::MAX),
        };
        match &self.low_entropy {
            Some(low_entropy) => low_entropy.mode.data_len(wire).min(limit),
            None => wire.min(limit),
        }
    }

    /// Returns the encrypted segment. `payload` must not be longer than [`Self::max_data`].
    pub(crate) fn seal(
        &mut self,
        header: Header,
        payload: &[u8],
        minute: u32,
    ) -> Result<Vec<u8>, RandomError> {
        let plan = self.plan(header.kind, payload.len())?;
        let payload_len = usize::from(plan.layout.payload);
        let mut out =
            Vec::with_capacity(PACKET_OVERHEAD + plan.middle.len() + payload_len + plan.end.len());
        let mut nonce = self.start(&mut out)?;

        let metadata = Metadata {
            header,
            layout: plan.layout,
            minute,
        };
        self.seal_part(&mut nonce, &metadata.encode(), &mut out);
        out.extend_from_slice(&plan.middle);
        if !payload.is_empty() {
            let start = out.len();
            self.seal_part(&mut nonce, payload, &mut out);
            if let Some(spread) = &plan.layout.spread {
                let sealed = out.split_off(start);
                let (body, tag) = sealed.split_at(payload.len());
                out.extend_from_slice(&spread.spreading.encode(body, self.filler));
                out.extend_from_slice(tag);
            }
        }
        out.extend_from_slice(&plan.end);
        if self.transport == Transport::Tcp {
            self.next_nonce = Some(nonce);
        }
        Ok(out)
    }

    /// Returns the nonce to begin with, after writing it to `out` if the server needs it.
    fn start(&mut self, out: &mut Vec<u8>) -> Result<Nonce, RandomError> {
        if let Some(nonce) = self.next_nonce {
            return Ok(nonce);
        }
        let nonce = self.nonces.next()?;
        out.extend_from_slice(&nonce);
        Ok(nonce)
    }

    fn seal_part(&self, nonce: &mut Nonce, plain: &[u8], out: &mut Vec<u8>) {
        let start = out.len();
        out.extend_from_slice(plain);
        self.cipher.seal(nonce, out, start);
        after_part(self.transport, nonce);
    }

    fn plan(&self, kind: Kind, payload_len: usize) -> Result<Plan, RandomError> {
        let spread = match &self.low_entropy {
            Some(pattern)
                if payload_len > 0 && matches!(kind, Kind::DataToServer | Kind::DataToClient) =>
            {
                Some(Spread {
                    spreading: Spreading::random(pattern.mode, pattern.rotation)?,
                    decoded_len: payload_len as u16,
                })
            }
            _ => None,
        };
        let wire_len = match &spread {
            Some(spread) => spread.spreading.mode.encoded_len(payload_len),
            None => payload_len,
        };
        let room = match self.transport {
            Transport::Tcp => usize::MAX,
            Transport::Udp => (PACKET_LEN - PACKET_OVERHEAD).saturating_sub(wire_len),
        };
        let (middle, end) = if kind.is_session() {
            let end = self.padding.session(PACKET_OVERHEAD + wire_len, room)?;
            (Vec::new(), end)
        } else {
            let middle = self.padding.middle(room)?;
            let end = self.padding.end(room - middle.len())?;
            (middle, end)
        };
        Ok(Plan {
            layout: Layout {
                middle_padding: middle.len() as u8,
                payload: wire_len as u16,
                end_padding: end.len() as u8,
                spread,
            },
            middle,
            end,
        })
    }
}

/// Decrypts the segments that arrive over TCP, however the bytes are split.
#[derive(Debug)]
pub(crate) struct StreamOpener {
    cipher: Cipher,
    nonce: Option<Nonce>,
    buffer: Vec<u8>,
    /// How much of `buffer` was already used.
    used: usize,
    /// The metadata of a segment whose remaining parts have not arrived yet.
    metadata: Option<Metadata>,
}

impl StreamOpener {
    pub(crate) fn new(cipher: Cipher) -> Self {
        Self {
            cipher,
            nonce: None,
            buffer: Vec::new(),
            used: 0,
            metadata: None,
        }
    }

    pub(crate) fn push(&mut self, wire: &[u8]) {
        self.buffer.drain(..self.used);
        self.used = 0;
        self.buffer.extend_from_slice(wire);
    }

    /// Returns the next segment, or `None` until more bytes arrive.
    pub(crate) fn next(&mut self) -> Result<Option<Segment>, SegmentError> {
        let Some(metadata) = self.metadata()? else {
            return Ok(None);
        };
        let len = body_len(&metadata.layout);
        let Some(body) = take(&mut self.buffer, &mut self.used, len) else {
            self.metadata = Some(metadata);
            return Ok(None);
        };
        let nonce = self.nonce.as_mut().ok_or(SegmentError::Malformed)?;
        let segment = open_body(&self.cipher, nonce, &metadata, body)?;
        if metadata.layout.payload > 0 {
            after_part(Transport::Tcp, nonce);
        }
        Ok(Some(segment))
    }

    fn metadata(&mut self) -> Result<Option<Metadata>, SegmentError> {
        if let Some(metadata) = self.metadata.take() {
            return Ok(Some(metadata));
        }
        if self.nonce.is_none() {
            self.nonce = take(&mut self.buffer, &mut self.used, NONCE_LEN)
                .and_then(|nonce| Nonce::try_from(&*nonce).ok());
        }
        let Some(nonce) = &mut self.nonce else {
            return Ok(None);
        };
        let Some(sealed) = take(&mut self.buffer, &mut self.used, SEALED_METADATA_LEN) else {
            return Ok(None);
        };
        let metadata = open_metadata(&self.cipher, nonce, sealed)?;
        after_part(Transport::Tcp, nonce);
        Ok(Some(metadata))
    }
}

/// Decrypts a packet, which must hold exactly one segment.
pub(crate) fn open_packet(cipher: &Cipher, packet: &mut [u8]) -> Result<Segment, SegmentError> {
    let (nonce, rest) = packet
        .split_at_mut_checked(NONCE_LEN)
        .ok_or(SegmentError::Malformed)?;
    let nonce = Nonce::try_from(&*nonce).map_err(|_| SegmentError::Malformed)?;
    let (sealed, body) = rest
        .split_at_mut_checked(SEALED_METADATA_LEN)
        .ok_or(SegmentError::Malformed)?;
    let metadata = open_metadata(cipher, &nonce, sealed)?;
    if body.len() != body_len(&metadata.layout) {
        return Err(SegmentError::Malformed);
    }
    open_body(cipher, &nonce, &metadata, body)
}

/// TCP never sends a nonce again, so both sides count it up after every use. Over UDP both
/// parts of a packet share its nonce, as the protocol demands.
fn after_part(transport: Transport, nonce: &mut Nonce) {
    if transport == Transport::Tcp {
        nonce::advance(nonce);
    }
}

fn take<'a>(buffer: &'a mut [u8], used: &mut usize, len: usize) -> Option<&'a mut [u8]> {
    let end = used.checked_add(len)?;
    let taken = buffer.get_mut(*used..end)?;
    *used = end;
    Some(taken)
}

/// Returns the length of everything behind the metadata.
fn body_len(layout: &Layout) -> usize {
    let payload = match layout.payload {
        0 => 0,
        len => usize::from(len) + TAG_LEN,
    };
    usize::from(layout.middle_padding) + payload + usize::from(layout.end_padding)
}

fn open_metadata(
    cipher: &Cipher,
    nonce: &Nonce,
    sealed: &mut [u8],
) -> Result<Metadata, SegmentError> {
    let plain = cipher
        .open(nonce, sealed)
        .map_err(|_| SegmentError::Forged)?;
    <&[u8; METADATA_LEN]>::try_from(&*plain)
        .ok()
        .and_then(Metadata::decode)
        .ok_or(SegmentError::Malformed)
}

/// Decrypts the payload in `body`, which must be as long as [`body_len`] says.
fn open_body(
    cipher: &Cipher,
    nonce: &Nonce,
    metadata: &Metadata,
    body: &mut [u8],
) -> Result<Segment, SegmentError> {
    let layout = &metadata.layout;
    let start = usize::from(layout.middle_padding);
    let end = body.len().saturating_sub(usize::from(layout.end_padding));
    let sealed = body.get_mut(start..end).ok_or(SegmentError::Malformed)?;
    let payload = match &layout.spread {
        _ if sealed.is_empty() => Vec::new(),
        None => open_payload(cipher, nonce, sealed)?,
        Some(spread) => {
            let (body, tag) = sealed
                .split_at_checked(usize::from(layout.payload))
                .ok_or(SegmentError::Malformed)?;
            let mut sealed = spread
                .spreading
                .decode(body, usize::from(spread.decoded_len))
                .ok_or(SegmentError::Malformed)?;
            sealed.extend_from_slice(tag);
            open_payload(cipher, nonce, &mut sealed)?
        }
    };
    Ok(Segment {
        header: metadata.header,
        payload,
    })
}

fn open_payload(
    cipher: &Cipher,
    nonce: &Nonce,
    sealed: &mut [u8],
) -> Result<Vec<u8>, SegmentError> {
    cipher
        .open(nonce, sealed)
        .map(|plain| plain.to_vec())
        .map_err(|_| SegmentError::Forged)
}

#[cfg(test)]
mod tests;
