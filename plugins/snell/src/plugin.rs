//! Glue between the engine's plugin interface and the Snell session.

use std::cell::Cell;

use futures_util::future::join;
use karvon_plugin_kit::bindings::exports::oxi_proxy::plugin::outbound::{
    Address, Guest, GuestProxy, Packet, Proxy,
};
use karvon_plugin_kit::bindings::oxi_proxy::plugin::host::Dialer;
use karvon_plugin_kit::bindings::wit_stream;
use karvon_plugin_kit::{Open, Seal, warn};
use wit_bindgen::{StreamReader, StreamResult, StreamWriter};

use crate::{
    options::Settings,
    packet::{self, ReceivedPacket},
    request,
    session::{self, PacketReader, Reader, Writer},
};

/// How much to read at once. The engine never delivers more than this per read.
const READ_SIZE: usize = 64 * 1024;
/// How many packets to take at once.
const READ_PACKETS: usize = 16;

/// Servers do not say more when the psk is wrong.
const NO_ANSWER: &str =
    "the Snell server closed the connection without an answer; check psk, version and obfs-opts";

struct Component;

impl Guest for Component {
    type Proxy = SnellProxy;
}

// TODO(verify T-009): Snell has never run inside the engine
//   What:      the plugin passes its unit tests, but `scripts/proofs/plugin-snell.sh` has not been run.
//   Why:       loading, speed, uploads and version 4 with TLS are unproven, and the connection code changed after the last test with real servers.
//   Done when: the proof script passes for every version it lists.
struct SnellProxy {
    settings: Settings,
}

impl GuestProxy for SnellProxy {
    fn create(options: String) -> Result<Proxy, String> {
        let settings = Settings::parse(&options).map_err(|e| e.to_string())?;
        if settings.wants_reuse {
            warn("reuse is not supported for Snell; every request gets a connection of its own");
        }
        Ok(Proxy::new(SnellProxy { settings }))
    }

    fn supports_udp(&self) -> bool {
        self.settings.udp
    }

    async fn connect_stream(
        &self,
        dialer: Dialer,
        target: Address,
        tx: StreamReader<u8>,
    ) -> Result<StreamReader<u8>, String> {
        let request = request::connect(&target.host, target.port).map_err(|e| e.to_string())?;
        let (mut writer, reader) = self.start_session()?;
        let mut wire = Vec::new();
        writer.seal(&request, &mut wire);
        let (to_server, from_server) = self.dial(&dialer, wire).await?;

        // The official server only replies once the target has sent something, which may be after
        // the client has. So traffic follows at once, and the reader checks the reply.
        let (to_client, incoming) = wit_stream::new::<u8>();
        wit_bindgen::spawn_local(relay(tx, to_server, writer, from_server, to_client, reader));
        Ok(incoming)
    }

    async fn connect_datagram(
        &self,
        dialer: Dialer,
        tx: StreamReader<Packet>,
    ) -> Result<StreamReader<Packet>, String> {
        let (mut writer, mut reader) = self.start_session()?;
        let mut wire = Vec::new();
        writer
            .seal_packet(&request::UDP_REQUEST, &mut wire)
            .map_err(|e| e.to_string())?;

        let (to_server, mut from_server) = self.dial(&dialer, wire).await?;

        // The official server drops packets that arrive before it has replied.
        await_reply(&mut from_server, &mut reader).await?;
        let (to_client, incoming) = wit_stream::new::<Packet>();
        wit_bindgen::spawn_local(upload_packets(tx, to_server, writer));
        wit_bindgen::spawn_local(download_packets(from_server, to_client, reader.into()));
        Ok(incoming)
    }
}

impl SnellProxy {
    /// Connects to the server and sends `request`.
    async fn dial(
        &self,
        dialer: &Dialer,
        request: Vec<u8>,
    ) -> Result<(StreamWriter<u8>, StreamReader<u8>), String> {
        let server = Address {
            host: self.settings.server.clone(),
            port: self.settings.port,
        };
        let (mut to_server, outgoing) = wit_stream::new::<u8>();
        let from_server = dialer.connect_tcp(server, outgoing).await?;
        if to_server.write_all(request).await.is_empty() {
            Ok((to_server, from_server))
        } else {
            Err(NO_ANSWER.into())
        }
    }

    fn start_session(&self) -> Result<(Writer, Reader), String> {
        let Settings {
            version, psk, obfs, ..
        } = &self.settings;
        session::start(*version, psk, obfs).map_err(|e| e.to_string())
    }
}

