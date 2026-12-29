use wit_bindgen::{StreamReader, StreamResult, StreamWriter};

use crate::bindings::{
    oxi_proxy::plugin::{
        host::{self, Dialer},
        types::{Address, LogLevel, TlsOptions},
    },
    wit_stream,
};
use crate::{Open, Seal};

/// How much to copy at once. The engine never delivers more than this per read.
const READ_SIZE: usize = 64 * 1024;

/// A connection to the proxy server, made by the engine.
#[derive(Debug)]
pub struct Connection {
    to_server: StreamWriter<u8>,
    from_server: StreamReader<u8>,
}

impl Connection {
    /// Connects over TCP.
    ///
    /// # Errors
    ///
    /// Returns the engine's reason if the server cannot be reached.
    pub async fn tcp(dialer: &Dialer, server: Address) -> Result<Self, String> {
        let (to_server, outgoing) = wit_stream::new::<u8>();
        let from_server = dialer.connect_tcp(server, outgoing).await?;
        Ok(Self {
            to_server,
            from_server,
        })
    }

    /// Connects over TLS, which the engine handles.
    ///
    /// # Errors
    ///
    /// Returns the engine's reason if the server cannot be reached or its certificate is refused.
    pub async fn tls(dialer: &Dialer, server: Address, tls: TlsOptions) -> Result<Self, String> {
        let (to_server, outgoing) = wit_stream::new::<u8>();
        let from_server = dialer.connect_tls(server, tls, outgoing).await?;
        Ok(Self {
            to_server,
            from_server,
        })
    }

    /// Sends all of `bytes`.
    ///
    /// # Errors
    ///
    /// Fails if the server has closed the connection.
    pub async fn send(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        if self.to_server.write_all(bytes).await.is_empty() {
            Ok(())
        } else {
            Err("the proxy server closed the connection".into())
        }
    }

    /// Waits for the next bytes, which are never empty.
    ///
    /// # Errors
    ///
    /// Fails if the server has closed the connection.
    pub async fn receive(&mut self) -> Result<Vec<u8>, String> {
        read(&mut self.from_server)
            .await
            .ok_or_else(|| "the proxy server closed the connection during the handshake".into())
    }
}

/// Moves traffic between the client and the server until both directions have ended.
///
/// `early` holds bytes for the client that arrived with the handshake. The returned stream is
/// what `connect-stream` hands back to the engine.
pub fn relay(
    connection: Connection,
    from_client: StreamReader<u8>,
    early: Vec<u8>,
    seal: impl Seal + 'static,
    open: impl Open + 'static,
) -> StreamReader<u8> {
    let (to_client, incoming) = wit_stream::new::<u8>();
    wit_bindgen::spawn_local(upload(from_client, connection.to_server, seal));
    wit_bindgen::spawn_local(download(connection.from_server, to_client, early, open));
    incoming
}

/// Writes to the engine's log, where the user can see why a connection failed.
pub fn warn(message: &str) {
    host::log(LogLevel::Warn, message);
}

async fn upload(mut from: StreamReader<u8>, mut to: StreamWriter<u8>, mut seal: impl Seal) {
    while let Some(plain) = read(&mut from).await {
        let mut wire = Vec::with_capacity(plain.len() + 1024);
        seal.seal(&plain, &mut wire);
        if !to.write_all(wire).await.is_empty() {
            return;
        }
    }
    let mut last = Vec::new();
    seal.finish(&mut last);
    if !last.is_empty() {
        // The server may have hung up first; the connection is over either way.
        let _ = to.write_all(last).await;
    }
}

async fn download(
    mut from: StreamReader<u8>,
    mut to: StreamWriter<u8>,
    early: Vec<u8>,
    mut open: impl Open,
) {
    if !early.is_empty() && !to.write_all(early).await.is_empty() {
        return;
    }
    while let Some(wire) = read(&mut from).await {
        let mut plain = Vec::with_capacity(wire.len());
        let result = open.open(&wire, &mut plain);
        // Data that was valid still belongs to the client, even if an error follows it.
        if !plain.is_empty() && !to.write_all(plain).await.is_empty() {
            return;
        }
        if let Err(error) = result {
            warn(&format!("the proxy server sent invalid data: {error}"));
            return;
        }
    }
}

/// Returns the next bytes, or `None` once the stream has ended.
async fn read(from: &mut StreamReader<u8>) -> Option<Vec<u8>> {
    loop {
        let (status, chunk) = from.read(Vec::with_capacity(READ_SIZE)).await;
        if !chunk.is_empty() {
            return Some(chunk);
        }
        if !matches!(status, StreamResult::Complete(_)) {
            return None;
        }
    }
}
