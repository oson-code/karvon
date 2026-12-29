//! What subscription servers say about a profile in the headers of their answer.

use std::time::Duration;

use base64::{Engine as _, prelude::BASE64_STANDARD};
use percent_encoding::percent_decode_str;
use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};

/// A longer name would not fit into a list.
const NAME_LIMIT: usize = 80;

/// How much of the subscription is used up. Servers leave out what they do not limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Bytes sent and received so far.
    pub used: u64,
    /// Bytes the subscription allows.
    pub total: Option<u64>,
    /// When it ends, in seconds since 1970.
    pub expires: Option<u64>,
}

/// Reads `subscription-userinfo`, such as `upload=1; download=2; total=3; expire=4`.
pub(super) fn usage(headers: &HeaderMap) -> Option<Usage> {
    let text = text(headers, "subscription-userinfo")?;
    let number = |name: &str| {
        let value = text.split(';').find_map(|part| {
            let (key, value) = part.split_once('=')?;
            key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
        })?;
        whole_number(value)
    };
    let limit = |name| number(name).filter(|value| *value > 0);
    let (upload, download) = (number("upload"), number("download"));
    let usage = Usage {
        used: upload.unwrap_or(0).saturating_add(download.unwrap_or(0)),
        total: limit("total"),
        expires: limit("expire"),
    };
    let says_something = upload.or(download).or(usage.total).or(usage.expires);
    says_something.map(|_| usage)
}

/// Reads `profile-update-interval`, which is in hours.
pub(super) fn update_interval(headers: &HeaderMap) -> Option<Duration> {
    const HOUR: u64 = 3600;
    const YEAR: u64 = 365 * 24;

    let hours = whole_number(&text(headers, "profile-update-interval")?)?;
    (1..=YEAR)
        .contains(&hours)
        .then(|| Duration::from_secs(hours * HOUR))
}

/// Reads the profile's name from `profile-title`, or from the file name of the download.
pub(super) fn name(headers: &HeaderMap) -> Option<String> {
    let title =
        text(headers, "profile-title").and_then(|title| match title.strip_prefix("base64:") {
            Some(code) => String::from_utf8(BASE64_STANDARD.decode(code.trim()).ok()?).ok(),
            None => Some(title),
        });
    title.as_deref().and_then(clean).or_else(|| {
        let name = file_name(&text(headers, "content-disposition")?)?;
        let stem = name.strip_suffix(".yaml").or(name.strip_suffix(".yml"));
        clean(stem.unwrap_or(&name))
    })
}

/// Reads `attachment; filename*=UTF-8''name`, or the older `attachment; filename="name"`.
fn file_name(disposition: &str) -> Option<String> {
    let value = |key: &str| {
        disposition.split(';').find_map(|part| {
            let (name, value) = part.split_once('=')?;
            name.trim().eq_ignore_ascii_case(key).then(|| value.trim())
        })
    };
    let encoded = value("filename*").and_then(|value| {
        let (_, code) = value.split_once("''")?;
        percent_decode_str(code).decode_utf8().ok()
    });
    match encoded {
        Some(name) => Some(name.into_owned()),
        None => value("filename").map(|name| name.trim_matches('"').to_owned()),
    }
}

/// Removes what could disturb a list or a menu, and returns nothing for an empty name.
fn clean(name: &str) -> Option<String> {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_LIMIT)
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Header values are often UTF-8, although the standard only allows ASCII.
fn text(headers: &HeaderMap, name: &str) -> Option<String> {
    let value = headers.get(name)?;
    Some(String::from_utf8_lossy(value.as_bytes()).trim().to_owned())
}

/// Some servers write whole numbers as `1073741824.0` or `1.07e9`.
fn whole_number(text: &str) -> Option<u64> {
    /// Above this, a fraction cannot be told from a whole number; no subscription is that large.
    const LIMIT: f64 = 9_007_199_254_740_992.0;

    text.parse().ok().or_else(|| {
        let number: f64 = text.parse().ok()?;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the range was just checked"
        )]
        (0.0..=LIMIT).contains(&number).then_some(number as u64)
    })
}

#[cfg(test)]
mod tests {
    use reqwest::header::{HeaderName, HeaderValue};

    use super::*;

    fn headers(name: &'static str, value: &str) -> HeaderMap {
        let value = HeaderValue::from_bytes(value.as_bytes()).unwrap();
        HeaderMap::from_iter([(HeaderName::from_static(name), value)])
    }

    #[test]
    fn usage_is_read_as_far_as_the_server_gives_it() {
        let read = |value| usage(&headers("subscription-userinfo", value));
        assert_eq!(
            read("upload=1; download=2;total=1.0e3; Expire=1900000000"),
            Some(Usage {
                used: 3,
                total: Some(1000),
                expires: Some(1_900_000_000)
            })
        );
        assert_eq!(
            read("upload=5; download=; total=0; expire="),
            Some(Usage {
                used: 5,
                ..Usage::default()
            })
        );
        assert_eq!(read("total=-5"), None);
        assert_eq!(read(""), None);
    }

    #[test]
    fn the_update_interval_has_to_make_sense() {
        let read = |value| update_interval(&headers("profile-update-interval", value));
        assert_eq!(read("24"), Some(Duration::from_secs(86_400)));
        for nonsense in ["0", "-1", "often", "99999999999999999999", "NaN"] {
            assert_eq!(read(nonsense), None, "{nonsense}");
        }
    }

    #[test]
    fn names_come_from_every_known_header() {
        let title = |value| name(&headers("profile-title", value));
        assert_eq!(title("Mening 🐫 VPN"), Some("Mening 🐫 VPN".into()));
        assert_eq!(title("base64:TXkgVlBO"), Some("My VPN".into()));
        assert_eq!(title("base64:%%%"), None);
        assert_eq!(title("  "), None);
        assert_eq!(
            title(&"x".repeat(500)).map(|name| name.len()),
            Some(NAME_LIMIT)
        );

        let file = |value| name(&headers("content-disposition", value));
        assert_eq!(
            file("attachment; filename=\"old\"; filename*=UTF-8''%D0%9C%D0%BE%D0%B9.yaml"),
            Some("Мой".into())
        );
        assert_eq!(
            file("attachment; filename=\"plain.yml\""),
            Some("plain".into())
        );
        assert_eq!(file("inline"), None);
    }
}
