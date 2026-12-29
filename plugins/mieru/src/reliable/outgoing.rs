//! Sends segments until the server has acknowledged them.
//!
//! The server acknowledges everything before a sequence number, but never says which later
//! segments it has. A repeated acknowledgement shows that one segment is lost, and it is sent
//! again at once, like in TCP. If another one from the same time turns out to be missing, all of
//! them are repeated: finding hundreds of lost ones takes a round trip each, and a queue that
//! overflows on the way loses that many. The server ignores what it has already.

use std::collections::VecDeque;
use std::time::Duration;

use super::congestion::{RoundTrip, Window};
use crate::metadata::{Kind, RECEIVE_WINDOW};

/// So many acknowledgements of the same number prove that the segment with it is lost.
const LOSS_EVIDENCE: u32 = 3;
/// If more than one out of so many segments is lost, the way is overloaded.
const OVERLOAD: usize = 10;
/// How often one segment is sent before the server counts as gone.
const MAX_TRANSMISSIONS: u32 = 20;
/// What the server can take before it has said so.
const INITIAL_PEER_WINDOW: u16 = 16;

/// A segment on its way to the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Message {
    pub(super) kind: Kind,
    pub(super) sequence: u32,
    /// How many segments of the same write follow.
    pub(super) remaining: u8,
    pub(super) payload: Vec<u8>,
}

#[derive(Debug)]
struct Sent {
    message: Message,
    at: Duration,
    transmissions: u32,
    /// Waits to be sent again.
    lost: bool,
}

/// How lost segments are being replaced. It is over once the server has everything before `until`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Recovery {
    /// Only the first missing segment was sent again.
    Single { until: u32 },
    /// Everything before `until` is sent again.
    Everything { until: u32 },
}

/// The server did not acknowledge a segment after many attempts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Unreachable;

#[derive(Debug)]
pub(super) struct Outgoing {
    /// The number of the next new segment.
    next_sequence: u32,
    /// Not sent yet.
    queue: VecDeque<Message>,
    /// Sent but not acknowledged, without gaps in the numbers.
    unacknowledged: VecDeque<Sent>,
    /// The numbers of segments to send again, in order.
    lost: VecDeque<u32>,
    peer_window: u16,
    window: Window,
    round_trip: RoundTrip,
    /// How often the current acknowledgement was repeated.
    repeated: u32,
    recovery: Option<Recovery>,
    /// Where the last recovery ended.
    recovered: u32,
    /// Timeouts since the last progress.
    timeouts: u32,
    last_progress: Duration,
}

impl Outgoing {
    pub(super) fn new() -> Self {
        Self {
            next_sequence: 0,
            queue: VecDeque::new(),
            unacknowledged: VecDeque::new(),
            lost: VecDeque::new(),
            peer_window: INITIAL_PEER_WINDOW,
            window: Window::new(),
            round_trip: RoundTrip::default(),
            repeated: 0,
            recovery: None,
            recovered: 0,
            timeouts: 0,
            last_progress: Duration::ZERO,
        }
    }

    /// Queues a segment. Returns `false` if the session has used up all its numbers.
    pub(super) fn push(&mut self, kind: Kind, remaining: u8, payload: Vec<u8>) -> bool {
        let Some(next) = self.next_sequence.checked_add(1) else {
            return false;
        };
        self.queue.push_back(Message {
            kind,
            sequence: self.next_sequence,
            remaining,
            payload,
        });
        self.next_sequence = next;
        true
    }

    pub(super) fn next_sequence(&self) -> u32 {
        self.next_sequence
    }

    /// Whether nothing was sent yet.
    pub(super) fn is_unused(&self) -> bool {
        self.queue
            .front()
            .is_some_and(|message| message.sequence == 0)
    }

    pub(super) fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Whether the server has acknowledged everything.
    pub(super) fn is_empty(&self) -> bool {
        self.queue.is_empty() && self.unacknowledged.is_empty()
    }

    pub(super) fn last_progress(&self) -> Duration {
        self.last_progress
    }

    /// Returns how long the server's answer usually takes at most.
    pub(super) fn timeout(&self) -> Duration {
        self.round_trip.timeout(0)
    }

