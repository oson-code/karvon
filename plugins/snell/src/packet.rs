//! UDP packets on their way through a Snell connection, each with the address of its other end.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    time::Instant,
};

use crate::{
    frame::{FrameSize, MAX_PAYLOAD},
    request::{HostLengthError, push_host},
};

const FORWARD: u8 = 1;
/// Stands where the length of a host name would be, before an IP address.
const NO_HOST_NAME: u8 = 0;
const IPV4: u8 = 4;
const IPV6: u8 = 6;

/// UDP cannot carry more, with the longest address before it.
const MAX_JOINED: usize = 19 + u16::MAX as usize;

/// Wraps a packet for `host:port`, where `host` is a domain name or an IP address.
///
/// # Errors
///
/// Fails if `host` is empty or longer than 255 bytes.
pub fn encode(host: &str, port: u16, data: &[u8]) -> Result<Vec<u8>, HostLengthError> {
    let mut packet = Vec::with_capacity(data.len() + host.len() + 20);
    packet.push(FORWARD);
    match host.parse() {
        Ok(IpAddr::V4(ip)) => {
            packet.extend_from_slice(&[NO_HOST_NAME, IPV4]);
            packet.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            packet.extend_from_slice(&[NO_HOST_NAME, IPV6]);
            packet.extend_from_slice(&ip.octets());
        }
        Err(_) => push_host(&mut packet, host)?,
    }
    packet.extend_from_slice(&port.to_be_bytes());
    packet.extend_from_slice(data);
    Ok(packet)
}

/// A packet that came back, with its sender.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReceivedPacket<'a> {
    pub ip: IpAddr,
    pub port: u16,
    pub data: &'a [u8],
}

impl<'a> ReceivedPacket<'a> {
    /// Reads the packet a message holds, or returns `None` if it does not hold one.
    #[must_use]
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let (&kind, rest) = message.split_first()?;
        let (ip, rest) = match kind {
            IPV4 => {
                let (ip, rest) = rest.split_first_chunk::<4>()?;
                (Ipv4Addr::from(*ip).into(), rest)
            }
            IPV6 => {
                let (ip, rest) = rest.split_first_chunk::<16>()?;
                // The official server reports IPv4 senders this way too.
                (Ipv6Addr::from(*ip).to_canonical(), rest)
            }
            _ => return None,
        };
        let (port, data) = rest.split_first_chunk::<2>()?;
        Some(Self {
            ip,
            port: u16::from_be_bytes(*port),
            data,
        })
    }
}

/// Puts packets back together that the server cut into several frames.
///
/// The official server treats a packet like any other write: what is longer than its current frame
/// size continues in the next frame, without a sign. That size follows a known pattern, so a frame
/// that has exactly this size is taken to continue.
#[derive(Debug)]
pub struct PacketJoiner {
    server_size: FrameSize,
    /// The frame size of the packet that is arriving.
    size: usize,
    partial: Vec<u8>,
}

impl PacketJoiner {
    /// `server_size` tells the frame size of the server's next write.
    #[must_use]
    pub fn new(server_size: FrameSize) -> Self {
        Self {
            server_size,
            size: 0,
            partial: Vec::new(),
        }
    }

