use std::{io, path::Path};

/// A connection inside this computer: a Unix socket, or a named pipe on Windows.
#[cfg(unix)]
pub type Stream = tokio::net::UnixStream;
/// A connection inside this computer: a Unix socket, or a named pipe on Windows.
#[cfg(windows)]
pub type Stream = tokio::net::windows::named_pipe::NamedPipeClient;

/// Connects to the program that listens at `address`.
///
/// # Errors
///
/// Fails if nobody listens there, or if this user may not connect.
#[cfg(unix)]
pub async fn connect(address: &Path) -> io::Result<Stream> {
    Stream::connect(address).await
}

/// Connects to the program that listens at `address`.
///
/// # Errors
///
/// Fails if nobody listens there, or if this user may not connect.
#[cfg(windows)]
pub async fn connect(address: &Path) -> io::Result<Stream> {
    /// Another client took the free end of the pipe; a new one is about to follow.
    const PIPE_BUSY: i32 = 231;
    const PAUSE: std::time::Duration = std::time::Duration::from_millis(20);

    loop {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(address) {
            Err(error) if error.raw_os_error() == Some(PIPE_BUSY) => {
                tokio::time::sleep(PAUSE).await;
            }
            result => return result,
        }
    }
}