    /// Learns that the server expects the segment with the number `expected` next.
    pub(super) fn on_expected(&mut self, expected: u32, now: Duration) {
        let Some(first) = self.unacknowledged.front().map(|s| s.message.sequence) else {
            return;
        };
        let arrived = expected.saturating_sub(first) as usize;
        // A number beyond everything sent cannot come from a correct server.
        if arrived == 0 || arrived > self.unacknowledged.len() {
            return;
        }
        let was_busy = self.on_their_way() >= self.window.size() / 2;
        let newest = self.unacknowledged.drain(..arrived).next_back();
        if let Some(newest) = newest {
            self.measure(&newest, now);
        }
        while self.lost.front().is_some_and(|lost| *lost < expected) {
            self.lost.pop_front();
        }
        self.repeated = 0;
        self.timeouts = 0;
        self.last_progress = now;
        self.continue_recovery(expected, now);
        // While the program sends little, a larger window would only be a guess.
        if was_busy {
            self.window.on_acknowledged(arrived, now);
        }
    }

    /// Learns from the time it took until `newest` was acknowledged.
    fn measure(&mut self, newest: &Sent, now: Duration) {
        // An acknowledgement of a repeated segment does not say which copy arrived, and one after
        // a gap comes late.
        if newest.transmissions == 1 && self.recovery.is_none() {
            let round_trip = now.saturating_sub(newest.at);
            self.round_trip.on_sample(round_trip);
            self.window.on_round_trip(round_trip, now);
        }
    }

    /// Handles a segment that only acknowledges.
    pub(super) fn on_acknowledgement(&mut self, expected: u32, now: Duration) {
        let first = self.unacknowledged.front().map(|s| s.message.sequence);
        if first != Some(expected) {
            self.on_expected(expected, now);
            return;
        }
        if self.peer_window == 0 {
            self.keep_asking();
            return;
        }
        if expected <= self.recovered {
            // The server answers segments that were repeated needlessly in the same way.
            return;
        }
        self.repeated += 1;
        if self.repeated == LOSS_EVIDENCE && self.recovery.is_none() {
            self.window.on_loss(now);
            self.recovery = Some(Recovery::Single {
                until: self.first_unsent(),
            });
            self.lose_first();
        }
    }

    /// The server is there but has no room, because its target reads slowly. This may take any
    /// time, so the segment that asks for room does not count as undeliverable.
    fn keep_asking(&mut self) {
        if let Some(first) = self.unacknowledged.front_mut() {
            first.transmissions = first.transmissions.min(2);
        }
    }

    pub(super) fn set_peer_window(&mut self, window: u16) {
        self.peer_window = window;
    }

    fn continue_recovery(&mut self, expected: u32, now: Duration) {
        match self.recovery {
            Some(Recovery::Single { until } | Recovery::Everything { until })
                if expected >= until =>
            {
                self.recovery = None;
                self.recovered = until;
            }
            // The gap is closed, but there is another one.
            Some(Recovery::Single { until }) => {
                self.recovery = Some(Recovery::Everything { until });
                self.lose_all_before(until);
                if self.lost.len().saturating_sub(self.held()) > self.lost.len() / OVERLOAD {
                    self.window.on_overflow(now);
                }
            }
            Some(Recovery::Everything { .. }) | None => {}
        }
    }

    fn lose_first(&mut self) {
        if let Some(first) = self.unacknowledged.front_mut()
            && !first.lost
        {
            first.lost = true;
            self.lost.push_front(first.message.sequence);
        }
    }

    fn lose_all_before(&mut self, until: u32) {
        self.lost.clear();
        let affected = self.unacknowledged.iter_mut();
        for sent in affected.take_while(|sent| sent.message.sequence < until) {
            sent.lost = true;
            self.lost.push_back(sent.message.sequence);
        }
    }

    fn first_unsent(&self) -> u32 {
        match self.queue.front() {
            Some(message) => message.sequence,
            None => self.next_sequence,
        }
    }

    fn on_their_way(&self) -> usize {
        let sent = self.unacknowledged.len().saturating_sub(self.lost.len());
        if self.is_replacing_single() {
            // What the server holds behind the gap has arrived. Without this, sending would
            // stop until the gap is closed.
            sent.saturating_sub(self.held())
        } else {
            sent
        }
    }

    /// Returns how many segments the server holds because an earlier one is missing.
    fn held(&self) -> usize {
        usize::from(RECEIVE_WINDOW.saturating_sub(self.peer_window))
    }

    fn is_replacing_single(&self) -> bool {
        matches!(self.recovery, Some(Recovery::Single { .. }))
    }

    /// Returns when [`Self::on_time`] has something to do.
    pub(super) fn deadline(&self) -> Option<Duration> {
        let first = self.unacknowledged.front()?;
        let since = first.at.max(self.last_progress);
        Some(since + self.round_trip.timeout(self.timeouts))
    }

