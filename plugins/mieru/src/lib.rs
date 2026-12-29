//! Mieru outbound for the Karvon engine, as an `oxi-proxy:plugin` component.
//!
//! Speaks version 3 of the protocol as a client, over TCP and over UDP. Everything but the glue in
//! `plugin` works on bytes in memory and has no clock:
//!
//! - [`options`] checks the user's config and [`pattern`] its `traffic-pattern`,
//! - [`account`] derives the keys, which change with the time, and [`cipher`] seals with them,
//! - [`metadata`] and [`segment`] hold the encrypted units of the protocol, with [`padding`],
//!   [`nonce`] and [`low_entropy`] to make them look like something else,
//! - [`stream`] carries a session over TCP, and [`reliable`] one over UDP, where it has to replace
//!   lost packets itself,
//! - [`socks`] holds the requests and UDP packets inside a session.
//!
//! Differences to the reference client that a user could notice:
//!
//! - Every proxied connection has a connection to the server of its own, like with
//!   `MULTIPLEXING_OFF`. The `multiplexing` option is checked but changes nothing: it only trades
//!   the time for a handshake against sharing one connection.
//! - Over UDP, the engine closes the socket the moment the user's program aborts a connection. The
//!   server then learns about it only when its own time limit of a minute ends.
//! - Downloads over UDP faster than about 100 Mbit/s lose packets, because the engine's socket has
//!   room for only about a hundred. They arrive complete, but slower than with the reference.
//!
//! Implemented after the documentation and source of [mieru](https://github.com/enfein/mieru)
//! (GPL-3.0). `scripts/proofs/plugin-mieru.sh` checks it against the official server.

// The build for the engine still finds dead code.
#![cfg_attr(
    not(target_family = "wasm"),
    expect(
        dead_code,
        reason = "the glue that uses the protocol only exists for wasm"
    )
)]

mod account;
mod cipher;
mod low_entropy;
mod metadata;
mod nonce;
mod options;
mod padding;
mod pattern;
mod protobuf;
mod random;
#[cfg(test)]
mod recorded;
mod reliable;
mod segment;
mod socks;
mod stream;

#[cfg(target_family = "wasm")]
mod plugin;
