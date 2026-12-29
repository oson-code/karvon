//! Tests of the public interface, in one program because they share their helpers.
//!
//! Some need the real engine: `scripts/build-core.sh`, `scripts/build-plugins.sh`, then
//! `cargo test -p karvon-core -- --include-ignored`.

mod common;
mod engine_accepts;
mod profiles;
mod session;
mod sidecar;
mod system_proxy;
