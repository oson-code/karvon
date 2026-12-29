//! What client and server say to each other before the traffic: a request and its reply.

use thiserror::Error;

/// Every Snell version puts a 1 here.
const REQUEST_VERSION: u8 = 1;
/// One target per connection. Command 5 would let the connection be used again.
const COMMAND_CONNECT: u8 = 1;
const COMMAND_UDP: u8 = 6;
/// An ID for telling clients apart, which no server before version 6 looks at.
const NO_CLIENT_ID: u8 = 0;

/// Asks for a connection that carries UDP packets.
pub const UDP_REQUEST: [u8; 3] = [REQUEST_VERSION, COMMAND_UDP, NO_CLIENT_ID];

const REPLY_ACCEPTED: u8 = 0;
const REPLY_ERROR: u8 = 2;

/// A target the request format cannot hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("Snell needs a target host of 1 to 255 bytes, not {0}")]
pub struct HostLengthError(pub(crate) usize);

/// Asks the server to connect to `host:port`.
///
/// # Errors
///
/// Fails if `host` is empty or longer than 255 bytes.
pub fn connect(host: &str, port: u16) -> Result<Vec<u8>, HostLengthError> {
    let mut request = vec![REQUEST_VERSION, COMMAND_CONNECT, NO_CLIENT_ID];
    push_host(&mut request, host)?;
    request.extend_from_slice(&port.to_be_bytes());
    Ok(request)
}

/// Why the server did not open the tunnel.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReplyError {
    #[error("the server could not reach the target: {message} (code {code})")]
    Refused { code: u8, message: String },
    #[error("the server answered with {0}, which is not a Snell reply")]
    Unknown(u8),
}

/// Takes the server's reply off the start of its data.
#[derive(Debug, Default)]
pub struct Reply {
    accepted: bool,
    /// An error reply whose end has not arrived yet.
    partial: Vec<u8>,
}

impl Reply {
    /// Whether the server has opened the tunnel.
    #[must_use]
    pub fn is_accepted(&self) -> bool {
        self.accepted
    }

    /// Returns the part of `data` that belongs to the tunnel.
    ///
    /// # Errors
    ///
    /// Fails if the server refused the request.
    pub fn strip<'a>(&mut self, data: &'a [u8]) -> Result<&'a [u8], ReplyError> {
        if self.accepted {
            return Ok(data);
        }
        self.partial.extend_from_slice(data);
        match self.partial.as_slice() {
            [] => Ok(&[]),
            // The first byte decides, so everything collected came with this call.
            [REPLY_ACCEPTED, ..] => {
                self.accepted = true;
                self.partial = Vec::new();
                Ok(data.get(1..).unwrap_or_default())
            }
            [REPLY_ERROR, code, length, message @ ..] => {
                match message.get(..usize::from(*length)) {
                    Some(message) => Err(ReplyError::Refused {
                        code: *code,
                        message: printable(message),
                    }),
                    None => Ok(&[]),
                }
            }
            [REPLY_ERROR, ..] => Ok(&[]),
            [other, ..] => Err(ReplyError::Unknown(*other)),
        }
    }
}

/// Appends a host name with its length before it.
pub(crate) fn push_host(message: &mut Vec<u8>, host: &str) -> Result<(), HostLengthError> {
    let length = u8::try_from(host.len())
        .ok()
        .filter(|length| *length > 0)
        .ok_or(HostLengthError(host.len()))?;
    message.push(length);
    message.extend_from_slice(host.as_bytes());
    Ok(())
}

/// The server's words end up in the log, where control characters could forge lines.
fn printable(text: &[u8]) -> String {
    String::from_utf8_lossy(text)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_for_the_target() {
        assert_eq!(
            connect("ab.c", 853).unwrap(),
            b"\x01\x01\x00\x04ab.c\x03\x55"
        );
        assert_eq!(
            connect("2001:db8::53", 853).unwrap(),
            b"\x01\x01\x00\x0c2001:db8::53\x03\x55"
        );
    }

    #[test]
    fn refuses_hosts_that_do_not_fit() {
        assert!(connect(&"n".repeat(255), 1).is_ok());
        assert_eq!(connect(&"n".repeat(256), 1), Err(HostLengthError(256)));
        assert_eq!(connect("", 1), Err(HostLengthError(0)));
    }

    #[test]
    fn keeps_data_that_follows_the_reply() {
        let mut reply = Reply::default();
        assert_eq!(reply.strip(b""), Ok(&b""[..]));
        assert!(!reply.is_accepted());
        assert_eq!(reply.strip(b"\x00SSH"), Ok(&b"SSH"[..]));
        assert!(reply.is_accepted());
        assert_eq!(reply.strip(b"\x02data"), Ok(&b"\x02data"[..]));
    }

    #[test]
    fn reports_why_the_server_refused() {
        let whole = b"\x02\x65\x0aRemote\nEOF";
        let mut reply = Reply::default();
        for byte in &whole[..whole.len() - 1] {
            assert_eq!(reply.strip(&[*byte]), Ok(&b""[..]));
        }
        assert_eq!(
            reply.strip(b"F"),
            Err(ReplyError::Refused {
                code: 0x65,
                message: "Remote EOF".into()
            })
        );
        assert_eq!(Reply::default().strip(b"\x07"), Err(ReplyError::Unknown(7)));
    }
}