    /// Notices segments that got no answer for too long.
    pub(super) fn on_time(&mut self, now: Duration) -> Result<(), Unreachable> {
        if self.deadline().is_none_or(|deadline| now < deadline) {
            return Ok(());
        }
        let transmissions = self.unacknowledged.front().map_or(0, |s| s.transmissions);
        if transmissions >= MAX_TRANSMISSIONS {
            return Err(Unreachable);
        }
        self.timeouts += 1;
        self.repeated = 0;
        self.window.on_timeout();
        let until = self.first_unsent();
        self.recovery = Some(Recovery::Everything { until });
        self.lose_all_before(until);
        // Starts the next timeout, even if the congestion window delays the repetition.
        if let Some(first) = self.unacknowledged.front_mut() {
            first.at = now;
        }
        Ok(())
    }

    /// Returns the next segment to send now. New ones only follow if `may_start` allows it.
    pub(super) fn next(&mut self, now: Duration, may_start: bool) -> Option<&Message> {
        let has_window = self.on_their_way() < self.window.size();
        let index = match self.next_lost(has_window) {
            Some(index) => index,
            None if may_start && has_window && self.server_has_room() => {
                let message = self.queue.pop_front()?;
                self.unacknowledged.push_back(Sent {
                    message,
                    at: now,
                    transmissions: 0,
                    lost: false,
                });
                self.unacknowledged.len() - 1
            }
            None => return None,
        };
        let sent = self.unacknowledged.get_mut(index)?;
        sent.lost = false;
        sent.at = now;
        sent.transmissions += 1;
        Some(&sent.message)
    }

    /// Returns the place of the next segment to repeat.
    fn next_lost(&mut self, has_window: bool) -> Option<usize> {
        // A single gap is closed at once, since everything else waits for it.
        if !has_window && !self.is_replacing_single() {
            return None;
        }
        let first = self.unacknowledged.front()?.message.sequence;
        let lost = self.lost.pop_front()?;
        Some(lost.checked_sub(first)? as usize)
    }

