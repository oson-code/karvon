//! The bundled proxy engine (clash-rs): how to start it, what it accepts, and how to talk to it.

mod command;
mod controller;
mod leftover;
mod log;
mod sidecar;

pub use command::EngineCommand;
pub use controller::{Controller, ControllerError, Proxies, Proxy, Test};
pub use sidecar::{RunningEngine, Sidecar, StartError};
