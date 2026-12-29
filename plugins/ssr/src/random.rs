//! Random values from the system.

/// Returns `N` random bytes.
pub fn array<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    fill(&mut bytes);
    bytes
}

/// Returns `count` random bytes.
pub fn bytes(count: usize) -> Vec<u8> {
    let mut bytes = vec![0; count];
    fill(&mut bytes);
    bytes
}

/// Returns a number from `0` up to, but not including, `limit`. The tiny bias does not matter for
/// padding lengths.
pub fn below(limit: u16) -> usize {
    let value = u32::from_le_bytes(array()) % u32::from(limit.max(1));
    value as usize
}

/// Returns a number from `0.0` up to, but not including, `1.0`.
pub fn fraction() -> f64 {
    f64::from(u32::from_le_bytes(array())) / (f64::from(u32::MAX) + 1.0)
}

/// Returns one of `items`, or `None` if there are none.
pub fn pick<T>(items: &[T]) -> Option<&T> {
    items.get(below(u16::try_from(items.len()).unwrap_or(u16::MAX)))
}

fn fill(bytes: &mut [u8]) {
    // Going on with predictable values would be worse than stopping.
    getrandom::fill(bytes).expect("the system provides random bytes");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_below_the_limit() {
        assert!((0..1000).all(|_| below(3) < 3));
        assert_eq!(below(0), 0);
        assert!((0..1000).all(|_| (0.0..1.0).contains(&fraction())));
    }

    #[test]
    fn picks_from_the_list() {
        assert_eq!(pick::<u8>(&[]), None);
        assert_eq!(pick(&["only"]), Some(&"only"));
    }

    #[test]
    fn does_not_repeat() {
        assert_ne!(array::<16>(), array::<16>());
        assert_ne!(bytes(16), bytes(16));
    }
}
