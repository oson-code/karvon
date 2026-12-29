//! A mieru session over UDP: the reliability that TCP would provide.
//!
//! [`PacketSession`] does no I/O and has no clock. Its owner passes in packets and the time, and
//! sends what [`PacketSession::next_packet`] returns, at the latest when
//! [`PacketSession::deadline`] has passed.
//!
//! The rules follow `pkg/protocol/session.go` of mieru (GPL-3.0). Loss is handled differently:
//! see [`outgoing`].

mod congestion;
mod incoming;
mod outgoing;

use std::time::Duration;

use self::incoming::Incoming;
use self::outgoing::Outgoing;
use crate::cipher::Cipher;
use crate::metadata::{Header, Kind, MAX_SESSION_PAYLOAD, RECEIVE_WINDOW};
use crate::random::{self, RandomError};
use crate::segment::{Sealer, open_packet};
use crate::stream::CloseReason;

/// How long an acknowledgement may wait for more segments to acknowledge. The reference client
/// waits as long. Waiting more would slow the server down, and acknowledging more often makes it
/// repeat segments that are only late.
const ACK_DELAY: Duration = Duration::from_millis(1);
/// The server drops a session after a minute of silence, so an idle one says something about
/// every five seconds, with a random deviation to have no rhythm.
const MIN_HEARTBEAT: Duration = Duration::from_secs(4);
const HEARTBEAT_SPREAD_MS: u32 = 2000;
/// How many segments may wait for being sent.
const MAX_QUEUE: usize = 128;
/// How long to try to deliver the rest while closing, without any progress.
const CLOSE_PATIENCE: Duration = Duration::from_secs(3);
const MAX_CLOSE_REQUESTS: u32 = 3;
/// How long to wait for missing segments after the server has closed the session.
const MIN_GRACE: Duration = Duration::from_millis(500);
const MAX_GRACE: Duration = Duration::from_secs(1);

/// How long the server may stay silent after the user's program has sent everything. The engine
/// cuts such a connection after ten seconds without letting the plugin send another packet, so
/// this leaves time to close the session properly.
const LINGER: Duration = Duration::from_secs(8);

/// How a session ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The client closed it.
    Closed,
    ClosedByServer(CloseReason),
    Failed(Failure),
}

/// Why a session ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Failure {
    #[error("the server stopped answering")]
    Unreachable,
    #[error("the end of the data from the server got lost")]
    Truncated,
    #[error("the connection has transferred as much as mieru allows")]
    Exhausted,
}

/// The server's wish to close the session.
#[derive(Clone, Copy, Debug)]
struct ServerClose {
    /// The number after its last data.
    sequence: u32,
    reason: CloseReason,
    /// When to stop waiting for missing data.
    deadline: Duration,
}

/// The client's wish to close the session.
#[derive(Clone, Copy, Debug)]
struct ClientClose {
    since: Duration,
    requests: u32,
    /// When to ask again, or to give up.
    next_request: Duration,
}

/// One session, which has a UDP socket of its own.
#[derive(Debug)]
pub(crate) struct PacketSession {
    id: u32,
    sealer: Sealer,
    cipher: Cipher,
    outgoing: Outgoing,
    incoming: Incoming,
    /// Whether the server has answered. Before that, only the opening may be sent.
    is_open: bool,
    /// When to acknowledge what has arrived.
    ack_due: Option<Duration>,
    /// Whether the server has to learn at once that there is room again.
    has_news: bool,
    /// The window the server was last told.
    told_window: u16,
    heartbeat_due: Duration,
    /// When data arrived last, or when the user's program ended, if it has.
    last_data: Option<Duration>,
    client_close: Option<ClientClose>,
    server_close: Option<ServerClose>,
    outcome: Option<Outcome>,
    /// The last segment, sent after the session has ended.
    farewell: Option<Kind>,
}

impl PacketSession {
    /// Prepares a session that starts with `request`.
    pub(crate) fn new(id: u32, sealer: Sealer, cipher: Cipher, request: &[u8]) -> Self {
        let mut session = Self {
            id,
            sealer,
            cipher,
            outgoing: Outgoing::new(),
            incoming: Incoming::default(),
            is_open: false,
            ack_due: None,
            has_news: false,
            told_window: RECEIVE_WINDOW,
            heartbeat_due: Duration::ZERO,
            last_data: None,
            client_close: None,
            server_close: None,
            outcome: None,
            farewell: None,
        };
        let fits = request.len() <= MAX_SESSION_PAYLOAD && session.sealer.can_open_with_data();
        let (early, later) = request.split_at(if fits { request.len() } else { 0 });
        session.outgoing.push(Kind::OpenRequest, 0, early.to_vec());
        session.write(later);
        session
    }

    /// Whether the session takes more data now.
    pub(crate) fn is_writable(&self) -> bool {
        self.outcome.is_none() && self.outgoing.queued() < MAX_QUEUE
    }