    /// Takes the next frame, which arrived at `now`, and hands complete packets to `deliver`.
    /// Frames that hold no packet are dropped, as lost packets would be.
    pub fn push(
        &mut self,
        frame: &[u8],
        now: Instant,
        deliver: &mut impl FnMut(ReceivedPacket<'_>),
    ) {
        let partial = std::mem::take(&mut self.partial);
        let started = ReceivedPacket::decode(&partial);
        // The same sender again means that the packet before had the size of a full frame by chance.
        let was_complete = started.is_some_and(|started| is_from(frame, started.ip, started.port));
        if let Some(started) = started.filter(|_| was_complete) {
            deliver(started);
        }

        let continues = !partial.is_empty() && !was_complete;
        let message = if continues {
            [&partial, frame].concat()
        } else {
            self.size = self.server_size.next(now);
            frame.to_vec()
        };
        let is_full = frame.len() == self.size || frame.len() == MAX_PAYLOAD;
        if is_full && message.len() <= MAX_JOINED {
            self.partial = message;
        } else if let Some(packet) = ReceivedPacket::decode(&message) {
            deliver(packet);
        }
    }
}

fn is_from(frame: &[u8], ip: IpAddr, port: u16) -> bool {
    ReceivedPacket::decode(frame).is_some_and(|packet| packet.ip == ip && packet.port == port)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const HEADER: &[u8] = b"\x04\x01\x02\x03\x04\x00\x35";

    #[test]
    fn wraps_packets_for_each_kind_of_address() {
        assert_eq!(
            encode("1.2.3.4", 53, b"abc").unwrap(),
            b"\x01\x00\x04\x01\x02\x03\x04\x00\x35abc"
        );
        assert_eq!(
            encode("::1", 53, b"abc").unwrap(),
            b"\x01\x00\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x01\x00\x35abc"
        );
        assert_eq!(
            encode("a.b", 53, b"abc").unwrap(),
            b"\x01\x03a.b\x00\x35abc"
        );
        assert_eq!(encode("", 1, b"x"), Err(HostLengthError(0)));
    }

    #[test]
    fn reads_packets_and_their_sender() {
        let sender: IpAddr = Ipv4Addr::new(1, 2, 3, 4).into();
        let v4 = [HEADER, b"abc"].concat();
        let expected = ReceivedPacket {
            ip: sender,
            port: 53,
            data: b"abc",
        };
        assert_eq!(ReceivedPacket::decode(&v4), Some(expected));

        let mapped = b"\x06\0\0\0\0\0\0\0\0\0\0\xff\xff\x01\x02\x03\x04\x00\x35";
        let empty = ReceivedPacket {
            data: b"",
            ..expected
        };
        assert_eq!(ReceivedPacket::decode(mapped), Some(empty));

        for whole in [HEADER, mapped] {
            for end in 0..whole.len() {
                assert_eq!(ReceivedPacket::decode(&whole[..end]), None, "cut at {end}");
            }
        }
        assert_eq!(ReceivedPacket::decode(&[9; 30]), None);
    }

    /// Cuts packets of these sizes as the official server does, and returns the sizes that arrive.
    fn join(size: &FrameSize, packets: &[(Duration, usize)]) -> Vec<usize> {
        let start = Instant::now();
        let mut server_size = size.clone();
        let mut joiner = PacketJoiner::new(size.clone());
        let mut sizes = Vec::new();
        for &(after, length) in packets {
            let now = start + after;
            let message = [HEADER, &vec![b'x'; length]].concat();
            for frame in message.chunks(server_size.next(now)) {
                joiner.push(frame, now, &mut |packet| {
                    assert!(packet.data.iter().all(|byte| *byte == b'x'));
                    sizes.push(packet.data.len());
                });
            }
        }
        sizes
    }

    #[test]
    fn joins_packets_the_server_has_cut() {
        let second = Duration::from_secs(1);
        let packets = [
            (second, 100),
            (second, 30_000),
            (second, 65_507),
            (second, 5),
            (second * 40, 1472),
            (second * 40, 30_000),
        ];
        let sizes = packets.map(|(_, length)| length);
        assert_eq!(join(&FrameSize::growing(300), &packets), sizes);
        assert_eq!(join(&FrameSize::Fixed, &packets), sizes);
    }

    #[test]
    fn a_packet_that_fills_its_frame_is_not_mixed_with_the_next() {
        let fills_the_first_frame = 1421 - 16 - 300 - HEADER.len();
        let packets = [
            (Duration::ZERO, fills_the_first_frame),
            (Duration::ZERO, 200),
            (Duration::ZERO, 100),
        ];
        assert_eq!(
            join(&FrameSize::growing(300), &packets),
            [fills_the_first_frame, 200, 100]
        );
    }

    #[test]
    fn limits_what_it_collects() {
        let mut joiner = PacketJoiner::new(FrameSize::Fixed);
        let frame = [b'x'; MAX_PAYLOAD];
        for _ in 0..100 {
            joiner.push(&frame, Instant::now(), &mut |_| {});
            assert!(joiner.partial.len() <= MAX_JOINED);
        }
    }
}
