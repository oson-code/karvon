use std::{collections::BTreeMap, io, time::Duration};

use reqwest::{Client, Proxy, StatusCode, header::HeaderMap, redirect};
use thiserror::Error;
use tokio::task::JoinSet;

use super::{
    headers::{self, Usage},
    link::Link,
};
use crate::config::{self, Section, YamlError};

/// Subscription servers choose the format by this name, and many look only at its start.
const USER_AGENT: &str = concat!("clash.meta Karvon/", env!("CARGO_PKG_VERSION"));

const CONNECT_LIMIT: Duration = Duration::from_secs(10);
const TOTAL_LIMIT: Duration = Duration::from_secs(60);

/// The largest real profiles have a few megabytes.
const SIZE_LIMIT: usize = 32 * 1024 * 1024;

/// Why a subscription was not downloaded. No message contains the link.
#[derive(Debug, Error)]
pub enum DownloadError {
    #[error("the server cannot be reached")]
    Unreachable(#[source] reqwest::Error),
    #[error("the server answered with an error: {0}")]
    Status(StatusCode),
    #[error("the profile is larger than {} MB", SIZE_LIMIT / 1024 / 1024)]
    TooLarge,
    #[error("the server did not send a Clash profile")]
    NotAProfile(#[source] YamlError),
    /// Usually an expired subscription, or a page that is not a profile at all.
    #[error("the profile contains no servers")]
    NoNodes,
    #[error("downloads cannot be set up")]
    Setup(#[source] io::Error),
}

/// A downloaded profile, and what its server says about it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Subscription {
    pub text: String,
    /// The nodes of each proxy provider that could be downloaded.
    pub provider_nodes: BTreeMap<String, Vec<Section>>,
    pub name: Option<String>,
    pub usage: Option<Usage>,
    /// How often the server wants to be asked again.
    pub update_interval: Option<Duration>,
}

/// Downloads the profile behind `link`.
///
/// This connects directly first. If the server cannot be reached that way and the engine runs, it
/// tries again through the engine's `local_port`.
///
/// # Errors
///
/// Fails if the server cannot be reached or does not send a profile with servers.
pub async fn download(link: &Link, local_port: Option<u16>) -> Result<Subscription, DownloadError> {
    let (headers, text) = reach(link, local_port).await?;
    Ok(Subscription {
        name: headers::name(&headers),
        usage: headers::usage(&headers),
        update_interval: headers::update_interval(&headers),
        ..complete(text, local_port).await?
    })
}

/// Checks a profile from a file or the clipboard, and downloads the nodes of its providers.
///
/// # Errors
///
/// Fails if the text is not a profile with servers. A provider that cannot be downloaded is left
/// out.
pub async fn complete(
    text: String,
    local_port: Option<u16>,
) -> Result<Subscription, DownloadError> {
    if !config::has_nodes(&text).map_err(DownloadError::NotAProfile)? {
        return Err(DownloadError::NoNodes);
    }
    let links = config::provider_links(&text).map_err(DownloadError::NotAProfile)?;
    let mut downloads = JoinSet::new();
    for (name, link) in links {
        let Ok(link) = link.parse::<Link>() else {
            continue;
        };
        downloads.spawn(async move {
            let (_, text) = reach(&link, local_port).await.ok()?;
            let nodes = config::provider_nodes(&text).ok()?;
            Some((name, nodes))
        });
    }
    let provider_nodes = downloads.join_all().await.into_iter().flatten().collect();
    Ok(Subscription {
        text,
        provider_nodes,
        ..Subscription::default()
    })
}

/// Connects directly, and through the engine if the server cannot be reached that way.
async fn reach(link: &Link, local_port: Option<u16>) -> Result<(HeaderMap, String), DownloadError> {
    match (fetch(link, None).await, local_port) {
        (Err(DownloadError::Unreachable(_)), Some(port)) => fetch(link, Some(port)).await,
        (result, _) => result,
    }
}

async fn fetch(link: &Link, local_port: Option<u16>) -> Result<(HeaderMap, String), DownloadError> {
    let client = client(local_port)?;
    let request = client.get(link.url().clone()).send();
    let mut response = request.await.map_err(unreachable)?;
    if !response.status().is_success() {
        return Err(DownloadError::Status(response.status()));
    }
    let headers = response.headers().clone();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(unreachable)? {
        if body.len() + chunk.len() > SIZE_LIMIT {
            return Err(DownloadError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok((headers, String::from_utf8_lossy(&body).into_owned()))
}

fn client(local_port: Option<u16>) -> Result<Client, DownloadError> {
    let setup = |error: reqwest::Error| DownloadError::Setup(io::Error::other(error));
    let builder = Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(CONNECT_LIMIT)
        .timeout(TOTAL_LIMIT)
        .redirect(redirect::Policy::limited(5));
    let builder = match local_port {
        Some(port) => {
            let proxy = Proxy::all(format!("http://127.0.0.1:{port}")).map_err(setup)?;
            builder.proxy(proxy)
        }
        // The system's proxy may be Karvon itself.
        None => builder.no_proxy(),
    };
    builder.build().map_err(setup)
}

/// The original error would show the whole link.
fn unreachable(error: reqwest::Error) -> DownloadError {
    DownloadError::Unreachable(error.without_url())
}
