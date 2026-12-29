//! Glue between the engine's plugin interface and the CONNECT handshake.

use std::collections::BTreeMap;

use serde::Deserialize;
use wit_bindgen::{StreamReader, StreamResult, StreamWriter};

use crate::connect::{self, Credentials};

wit_bindgen::generate!({
    path: "../wit",
    world: "plugin",
    generate_all,
});

use exports::oxi_proxy::plugin::outbound::{Address, Guest, GuestProxy, Packet, Proxy};
use oxi_proxy::plugin::{host::Dialer, types::TlsOptions};

/// How much to copy at once. The engine never delivers more than this per read.
const READ_SIZE: usize = 64 * 1024;

/// The proxy entry from the user's config, with the names Clash configs use.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Options {
    server: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
    #[serde(default)]
    tls: bool,
    sni: Option<String>,
    #[serde(default)]
    skip_cert_verify: bool,
    #[serde(default)]
    headers: BTreeMap<String, String>,
}

struct Component;

impl Guest for Component {
    type Proxy = HttpProxy;
}

struct HttpProxy {
    server: Address,
    tls: Option<TlsOptions>,
    credentials: Option<Credentials>,
    headers: BTreeMap<String, String>,
}

impl GuestProxy for HttpProxy {
    fn create(options: String) -> Result<Proxy, String> {
        let options: Options = serde_json::from_str(&options).map_err(|e| e.to_string())?;
        let tls = options.tls.then(|| TlsOptions {
            sni: Some(options.sni.unwrap_or_else(|| options.server.clone())),
            alpn: vec!["http/1.1".into()],
            skip_cert_verify: options.skip_cert_verify,
        });
        Ok(Proxy::new(HttpProxy {
            server: Address {
                host: options.server,
                port: options.port,
            },
            tls,
            credentials: options.username.map(|username| Credentials {
                username,
                password: options.password.unwrap_or_default(),
            }),
            headers: options.headers,
        }))
    }

    fn supports_udp(&self) -> bool {
        false
    }

    async fn connect_stream(
        &self,
        dialer: Dialer,
        target: Address,
        tx: StreamReader<u8>,
    ) -> Result<StreamReader<u8>, String> {
        let request = connect::request(
            &target.host,
            target.port,
            self.credentials.as_ref(),
            &self.headers,
        )
        .map_err(|e| e.to_string())?;

        let (mut to_server, outgoing) = wit_stream::new::<u8>();
        let mut from_server = self.dial(dialer, outgoing).await?;
        if !to_server.write_all(request).await.is_empty() {
            return Err("proxy server closed the connection".into());
        }
        let early = read_reply(&mut from_server).await?;

        // Client data may only follow once the server has opened the tunnel.
        wit_bindgen::spawn_local(copy(tx, to_server));
        if early.is_empty() {
            return Ok(from_server);
        }
        let (mut to_client, incoming) = wit_stream::new::<u8>();
        wit_bindgen::spawn_local(async move {
            if to_client.write_all(early).await.is_empty() {
                copy(from_server, to_client).await;
            }
        });
        Ok(incoming)
    }

    async fn connect_datagram(
        &self,
        _dialer: Dialer,
        _tx: StreamReader<Packet>,
    ) -> Result<StreamReader<Packet>, String> {
        Err("HTTP proxies cannot carry UDP".into())
    }
}

impl HttpProxy {
    async fn dial(
        &self,
        dialer: Dialer,
        outgoing: StreamReader<u8>,
    ) -> Result<StreamReader<u8>, String> {
        let server = self.server.clone();
        match &self.tls {
            Some(tls) => dialer.connect_tls(server, tls.clone(), outgoing).await,
            None => dialer.connect_tcp(server, outgoing).await,
        }
    }
}

/// Reads until the reply header is complete; returns the tunnel bytes that came with it.
async fn read_reply(from_server: &mut StreamReader<u8>) -> Result<Vec<u8>, String> {
    let mut received = Vec::new();
    loop {
        let (status, chunk) = from_server.read(Vec::with_capacity(READ_SIZE)).await;
        received.extend_from_slice(&chunk);
        if let Some(early) = connect::parse_reply(&received).map_err(|e| e.to_string())? {
            return Ok(early);
        }
        if !matches!(status, StreamResult::Complete(_)) {
            return Err("proxy server closed the connection during the handshake".into());
        }
    }
}

/// Copies `from` into `to` until either side ends.
async fn copy(mut from: StreamReader<u8>, mut to: StreamWriter<u8>) {
    loop {
        let (status, chunk) = from.read(Vec::with_capacity(READ_SIZE)).await;
        if !chunk.is_empty() && !to.write_all(chunk).await.is_empty() {
            return;
        }
        if !matches!(status, StreamResult::Complete(_)) {
            return;
        }
    }
}

export!(Component);
