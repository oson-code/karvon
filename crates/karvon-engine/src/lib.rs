//! The bundled proxy engine (clash-rs): how to start it, what it accepts, and how to talk to it.
//!
//! The app uses this to run the engine with the rights of the user, and the privileged helper to
//! run it with TUN.

mod command;
mod controller;
pub mod files;
mod leftover;
mod log;
mod mode;
pub mod plugins;
mod sidecar;

pub use command::EngineCommand;
pub use controller::{Controller, ControllerError, Proxies, Proxy, Test};
pub use mode::Mode;
pub use sidecar::{RunningEngine, Sidecar, StartError};
