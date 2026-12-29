//! Glue between the engine's plugin interface and mieru sessions.

mod session;
mod shared;
mod tcp;
mod timer;
mod udp;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use karvon_plugin_kit::bindings::exports::oxi_proxy::plugin::outbound::{
    Address, Guest, GuestProxy, Packet, Proxy,
};
use karvon_plugin_kit::bindings::oxi_proxy::plugin::host::Dialer;
use karvon_plugin_kit::bindings::wit_stream;
use wit_bindgen::StreamReader;

use self::session::{Download, FromClient, PacketsToClient, Reply, ToClient, Upload};
use crate::options::{Config, Handshake};
use crate::segment::Transport;
use crate::socks;

/// How long the server may take to reach the target. The reference client waits as long.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

struct Component;

impl Guest for Component {
    type Proxy = MieruProxy;
}

struct MieruProxy {
    config: Config,
}

impl GuestProxy for MieruProxy {
    fn create(options: String) -> Result<Proxy, String> {
        let config = Config::parse(&options).map_err(|e| e.to_string())?;
        Ok(Proxy::new(Self { config }))
    }

    fn supports_udp(&self) -> bool {
        self.config.udp
    }

    async fn connect_stream(
        &self,
        dialer: Dialer,
        target: Address,
        tx: StreamReader<u8>,
    ) -> Result<StreamReader<u8>, String> {
        let request =
            socks::connect_request(&target.host, target.port).map_err(|e| e.to_string())?;
        let (to_client, incoming) = wit_stream::new::<u8>();
        self.connect(&dialer, &request, tx, to_client).await?;
        Ok(incoming)
    }

    async fn connect_datagram(
        &self,
        dialer: Dialer,
        tx: StreamReader<Packet>,
    ) -> Result<StreamReader<Packet>, String> {
        if !self.config.udp {
            return Err("UDP is off for this proxy; set `udp: true` to use it".into());
        }
        let request = socks::associate_request();
        let (to_client, incoming) = PacketsToClient::new();
        self.connect(&dialer, &request, tx, to_client).await?;
        Ok(incoming)
    }
}

impl MieruProxy {
    /// Opens a session for `request` and connects it to the user's program.
    async fn connect(
        &self,
        dialer: &Dialer,
        request: &[u8],
        from_client: impl FromClient + 'static,
        to_client: impl ToClient + 'static,
    ) -> Result<(), String> {
        let config = &self.config;
        let server = Address {
            host: config.server.clone(),
            port: config.pick_port().map_err(|e| e.to_string())?,
        };
        match config.transport {
            Transport::Tcp => {
                let (upload, download) = tcp::open(dialer, config, server, request).await?;
                self.start(upload, download, from_client, to_client).await
            }
            Transport::Udp => {
                let (upload, download) = udp::open(dialer, config, server, request).await?;
                self.start(upload, download, from_client, to_client).await
            }
        }
    }

    async fn start(
        &self,
        upload: impl Upload + 'static,
        mut download: impl Download + 'static,
        from_client: impl FromClient + 'static,
        to_client: impl ToClient + 'static,
    ) -> Result<(), String> {
        let reply = match self.config.handshake {
            Handshake::NoWait => Reply::Expected,
            Handshake::Standard => {
                timer::within(HANDSHAKE_TIMEOUT, session::read_reply(&mut download))
                    .await
                    .ok_or(NO_ANSWER)?
                    .map(Reply::Received)?
            }
        };
        session::relay(upload, download, from_client, to_client, reply);
        Ok(())
    }
}

/// A mieru server never says that it does not know a user, to look like no server at all.
const NO_ANSWER: &str = "the server did not answer in time. Check the username, the password, \
                         the port, and that this computer's clock is right";

/// Returns the time since 1970 by the computer's clock.
fn unix_time() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn unix_minute() -> u32 {
    u32::try_from(unix_time().as_secs() / 60).unwrap_or(u32::MAX)
}

karvon_plugin_kit::bindings::export!(Component with_types_in karvon_plugin_kit::bindings);
