//! The SOCKS5 messages inside a session: the request for a target, and UDP packets.
//!
//! There is no method negotiation, since the server already knows the user.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const VERSION: u8 = 5;
const CONNECT: u8 = 1;
const ASSOCIATE: u8 = 3;
const SUCCEEDED: u8 = 0;

const ADDRESS_IPV4: u8 = 1;
const ADDRESS_DOMAIN: u8 = 3;
const ADDRESS_IPV6: u8 = 4;

/// The bytes around a UDP packet in the stream.
const FRAME_START: u8 = 0;
const FRAME_END: u8 = 0xff;
const FRAME_HEADER_LEN: usize = 3;

/// The SOCKS exchange inside a session failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum SocksError {
    #[error("the host name is empty or longer than 255 bytes")]
    HostName,
    #[error("the packet is too large")]
    PacketTooLarge,
    #[error("the server could not reach the target: {0}")]
    Refused(Refusal),
    #[error("the server sent an invalid SOCKS message")]
    Malformed,
}

/// The server's reason for not opening a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Refusal(u8);

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let reason = match self.0 {
            1 => "general failure",
            2 => "not allowed by its rules",
            3 => "network unreachable",
            4 => "host unreachable",
            5 => "connection refused",
            6 => "timed out",
            7 => "command not supported",
            8 => "address type not supported",
            code => return write!(f, "error {code}"),
        };
        f.write_str(reason)
    }
}

/// Asks the server to connect to a target.
pub(crate) fn connect_request(host: &str, port: u16) -> Result<Vec<u8>, SocksError> {
    let mut request = vec![VERSION, CONNECT, 0];
    write_address(&mut request, host, port)?;
    Ok(request)
}

/// Asks the server to relay UDP packets. Each packet names its own target.
pub(crate) fn associate_request() -> Vec<u8> {
    let mut request = vec![VERSION, ASSOCIATE, 0, ADDRESS_IPV4];
    request.extend_from_slice(&[0; 6]);
    request
}

/// Collects the server's reply, which may arrive in pieces.
#[derive(Debug, Default)]
pub(crate) struct ReplyReader {
    received: Vec<u8>,
}

impl ReplyReader {
    /// Returns what followed the reply once it is complete, or `None` until then.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<Option<Vec<u8>>, SocksError> {
        self.received.extend_from_slice(bytes);
        match self.received[..] {
            [] => return Ok(None),
            [version, ..] if version != VERSION => return Err(SocksError::Malformed),
            [_, code, ..] if code != SUCCEEDED => {
                return Err(SocksError::Refused(Refusal(code)));
            }
            _ => {}
        }
        let Some(address) = self.received.get(3..) else {
            return Ok(None);
        };
        let Some((_, rest)) = read_address(address)? else {
            return Ok(None);
        };
        Ok(Some(rest.to_vec()))
    }
}

/// A UDP packet and its target or source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Datagram {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) data: Vec<u8>,
}

impl Datagram {
    /// Frames the packet for the stream.
    pub(crate) fn encode(&self) -> Result<Vec<u8>, SocksError> {
        let mut message = vec![0; 3];
        write_address(&mut message, &self.host, self.port)?;
        message.extend_from_slice(&self.data);
        let len = u16::try_from(message.len()).map_err(|_| SocksError::PacketTooLarge)?;

        let mut frame = Vec::with_capacity(message.len() + FRAME_HEADER_LEN + 1);
        frame.push(FRAME_START);
        frame.extend_from_slice(&len.to_be_bytes());
        frame.extend_from_slice(&message);
        frame.push(FRAME_END);
        Ok(frame)
    }

    fn decode(message: &[u8]) -> Result<Self, SocksError> {
        // Two reserved bytes, then the number of a fragment, which mieru never uses.
        let [_, _, 0, address @ ..] = message else {
            return Err(SocksError::Malformed);
        };
        let ((host, port), data) = read_address(address)?.ok_or(SocksError::Malformed)?;
        Ok(Self {
            host,
            port,
            data: data.to_vec(),
        })
    }
}

