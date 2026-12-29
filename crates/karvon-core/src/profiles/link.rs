use std::{fmt, str::FromStr};

use reqwest::Url;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Why a text is not the link of a subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum LinkError {
    #[error("this is not a link")]
    Invalid,
    #[error("only http and https links can be subscribed to")]
    UnknownScheme,
}

/// The address of a subscription.
///
/// Whoever knows it can use the subscription, so it is only shown shortened: `https://host/…`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Link(Url);

impl Link {
    pub(super) fn url(&self) -> &Url {
        &self.0
    }

    /// The name of the server, which is all that is safe to show.
    #[must_use]
    pub fn host(&self) -> &str {
        self.0.host_str().unwrap_or_default()
    }
}

impl FromStr for Link {
    type Err = LinkError;

    /// Reads a web address, or a `clash://install-config?url=…` link that holds one.
    fn from_str(text: &str) -> Result<Self, LinkError> {
        let url = Url::parse(text.trim()).map_err(|_| LinkError::Invalid)?;
        match url.scheme() {
            "http" | "https" => Ok(Self(url)),
            "clash" if url.host_str() == Some("install-config") => {
                let (_, inner) = url
                    .query_pairs()
                    .find(|(key, _)| key == "url")
                    .ok_or(LinkError::Invalid)?;
                let inner = Url::parse(&inner).map_err(|_| LinkError::Invalid)?;
                match inner.scheme() {
                    "http" | "https" => Ok(Self(inner)),
                    _ => Err(LinkError::UnknownScheme),
                }
            }
            _ => Err(LinkError::UnknownScheme),
        }
    }
}

impl TryFrom<String> for Link {
    type Error = LinkError;

    fn try_from(text: String) -> Result<Self, LinkError> {
        text.parse()
    }
}

impl From<Link> for String {
    /// The whole address, for the app's private files only.
    fn from(link: Link) -> Self {
        link.0.into()
    }
}

impl fmt::Display for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://{}/…", self.0.scheme(), self.host())
    }
}

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Link({self})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_secret_part_is_never_shown() {
        let link: Link = " https://user:pw@sub.example.com:8443/s3cret?token=s3cret "
            .parse()
            .unwrap();
        assert_eq!(link.to_string(), "https://sub.example.com/…");
        assert_eq!(format!("{link:?}"), "Link(https://sub.example.com/…)");
        assert!(String::from(link).contains("s3cret"));
    }

    #[test]
    fn install_links_are_unpacked() {
        let text = "clash://install-config?url=https%3A%2F%2Fa.example.com%2Fx%3Ft%3D1%26b&name=A";
        let link: Link = text.parse().unwrap();
        assert_eq!(String::from(link), "https://a.example.com/x?t=1&b");
    }

    #[test]
    fn other_links_are_refused() {
        for (text, error) in [
            ("sub.example.com", LinkError::Invalid),
            ("file:///etc/passwd", LinkError::UnknownScheme),
            ("vless://id@a.example.com:443", LinkError::UnknownScheme),
            ("clash://install-config?name=A", LinkError::Invalid),
            (
                "clash://install-config?url=file%3A%2F%2F%2Fetc%2Fpasswd",
                LinkError::UnknownScheme,
            ),
        ] {
            assert_eq!(text.parse::<Link>(), Err(error), "{text}");
        }
    }
}
