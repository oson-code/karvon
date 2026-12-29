//! The user's credentials and the keys derived from them.
//!
//! The key depends on the current time, rounded to two minutes. The server also tries the
//! neighbouring slots, so both clocks may differ a little.

use std::fmt;
use std::time::Duration;

use pbkdf2::pbkdf2_hmac;
use sha2::{Digest, Sha256};

pub(crate) const KEY_LEN: usize = 32;

/// Every slot starts at a multiple of this many seconds.
const SLOT_SECS: u64 = 120;
const KEY_ROUNDS: u32 = 64;

/// Who the user is on the server. The password itself is not kept.
#[derive(Clone)]
pub struct Account {
    username: String,
    hashed_password: [u8; 32],
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Account")
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

impl Account {
    /// Prepares the credentials for deriving keys.
    pub fn new(username: &str, password: &str) -> Self {
        let mut hash = Sha256::new();
        hash.update(password.as_bytes());
        hash.update([0]);
        hash.update(username.as_bytes());
        Self {
            username: username.to_owned(),
            hashed_password: hash.finalize().into(),
        }
    }

    pub(crate) fn username(&self) -> &str {
        &self.username
    }

    /// Returns the key a connection opened at `unix_time` uses for its whole life.
    pub(crate) fn key_at(&self, unix_time: Duration) -> [u8; KEY_LEN] {
        let salt: [u8; 32] = Sha256::digest(slot(unix_time).to_be_bytes()).into();
        let mut key = [0; KEY_LEN];
        pbkdf2_hmac::<Sha256>(&self.hashed_password, &salt, KEY_ROUNDS, &mut key);
        key
    }
}

/// Rounds to the nearest slot; the middle of two slots belongs to the later one.
fn slot(unix_time: Duration) -> u64 {
    unix_time.as_secs().saturating_add(SLOT_SECS / 2) / SLOT_SECS * SLOT_SECS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Computed with Python's `hashlib`, for the slots 1700000040 and 1700000160.
    const FIRST_KEY: &str = "79f1d9342298f70368731a0a7ba8251f28114e7fa993f47e79620f8d8f9545c7";
    const SECOND_KEY: &str = "ac423fad93f4ee39f7e6d824a2d46cee3c8e99668490ec3ea6bf3a49d13bb66e";

    fn key_at(secs: u64) -> String {
        Account::new("user", "secret")
            .key_at(Duration::from_secs(secs))
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    #[test]
    fn the_key_changes_in_the_middle_between_two_slots() {
        for secs in [1_699_999_980, 1_700_000_040, 1_700_000_099] {
            assert_eq!(key_at(secs), FIRST_KEY, "{secs}");
        }
        for secs in [1_700_000_100, 1_700_000_160, 1_700_000_219] {
            assert_eq!(key_at(secs), SECOND_KEY, "{secs}");
        }
        for secs in [1_699_999_979, 1_700_000_220] {
            assert!(![FIRST_KEY, SECOND_KEY].contains(&key_at(secs).as_str()));
        }
    }

    /// The server tries the slot of its own clock and both neighbours.
    #[test]
    fn clocks_may_differ_by_two_minutes() {
        for server in 1_700_000_040_u64..1_700_000_160 {
            for client in [server - 120, server - 61, server, server + 61, server + 120] {
                let distance =
                    slot(Duration::from_secs(client)).abs_diff(slot(Duration::from_secs(server)));
                assert!(distance <= SLOT_SECS, "client {client}, server {server}");
            }
        }
    }

    #[test]
    fn extreme_clocks_do_not_panic() {
        assert_eq!(slot(Duration::ZERO), 0);
        slot(Duration::MAX);
    }

    #[test]
    fn the_password_is_not_shown() {
        let shown = format!("{:?}", Account::new("user", "secret"));
        assert_eq!(shown, "Account { username: \"user\", .. }");
    }
}
