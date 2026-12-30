//! Karvon's helper: a small service that runs the engine with the rights TUN needs.
//!
//! The app itself has no more rights than its user. It connects to this service, which checks who
//! is asking and what the engine is asked to do.

// TODO(task T-001): TUN does not work on Windows
//   What:      the helper has no way to install itself, listen and set DNS there.
//   Why:       only programs that follow the system proxy go through Karvon.
//   Done when: TUN can be turned on in the app on Windows, and the network works after the engine,
//              the helper or the app is killed.
#[cfg(unix)]
mod network;
#[cfg(unix)]
mod server;
#[cfg(unix)]
mod setup;
#[cfg(unix)]
mod tun;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
mod vet;

#[cfg(unix)]
fn main() -> anyhow::Result<()> {
    unix::main()
}

#[cfg(not(unix))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("the helper does not support this system yet")
}
