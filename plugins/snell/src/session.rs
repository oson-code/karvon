//! The two directions of one connection: disguise, frames and messages stacked together.

use std::time::Instant;

use karvon_plugin_kit::{Open, Seal};
use thiserror::Error;

use crate::{
    cipher::{Psk, SetupError, Version},
    frame::{FrameError, FrameReader, FrameWriter, TooLong},
    obfs::{Obfs, ObfsError, ObfsReader, ObfsWriter},
    packet::{PacketJoiner, ReceivedPacket},
    request::{Reply, ReplyError},
};

/// Why the server's data cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SessionError {
    #[error(transparent)]
    Obfs(#[from] ObfsError),
    #[error(transparent)]
    Frame(#[from] FrameError),
    #[error(transparent)]
    Reply(#[from] ReplyError),
}

/// Prepares both directions of a new connection.
///
/// # Errors
///
/// Fails if the system cannot provide random numbers or memory.
pub fn start(version: Version, psk: &Psk, obfs: &Obfs) -> Result<(Writer, Reader), SetupError> {
    let (obfs_writer, obfs_reader) = obfs.start()?;
    let writer = Writer {
        frames: FrameWriter::new(version, psk)?,
        obfs: obfs_writer,
        framed: Vec::new(),
    };
    let reader = Reader {
        obfs: obfs_reader,
        frames: FrameReader::new(version, psk.clone()),
        reply: Reply::default(),
        unwrapped: Vec::new(),
    };
    Ok((writer, reader))
}

/// What the client sends.
#[derive(Debug)]
pub struct Writer {
    frames: FrameWriter,
    obfs: ObfsWriter,
    /// Frames on their way into the disguise. Kept to reuse its memory.
    framed: Vec<u8>,
}

impl Writer {
    /// Appends `packet` to `wire` so that the server sees where it ends.
    ///
    /// # Errors
    ///
    /// Fails if `packet` is too long for the protocol.
    pub fn seal_packet(&mut self, packet: &[u8], wire: &mut Vec<u8>) -> Result<(), TooLong> {
        self.framed.clear();
        self.frames.write_packet(packet, &mut self.framed)?;
        self.obfs.seal(&self.framed, wire);
        Ok(())
    }
}

impl Seal for Writer {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        self.framed.clear();
        self.frames.write(plain, &mut self.framed);
        self.obfs.seal(&self.framed, wire);
    }

    fn finish(&mut self, wire: &mut Vec<u8>) {
        self.framed.clear();
        self.frames.finish(&mut self.framed);
        self.obfs.seal(&self.framed, wire);
    }
}

/// What the server sends.
#[derive(Debug)]
pub struct Reader {
    obfs: ObfsReader,
    frames: FrameReader,
    reply: Reply,
    /// Frames that have left the disguise. Kept to reuse its memory.
    unwrapped: Vec<u8>,
}

impl Reader {
    /// Whether the server has accepted the request.
    #[must_use]
    pub fn is_accepted(&self) -> bool {
        self.reply.is_accepted()
    }

    /// Takes the next bytes from the server, cut at any point, and hands the content of each frame
    /// that is complete to `deliver`.
    ///
    /// # Errors
    ///
    /// Fails if the server refused the request or the data is not valid.
    pub fn read(
        &mut self,
        wire: &[u8],
        mut deliver: impl FnMut(&[u8]),
    ) -> Result<(), SessionError> {
        self.unwrapped.clear();
        self.obfs.open(wire, &mut self.unwrapped)?;
        self.frames.push(&self.unwrapped);
        while let Some(frame) = self.frames.next_frame()? {
            let content = self.reply.strip(frame)?;
            // An empty frame ends the request. The server closes the connection then.
            if !content.is_empty() {
                deliver(content);
            }
        }
        Ok(())
    }
}

impl Open for Reader {
    type Error = SessionError;

    fn open(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<(), SessionError> {
        self.read(wire, |content| plain.extend_from_slice(content))
    }
}

/// What the server sends once it has accepted a request for UDP.
#[derive(Debug)]
pub struct PacketReader {
    reader: Reader,
    joiner: PacketJoiner,
}

impl From<Reader> for PacketReader {
    /// `reader` must have read the server's reply, and nothing after it.
    fn from(reader: Reader) -> Self {
        let mut size = reader.frames.server_frame_size();
        size.next(Instant::now()); // The reply was the server's first write.
        Self {
            reader,
            joiner: PacketJoiner::new(size),
        }
    }
}

impl PacketReader {
    /// Takes the next bytes from the server, cut at any point, and hands each packet that is
    /// complete to `deliver`.
    ///
    /// # Errors
    ///
    /// Fails if the data is not valid.
    pub fn read(
        &mut self,
        wire: &[u8],
        mut deliver: impl FnMut(ReceivedPacket<'_>),
    ) -> Result<(), SessionError> {
        let now = Instant::now();
        self.reader
            .read(wire, |frame| self.joiner.push(frame, now, &mut deliver))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::obfs::HostName;

    fn psk() -> Psk {
        Psk::new("secret")
    }

    fn host() -> HostName {
        HostName::try_from("bing.com".to_owned()).unwrap()
    }

    /// The server's bytes for these writes, in the disguise that `obfs` expects.
    fn server_wire(version: Version, obfs: &Obfs, writes: &[&[u8]]) -> Vec<u8> {
        let mut frames = FrameWriter::new(version, &psk()).unwrap();
        let mut framed = Vec::new();
        for data in writes {
            frames.write(data, &mut framed);
        }
        let start = match obfs {
            Obfs::None => Vec::new(),
            Obfs::Http { .. } => b"HTTP/1.1 101 Switching Protocols\r\n\r\n".to_vec(),
            Obfs::Tls { .. } => {
                let length = u16::try_from(framed.len()).unwrap().to_be_bytes();
                let hello = [&b"\x16\x03\x01\x00\x5b"[..], &[2; 91]].concat();
                let rest = [&b"\x14\x03\x03\x00\x01\x01\x16\x03\x03"[..], &length].concat();
                [hello, rest].concat()
            }
        };
        [start, framed].concat()
    }

    #[test]
    fn reads_the_answer_behind_every_disguise_cut_at_every_byte() {
        let http = Obfs::Http {
            host: host(),
            port: 1,
        };
        for obfs in [Obfs::None, http, Obfs::Tls { host: host() }] {
            for version in [Version::V1, Version::V2, Version::V3, Version::V4] {
                let wire = server_wire(version, &obfs, &[b"\x00hel", b"lo"]);
                for cut in 0..=wire.len() {
                    let (_, mut reader) = start(version, &psk(), &obfs).unwrap();
                    let mut plain = Vec::new();
                    reader.open(&wire[..cut], &mut plain).unwrap();
                    reader.open(&wire[cut..], &mut plain).unwrap();
                    assert_eq!(plain, b"hello", "{obfs:?} {version:?} cut at {cut}");
                    assert!(reader.is_accepted());
                }
            }
        }
    }

    #[test]
    fn reports_a_refused_request() {
        let wire = server_wire(Version::V4, &Obfs::None, &[b"\x02\x06\x07refused"]);
        let (_, mut reader) = start(Version::V4, &psk(), &Obfs::None).unwrap();
        let error = reader.open(&wire, &mut Vec::new()).unwrap_err();
        assert_eq!(
            error.to_string(),
            "the server could not reach the target: refused (code 6)"
        );
        assert!(!reader.is_accepted());
    }

    #[test]
    fn reads_packets_after_the_reply() {
        let packet = [&b"\x04\x01\x02\x03\x04\x00\x35"[..], &[b'x'; 3000]].concat();
        let mut frames = FrameWriter::new(Version::V4, &psk()).unwrap();
        let mut reply = Vec::new();
        frames.write(b"\x00", &mut reply);
        let mut wire = Vec::new();
        frames.write(&packet, &mut wire); // Longer than one frame at this point.

        let (_, mut reader) = start(Version::V4, &psk(), &Obfs::None).unwrap();
        reader.read(&reply, |_| panic!("no packet yet")).unwrap();
        let mut packets = Vec::new();
        PacketReader::from(reader)
            .read(&wire, |packet| {
                packets.push((packet.port, packet.data.len()))
            })
            .unwrap();
        assert_eq!(packets, [(53, 3000)]);
    }

    #[test]
    fn an_empty_write_sends_nothing() {
        let (mut writer, _) = start(Version::V4, &psk(), &Obfs::None).unwrap();
        let mut wire = Vec::new();
        writer.seal(b"", &mut wire);
        assert!(wire.is_empty());
    }
}
