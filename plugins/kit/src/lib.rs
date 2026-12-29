//! What every Karvon engine plugin shares, so that a protocol crate only holds its protocol.
//!
//! A protocol implements [`Seal`] and [`Open`] without any I/O, which keeps it testable without
//! WebAssembly. In a WebAssembly build, `Connection` dials the server and `relay` moves the
//! traffic through the two halves.

mod codec;
pub use codec::{Open, Plain, Seal};

#[cfg(target_family = "wasm")]
mod connection;
#[cfg(target_family = "wasm")]
pub use connection::{Connection, relay, warn};

/// The engine's plugin interface, generated from `plugins/wit`.
#[cfg(target_family = "wasm")]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../wit",
        world: "plugin",
        generate_all,
        pub_export_macro: true,
    });
}
