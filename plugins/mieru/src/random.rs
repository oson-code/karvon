//! Random values, always taken from the system.

const FIRST_PRINTABLE: u8 = b' ';
const LAST_PRINTABLE: u8 = b'~';

/// The system could not provide random values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the system has no random values: {0}")]
pub struct RandomError(getrandom::Error);

/// Overwrites `buffer` with random bytes.
pub(crate) fn fill(buffer: &mut [u8]) -> Result<(), RandomError> {
    getrandom::fill(buffer).map_err(RandomError)
}

/// Returns `len` random bytes.
pub(crate) fn bytes(len: usize) -> Result<Vec<u8>, RandomError> {
    let mut buffer = vec![0; len];
    fill(&mut buffer)?;
    Ok(buffer)
}

/// Overwrites `buffer` with random printable ASCII characters.
pub(crate) fn fill_printable(buffer: &mut [u8]) -> Result<(), RandomError> {
    const CHOICES: u16 = (LAST_PRINTABLE - FIRST_PRINTABLE) as u16 + 1;
    let source = bytes(buffer.len() * 2)?;
    for (target, pair) in buffer.iter_mut().zip(source.as_chunks().0) {
        let number = u16::from_be_bytes(*pair);
        *target = FIRST_PRINTABLE + (number % CHOICES) as u8;
    }
    Ok(())
}

/// Returns any 32-bit number.
pub(crate) fn number() -> Result<u32, RandomError> {
    getrandom::u32().map_err(RandomError)
}

/// Returns the number of a new session. Zero is reserved.
pub(crate) fn session_id() -> Result<u32, RandomError> {
    Ok(number()?.max(1))
}

/// Returns a number in `0..=limit`, each about equally likely.
///
/// The tiny bias of this method is harmless: these numbers choose sizes, never key material.
pub(crate) fn up_to(limit: u32) -> Result<u32, RandomError> {
    let scaled = u64::from(number()?) * (u64::from(limit) + 1);
    Ok((scaled >> u32::BITS) as u32)
}

/// Returns a number in `0..=limit` where small numbers are much likelier, as the reference
/// client prefers for padding: most segments stay small, some do not.
pub(crate) fn mostly_small_up_to(limit: u32) -> Result<u32, RandomError> {
    let base = f64::from(number()?) / (f64::from(u32::MAX) + 1.0);
    Ok((f64::from(up_to(limit)?) * base.powf(1.5)) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_stay_within_the_limit_and_reach_both_ends() {
        let drawn: Vec<u32> = (0..400).map(|_| up_to(3).unwrap()).collect();
        assert!((0..=3).all(|n| drawn.contains(&n)));
        assert!(drawn.iter().all(|&n| n <= 3));
        assert_eq!(up_to(0).unwrap(), 0);
        up_to(u32::MAX).unwrap();
    }

    #[test]
    fn printable_characters_are_printable() {
        let mut text = [0; 1000];
        fill_printable(&mut text).unwrap();
        assert!(text.iter().all(|b| (b' '..=b'~').contains(b)));
        assert!(text.contains(&b' ') && text.contains(&b'~'));
    }

    #[test]
    fn small_numbers_are_preferred() {
        let drawn: Vec<u32> = (0..2000)
            .map(|_| mostly_small_up_to(255).unwrap())
            .collect();
        assert!(drawn.iter().all(|&n| n <= 255));
        let small = drawn.iter().filter(|&&n| n < 64).count();
        assert!(small > 1000, "only {small} of 2000 were small");
    }
}
