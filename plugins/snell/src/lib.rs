//! Snell outbound for the Karvon engine, as an `oxi-proxy:plugin` component.
//!
//! Speaks Snell versions 1 to 4 as a client, optionally behind the "simple-obfs" HTTP or TLS
//! disguise. Everything but the glue in `plugin` works on bytes in memory:
//!
//! - [`options`] checks the user's config,
//! - [`cipher`] derives keys and seals, [`frame`] cuts traffic into encrypted frames,
//! - [`request`] and [`packet`] hold the messages inside the frames,
//! - [`obfs`] disguises the encrypted bytes,
//! - [`session`] stacks these into the two directions of one connection.
//!
//! The protocol has no public specification. It is implemented after mihomo's `transport/snell` and
//! `transport/simple-obfs`, open-snell, opensnell and opensnell-rust, all GPL-3.0.
//! `scripts/proofs/plugin-snell.sh` checks it against the official server and others.

pub mod cipher;
pub mod frame;
pub mod obfs;
pub mod options;
pub mod packet;
pub mod request;
pub mod session;

#[cfg(target_family = "wasm")]
mod plugin;
