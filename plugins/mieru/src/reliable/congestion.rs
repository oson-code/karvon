//! How fast to send, and when to consider a packet lost.
//!
//! The congestion window is ported from `pkg/congestion/cubic.go` of mieru (GPL-3.0).

use std::time::Duration;

/// The window in packets. It has the same bounds as the reference's.
const MIN_WINDOW: u32 = 16;
const MAX_WINDOW: u32 = 4096;
/// The window shrinks to this share after a loss because of a full queue.
const BETA: f64 = 0.7;
/// The same for a single loss while no queue was filling. Some networks lose single packets at any speed, and sending
/// much slower would not help there. TCP Veno makes the same difference.
const BETA_RANDOM: f64 = 0.9;
/// How quickly the window grows back.
const CUBIC: f64 = 0.4;
/// So many acknowledged packets always add one to the window.
const ACKS_PER_STEP: u32 = 16;

const INITIAL_TIMEOUT: Duration = Duration::from_secs(1);
/// Added to the round trip at least, since both sides delay acknowledgements and the engine
/// may be busy with other connections.
const MIN_MARGIN: Duration = Duration::from_millis(50);
const MAX_TIMEOUT: Duration = Duration::from_secs(5);
const BACKOFF: f64 = 1.5;

/// The number of packets that may be on their way.
#[derive(Debug)]
pub(super) struct Window {
    size: u32,
    /// Below this size the window doubles with every round trip. It grows slowly from there on,
    /// since that much was too much once.
    slow_from: u32,
    growth: Growth,
    queue: QueueDetector,
}

/// The slow growth, which follows a cubic curve around the size that was too much.
#[derive(Debug, Default)]
struct Growth {
    /// When the curve started, and where it has its plateau.
    start: Option<(Duration, u32)>,
    acknowledged: u32,
}

impl Window {
    pub(super) fn new() -> Self {
        Self {
            size: MIN_WINDOW,
            slow_from: MAX_WINDOW,
            growth: Growth::default(),
            queue: QueueDetector::default(),
        }
    }

    pub(super) fn size(&self) -> usize {
        self.size as usize
    }

    pub(super) fn on_acknowledged(&mut self, packets: usize, now: Duration) {
        let packets = u32::try_from(packets).unwrap_or(MAX_WINDOW);
        let size = if self.size < self.slow_from {
            self.size.saturating_add(packets).min(self.slow_from)
        } else {
            self.growth
                .size_after(packets, self.size, now)
                .max(self.size)
        };
        self.size = size.clamp(MIN_WINDOW, MAX_WINDOW);
    }

    /// Stops doubling before packets get lost, if the way there is getting crowded.
    pub(super) fn on_round_trip(&mut self, round_trip: Duration, now: Duration) {
        self.queue.on_round_trip(round_trip);
        if self.queue.is_filling() && self.size < self.slow_from {
            self.slow_from = self.size;
            self.growth = Growth::new(self.size, now);
        }
    }

    /// Handles the loss of a segment, which may have nothing to do with the speed.
    pub(super) fn on_loss(&mut self, now: Duration) {
        if self.queue.is_filling() {
            self.on_overflow(now);
        } else {
            self.shrink(BETA_RANDOM);
        }
    }

    /// Handles losses that can only come from sending too much.
    pub(super) fn on_overflow(&mut self, now: Duration) {
        self.growth = Growth::new(self.size, now);
        self.shrink(BETA);
        self.slow_from = self.size;
        // The queue gets a chance to drain before it counts again.
        self.queue.slower = 0;
    }

    fn shrink(&mut self, share: f64) {
        self.size = ((f64::from(self.size) * share) as u32).max(MIN_WINDOW);
    }

    /// Starts over, but remembers which size was too much.
    pub(super) fn on_timeout(&mut self) {
        if self.size > self.slow_from {
            self.slow_from = (f64::from(self.size) * BETA) as u32;
        }
        self.size = MIN_WINDOW;
        self.growth = Growth::default();
    }
}

impl Growth {
    fn new(plateau: u32, now: Duration) -> Self {
        Self {
            start: Some((now, plateau)),
            acknowledged: 0,
        }
    }

    fn size_after(&mut self, packets: u32, size: u32, now: Duration) -> u32 {
        let (start, plateau) = *self.start.get_or_insert((now, size));
        self.acknowledged = self.acknowledged.saturating_add(packets);
        let plateau = f64::from(plateau);
        let seconds = now.saturating_sub(start).as_secs_f64();
        let until_plateau = (plateau * (1.0 - BETA) / CUBIC).cbrt();
        let grown = CUBIC * (seconds - until_plateau).powi(3) + plateau;
        // Numbers out of range become the nearest bound.
        (grown as u32).saturating_add(self.acknowledged / ACKS_PER_STEP)
    }
}

/// Notices that packets wait in a queue on their way, because they take longer than before.
/// Works like HyStart (RFC 9406).
#[derive(Debug, Default)]
struct QueueDetector {
    shortest: Option<Duration>,
    /// Round trips in a row that took longer.
    slower: u32,
}