    /// Queues data for the server.
    pub(crate) fn write(&mut self, data: &[u8]) {
        let pieces = data.chunks(self.sealer.max_data());
        for (piece, remaining) in pieces.clone().zip((0..pieces.len()).rev()) {
            let remaining = u8::try_from(remaining).unwrap_or(u8::MAX);
            if !self
                .outgoing
                .push(Kind::DataToServer, remaining, piece.to_vec())
            {
                self.end(
                    Outcome::Failed(Failure::Exhausted),
                    Some(Kind::CloseRequest),
                );
                return;
            }
        }
    }

    /// Notes that the user's program sends nothing more. The answer may still arrive, since a
    /// session cannot be closed for one direction only.
    pub(crate) fn end_data(&mut self, now: Duration) {
        self.last_data = Some(now);
    }

    /// Closes the session once the server has received everything.
    pub(crate) fn close(&mut self, now: Duration) {
        self.client_close.get_or_insert(ClientClose {
            since: now,
            requests: 0,
            next_request: now,
        });
    }

    /// Ends the session without telling the server, because it cannot be reached any more.
    pub(crate) fn abandon(&mut self) {
        self.end(Outcome::Closed, None);
    }

    /// Returns the next data for the user's program.
    pub(crate) fn read(&mut self) -> Option<Vec<u8>> {
        let data = self.incoming.read()?;
        // The server does not ask whether there is room again, so it has to be told.
        if self.told_window < RECEIVE_WINDOW / 4 && self.incoming.window() >= RECEIVE_WINDOW / 2 {
            self.has_news = true;
        }
        Some(data)
    }

    /// Whether an acknowledgement should be sent without waiting for the deadline.
    pub(crate) fn has_urgent_news(&self) -> bool {
        self.has_news
    }

    /// Returns how the session ended, once it has.
    pub(crate) fn outcome(&self) -> Option<Outcome> {
        self.outcome
    }

    fn end(&mut self, outcome: Outcome, farewell: Option<Kind>) {
        if self.outcome.is_none() {
            self.outcome = Some(outcome);
            self.farewell = farewell;
        }
    }

    /// Takes a packet from the server. Anything invalid is ignored: anyone can send packets.
    pub(crate) fn receive(&mut self, packet: &mut [u8], now: Duration) {
        let Ok(segment) = open_packet(&self.cipher, packet) else {
            return;
        };
        let header = segment.header;
        if header.session != self.id || self.outcome.is_some() {
            return;
        }
        match header.kind {
            Kind::OpenResponse => {
                // The answer proves that the opening, the segment with number 0, has arrived.
                self.outgoing.on_expected(1, now);
                self.accept(header.sequence, segment.payload, now);
            }
            Kind::DataToClient => {
                self.outgoing.set_peer_window(header.window);
                self.outgoing.on_expected(header.expected, now);
                self.accept(header.sequence, segment.payload, now);
            }
            Kind::AckToClient => {
                self.outgoing.set_peer_window(header.window);
                self.outgoing.on_acknowledgement(header.expected, now);
            }
            Kind::CloseRequest => self.on_close_request(&header, now),
            Kind::CloseResponse => {
                if self.client_close.is_some_and(|close| close.requests > 0) {
                    self.end(Outcome::Closed, None);
                }
            }
            Kind::OpenRequest | Kind::DataToServer | Kind::AckToServer => {}
        }
        self.finish_server_close();
    }

    fn accept(&mut self, sequence: u32, payload: Vec<u8>, now: Duration) {
        self.is_open = true;
        if let Some(last_data) = &mut self.last_data {
            *last_data = now;
        }
        let expected = self.incoming.expected();
        self.incoming.accept(sequence, payload);
        self.ack_due.get_or_insert(now + ACK_DELAY);
        if let Some(close) = &mut self.server_close
            && self.incoming.expected() > expected
        {
            close.deadline = now + grace(&self.outgoing);
        }
    }

    fn on_close_request(&mut self, header: &Header, now: Duration) {
        let reason = CloseReason::from_status(header.status);
        if reason == CloseReason::QuotaExhausted {
            self.end(Outcome::ClosedByServer(reason), Some(Kind::CloseResponse));
            return;
        }
        self.server_close.get_or_insert(ServerClose {
            sequence: header.sequence,
            reason,
            deadline: now + grace(&self.outgoing),
        });
        self.ack_due = Some(now);
    }

    /// Ends the session if the server has closed it and all its data is here.
    fn finish_server_close(&mut self) {
        if let Some(close) = self.server_close
            && self.incoming.expected() >= close.sequence
        {
            self.end(
                Outcome::ClosedByServer(close.reason),
                Some(Kind::CloseResponse),
            );
        }
    }