/// Finds the packets in the stream from the server.
#[derive(Debug, Default)]
pub(crate) struct DatagramReader {
    buffer: Vec<u8>,
    used: usize,
}

impl DatagramReader {
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.buffer.drain(..self.used);
        self.used = 0;
        self.buffer.extend_from_slice(bytes);
    }

    /// Returns the next packet, or `None` until more bytes arrive.
    pub(crate) fn next(&mut self) -> Result<Option<Datagram>, SocksError> {
        let rest = self.buffer.get(self.used..).unwrap_or_default();
        let [start, high, low, rest @ ..] = rest else {
            return Ok(None);
        };
        if *start != FRAME_START {
            return Err(SocksError::Malformed);
        }
        let len = usize::from(u16::from_be_bytes([*high, *low]));
        let Some((message, [end, ..])) = rest.split_at_checked(len) else {
            return Ok(None);
        };
        if *end != FRAME_END {
            return Err(SocksError::Malformed);
        }
        let datagram = Datagram::decode(message)?;
        self.used += FRAME_HEADER_LEN + len + 1;
        Ok(Some(datagram))
    }
}

fn write_address(out: &mut Vec<u8>, host: &str, port: u16) -> Result<(), SocksError> {
    match host.parse() {
        Ok(IpAddr::V4(ip)) => {
            out.push(ADDRESS_IPV4);
            out.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            out.push(ADDRESS_IPV6);
            out.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            let len = u8::try_from(host.len()).map_err(|_| SocksError::HostName)?;
            if len == 0 {
                return Err(SocksError::HostName);
            }
            out.extend_from_slice(&[ADDRESS_DOMAIN, len]);
            out.extend_from_slice(host.as_bytes());
        }
    }
    out.extend_from_slice(&port.to_be_bytes());
    Ok(())
}

type HostAndPort = (String, u16);

