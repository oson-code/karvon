//! A mieru session over its own TCP connection.
//!
//! TCP already delivers everything in order, so sequence numbers only count up and there are no
//! acknowledgements.

use std::time::Duration;

use crate::metadata::{Header, Kind, MAX_SESSION_PAYLOAD, RECEIVE_WINDOW};
use crate::pattern::{FragmentPattern, FragmentTarget};
use crate::random::{self, RandomError};
use crate::segment::{Sealer, Segment, SegmentError, StreamOpener};

/// What a session reports as its status when the user's traffic quota is used up.
const STATUS_QUOTA_EXHAUSTED: u8 = 1;

/// The server broke the rules of the protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum SessionError {
    #[error(transparent)]
    Segment(#[from] SegmentError),
    #[error("a segment belongs to another session or is not meant for a client")]
    Unexpected,
}

/// Why the server closed a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloseReason {
    Finished,
    QuotaExhausted,
}

impl CloseReason {
    pub(crate) fn from_status(status: u8) -> Self {
        if status == STATUS_QUOTA_EXHAUSTED {
            Self::QuotaExhausted
        } else {
            Self::Finished
        }
    }
}

/// Bytes for the server, and how long to wait before the next write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Write {
    pub(crate) bytes: Vec<u8>,
    pub(crate) pause: Duration,
}

/// Turns the client's data into segments.
#[derive(Debug)]
pub(crate) struct StreamSender {
    sealer: Sealer,
    fragments: Option<FragmentPattern>,
    session: u32,
    sequence: u32,
}

impl StreamSender {
    pub(crate) fn new(sealer: Sealer, fragments: Option<FragmentPattern>, session: u32) -> Self {
        Self {
            sealer,
            fragments,
            session,
            sequence: 0,
        }
    }

    /// Opens the session. This must come first, and only once.
    pub(crate) fn open(&mut self, data: &[u8], minute: u32) -> Result<Vec<Write>, RandomError> {
        let fits = data.len() <= MAX_SESSION_PAYLOAD && self.sealer.can_open_with_data();
        let (early, later) = data.split_at(if fits { data.len() } else { 0 });
        let header = self.header(Kind::OpenRequest);
        let opening = self.sealer.seal(header, early, minute)?;
        // Opening is both a session's message and the first write, so either target means it.
        let mut writes = self.split(opening)?;
        writes.extend(self.data(later, minute)?);
        Ok(writes)
    }

    pub(crate) fn data(&mut self, data: &[u8], minute: u32) -> Result<Vec<Write>, RandomError> {
        let mut bytes = Vec::with_capacity(data.len() + 1024);
        let pieces = data.chunks(self.sealer.max_data());
        for (piece, remaining) in pieces.clone().zip((0..pieces.len()).rev()) {
            let header = Header {
                remaining: u8::try_from(remaining).unwrap_or(u8::MAX),
                window: RECEIVE_WINDOW,
                ..self.header(Kind::DataToServer)
            };
            bytes.extend(self.sealer.seal(header, piece, minute)?);
        }
        Ok(whole(bytes))
    }

    /// Asks the server to close the session.
    pub(crate) fn close(&mut self, minute: u32) -> Result<Vec<Write>, RandomError> {
        self.control(Kind::CloseRequest, minute)
    }

    /// Confirms that the server closed the session.
    pub(crate) fn confirm_close(&mut self, minute: u32) -> Result<Vec<Write>, RandomError> {
        self.control(Kind::CloseResponse, minute)
    }

    fn control(&mut self, kind: Kind, minute: u32) -> Result<Vec<Write>, RandomError> {
        let header = self.header(kind);
        let bytes = self.sealer.seal(header, &[], minute)?;
        match &self.fragments {
            Some(fragments) if fragments.target == FragmentTarget::Sessions => self.split(bytes),
            _ => Ok(whole(bytes)),
        }
    }

