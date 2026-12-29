//! What both transports offer once a session is open, and the traffic through it.

use std::rc::Rc;

use futures_util::future::{Either, select};
use karvon_plugin_kit::bindings::oxi_proxy::plugin::types::{Address, Packet};
use karvon_plugin_kit::bindings::wit_stream;
use karvon_plugin_kit::warn;
use wit_bindgen::{StreamReader, StreamResult, StreamWriter};

use super::shared::Shared;
use crate::socks::{Datagram, DatagramReader, ReplyReader};
use crate::stream::CloseReason;

/// How much to copy at once. The engine never delivers more than this per read.
pub(super) const READ_SIZE: usize = 64 * 1024;

/// The other side does not take any more data.
#[derive(Clone, Copy, Debug)]
pub(super) struct Gone;

/// How a session ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum End {
    /// The server closed it and waits for a confirmation.
    ClosedByServer,
    /// The user's program or the connection to the server is gone.
    Interrupted,
}

/// What arrives through a session.
#[derive(Debug)]
pub(super) enum Received {
    Data(Vec<u8>),
    End(End),
}

/// The way to the server.
pub(super) trait Upload {
    async fn send(&mut self, data: &[u8]) -> Result<(), Gone>;

    /// Notes that the user's program sends nothing more. The answer may still arrive.
    fn end_data(&mut self) {}

    /// Closes the session.
    async fn finish(self, end: End);
}

/// The way from the server.
pub(super) trait Download {
    /// Returns the next data or the end, or fails if the server broke the protocol.
    async fn receive(&mut self) -> Result<Received, String>;
}

/// Data from the user's program, in the form the session carries.
pub(super) trait FromClient {
    async fn read(&mut self) -> Option<Vec<u8>>;
}

/// Hands data from the session to the user's program.
pub(super) trait ToClient {
    async fn write(&mut self, data: Vec<u8>) -> Result<(), ToClientError>;
}

/// Why data did not reach the user's program.
#[derive(Debug)]
pub(super) enum ToClientError {
    Gone,
    Invalid(String),
}

/// Whether the server already confirmed that it reached the target.
#[derive(Debug)]
pub(super) enum Reply {
    /// It did, and sent this along.
    Received(Vec<u8>),
    Expected,
}

/// Waits for the server's answer to the SOCKS request and returns the data that came with it.
pub(super) async fn read_reply(download: &mut impl Download) -> Result<Vec<u8>, String> {
    let mut reply = ReplyReader::default();
    loop {
        match download.receive().await? {
            Received::Data(data) => {
                if let Some(early) = reply.push(&data).map_err(|e| e.to_string())? {
                    return Ok(early);
                }
            }
            Received::End(_) => return Err("the server closed the connection".into()),
        }
    }
}

/// Moves traffic in both directions until the session ends.
pub(super) fn relay(
    upload: impl Upload + 'static,
    download: impl Download + 'static,
    from_client: impl FromClient + 'static,
    to_client: impl ToClient + 'static,
    reply: Reply,
) {
    let ended = Rc::new(Shared::new(None));
    wit_bindgen::spawn_local(send_all(upload, from_client, Rc::clone(&ended)));
    wit_bindgen::spawn_local(async move {
        let end = deliver_all(download, to_client, reply).await;
        ended.update(|ended| *ended = Some(end));
    });
}

async fn send_all(
    mut upload: impl Upload,
    mut from_client: impl FromClient,
    ended: Rc<Shared<Option<End>>>,
) {
    loop {
        let next = {
            let read = std::pin::pin!(from_client.read());
            let end = std::pin::pin!(ended.until(|end| *end));
            match select(read, end).await {
                Either::Left((data, _)) => data,
                Either::Right(_) => None,
            }
        };
        let Some(data) = next else { break };
        if upload.send(&data).await.is_err() {
            break;
        }
    }
    drop(from_client);
    upload.end_data();
    // A session cannot be closed for one direction only, and the answer may still arrive.
    let end = ended.until(|end| *end).await;
    upload.finish(end).await;
}

async fn deliver_all(
    mut download: impl Download,
    mut to_client: impl ToClient,
    reply: Reply,
) -> End {
    match deliver(&mut download, &mut to_client, reply).await {
        Ok(end) => end,
        Err(message) => {
            warn(&message);
            End::Interrupted
        }
    }
}

async fn deliver(
    download: &mut impl Download,
    to_client: &mut impl ToClient,
    reply: Reply,
) -> Result<End, String> {
    let mut data = match reply {
        Reply::Received(early) => early,
        Reply::Expected => read_reply(download).await?,
    };
    loop {
        match to_client.write(data).await {
            Ok(()) => {}
            Err(ToClientError::Gone) => return Ok(End::Interrupted),
            Err(ToClientError::Invalid(message)) => return Err(message),
        }
        data = match download.receive().await? {
            Received::Data(data) => data,
            Received::End(end) => return Ok(end),
        };
    }
}

/// Explains why the server closed a session, if the user can do something about it.
pub(super) fn report(reason: CloseReason) {
    if reason == CloseReason::QuotaExhausted {
        warn("the mieru server closed the connection: the traffic quota of this user is used up");
    }
}

impl FromClient for StreamReader<u8> {
    async fn read(&mut self) -> Option<Vec<u8>> {
        read_bytes(self).await
    }
}

impl ToClient for StreamWriter<u8> {
    async fn write(&mut self, data: Vec<u8>) -> Result<(), ToClientError> {
        if data.is_empty() || self.write_all(data).await.is_empty() {
            Ok(())
        } else {
            Err(ToClientError::Gone)
        }
    }
}

impl FromClient for StreamReader<Packet> {
    async fn read(&mut self) -> Option<Vec<u8>> {
        loop {
            let packet = self.next().await?;
            let datagram = Datagram {
                host: packet.addr.host,
                port: packet.addr.port,
                data: packet.data,
            };
            // Packets may get lost anyway, so one that does not fit is no reason to stop.
            if let Ok(frame) = datagram.encode() {
                return Some(frame);
            }
        }
    }
}

/// Finds the packets in a session's data and hands them on.
#[derive(Debug)]
pub(super) struct PacketsToClient {
    reader: DatagramReader,
    writer: StreamWriter<Packet>,
}

impl PacketsToClient {
    /// Returns the end for the session and the one for the user's program.
    pub(super) fn new() -> (Self, StreamReader<Packet>) {
        let (writer, incoming) = wit_stream::new::<Packet>();
        let reader = DatagramReader::default();
        (Self { reader, writer }, incoming)
    }
}

impl ToClient for PacketsToClient {
    async fn write(&mut self, data: Vec<u8>) -> Result<(), ToClientError> {
        self.reader.push(&data);
        loop {
            let packet = match self.reader.next() {
                Ok(Some(datagram)) => Packet {
                    data: datagram.data,
                    addr: Address {
                        host: datagram.host,
                        port: datagram.port,
                    },
                },
                Ok(None) => return Ok(()),
                Err(error) => return Err(ToClientError::Invalid(error.to_string())),
            };
            if self.writer.write_one(packet).await.is_some() {
                return Err(ToClientError::Gone);
            }
        }
    }
}

/// Returns the next bytes, or `None` once the stream has ended.
pub(super) async fn read_bytes(from: &mut StreamReader<u8>) -> Option<Vec<u8>> {
    loop {
        let (status, chunk) = StreamReader::read(from, Vec::with_capacity(READ_SIZE)).await;
        if !chunk.is_empty() {
            return Some(chunk);
        }
        if !matches!(status, StreamResult::Complete(_)) {
            return None;
        }
    }
}
