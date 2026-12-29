//! Karvon's helper: a small service that runs the engine with the rights TUN needs.
//!
//! The app itself has no more rights than its user. It connects to this service, which checks who
//! is asking and what the engine is asked to do.

// TODO(task T-001): TUN works on Linux only
//   What:      the helper has no way to install itself, listen and set DNS on macOS and Windows.
//   Why:       there, only programs that follow the system proxy go through Karvon.
//   Done when: TUN can be turned on in the app on macOS and Windows, and the network works after
//              the engine, the helper or the app is killed.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod network;
#[cfg(target_os = "linux")]
mod server;
#[cfg(target_os = "linux")]
mod setup;
#[cfg(target_os = "linux")]
mod tun;
#[cfg(target_os = "linux")]
mod vet;

#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("the helper does not support this system yet")
}