impl QueueDetector {
    const EVIDENCE: u32 = 4;
    const MIN_DELAY: Duration = Duration::from_millis(4);
    const MAX_DELAY: Duration = Duration::from_millis(16);

    fn on_round_trip(&mut self, round_trip: Duration) {
        let shortest = self.shortest.map_or(round_trip, |s| s.min(round_trip));
        self.shortest = Some(shortest);
        let delay = (shortest / 8).clamp(Self::MIN_DELAY, Self::MAX_DELAY);
        self.slower = if round_trip > shortest + delay {
            self.slower + 1
        } else {
            0
        };
    }

    fn is_filling(&self) -> bool {
        self.slower >= Self::EVIDENCE
    }
}

/// Learns how long a round trip takes.
#[derive(Debug, Default)]
pub(super) struct RoundTrip {
    /// The average and the usual deviation from it.
    measured: Option<(Duration, Duration)>,
}

impl RoundTrip {
    pub(super) fn on_sample(&mut self, sample: Duration) {
        self.measured = Some(match self.measured {
            None => (sample, sample / 2),
            Some((average, deviation)) => (
                (average * 7 + sample) / 8,
                (deviation * 3 + average.abs_diff(sample)) / 4,
            ),
        });
    }

    /// Returns when to send a packet again that was already repeated `repeats` times.
    pub(super) fn timeout(&self, repeats: u32) -> Duration {
        let timeout = match self.measured {
            None => INITIAL_TIMEOUT,
            Some((average, deviation)) => average + (deviation * 4).max(MIN_MARGIN),
        };
        let factor = BACKOFF.powi(i32::try_from(repeats.min(16)).unwrap_or(16));
        timeout.min(MAX_TIMEOUT).mul_f64(factor).min(MAX_TIMEOUT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn the_window_doubles_until_the_first_loss() {
        let mut window = Window::new();
        assert_eq!(window.size(), 16);
        window.on_acknowledged(16, SECOND);
        assert_eq!(window.size(), 32);
        window.on_acknowledged(100_000, SECOND);
        assert_eq!(window.size(), 4096);
    }

    #[test]
    fn the_window_returns_to_its_size_after_an_overflow() {
        let mut window = Window::new();
        window.on_acknowledged(984, SECOND);
        window.on_overflow(SECOND);
        assert_eq!(window.size(), 700);
        window.on_acknowledged(1, SECOND);
        assert!((695..=705).contains(&window.size()));
        // The plateau is at the cube root of 1000 * 0.3 / 0.4, about 9 seconds later.
        window.on_acknowledged(1, SECOND * 10);
        assert!((995..=1001).contains(&window.size()));
        window.on_acknowledged(1, SECOND * 1000);
        assert_eq!(window.size(), 4096);
    }

    #[test]
    fn a_single_loss_only_counts_while_a_queue_fills() {
        let mut window = Window::new();
        window.on_acknowledged(984, SECOND);
        window.on_loss(SECOND);
        window.on_acknowledged(100, SECOND);
        assert_eq!(window.size(), 1000, "still doubles");

        window.on_round_trip(Duration::from_millis(40), SECOND);
        for _ in 0..4 {
            window.on_round_trip(Duration::from_millis(60), SECOND);
        }
        window.on_acknowledged(100, SECOND);
        assert!(window.size() < 1010, "stops doubling");
        window.on_loss(SECOND);
        assert!(window.size() < 710);
        // The same evidence does not count twice.
        window.on_loss(SECOND);
        assert!(window.size() > 600);
    }

    #[test]
    fn a_timeout_starts_over_up_to_the_known_limit() {
        let mut window = Window::new();
        window.on_acknowledged(984, SECOND);
        window.on_overflow(SECOND);
        window.on_timeout();
        assert_eq!(window.size(), 16);
        window.on_acknowledged(10_000, SECOND);
        assert_eq!(window.size(), 700);
    }

    #[test]
    fn the_window_never_leaves_its_bounds() {
        let mut window = Window::new();
        for _ in 0..100 {
            window.on_overflow(SECOND);
            window.on_loss(SECOND);
            window.on_acknowledged(1, Duration::ZERO);
            assert!((16..=4096).contains(&window.size()));
        }
        window.on_acknowledged(usize::MAX, Duration::MAX);
        assert_eq!(window.size(), 4096);
    }

    #[test]
    fn the_timeout_follows_the_round_trip() {
        let mut round_trip = RoundTrip::default();
        assert_eq!(round_trip.timeout(0), INITIAL_TIMEOUT);
        for _ in 0..100 {
            round_trip.on_sample(Duration::from_millis(100));
        }
        let steady = round_trip.timeout(0).as_millis();
        assert!((145..=155).contains(&steady), "{steady} ms");
        let repeated = round_trip.timeout(1).as_millis();
        assert!((220..=230).contains(&repeated), "{repeated} ms");
        assert_eq!(round_trip.timeout(1000), MAX_TIMEOUT);
        round_trip.on_sample(SECOND);
        assert!(round_trip.timeout(0) > Duration::from_millis(900));
        round_trip.on_sample(Duration::from_secs(1_000_000));
        assert_eq!(round_trip.timeout(0), MAX_TIMEOUT);
    }
}