    fn header(&mut self, kind: Kind) -> Header {
        let header = Header::new(kind, self.session, self.sequence);
        self.sequence = self.sequence.wrapping_add(1);
        header
    }

    /// Splits a segment into small writes if the traffic pattern says so.
    fn split(&self, bytes: Vec<u8>) -> Result<Vec<Write>, RandomError> {
        let Some(pattern) = &self.fragments else {
            return Ok(whole(bytes));
        };
        let (min, max) = fragment_lens(bytes.len(), pattern);
        let max_pause_ms = pattern.max_pause.as_millis() as u32;
        let mut rest = bytes.as_slice();
        let mut writes = Vec::new();
        while !rest.is_empty() {
            let len = if writes.len() + 1 >= pattern.max_fragments {
                rest.len()
            } else {
                (min + random::up_to((max - min) as u32)? as usize).min(rest.len())
            };
            let (piece, later) = rest.split_at(len);
            rest = later;
            let pause_ms = if rest.is_empty() || max_pause_ms == 0 {
                0
            } else {
                1 + random::up_to(max_pause_ms - 1)?
            };
            writes.push(Write {
                bytes: piece.to_vec(),
                pause: Duration::from_millis(u64::from(pause_ms)),
            });
        }
        Ok(writes)
    }
}

fn whole(bytes: Vec<u8>) -> Vec<Write> {
    if bytes.is_empty() {
        return Vec::new();
    }
    vec![Write {
        bytes,
        pause: Duration::ZERO,
    }]
}

/// Returns the shortest and longest fragment for a segment of `len` bytes, neither below one.
fn fragment_lens(len: usize, pattern: &FragmentPattern) -> (usize, usize) {
    let default_min = len.isqrt() + 1;
    let (min, max) = (usize::from(pattern.min_len), usize::from(pattern.max_len));
    match (min, max) {
        (0, 0) => (default_min, default_min.max(len / 2)),
        (0, max) => (default_min.min((max / 2).max(1)), max),
        (min, 0) => (min, min.max(len / 2)),
        (min, max) => (min, min.max(max)),
    }
}

/// What arrives from the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    Data(Vec<u8>),
    /// The server closed the session and waits for a confirmation.
    CloseRequested(CloseReason),
    /// The server confirmed that the session is closed.
    Closed,
}

/// Turns the bytes from the server into the client's data.
#[derive(Debug)]
pub(crate) struct StreamReceiver {
    opener: StreamOpener,
    session: u32,
}

impl StreamReceiver {
    pub(crate) fn new(opener: StreamOpener, session: u32) -> Self {
        Self { opener, session }
    }

    pub(crate) fn push(&mut self, wire: &[u8]) {
        self.opener.push(wire);
    }

    /// Returns the next event, or `None` until more bytes arrive.
    pub(crate) fn next(&mut self) -> Result<Option<Event>, SessionError> {
        while let Some(segment) = self.opener.next()? {
            if let Some(event) = self.event(segment)? {
                return Ok(Some(event));
            }
        }
        Ok(None)
    }

    fn event(&self, segment: Segment) -> Result<Option<Event>, SessionError> {
        if segment.header.session != self.session {
            return Err(SessionError::Unexpected);
        }
        match segment.header.kind {
            Kind::OpenResponse | Kind::DataToClient if segment.payload.is_empty() => Ok(None),
            Kind::OpenResponse | Kind::DataToClient => Ok(Some(Event::Data(segment.payload))),
            Kind::AckToClient => Ok(None),
            Kind::CloseRequest => Ok(Some(Event::CloseRequested(CloseReason::from_status(
                segment.header.status,
            )))),
            Kind::CloseResponse => Ok(Some(Event::Closed)),
            Kind::OpenRequest | Kind::DataToServer | Kind::AckToServer => {
                Err(SessionError::Unexpected)
            }
        }
    }
}

#[cfg(test)]
mod tests;
