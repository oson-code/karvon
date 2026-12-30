//! What the app and its privileged helper say to each other.
//!
//! The helper runs the engine with the rights that TUN needs. Each connection does one thing: the
//! helper speaks first with a [`Greeting`], the client answers with a [`Request`], and the rest
//! depends on that request.
//!
//! The app and the helper have to be of the same [`VERSION`], so these messages may change with
//! every release.

mod frame;
mod local;

use std::path::Path;

use serde::{Deserialize, Serialize};

pub use frame::{read, write};
pub use local::{Stream, connect};

/// The version of the app and the helper this was built into.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where the helper listens.
#[must_use]
pub fn address() -> &'static Path {
    Path::new(if cfg!(windows) {
        // Windows lets only administrators open pipes with this start, so the helper is real.
        r"\\.\pipe\ProtectedPrefix\Administrators\karvon-helper"
    } else if cfg!(target_os = "macos") {
        "/var/run/karvon/helper.sock"
    } else {
        "/run/karvon/helper.sock"
    })
}

/// The first message of every connection, from the helper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Greeting {
    Welcome {
        version: String,
    },
    /// The helper works for another user. It ends the connection.
    Stranger,
}

/// What the client wants from this connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Request {
    /// Runs the engine with TUN until the client closes the connection, or sends one more byte to
    /// be told when the engine is gone. The helper answers with [`Event`]s.
    Run { config: String, port: u16 },
    /// Passes one request on to the running engine. The helper answers with a [`Reply`].
    Ask(Question),
}

/// A request to the engine's own interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub method: String,
    pub path: String,
    pub body: String,
}

/// What the engine answered to a [`Question`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub status: u16,
    pub body: String,
}

/// What happens to the engine after [`Request::Run`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Event {
    /// Traffic goes through it from now on.
    Running,
    /// It never started; the last message.
    Failed { failure: Failure, detail: String },
    /// It ended although nobody asked it to; the last message. `log` holds what it wrote.
    Ended { log: String },
    /// It ended because the client or the system asked for it; the last message.
    Stopped,
}

/// Why the helper did not start the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Failure {
    /// Another connection runs it.
    Busy,
    /// Another program uses the port.
    PortTaken,
    /// The helper does not pass on such a config.
    Config,
    /// The engine or the system refused.
    Engine,
}
