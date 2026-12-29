//! Glue between the engine's plugin interface and the CONNECT handshake.

use std::collections::BTreeMap;

use karvon_plugin_kit::bindings::exports::oxi_proxy::plugin::outbound::{
    Address, Guest, GuestProxy, Packet, Proxy,
};
use karvon_plugin_kit::bindings::oxi_proxy::plugin::{host::Dialer, types::TlsOptions};
use karvon_plugin_kit::{Connection, Plain, relay};
use serde::Deserialize;
use wit_bindgen::StreamReader;

use crate::connect::{self, Credentials};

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

        let mut connection = self.dial(&dialer).await?;
        connection.send(request).await?;
        // Client data may only follow once the server has opened the tunnel.
        let early = read_reply(&mut connection).await?;
        Ok(relay(connection, tx, early, Plain, Plain))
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
    async fn dial(&self, dialer: &Dialer) -> Result<Connection, String> {
        let server = self.server.clone();
        match &self.tls {
            Some(tls) => Connection::tls(dialer, server, tls.clone()).await,
            None => Connection::tcp(dialer, server).await,
        }
    }
}

/// Reads until the reply header is complete; returns the tunnel bytes that came with it.
async fn read_reply(connection: &mut Connection) -> Result<Vec<u8>, String> {
    let mut received = Vec::new();
    loop {
        received.extend(connection.receive().await?);
        if let Some(early) = connect::parse_reply(&received).map_err(|e| e.to_string())? {
            return Ok(early);
        }
    }
}

karvon_plugin_kit::bindings::export!(Component with_types_in karvon_plugin_kit::bindings);
