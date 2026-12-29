//! Puts the segments from the server in order.

use std::collections::{BTreeMap, VecDeque};

use crate::metadata::RECEIVE_WINDOW;

#[derive(Debug, Default)]
pub(super) struct Incoming {
    /// The sequence number of the next segment for the user's program.
    expected: u32,
    /// Segments that arrived before an earlier one.
    early: BTreeMap<u32, Vec<u8>>,
    /// Data in order, not read yet.
    ready: VecDeque<Vec<u8>>,
}

impl Incoming {
    pub(super) fn expected(&self) -> u32 {
        self.expected
    }

    /// Returns how many more segments there is room for.
    pub(super) fn window(&self) -> u16 {
        let held = self.early.len() + self.ready.len();
        RECEIVE_WINDOW.saturating_sub(u16::try_from(held).unwrap_or(u16::MAX))
    }

    /// Takes a segment. Those that are too early or known already are ignored.
    pub(super) fn accept(&mut self, sequence: u32, payload: Vec<u8>) {
        let Some(distance) = sequence.checked_sub(self.expected) else {
            return;
        };
        if self.window() == 0 || distance >= u32::from(RECEIVE_WINDOW) {
            return;
        }
        self.early.entry(sequence).or_insert(payload);
        while let Some(payload) = self.early.remove(&self.expected) {
            self.expected = self.expected.saturating_add(1);
            if !payload.is_empty() {
                self.ready.push_back(payload);
            }
        }
    }

    pub(super) fn read(&mut self) -> Option<Vec<u8>> {
        self.ready.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(sequence: u32) -> Vec<u8> {
        sequence.to_be_bytes().to_vec()
    }

    fn read_all(incoming: &mut Incoming) -> Vec<Vec<u8>> {
        std::iter::from_fn(|| incoming.read()).collect()
    }

    #[test]
    fn puts_segments_in_order_and_ignores_copies() {
        let mut incoming = Incoming::default();
        for sequence in [2, 0, 2, 0, 1, 4, 3, 1, 3] {
            incoming.accept(sequence, payload(sequence));
        }
        assert_eq!(incoming.expected(), 5);
        let expected: Vec<_> = (0..5).map(payload).collect();
        assert_eq!(read_all(&mut incoming), expected);
    }

    #[test]
    fn empty_segments_only_count() {
        let mut incoming = Incoming::default();
        incoming.accept(0, Vec::new());
        assert_eq!(incoming.expected(), 1);
        assert_eq!(incoming.read(), None);
    }

    #[test]
    fn the_window_bounds_the_memory() {
        let mut incoming = Incoming::default();
        for sequence in 1..10_000 {
            incoming.accept(sequence, payload(sequence));
        }
        incoming.accept(u32::MAX, payload(0));
        // Only what lies within the window was kept, and one place is left for the missing one.
        assert_eq!(incoming.window(), 1);
        incoming.accept(0, payload(0));
        assert_eq!((incoming.expected(), incoming.window()), (4096, 0));
        incoming.accept(4096, payload(4096));
        assert_eq!(incoming.expected(), 4096);
        incoming.read();
        incoming.accept(4096, payload(4096));
        assert_eq!(incoming.expected(), 4097);
    }
}