    fn server_has_room(&self) -> bool {
        // One segment is always allowed: only its acknowledgement tells that there is room again.
        self.unacknowledged.is_empty() || self.unacknowledged.len() < usize::from(self.peer_window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    fn with_queue(len: u32) -> Outgoing {
        let mut outgoing = Outgoing::new();
        outgoing.set_peer_window(RECEIVE_WINDOW);
        for sequence in 0..len {
            let payload = sequence.to_be_bytes().to_vec();
            assert!(outgoing.push(Kind::DataToServer, 0, payload));
        }
        outgoing
    }

    fn send_all(outgoing: &mut Outgoing, now: Duration) -> Vec<u32> {
        std::iter::from_fn(|| outgoing.next(now, true).map(|m| m.sequence)).collect()
    }

    #[test]
    fn sends_as_much_as_the_window_allows() {
        let mut outgoing = with_queue(100);
        assert!(send_all(&mut outgoing, ms(0)).into_iter().eq(0..16));
        outgoing.on_acknowledgement(16, ms(10));
        // Each acknowledged segment lets two follow.
        assert!(send_all(&mut outgoing, ms(10)).into_iter().eq(16..48));
        outgoing.on_acknowledgement(48, ms(20));
        send_all(&mut outgoing, ms(20));
        outgoing.on_acknowledgement(100, ms(30));
        assert!(outgoing.is_empty());
        assert_eq!(outgoing.deadline(), None);
    }

    #[test]
    fn respects_the_room_of_the_server() {
        let mut outgoing = with_queue(100);
        outgoing.set_peer_window(3);
        assert_eq!(send_all(&mut outgoing, ms(0)), [0, 1, 2]);
        outgoing.set_peer_window(0);
        outgoing.on_acknowledgement(2, ms(1));
        assert!(send_all(&mut outgoing, ms(1)).is_empty());
        // With nothing on its way, one segment asks for more room.
        outgoing.on_acknowledgement(3, ms(2));
        assert_eq!(send_all(&mut outgoing, ms(2)), [3]);
    }

    #[test]
    fn repeated_acknowledgements_replace_one_segment() {
        let mut outgoing = with_queue(16);
        send_all(&mut outgoing, ms(0));
        outgoing.on_acknowledgement(4, ms(10));
        for _ in 0..2 {
            outgoing.on_acknowledgement(4, ms(11));
            assert!(send_all(&mut outgoing, ms(11)).is_empty());
        }
        outgoing.on_acknowledgement(4, ms(12));
        assert_eq!(send_all(&mut outgoing, ms(12)), [4]);
        outgoing.on_acknowledgement(4, ms(13));
        assert!(send_all(&mut outgoing, ms(13)).is_empty());
        outgoing.on_acknowledgement(16, ms(22));
        assert!(outgoing.is_empty());
        assert_eq!(outgoing.recovery, None);
    }

    #[test]
    fn a_second_gap_repeats_the_whole_window() {
        let mut outgoing = with_queue(16);
        send_all(&mut outgoing, ms(0));
        outgoing.on_acknowledgement(4, ms(10));
        for _ in 0..3 {
            outgoing.on_acknowledgement(4, ms(11));
        }
        assert_eq!(send_all(&mut outgoing, ms(11)), [4]);
        outgoing.on_acknowledgement(9, ms(21));
        assert!(send_all(&mut outgoing, ms(21)).into_iter().eq(9..16));
        // The server had most of them. Its answers to the copies are no new loss.
        for _ in 0..7 {
            outgoing.on_acknowledgement(16, ms(31));
        }
        assert!(outgoing.push(Kind::DataToServer, 0, Vec::new()));
        send_all(&mut outgoing, ms(31));
        for _ in 0..7 {
            outgoing.on_acknowledgement(16, ms(32));
        }
        assert!(send_all(&mut outgoing, ms(32)).is_empty());
    }

    #[test]
    fn keeps_sending_while_a_gap_is_closed() {
        let mut outgoing = with_queue(200);
        send_all(&mut outgoing, ms(0));
        outgoing.on_acknowledgement(16, ms(10));
        assert_eq!(send_all(&mut outgoing, ms(10)).len(), 32);
        // Segment 16 is lost, the 31 after it wait at the server.
        outgoing.set_peer_window(RECEIVE_WINDOW - 31);
        for _ in 0..3 {
            outgoing.on_acknowledgement(16, ms(20));
        }
        let sent = send_all(&mut outgoing, ms(20));
        assert_eq!(sent[0], 16);
        assert!(sent.len() > 16, "only {sent:?}");
    }

    #[test]
    fn a_timeout_repeats_everything_in_small_steps() {
        let mut outgoing = with_queue(100);
        send_all(&mut outgoing, ms(0));
        outgoing.on_acknowledgement(16, ms(10));
        assert_eq!(send_all(&mut outgoing, ms(10)).len(), 32);

        let deadline = outgoing.deadline().unwrap();
        assert!(deadline > ms(60) && deadline < ms(100), "{deadline:?}");
        outgoing.on_time(deadline - ms(1)).unwrap();
        assert!(send_all(&mut outgoing, deadline).is_empty());
        outgoing.on_time(deadline).unwrap();
        assert!(send_all(&mut outgoing, deadline).into_iter().eq(16..32));
        // Only the first one was lost: the rest is not sent again.
        outgoing.on_acknowledgement(48, deadline + ms(10));
        let next = send_all(&mut outgoing, deadline + ms(10));
        assert_eq!(next.first(), Some(&48));
    }

    #[test]
    fn gives_up_on_a_silent_server() {
        let mut outgoing = with_queue(1);
        let mut now = ms(0);
        let mut sent = 0;
        loop {
            sent += send_all(&mut outgoing, now).len();
            now = outgoing.deadline().unwrap();
            if outgoing.on_time(now).is_err() {
                break;
            }
        }
        assert_eq!(sent, MAX_TRANSMISSIONS as usize);
        assert!(now < Duration::from_secs(120), "{now:?}");
    }

    #[test]
    fn waits_for_a_target_that_reads_slowly() {
        let mut outgoing = with_queue(3);
        outgoing.set_peer_window(0);
        let mut now = ms(0);
        for _ in 0..200 {
            assert_eq!(send_all(&mut outgoing, now), [0]);
            outgoing.on_acknowledgement(0, now + ms(1));
            now = outgoing.deadline().unwrap();
            outgoing.on_time(now).unwrap();
        }
        assert!(now > Duration::from_secs(600));
        send_all(&mut outgoing, now);
        outgoing.set_peer_window(RECEIVE_WINDOW);
        outgoing.on_acknowledgement(1, now + ms(1));
        assert_eq!(send_all(&mut outgoing, now + ms(1)), [1, 2]);
    }

    #[test]
    fn ignores_numbers_that_were_never_sent() {
        let mut outgoing = with_queue(20);
        send_all(&mut outgoing, ms(0));
        outgoing.on_acknowledgement(5, ms(1));
        for wrong in [0, 4, 17, u32::MAX] {
            outgoing.on_acknowledgement(wrong, ms(2));
        }
        assert_eq!(outgoing.unacknowledged.len(), 11);
    }

    #[test]
    fn never_reuses_a_number() {
        let mut outgoing = Outgoing::new();
        outgoing.next_sequence = u32::MAX - 1;
        assert!(outgoing.push(Kind::DataToServer, 0, Vec::new()));
        assert!(!outgoing.push(Kind::DataToServer, 0, Vec::new()));
    }
}