/// Moves traffic both ways until both directions have ended.
///
/// The server gives up on a request as soon as its connection is half closed. `to_server` therefore
/// stays open until the answer is complete, which is why this is not the kit's `relay`.
async fn relay(
    from_client: StreamReader<u8>,
    mut to_server: StreamWriter<u8>,
    writer: Writer,
    from_server: StreamReader<u8>,
    to_client: StreamWriter<u8>,
    reader: Reader,
) {
    let client_is_done = Cell::new(false);
    let up = async {
        if upload(from_client, &mut to_server, writer).await {
            client_is_done.set(true);
        }
    };
    let down = async {
        if download(from_server, to_client, reader).await {
            return;
        }
        // When the client hangs up, both directions end at once. That is no reason to complain.
        wit_bindgen::yield_async().await;
        if !client_is_done.get() {
            warn(NO_ANSWER);
        }
    };
    join(up, down).await;
}

/// Returns whether the client has finished, rather than the server.
async fn upload(mut from: StreamReader<u8>, to: &mut StreamWriter<u8>, mut writer: Writer) -> bool {
    while let Some(plain) = read(&mut from, READ_SIZE).await {
        let mut wire = Vec::with_capacity(plain.len() + 1024);
        writer.seal(&plain, &mut wire);
        if !to.write_all(wire).await.is_empty() {
            return false;
        }
    }
    let mut last = Vec::new();
    writer.finish(&mut last);
    if !last.is_empty() {
        // The server may have hung up first; the connection is over either way.
        let _ = to.write_all(last).await;
    }
    true
}

/// Returns whether the server has answered, or the log already says why not.
async fn download(
    mut from: StreamReader<u8>,
    mut to: StreamWriter<u8>,
    mut reader: Reader,
) -> bool {
    while let Some(wire) = read(&mut from, READ_SIZE).await {
        let mut plain = Vec::with_capacity(wire.len());
        let result = reader.open(&wire, &mut plain);
        // Data that was valid still belongs to the client, even if an error follows it.
        if !plain.is_empty() && !to.write_all(plain).await.is_empty() {
            return true;
        }
        if let Err(error) = result {
            warn(&error.to_string());
            return true;
        }
    }
    reader.is_accepted()
}

/// Waits until the server accepts the request for UDP.
async fn await_reply(from: &mut StreamReader<u8>, reader: &mut Reader) -> Result<(), String> {
    while !reader.is_accepted() {
        let wire = read(from, READ_SIZE).await.ok_or(NO_ANSWER)?;
        // Nothing has been sent yet that could be answered with a packet.
        reader.read(&wire, |_| {}).map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn upload_packets(
    mut from: StreamReader<Packet>,
    mut to: StreamWriter<u8>,
    mut writer: Writer,
) {
    while let Some(packets) = read(&mut from, READ_PACKETS).await {
        let mut wire = Vec::new();
        // The official server ends the connection, or crashes, on a packet without data.
        for packet in packets.iter().filter(|packet| !packet.data.is_empty()) {
            if let Err(error) = seal_packet(&mut writer, packet, &mut wire) {
                warn(&format!("dropped a UDP packet: {error}"));
            }
        }
        if !wire.is_empty() && !to.write_all(wire).await.is_empty() {
            return;
        }
    }
}

fn seal_packet(writer: &mut Writer, packet: &Packet, wire: &mut Vec<u8>) -> Result<(), String> {
    let Address { host, port } = &packet.addr;
    let message = packet::encode(host, *port, &packet.data).map_err(|error| error.to_string())?;
    writer
        .seal_packet(&message, wire)
        .map_err(|error| error.to_string())
}

async fn download_packets(
    mut from: StreamReader<u8>,
    mut to: StreamWriter<Packet>,
    mut reader: PacketReader,
) {
    while let Some(wire) = read(&mut from, READ_SIZE).await {
        let mut packets = Vec::new();
        let result = reader.read(&wire, |packet| packets.push(to_packet(packet)));
        if !packets.is_empty() && !to.write_all(packets).await.is_empty() {
            return;
        }
        if let Err(error) = result {
            warn(&error.to_string());
            return;
        }
    }
}

fn to_packet(received: ReceivedPacket<'_>) -> Packet {
    Packet {
        data: received.data.to_vec(),
        addr: Address {
            host: received.ip.to_string(),
            port: received.port,
        },
    }
}

/// Returns the next items, or `None` once the stream has ended.
async fn read<T: 'static>(from: &mut StreamReader<T>, limit: usize) -> Option<Vec<T>> {
    loop {
        let (status, items) = from.read(Vec::with_capacity(limit)).await;
        if !items.is_empty() {
            return Some(items);
        }
        if !matches!(status, StreamResult::Complete(_)) {
            return None;
        }
    }
}

karvon_plugin_kit::bindings::export!(Component with_types_in karvon_plugin_kit::bindings);
