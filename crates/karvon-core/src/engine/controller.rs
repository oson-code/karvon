use std::{collections::BTreeMap, io, path::PathBuf, time::Duration};

use http_body_util::{BodyExt as _, Full};
use hyper::{
    Method, Request, StatusCode,
    body::Bytes,
    client::conn::http1,
    header::{CONTENT_TYPE, HOST},
};
use hyper_util::rt::TokioIo;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde_json::{Value, json};
use thiserror::Error;
use tokio::time;

use crate::config::Mode;

/// How long the engine may take to answer, on top of the time a request needs by itself.
const PATIENCE: Duration = Duration::from_secs(5);

/// What may stay readable in a path or a query value.
const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.');

/// Why the running engine did not do what it was asked.
#[derive(Debug, Error)]
pub enum ControllerError {
    /// The engine is not running, or its socket belongs to someone else.
    #[error("the engine cannot be reached")]
    Unreachable(#[source] io::Error),
    #[error("the connection to the engine broke")]
    Broken(#[source] hyper::Error),
    #[error("the engine did not answer in time")]
    TimedOut,
    /// The engine said no, in its own words.
    #[error("{message}")]
    Refused { status: u16, message: String },
    #[error("the engine gave an answer Karvon does not understand")]
    Unexpected(#[source] serde_json::Error),
}

/// Every node and group of the running engine, by name.
pub type Proxies = BTreeMap<String, Proxy>;

/// A node, or a group of nodes, as the running engine sees it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Proxy {
    /// The protocol or the kind of group, such as `Vless` or `Selector`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The members of a group, in the profile's order.
    pub all: Option<Vec<String>>,
    /// The member a group uses at the moment.
    pub now: Option<String>,
    /// Whether the profile asks not to show the group.
    #[serde(default)]
    pub hidden: bool,
    /// The latest latency tests, oldest first.
    #[serde(default)]
    pub history: Vec<Test>,
}

/// The result of one latency test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Test {
    /// Milliseconds, or 0 if there was no answer.
    pub delay: u64,
}

/// Whether one of the engine's ports is open.
#[derive(Debug, Deserialize)]
struct Listener {
    port: u16,
    active: bool,
}

/// Talks to a running engine through its local socket, or its named pipe on Windows.
#[derive(Debug, Clone)]
pub struct Controller {
    address: PathBuf,
}

impl Controller {
    pub(super) fn new(address: PathBuf) -> Self {
        Self { address }
    }

    /// The version of the running engine.
    ///
    /// # Errors
    ///
    /// Fails if the engine does not answer.
    pub async fn version(&self) -> Result<String, ControllerError> {
        #[derive(Deserialize)]
        struct Answer {
            version: String,
        }
        let answer: Answer = read(&self.get("/version").await?)?;
        Ok(answer.version)
    }

    /// Lists every node and group.
    ///
    /// # Errors
    ///
    /// Fails if the engine does not answer.
    pub async fn proxies(&self) -> Result<Proxies, ControllerError> {
        #[derive(Deserialize)]
        struct Answer {
            proxies: Proxies,
        }
        let answer: Answer = read(&self.get("/proxies").await?)?;
        Ok(answer.proxies)
    }

    /// Makes `group` use `member`. The engine remembers this between runs.
    ///
    /// # Errors
    ///
    /// Fails if the group cannot be chosen from by hand, or has no such member.
    pub async fn select(&self, group: &str, member: &str) -> Result<(), ControllerError> {
        let path = format!("/proxies/{}", escape(group));
        self.send(Method::PUT, &path, &json!({"name": member}))
            .await
    }

    /// Measures how long `proxy` takes to fetch `url`.
    ///
    /// # Errors
    ///
    /// Fails if there was no answer within `limit`, or if the proxy does not exist.
    pub async fn delay(
        &self,
        proxy: &str,
        url: &str,
        limit: Duration,
    ) -> Result<Duration, ControllerError> {
        let bytes = self.test("proxies", proxy, url, limit).await?;
        let answer: Test = read(&bytes)?;
        Ok(Duration::from_millis(answer.delay))
    }

