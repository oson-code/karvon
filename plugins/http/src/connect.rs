//! The CONNECT handshake: building the request and reading the reply.

use std::{collections::BTreeMap, net::Ipv6Addr};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use thiserror::Error;

/// Longest reply header we accept, so a broken server cannot exhaust memory.
pub const MAX_REPLY_HEADER: usize = 16 * 1024;

const HEADER_END: &[u8] = b"\r\n\r\n";

/// Why the proxy server could not be used.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConnectError {
    #[error("{0} contains a control character")]
    ControlCharacter(&'static str),
    #[error("proxy server refused the connection: {0}")]
    Refused(String),
    #[error("proxy server did not send a valid HTTP reply")]
    InvalidReply,
    #[error("proxy server sent a reply header longer than {MAX_REPLY_HEADER} bytes")]
    ReplyTooLong,
}

/// Sign-in details for the proxy server.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials").finish_non_exhaustive()
    }
}

/// Builds the CONNECT request for `host:port`.
///
/// # Errors
///
/// Fails if any value holds a control character, which could smuggle in extra headers.
pub fn request(
    host: &str,
    port: u16,
    credentials: Option<&Credentials>,
    headers: &BTreeMap<String, String>,
) -> Result<Vec<u8>, ConnectError> {
    reject_control_characters("target host", host)?;
    let authority = if host.parse::<Ipv6Addr>().is_ok() {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };

    let mut request = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
    if let Some(Credentials { username, password }) = credentials {
        let token = STANDARD.encode(format!("{username}:{password}"));
        request.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    for (name, value) in headers {
        reject_control_characters("header name", name)?;
        reject_control_characters("header value", value)?;
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    Ok(request.into_bytes())
}

/// Reads the server's reply from `received`.
///
/// Returns `None` while the header is incomplete. Once the tunnel is open, returns the bytes
/// that followed the header, which already belong to the tunnel.
///
/// # Errors
///
/// Fails if the server refused the request or did not answer with HTTP.
pub fn parse_reply(received: &[u8]) -> Result<Option<Vec<u8>>, ConnectError> {
    let Some(end) = received
        .windows(HEADER_END.len())
        .position(|window| window == HEADER_END)
    else {
        return if received.len() > MAX_REPLY_HEADER {
            Err(ConnectError::ReplyTooLong)
        } else {
            Ok(None)
        };
    };

    let header = std::str::from_utf8(&received[..end]).map_err(|_| ConnectError::InvalidReply)?;
    let status_line = header.lines().next().unwrap_or_default();
    let mut parts = status_line.splitn(3, ' ');
    let is_http = parts.next().is_some_and(|part| part.starts_with("HTTP/1."));
    let status: u16 = parts
        .next()
        .and_then(|part| part.parse().ok())
        .filter(|_| is_http)
        .ok_or(ConnectError::InvalidReply)?;

    if !(200..300).contains(&status) {
        let reason = parts.next().unwrap_or_default();
        return Err(ConnectError::Refused(
            format!("{status} {reason}").trim_end().to_owned(),
        ));
    }
    Ok(Some(received[end + HEADER_END.len()..].to_vec()))
}

fn reject_control_characters(what: &'static str, value: &str) -> Result<(), ConnectError> {
    if value.chars().any(char::is_control) {
        return Err(ConnectError::ControlCharacter(what));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request_text(host: &str, credentials: Option<&Credentials>) -> String {
        let bytes = request(host, 443, credentials, &BTreeMap::new()).unwrap();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn asks_for_the_target() {
        assert_eq!(
            request_text("example.com", None),
            "CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\n\r\n"
        );
    }

    #[test]
    fn brackets_ipv6_targets() {
        assert!(request_text("2001:db8::1", None).starts_with("CONNECT [2001:db8::1]:443 "));
    }

    #[test]
    fn signs_in_when_credentials_are_set() {
        let credentials = Credentials {
            username: "user".into(),
            password: "pass".into(),
        };
        assert!(
            request_text("example.com", Some(&credentials))
                .contains("Proxy-Authorization: Basic dXNlcjpwYXNz\r\n")
        );
    }

    #[test]
    fn refuses_values_that_would_add_headers() {
        let headers = BTreeMap::from([("X-Test".to_owned(), "a\r\nEvil: 1".to_owned())]);
        assert_eq!(
            request("example.com", 443, None, &headers),
            Err(ConnectError::ControlCharacter("header value"))
        );
        assert_eq!(
            request("a\r\nb", 443, None, &BTreeMap::new()),
            Err(ConnectError::ControlCharacter("target host"))
        );
    }

    #[test]
    fn waits_for_the_whole_header() {
        assert_eq!(parse_reply(b"HTTP/1.1 200 OK\r\nVia: x\r\n"), Ok(None));
    }

    #[test]
    fn keeps_bytes_that_follow_the_header() {
        assert_eq!(
            parse_reply(b"HTTP/1.1 200 Connection established\r\n\r\nSSH-2.0"),
            Ok(Some(b"SSH-2.0".to_vec()))
        );
    }

    #[test]
    fn reports_why_the_server_refused() {
        assert_eq!(
            parse_reply(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n"),
            Err(ConnectError::Refused(
                "407 Proxy Authentication Required".into()
            ))
        );
    }

    #[test]
    fn rejects_replies_that_are_not_http() {
        assert_eq!(
            parse_reply(b"SSH-2.0-OpenSSH_9.9\r\n\r\n"),
            Err(ConnectError::InvalidReply)
        );
        assert_eq!(
            parse_reply(&vec![b'a'; MAX_REPLY_HEADER + 1]),
            Err(ConnectError::ReplyTooLong)
        );
    }

    #[test]
    fn debug_output_hides_credentials() {
        let credentials = Credentials {
            username: "user".into(),
            password: "hunter2".into(),
        };
        assert!(!format!("{credentials:?}").contains("hunter2"));
    }
}
