//! Destinations in the form SOCKS5 and Shadowsocks use: type, host, port.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::error::{InvalidTargetError, OpenError};

const IPV4: u8 = 1;
const DOMAIN: u8 = 3;
const IPV6: u8 = 4;

/// A host name or IP address, with a port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
}

impl Target {
    /// Returns the target as it is written in a request.
    ///
    /// # Errors
    ///
    /// Fails if the host name does not fit the format.
    pub fn to_bytes(&self) -> Result<Vec<u8>, InvalidTargetError> {
        let mut bytes = Vec::with_capacity(self.host.len() + 4);
        match self.host.parse() {
            Ok(IpAddr::V4(ip)) => {
                bytes.push(IPV4);
                bytes.extend_from_slice(&ip.octets());
            }
            Ok(IpAddr::V6(ip)) => {
                bytes.push(IPV6);
                bytes.extend_from_slice(&ip.octets());
            }
            Err(_) => {
                let length = u8::try_from(self.host.len()).map_err(|_| InvalidTargetError)?;
                if length == 0 {
                    return Err(InvalidTargetError);
                }
                bytes.extend_from_slice(&[DOMAIN, length]);
                bytes.extend_from_slice(self.host.as_bytes());
            }
        }
        bytes.extend_from_slice(&self.port.to_be_bytes());
        Ok(bytes)
    }

    /// Reads the target that starts `bytes`; returns it with what follows it.
    ///
    /// # Errors
    ///
    /// Fails if `bytes` does not start with a whole address.
    pub fn split_from(bytes: &[u8]) -> Result<(Self, &[u8]), OpenError> {
        Self::read(bytes).ok_or(OpenError::InvalidAddress)
    }

    fn read(bytes: &[u8]) -> Option<(Self, &[u8])> {
        let (kind, rest) = bytes.split_first()?;
        let (host, rest) = match *kind {
            IPV4 => {
                let (ip, rest) = rest.split_first_chunk::<4>()?;
                (Ipv4Addr::from(*ip).to_string(), rest)
            }
            IPV6 => {
                let (ip, rest) = rest.split_first_chunk::<16>()?;
                (Ipv6Addr::from(*ip).to_string(), rest)
            }
            DOMAIN => {
                let (length, rest) = rest.split_first()?;
                let (name, rest) = rest.split_at_checked(usize::from(*length))?;
                (std::str::from_utf8(name).ok()?.to_owned(), rest)
            }
            _ => return None,
        };
        let (port, rest) = rest.split_first_chunk::<2>()?;
        let port = u16::from_be_bytes(*port);
        Some((Self { host, port }, rest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(host: &str) -> Target {
        Target {
            host: host.into(),
            port: 443,
        }
    }

    #[test]
    fn writes_each_kind_of_host() {
        assert_eq!(
            target("1.2.3.4").to_bytes().unwrap(),
            b"\x01\x01\x02\x03\x04\x01\xbb"
        );
        assert_eq!(
            target("a.example").to_bytes().unwrap(),
            b"\x03\x09a.example\x01\xbb"
        );
        assert_eq!(
            target("2001:db8::1").to_bytes().unwrap(),
            b"\x04\x20\x01\x0d\xb8\0\0\0\0\0\0\0\0\0\0\0\x01\x01\xbb"
        );
    }

    #[test]
    fn reads_back_what_it_writes() {
        for host in ["1.2.3.4", "2001:db8::1", "a.example", &"a".repeat(255)] {
            let mut bytes = target(host).to_bytes().unwrap();
            bytes.extend_from_slice(b"rest");
            assert_eq!(Target::split_from(&bytes), Ok((target(host), &b"rest"[..])));
        }
    }

    #[test]
    fn rejects_names_that_do_not_fit() {
        assert_eq!(target("").to_bytes(), Err(InvalidTargetError));
        assert_eq!(target(&"a".repeat(256)).to_bytes(), Err(InvalidTargetError));
    }

    #[test]
    fn rejects_incomplete_and_unknown_addresses() {
        for host in ["1.2.3.4", "2001:db8::1", "a.example"] {
            let bytes = target(host).to_bytes().unwrap();
            for cut in 0..bytes.len() {
                assert_eq!(
                    Target::split_from(&bytes[..cut]),
                    Err(OpenError::InvalidAddress)
                );
            }
        }
        assert!(Target::split_from(b"\x05\x01\x02\x03\x04\x01\xbb").is_err());
        assert!(Target::split_from(b"\x03\x01\xff\x01\xbb").is_err());
    }
}
