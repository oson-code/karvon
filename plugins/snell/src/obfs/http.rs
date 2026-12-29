//! The HTTP disguise: the first bytes are the body of a WebSocket upgrade request, and the first
//! answer follows the header that accepts it. Everything after that is sent as it is.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use karvon_plugin_kit::{Open, Seal};

use super::ObfsError;
use crate::cipher::{SetupError, random};

/// Longest reply header we accept, so a broken server cannot exhaust memory.
const MAX_HEADER: usize = 16 * 1024;
const HEADER_END: &[u8] = b"\r\n\r\n";
const DEFAULT_PORT: u16 = 80;

#[derive(Debug)]
pub struct HttpWriter {
    /// Taken when it is sent. `Content-Length` and the empty line are still missing.
    header: Option<String>,
}

impl HttpWriter {
    pub fn new(host: &str, port: u16) -> Result<Self, SetupError> {
        let authority = if port == DEFAULT_PORT {
            host.to_owned()
        } else {
            format!("{host}:{port}")
        };
        // The same versions of curl as simple-obfs claims to be.
        let [minor, patch] = random()?.map(u32::from);
        let (minor, patch) = (minor % 51, patch % 2);
        let key = STANDARD.encode(random::<16>()?);
        Ok(Self {
            header: Some(format!(
                "GET / HTTP/1.1\r\n\
                 Host: {authority}\r\n\
                 User-Agent: curl/7.{minor}.{patch}\r\n\
                 Upgrade: websocket\r\n\
                 Connection: Upgrade\r\n\
                 Sec-WebSocket-Key: {key}\r\n"
            )),
        })
    }
}

impl Seal for HttpWriter {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        if plain.is_empty() {
            return;
        }
        if let Some(header) = self.header.take() {
            let length = plain.len();
            wire.extend_from_slice(header.as_bytes());
            wire.extend_from_slice(format!("Content-Length: {length}\r\n\r\n").as_bytes());
        }
        wire.extend_from_slice(plain);
    }
}

#[derive(Debug, Default)]
pub struct HttpReader {
    /// The start of a header whose end has not arrived yet.
    partial: Vec<u8>,
    is_open: bool,
}

impl Open for HttpReader {
    type Error = ObfsError;

    fn open(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<(), ObfsError> {
        if self.is_open {
            plain.extend_from_slice(wire);
            return Ok(());
        }
        self.partial.extend_from_slice(wire);
        let Some(end) = self
            .partial
            .windows(HEADER_END.len())
            .position(|window| window == HEADER_END)
        else {
            return if self.partial.len() > MAX_HEADER {
                Err(ObfsError::HeaderTooLong)
            } else {
                Ok(())
            };
        };
        let (header, rest) = self.partial.split_at(end + HEADER_END.len());
        check_upgraded(header)?;
        plain.extend_from_slice(rest);
        self.partial = Vec::new();
        self.is_open = true;
        Ok(())
    }
}

fn check_upgraded(header: &[u8]) -> Result<(), ObfsError> {
    let header = String::from_utf8_lossy(header);
    let status_line = header.lines().next().unwrap_or_default();
    let mut parts = status_line.split(' ');
    let is_http = parts.next().is_some_and(|part| part.starts_with("HTTP/1."));
    if is_http && parts.next() == Some("101") {
        return Ok(());
    }
    // Enough to recognise a web server's answer, without filling the log.
    let shown = status_line.chars().filter(|c| !c.is_control()).take(80);
    Err(ObfsError::NotUpgraded(shown.collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: &[u8] = b"HTTP/1.1 101 Switching Protocols\r\nServer: nginx\r\n\r\ndata";

    #[test]
    fn puts_the_first_bytes_into_an_upgrade_request() {
        let mut writer = HttpWriter::new("bing.com", 8443).unwrap();
        let mut wire = Vec::new();
        writer.seal(b"", &mut wire);
        assert!(wire.is_empty());
        writer.seal(b"first", &mut wire);
        writer.seal(b"second", &mut wire);

        let text = String::from_utf8(wire).unwrap();
        assert!(text.starts_with("GET / HTTP/1.1\r\nHost: bing.com:8443\r\nUser-Agent: curl/7."));
        assert!(text.contains("\r\nUpgrade: websocket\r\n"));
        assert!(text.ends_with("\r\nContent-Length: 5\r\n\r\nfirstsecond"));
    }

    #[test]
    fn leaves_out_the_default_port() {
        let mut wire = Vec::new();
        HttpWriter::new("bing.com", 80)
            .unwrap()
            .seal(b"x", &mut wire);
        assert!(
            String::from_utf8(wire)
                .unwrap()
                .contains("Host: bing.com\r\n")
        );
    }

    #[test]
    fn reads_the_answer_cut_at_every_byte() {
        for cut in 0..=REPLY.len() {
            let mut reader = HttpReader::default();
            let mut plain = Vec::new();
            for part in [&REPLY[..cut], &REPLY[cut..], b" and more"] {
                reader.open(part, &mut plain).unwrap();
            }
            assert_eq!(plain, b"data and more", "cut at {cut}");
        }
    }

    #[test]
    fn refuses_other_answers() {
        let mut plain = Vec::new();
        let refused = b"HTTP/1.1 400 Bad Request\r\n\r\n<html>";
        assert_eq!(
            HttpReader::default().open(refused, &mut plain),
            Err(ObfsError::NotUpgraded("HTTP/1.1 400 Bad Request".into()))
        );
        assert_eq!(
            HttpReader::default().open(&[b'a'; MAX_HEADER + 1], &mut plain),
            Err(ObfsError::HeaderTooLong)
        );
        assert!(plain.is_empty());
    }
}
