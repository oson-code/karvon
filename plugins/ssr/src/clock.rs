//! The current time.

use std::time::SystemTime;

/// Seconds since 1970, cut to the 32 bits the protocols and the TLS disguise use.
pub fn unix_time() -> u32 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as u32)
}
