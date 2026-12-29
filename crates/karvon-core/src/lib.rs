//! Runs, configures and talks to the proxy engine behind Karvon.
//!
//! This crate knows nothing about the user interface. Everything specific to the engine
//! we bundle lives in [`engine`] and [`config`].

pub mod config;
pub mod helper;
pub mod profiles;
pub mod session;
pub mod system_proxy;

pub use karvon_engine as engine;
