//! Glue between the engine's plugin interface and the SSR layers.

use karvon_plugin_kit::bindings::exports::oxi_proxy::plugin::outbound::{
    Address, Guest, GuestProxy, Packet, Proxy,
};
use karvon_plugin_kit::bindings::{oxi_proxy::plugin::host::Dialer, wit_stream};
use karvon_plugin_kit::{Connection, Open, relay, warn};
use wit_bindgen::{StreamReader, StreamResult, StreamWriter};

use crate::address::Target;
use crate::options::Options;
use crate::outbound::{Outbound, PacketCodec, Session};

struct Component;

impl Guest for Component {
    type Proxy = SsrProxy;
}

struct SsrProxy {
    server: Address,
    udp: bool,
    outbound: Outbound,
}

impl GuestProxy for SsrProxy {
    fn create(options: String) -> Result<Proxy, String> {
        let options = Options::parse(&options).map_err(|e| e.to_string())?;
        let outbound = Outbound::new(&options).map_err(|e| e.to_string())?;
        for warning in options.warnings() {
            warn(&warning);
        }
        Ok(Proxy::new(SsrProxy {
            server: Address {
                host: options.server,
                port: options.port,
            },
            udp: options.udp,
            outbound,
        }))
    }

    fn supports_udp(&self) -> bool {
        self.udp
    }

    async fn connect_stream(
        &self,
        dialer: Dialer,
        target: Address,
        tx: StreamReader<u8>,
    ) -> Result<StreamReader<u8>, String> {
        let session = self
            .outbound
            .connect(&target.into())
            .map_err(|e| e.to_string())?;
        let mut connection = Connection::tcp(&dialer, self.server.clone()).await?;
        let Session {
            hello,
            request,
            seal,
            mut open,
        } = session;

        send(&mut connection, hello).await?;
        let mut early = Vec::new();
        if let Some(request) = request {
            while !open.has_replied() {
                let reply = connection.receive().await?;
                open.open(&reply, &mut early).map_err(|e| e.to_string())?;
            }
            send(&mut connection, request).await?;
        }
        Ok(relay(connection, tx, early, seal, open))
    }

    async fn connect_datagram(
        &self,
        dialer: Dialer,
        tx: StreamReader<Packet>,
    ) -> Result<StreamReader<Packet>, String> {
        if !self.udp {
            return Err("UDP is not turned on for this proxy".into());
        }
        let (to_server, outgoing) = wit_stream::new::<Packet>();
        let from_server = dialer.bind_udp(self.server.clone(), outgoing).await?;
        let (to_client, incoming) = wit_stream::new::<Packet>();
        let codec = self.outbound.packets();
        wit_bindgen::spawn_local(upload(tx, to_server, codec.clone(), self.server.clone()));
        wit_bindgen::spawn_local(download(from_server, to_client, codec));
        Ok(incoming)
    }
}

/// Sends `bytes`, if there are any.
async fn send(connection: &mut Connection, bytes: Vec<u8>) -> Result<(), String> {
    if bytes.is_empty() {
        return Ok(());
    }
    connection.send(bytes).await
}

async fn upload(
    mut from: StreamReader<Packet>,
    mut to: StreamWriter<Packet>,
    codec: PacketCodec,
    server: Address,
) {
    while let Some(packets) = read(&mut from).await {
        let sealed = packets
            .into_iter()
            .filter_map(|packet| codec.seal(&packet.addr.into(), &packet.data).ok())
            .map(|data| Packet {
                data,
                addr: server.clone(),
            })
            .collect();
        if !to.write_all(sealed).await.is_empty() {
            return;
        }
    }
}

async fn download(
    mut from: StreamReader<Packet>,
    mut to: StreamWriter<Packet>,
    codec: PacketCodec,
) {
    let mut has_warned = false;
    while let Some(packets) = read(&mut from).await {
        let mut opened = Vec::with_capacity(packets.len());
        for packet in packets {
            match codec.open(&packet.data) {
                Ok((source, data)) => opened.push(Packet {
                    data,
                    addr: source.into(),
                }),
                // Anyone can send us a packet, so a bad one does not end the association.
                Err(error) if !has_warned => {
                    has_warned = true;
                    warn(&format!("dropped a UDP packet: {error}"));
                }
                Err(_) => {}
            }
        }
        if !to.write_all(opened).await.is_empty() {
            return;
        }
    }
}

/// Returns the next packets, or `None` once the stream has ended.
async fn read(from: &mut StreamReader<Packet>) -> Option<Vec<Packet>> {
    /// How many packets to take at once.
    const BATCH: usize = 16;
    loop {
        let (status, packets) = from.read(Vec::with_capacity(BATCH)).await;
        if !packets.is_empty() {
            return Some(packets);
        }
        if !matches!(status, StreamResult::Complete(_)) {
            return None;
        }
    }
}

impl From<Address> for Target {
    fn from(Address { host, port }: Address) -> Self {
        Self { host, port }
    }
}

impl From<Target> for Address {
    fn from(Target { host, port }: Target) -> Self {
        Self { host, port }
    }
}

karvon_plugin_kit::bindings::export!(Component with_types_in karvon_plugin_kit::bindings);
