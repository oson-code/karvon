//! HTTP CONNECT proxy outbound, as an `oxi-proxy:plugin` component.
//!
//! The engine makes the TCP or TLS connection. This crate only speaks the handshake, which
//! lives in [`connect`] so it can be tested without WebAssembly.

pub mod connect;

#[cfg(target_family = "wasm")]
mod plugin;