    /// Measures every member of `group` at once. The results are in their [`Proxy::history`].
    ///
    /// # Errors
    ///
    /// Fails if no member answered within `limit`, or if the group does not exist.
    pub async fn test_group(
        &self,
        group: &str,
        url: &str,
        limit: Duration,
    ) -> Result<(), ControllerError> {
        self.test("group", group, url, limit).await.map(drop)
    }

    /// Changes how the engine picks a route, without a restart.
    ///
    /// # Errors
    ///
    /// Fails if the engine does not answer.
    pub async fn set_mode(&self, mode: Mode) -> Result<(), ControllerError> {
        self.send(Method::PATCH, "/configs", &json!({"mode": mode.name()}))
            .await
    }

    /// Whether the engine has really opened `port`. It keeps running if another program has it.
    pub(super) async fn is_listening_on(&self, port: u16) -> Result<bool, ControllerError> {
        #[derive(Deserialize)]
        struct Answer {
            listeners: Vec<Listener>,
        }
        let answer: Answer = read(&self.get("/configs").await?)?;
        let mut listeners = answer.listeners.iter();
        Ok(listeners.any(|listener| listener.port == port && listener.active))
    }

    async fn test(
        &self,
        kind: &str,
        name: &str,
        url: &str,
        limit: Duration,
    ) -> Result<Bytes, ControllerError> {
        let path = format!(
            "/{kind}/{}/delay?url={}&timeout={}",
            escape(name),
            escape(url),
            limit.as_millis()
        );
        self.request(Method::GET, &path, None, limit + PATIENCE)
            .await
    }

    async fn get(&self, path: &str) -> Result<Bytes, ControllerError> {
        self.request(Method::GET, path, None, PATIENCE).await
    }

    async fn send(&self, method: Method, path: &str, body: &Value) -> Result<(), ControllerError> {
        self.request(method, path, Some(body), PATIENCE)
            .await
            .map(drop)
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        limit: Duration,
    ) -> Result<Bytes, ControllerError> {
        let body = body.map(Value::to_string).unwrap_or_default();
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, "engine")
            .header(CONTENT_TYPE, "application/json")
            .body(Full::new(Bytes::from(body)))
            .expect("escaped paths and fixed headers are always valid");
        time::timeout(limit, self.exchange(request))
            .await
            .map_err(|_| ControllerError::TimedOut)?
    }

    async fn exchange(&self, request: Request<Full<Bytes>>) -> Result<Bytes, ControllerError> {
        let stream = connect(&self.address)
            .await
            .map_err(ControllerError::Unreachable)?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
            .await
            .map_err(ControllerError::Broken)?;
        let exchange = async {
            let response = sender.send_request(request).await?;
            let status = response.status();
            let body = response.into_body().collect().await?.to_bytes();
            Ok((status, body))
        };
        // The connection moves the bytes and ends by itself; its errors reach `exchange` as well.
        let driven = async {
            let _ = connection.await;
            std::future::pending::<()>().await;
        };
        let answer = tokio::select! {
            answer = exchange => answer,
            () = driven => unreachable!("never finishes"),
        };
        let (status, body) = answer.map_err(ControllerError::Broken)?;
        if status.is_success() {
            Ok(body)
        } else {
            Err(refusal(status, &body))
        }
    }
}

#[cfg(unix)]
async fn connect(address: &std::path::Path) -> io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(address).await
}

#[cfg(windows)]
async fn connect(
    address: &std::path::Path,
) -> io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    /// Another client took the free end of the pipe; the engine is about to offer a new one.
    const PIPE_BUSY: i32 = 231;

    loop {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(address) {
            Err(error) if error.raw_os_error() == Some(PIPE_BUSY) => {
                time::sleep(Duration::from_millis(20)).await;
            }
            result => return result,
        }
    }
}

fn escape(text: &str) -> impl std::fmt::Display {
    utf8_percent_encode(text, ESCAPED)
}

fn read<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, ControllerError> {
    serde_json::from_slice(bytes).map_err(ControllerError::Unexpected)
}

fn refusal(status: StatusCode, body: &[u8]) -> ControllerError {
    #[derive(Deserialize)]
    struct Answer {
        message: String,
    }
    let message = serde_json::from_slice(body)
        .map(|answer: Answer| answer.message)
        .unwrap_or_else(|_| String::from_utf8_lossy(body).into_owned());
    ControllerError::Refused {
        status: status.as_u16(),
        message,
    }
}
