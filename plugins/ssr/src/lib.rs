//! ShadowsocksR outbound for the Karvon engine, as an `oxi-proxy:plugin` component.
//!
//! Three layers wrap the traffic, each chosen by its name in the proxy's options:
//!
//! 1. [`protocol`] signs the client in and frames the data,
//! 2. [`cipher`] encrypts it,
//! 3. [`obfs`] makes it look like something else.
//!
//! [`outbound`] puts them together. Nothing here does any I/O; only the `plugin` module, built for
//! WebAssembly, talks to the engine.
//!
//! The wire formats follow mihomo's `transport/ssr` (GPL-3.0) and the original Python server,
//! `shadowsocksr` 3.4.0 (Apache-2.0). The test vectors come from the latter.

pub mod address;
pub mod cipher;
mod clock;
pub mod error;
mod frames;
mod hash;
pub mod obfs;
pub mod options;
pub mod outbound;
pub mod protocol;
mod random;

#[cfg(target_family = "wasm")]
mod plugin;
