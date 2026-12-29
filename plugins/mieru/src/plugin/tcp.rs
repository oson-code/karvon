//! A session over TCP.

use karvon_plugin_kit::bindings::oxi_proxy::plugin::{host::Dialer, types::Address};
use karvon_plugin_kit::bindings::wit_stream;
use karvon_plugin_kit::warn;
use wit_bindgen::{StreamReader, StreamWriter};

use super::session::{Download, End, Gone, Received, Upload, read_bytes, report};
use super::{timer, unix_minute, unix_time};
use crate::cipher::Cipher;
use crate::options::Config;
use crate::random::{self, RandomError};
use crate::segment::{Sealer, StreamOpener, Transport};
use crate::stream::{Event, StreamReceiver, StreamSender, Write};

/// Connects to the server and opens a session that starts with `request`.
pub(super) async fn open(
    dialer: &Dialer,
    config: &Config,
    server: Address,
    request: &[u8],
) -> Result<(TcpUpload, TcpDownload), String> {
    let (mut sender, receiver) = session(config).map_err(|e| e.to_string())?;
    let opening = sender
        .open(request, unix_minute())
        .map_err(|e| e.to_string())?;

    let (to_server, outgoing) = wit_stream::new::<u8>();
    let from_server = dialer.connect_tcp(server, outgoing).await?;
    let mut upload = TcpUpload { sender, to_server };
    upload
        .write(opening)
        .await
        .map_err(|_| "the server closed the connection")?;
    let download = TcpDownload {
        receiver,
        from_server,
    };
    Ok((upload, download))
}

/// Prepares both directions, which share the key of this moment.
fn session(config: &Config) -> Result<(StreamSender, StreamReceiver), RandomError> {
    let cipher = Cipher::new(&config.account.key_at(unix_time()));
    let id = random::session_id()?;
    let sealer = Sealer::new(
        Transport::Tcp,
        cipher.clone(),
        config.account.username(),
        &config.pattern,
    )?;
    Ok((
        StreamSender::new(sealer, config.pattern.fragments.clone(), id),
        StreamReceiver::new(StreamOpener::new(cipher), id),
    ))
}

pub(super) struct TcpUpload {
    sender: StreamSender,
    to_server: StreamWriter<u8>,
}

impl TcpUpload {
    async fn write(&mut self, writes: Vec<Write>) -> Result<(), Gone> {
        for write in writes {
            if !self.to_server.write_all(write.bytes).await.is_empty() {
                return Err(Gone);
            }
            if !write.pause.is_zero() {
                timer::sleep(write.pause).await;
            }
        }
        Ok(())
    }

    async fn write_sealed(&mut self, sealed: Result<Vec<Write>, RandomError>) -> Result<(), Gone> {
        match sealed {
            Ok(writes) => self.write(writes).await,
            Err(error) => {
                warn(&error.to_string());
                Err(Gone)
            }
        }
    }
}

impl Upload for TcpUpload {
    async fn send(&mut self, data: &[u8]) -> Result<(), Gone> {
        let sealed = self.sender.data(data, unix_minute());
        self.write_sealed(sealed).await
    }

    async fn finish(mut self, end: End) {
        let sealed = match end {
            End::ClosedByServer => self.sender.confirm_close(unix_minute()),
            End::Interrupted => self.sender.close(unix_minute()),
        };
        // The connection closes in any case; this only tells the server sooner.
        let _ = self.write_sealed(sealed).await;
    }
}

pub(super) struct TcpDownload {
    receiver: StreamReceiver,
    from_server: StreamReader<u8>,
}

impl Download for TcpDownload {
    async fn receive(&mut self) -> Result<Received, String> {
        loop {
            match self.receiver.next() {
                Ok(Some(Event::Data(data))) => return Ok(Received::Data(data)),
                Ok(Some(Event::CloseRequested(reason))) => {
                    report(reason);
                    return Ok(Received::End(End::ClosedByServer));
                }
                Ok(Some(Event::Closed)) => return Ok(Received::End(End::Interrupted)),
                Ok(None) => {}
                Err(error) => return Err(format!("the server sent invalid data: {error}")),
            }
            match read_bytes(&mut self.from_server).await {
                Some(wire) => self.receiver.push(&wire),
                None => return Ok(Received::End(End::Interrupted)),
            }
        }
    }
}