/// Returns the address at the start of `bytes` and what follows it, or `None` if it is cut off.
fn read_address(bytes: &[u8]) -> Result<Option<(HostAndPort, &[u8])>, SocksError> {
    let (kind, len, rest) = match bytes {
        [ADDRESS_IPV4, rest @ ..] => (ADDRESS_IPV4, 4, rest),
        [ADDRESS_IPV6, rest @ ..] => (ADDRESS_IPV6, 16, rest),
        [ADDRESS_DOMAIN, len, rest @ ..] => (ADDRESS_DOMAIN, usize::from(*len), rest),
        [] | [ADDRESS_DOMAIN] => return Ok(None),
        _ => return Err(SocksError::Malformed),
    };
    let Some((host, [high, low, rest @ ..])) = rest.split_at_checked(len) else {
        return Ok(None);
    };
    let host = match kind {
        ADDRESS_IPV4 => <[u8; 4]>::try_from(host).map(|ip| Ipv4Addr::from(ip).to_string()),
        ADDRESS_IPV6 => <[u8; 16]>::try_from(host).map(|ip| Ipv6Addr::from(ip).to_string()),
        _ => Ok(String::from_utf8_lossy(host).into_owned()),
    }
    .map_err(|_| SocksError::Malformed)?;
    let port = u16::from_be_bytes([*high, *low]);
    Ok(Some(((host, port), rest)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn datagram(host: &str, data: &[u8]) -> Datagram {
        Datagram {
            host: host.to_owned(),
            port: 53,
            data: data.to_vec(),
        }
    }

    #[test]
    fn requests_name_the_target() {
        assert_eq!(
            connect_request("a.example", 443).unwrap(),
            b"\x05\x01\x00\x03\x09a.example\x01\xbb"
        );
        assert_eq!(
            connect_request("1.2.3.4", 80).unwrap(),
            [5, 1, 0, 1, 1, 2, 3, 4, 0, 80]
        );
        let v6 = connect_request("::1", 80).unwrap();
        assert_eq!((v6[3], v6[19], v6.len()), (4, 1, 22));
        assert_eq!(associate_request(), [5, 3, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(connect_request("", 80), Err(SocksError::HostName));
        let long = "a".repeat(256);
        assert_eq!(connect_request(&long, 80), Err(SocksError::HostName));
        assert!(connect_request(&long[..255], 80).is_ok());
    }

    #[test]
    fn a_reply_may_be_split_anywhere() {
        let replies: [&[u8]; 3] = [
            &[5, 0, 0, 1, 0, 0, 0, 0, 0, 80, b'h', b'i'],
            &[5, 0, 0, 3, 1, b'a', 0, 80, b'h', b'i'],
            b"\x05\x00\x00\x04\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x01\x00\x50hi",
        ];
        for reply in replies {
            for cut in 0..reply.len() - 2 {
                let mut reader = ReplyReader::default();
                assert_eq!(reader.push(&reply[..cut]).unwrap(), None);
                assert_eq!(reader.push(&reply[cut..]).unwrap().unwrap(), b"hi");
            }
        }
    }

    #[test]
    fn a_refusal_says_why() {
        let error = ReplyReader::default().push(&[5, 5, 0]).unwrap_err();
        assert_eq!(
            error.to_string(),
            "the server could not reach the target: connection refused"
        );
        let error = ReplyReader::default().push(&[5, 99]).unwrap_err();
        assert!(error.to_string().ends_with("error 99"));
        for invalid in [&[4][..], &[5, 0, 0, 2], &[5, 0, 0, 0, 1]] {
            assert_eq!(
                ReplyReader::default().push(invalid),
                Err(SocksError::Malformed)
            );
        }
    }

    #[test]
    fn a_packet_is_framed_as_documented() {
        let frame = datagram("1.2.3.4", b"hi").encode().unwrap();
        assert_eq!(
            frame,
            [0, 0, 12, 0, 0, 0, 1, 1, 2, 3, 4, 0, 53, b'h', b'i', 0xff]
        );
    }

    #[test]
    fn packets_may_be_split_anywhere() {
        let packets = [
            datagram("1.2.3.4", b"first"),
            datagram("::1", b""),
            datagram("a.example", &[0xff; 300]),
        ];
        let stream: Vec<u8> = packets.iter().flat_map(|p| p.encode().unwrap()).collect();
        for cut in 0..=stream.len() {
            let mut reader = DatagramReader::default();
            let mut found = Vec::new();
            for part in [&stream[..cut], &stream[cut..]] {
                reader.push(part);
                while let Some(packet) = reader.next().unwrap() {
                    found.push(packet);
                }
            }
            assert_eq!(found, packets, "cut at {cut}");
        }
    }

    #[test]
    fn the_largest_packet_fits_and_a_larger_one_is_refused() {
        // 3 bytes, then 7 for the address.
        let largest = datagram("1.2.3.4", &vec![1; usize::from(u16::MAX) - 10]);
        let mut reader = DatagramReader::default();
        reader.push(&largest.encode().unwrap());
        assert_eq!(reader.next().unwrap().unwrap(), largest);
        let larger = datagram("1.2.3.4", &vec![1; usize::from(u16::MAX) - 9]);
        assert_eq!(larger.encode(), Err(SocksError::PacketTooLarge));
    }

    #[test]
    fn refuses_streams_that_are_not_packets() {
        for invalid in [
            &[1, 0, 0][..],
            // A wrong end, a fragment, no address, and a cut address.
            &[0, 0, 10, 0, 0, 0, 1, 1, 2, 3, 4, 0, 53, 0],
            &[0, 0, 10, 0, 0, 1, 1, 1, 2, 3, 4, 0, 53, 0xff],
            &[0, 0, 3, 0, 0, 0, 0xff],
            &[0, 0, 0, 0xff],
            &[0, 0, 5, 0, 0, 0, 1, 1, 0xff],
        ] {
            let mut reader = DatagramReader::default();
            reader.push(invalid);
            assert_eq!(reader.next(), Err(SocksError::Malformed), "{invalid:?}");
        }
    }
}