    /// Returns the next packet to send now, or `None` until something arrives, is written or
    /// the deadline has passed.
    pub(crate) fn next_packet(
        &mut self,
        now: Duration,
        minute: u32,
    ) -> Result<Option<Vec<u8>>, RandomError> {
        self.on_time(now);
        if self.outcome.is_some() {
            return match self.farewell.take() {
                Some(kind) => self.seal_control(kind, minute).map(Some),
                None => Ok(None),
            };
        }
        if let Some(packet) = self.next_data(now, minute)? {
            return Ok(Some(packet));
        }
        if self.wants_acknowledgement(now) {
            return self.seal_acknowledgement(now, minute).map(Some);
        }
        if self.wants_close_request(now) {
            return self.seal_control(Kind::CloseRequest, minute).map(Some);
        }
        Ok(None)
    }

    /// Ends the session if the server took too long.
    fn on_time(&mut self, now: Duration) {
        if self.linger_ends().is_some_and(|end| now >= end) {
            self.close(now);
        }
        if self.outgoing.on_time(now).is_err() {
            self.end(Outcome::Failed(Failure::Unreachable), None);
        }
        if self.server_close.is_some_and(|close| now >= close.deadline) {
            self.end(
                Outcome::Failed(Failure::Truncated),
                Some(Kind::CloseResponse),
            );
        }
        if self.patience_ends().is_some_and(|end| now >= end) {
            self.end(Outcome::Closed, Some(Kind::CloseRequest));
        }
    }

    /// Returns when to close the session because nobody uses it any more.
    fn linger_ends(&self) -> Option<Duration> {
        let last_data = self.last_data.filter(|_| self.client_close.is_none())?;
        Some(last_data + LINGER)
    }

    /// Returns when to stop delivering the rest of the data while closing.
    fn patience_ends(&self) -> Option<Duration> {
        let close = self.client_close?;
        (!self.outgoing.is_empty())
            .then(|| close.since.max(self.outgoing.last_progress()) + CLOSE_PATIENCE)
    }

    fn next_data(&mut self, now: Duration, minute: u32) -> Result<Option<Vec<u8>>, RandomError> {
        let is_opening = self.outgoing.is_unused();
        let Some(message) = self.outgoing.next(now, self.is_open || is_opening) else {
            return Ok(None);
        };
        let header = Header {
            expected: self.incoming.expected(),
            window: self.incoming.window(),
            remaining: message.remaining,
            ..Header::new(message.kind, self.id, message.sequence)
        };
        let packet = self.sealer.seal(header, &message.payload, minute)?;
        if message.kind == Kind::DataToServer {
            // Data acknowledges as well.
            self.told(header.window, now)?;
        }
        Ok(Some(packet))
    }

    fn wants_acknowledgement(&self, now: Duration) -> bool {
        self.is_open
            && (self.has_news
                || self.ack_due.is_some_and(|due| now >= due)
                || now >= self.heartbeat_due)
    }

    fn seal_acknowledgement(&mut self, now: Duration, minute: u32) -> Result<Vec<u8>, RandomError> {
        let last = self.outgoing.next_sequence().saturating_sub(1);
        let header = Header {
            expected: self.incoming.expected(),
            window: self.incoming.window(),
            ..Header::new(Kind::AckToServer, self.id, last)
        };
        self.told(header.window, now)?;
        self.sealer.seal(header, &[], minute)
    }

    /// Notes that the server is up to date.
    fn told(&mut self, window: u16, now: Duration) -> Result<(), RandomError> {
        self.told_window = window;
        self.has_news = false;
        self.ack_due = None;
        let deviation = Duration::from_millis(u64::from(random::up_to(HEARTBEAT_SPREAD_MS)?));
        self.heartbeat_due = now + MIN_HEARTBEAT + deviation;
        Ok(())
    }

    /// Whether to ask the server to close the session, for the first time or again.
    fn wants_close_request(&mut self, now: Duration) -> bool {
        if !self.outgoing.is_empty() {
            return false;
        }
        let timeout = self.outgoing.timeout();
        let Some(close) = &mut self.client_close else {
            return false;
        };
        if now < close.next_request {
            return false;
        }
        if close.requests == MAX_CLOSE_REQUESTS {
            self.end(Outcome::Closed, None);
            return false;
        }
        close.requests += 1;
        close.next_request = now + timeout;
        true
    }

    fn seal_control(&mut self, kind: Kind, minute: u32) -> Result<Vec<u8>, RandomError> {
        let header = Header::new(kind, self.id, self.outgoing.next_sequence());
        self.sealer.seal(header, &[], minute)
    }

    /// Returns when [`Self::next_packet`] should be called even if nothing happens.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        if self.outcome.is_some() {
            return None;
        }
        let close_request = self
            .client_close
            .filter(|_| self.outgoing.is_empty())
            .map(|close| close.next_request);
        [
            self.outgoing.deadline(),
            self.ack_due.filter(|_| self.is_open),
            self.is_open.then_some(self.heartbeat_due),
            self.server_close.map(|close| close.deadline),
            self.linger_ends(),
            self.patience_ends(),
            close_request,
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

/// Returns how long missing segments may take once the server has closed the session.
fn grace(outgoing: &Outgoing) -> Duration {
    (outgoing.timeout() * 2).clamp(MIN_GRACE, MAX_GRACE)
}

#[cfg(test)]
mod tests;
