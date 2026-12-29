//! `http_simple` and `http_post`: start each direction with an HTTP header. The request's path
//! carries the first bytes of the stream; everything after the header is sent as it is.

use std::net::Ipv6Addr;

use karvon_plugin_kit::{Open, Seal};

use super::{Hosts, MAX_REPLY, Obfs, ObfsConnection, ObfsMethod, ObfsOpen, ObfsSettings};
use crate::error::{OpenError, SetupError};
use crate::random;

pub(super) const HTTP_SIMPLE: ObfsMethod = ObfsMethod {
    name: "http_simple",
    overhead: 0,
    new: |settings| Http::boxed(settings, "GET", String::new),
};

pub(super) const HTTP_POST: ObfsMethod = ObfsMethod {
    name: "http_post",
    overhead: 0,
    new: |settings| Http::boxed(settings, "POST", form_header),
};

const HEADER_END: &[u8] = b"\r\n\r\n";
// TODO(debt T-010): ShadowsocksR over http_* can wait for the client
//   What:      with cipher `none`, protocol `origin` and an `http_*` obfs, nothing is sent to an IPv4 target until the client has sent 6 bytes.
//   Why:       connections where the server speaks first, such as SSH or SMTP, hang with that combination.
//   Done when: the header is sent without waiting, or the reference server is shown to refuse that.
/// Servers refuse a request that carries less of the stream than this.
const MIN_DATA: usize = 13;
/// Bytes of the stream in the path, on top of the IV, before the random part.
const PATH_DATA: usize = 30;

/// Browsers from the time of the protocol, as the original client claims to be.
const USER_AGENTS: &[&str] = &[
    "Mozilla/5.0 (Windows NT 6.3; WOW64; rv:40.0) Gecko/20100101 Firefox/40.0",
    "Mozilla/5.0 (Windows NT 6.3; WOW64; rv:40.0) Gecko/20100101 Firefox/44.0",
    "Mozilla/5.0 (Windows NT 6.1) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/41.0.2228.0 Safari/537.36",
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/535.11 (KHTML, like Gecko) Ubuntu/11.10 Chromium/27.0.1453.93 Chrome/27.0.1453.93 Safari/537.36",
    "Mozilla/5.0 (X11; Ubuntu; Linux x86_64; rv:35.0) Gecko/20100101 Firefox/35.0",
    "Mozilla/5.0 (Windows NT 6.3; Trident/7.0; rv:11.0) like Gecko",
    "Mozilla/5.0 (Linux; Android 4.4; Nexus 5 Build/BuildID) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/30.0.0.0 Mobile Safari/537.36",
    "Mozilla/5.0 (iPad; CPU OS 5_0 like Mac OS X) AppleWebKit/534.46 (KHTML, like Gecko) Version/5.1 Mobile/9A334 Safari/7534.48.3",
];

struct Http {
    verb: &'static str,
    /// Returns the header that belongs to the verb.
    verb_header: fn() -> String,
    hosts: Hosts,
    port: u16,
    /// Headers from the user that take the place of ours.
    own_headers: Option<String>,
    path_data: usize,
}

impl Http {
    /// `obfs-param` is a list of hosts, which `#` and the user's own headers may follow.
    fn boxed(
        settings: &ObfsSettings,
        verb: &'static str,
        verb_header: fn() -> String,
    ) -> Result<Box<dyn Obfs>, SetupError> {
        let (hosts, own_headers) = match settings.param.split_once('#') {
            Some((hosts, headers)) => (hosts, Some(headers)),
            None => (settings.param, None),
        };
        let own_headers = own_headers
            .filter(|headers| !headers.is_empty())
            .map(|headers| headers.replace("\\n", "\n").replace('\n', "\r\n"));
        Ok(Box::new(Self {
            verb,
            verb_header,
            hosts: Hosts::new(if settings.param.is_empty() {
                settings.host
            } else {
                hosts
            })?,
            port: settings.port,
            own_headers,
            path_data: settings.iv_len + PATH_DATA,
        }))
    }

    /// Everything after the request line, up to where the stream goes on.
    fn headers(&self) -> String {
        let host = self.hosts.pick();
        let host = match host.parse::<Ipv6Addr>() {
            Ok(_) => format!("[{host}]"),
            Err(_) => host.to_owned(),
        };
        let port = match self.port {
            80 => String::new(),
            port => format!(":{port}"),
        };
        let others = self
            .own_headers
            .as_ref()
            .map_or_else(|| self.browser_headers(), |own| format!("{own}\r\n"));
        format!("Host: {host}{port}\r\n{others}\r\n")
    }

    fn browser_headers(&self) -> String {
        let user_agent = random::pick(USER_AGENTS).copied().unwrap_or_default();
        let verb_header = (self.verb_header)();
        format!(
            "User-Agent: {user_agent}\r\n\
             Accept: text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8\r\n\
             Accept-Language: en-US,en;q=0.8\r\n\
             Accept-Encoding: gzip, deflate\r\n\
             {verb_header}\
             DNT: 1\r\n\
             Connection: keep-alive\r\n"
        )
    }
}

fn form_header() -> String {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let boundary: String = (0..32)
        .filter_map(|_| random::pick(LETTERS))
        .map(|letter| char::from(*letter))
        .collect();
    format!("Content-Type: multipart/form-data; boundary={boundary}\r\n")
}

impl Obfs for Http {
    fn connect(&self) -> ObfsConnection {
        ObfsConnection {
            hello: Vec::new(),
            answer: None,
            seal: Box::new(Request {
                parts: Some(RequestParts {
                    verb: self.verb,
                    headers: self.headers(),
                    path_data: self.path_data,
                }),
                held: Vec::new(),
            }),
            open: Box::new(Reply::Header(Vec::new())),
        }
    }
}

struct RequestParts {
    verb: &'static str,
    headers: String,
    path_data: usize,
}

impl RequestParts {
    /// Writes the request that carries `data`.
    fn append(self, data: &[u8], wire: &mut Vec<u8>) {
        /// How much the amount of data in the path varies.
        const SPREAD: usize = 64;
        let in_path = if data.len() > self.path_data + SPREAD {
            self.path_data + random::below(SPREAD as u16 + 1)
        } else {
            data.len()
        };
        let (path, rest) = data.split_at(in_path);
        let path: String = path.iter().map(|byte| format!("%{byte:02x}")).collect();
        let Self { verb, headers, .. } = self;
        wire.extend_from_slice(format!("{verb} /{path} HTTP/1.1\r\n{headers}").as_bytes());
        wire.extend_from_slice(rest);
    }
}

/// The client's direction.
struct Request {
    /// What the header is made of, until it is sent.
    parts: Option<RequestParts>,
    /// The start of the stream, while it is too short for the server to accept.
    held: Vec<u8>,
}

impl Seal for Request {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        if self.parts.is_none() {
            wire.extend_from_slice(plain);
            return;
        }
        self.held.extend_from_slice(plain);
        if self.held.len() >= MIN_DATA {
            self.finish(wire);
        }
    }

    fn finish(&mut self, wire: &mut Vec<u8>) {
        let held = std::mem::take(&mut self.held);
        if !held.is_empty()
            && let Some(parts) = self.parts.take()
        {
            parts.append(&held, wire);
        }
    }
}

/// The server's direction.
enum Reply {
    /// What has arrived of the header.
    Header(Vec<u8>),
    Data,
}

impl Open for Reply {
    type Error = OpenError;

    fn open(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<(), OpenError> {
        const START: &[u8] = b"HTTP/";
        let Self::Header(received) = self else {
            plain.extend_from_slice(wire);
            return Ok(());
        };
        received.extend_from_slice(wire);
        if received.iter().zip(START).any(|(got, want)| got != want) {
            return Err(OpenError::UnexpectedReply);
        }
        let end = received
            .windows(HEADER_END.len())
            .position(|window| window == HEADER_END);
        match end {
            Some(end) => {
                plain.extend_from_slice(&received[end + HEADER_END.len()..]);
                *self = Self::Data;
                Ok(())
            }
            None if received.len() > MAX_REPLY => Err(OpenError::ReplyTooLong(MAX_REPLY)),
            None => Ok(()),
        }
    }
}

impl ObfsOpen for Reply {
    fn has_replied(&self) -> bool {
        matches!(self, Self::Data)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::settings;
    use super::*;
    use crate::frames::testing::assert_opens;

    fn request(method: &ObfsMethod, settings: &ObfsSettings, data: &[u8]) -> String {
        let mut connection = method.create(settings).unwrap().connect();
        let mut wire = Vec::new();
        connection.seal.seal(data, &mut wire);
        String::from_utf8(wire).unwrap()
    }

    fn header<'a>(request: &'a str, name: &str) -> Option<&'a str> {
        request
            .split("\r\n")
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
    }

    #[test]
    fn puts_a_short_start_into_the_path() {
        let request = request(&HTTP_SIMPLE, &settings(""), b"0123456789abc");
        assert!(
            request.starts_with("GET /%30%31%32%33%34%35%36%37%38%39%61%62%63 HTTP/1.1\r\n"),
            "{request}"
        );
        assert_eq!(header(&request, "Host"), Some("proxy.example:8388"));
        assert!(request.ends_with("Connection: keep-alive\r\n\r\n"));
        assert_eq!(header(&request, "Content-Type"), None);
    }

    #[test]
    fn sends_the_rest_after_the_header() {
        let data = "x".repeat(1000);
        for _ in 0..200 {
            let request = request(&HTTP_POST, &settings(""), data.as_bytes());
            let (head, rest) = request.split_once("\r\n\r\n").unwrap();
            assert!(head.starts_with("POST /%78%78"));
            let in_path = head.matches("%78").count();
            assert!((46..=110).contains(&in_path), "{in_path}");
            assert_eq!(in_path + rest.len(), 1000);
            let form = header(head, "Content-Type").unwrap();
            assert_eq!(form.len(), "multipart/form-data; boundary=".len() + 32);
        }
    }

    #[test]
    fn claims_to_go_to_the_hosts_from_the_options() {
        for _ in 0..50 {
            let request = request(&HTTP_SIMPLE, &settings("a.example,b.example"), &[0; 20]);
            let host = header(&request, "Host").unwrap();
            assert!(["a.example:8388", "b.example:8388"].contains(&host));
        }
        let on_port_80 = ObfsSettings {
            port: 80,
            host: "2001:db8::1",
            ..settings("")
        };
        let request = request(&HTTP_SIMPLE, &on_port_80, &[0; 20]);
        assert_eq!(header(&request, "Host"), Some("[2001:db8::1]"));
    }

    #[test]
    fn uses_the_headers_from_the_options() {
        for param in [
            "a.example#X-One: 1\nX-Two: 2",
            "a.example#X-One: 1\\nX-Two: 2",
        ] {
            let request = request(&HTTP_POST, &settings(param), &[0; 20]);
            let (_, headers) = request.split_once("HTTP/1.1\r\n").unwrap();
            assert_eq!(
                headers,
                "Host: a.example:8388\r\nX-One: 1\r\nX-Two: 2\r\n\r\n"
            );
        }
    }

    #[test]
    fn holds_back_a_start_the_server_would_refuse() {
        let mut seal = HTTP_SIMPLE.create(&settings("")).unwrap().connect().seal;
        let mut wire = Vec::new();
        seal.seal(b"0123456", &mut wire);
        assert!(wire.is_empty());
        seal.seal(b"789abc", &mut wire);
        assert!(wire.starts_with(b"GET /%30%31"));
        wire.clear();
        seal.seal(b"more", &mut wire);
        assert_eq!(wire, b"more");
        seal.finish(&mut wire);
        assert_eq!(wire, b"more");
    }

    #[test]
    fn sends_what_it_held_back_when_the_client_finishes() {
        let mut seal = HTTP_SIMPLE.create(&settings("")).unwrap().connect().seal;
        let mut wire = Vec::new();
        seal.seal(b"0123456", &mut wire);
        seal.finish(&mut wire);
        assert!(wire.starts_with(b"GET /%30%31%32%33%34%35%36 HTTP/1.1\r\n"));
    }

    #[test]
    fn removes_the_reply_header_wherever_it_is_cut() {
        let wire = b"HTTP/1.1 200 OK\r\nServer: nginx\r\n\r\ndata\r\n\r\nmore";
        assert_opens(|| Reply::Header(Vec::new()), wire, b"data\r\n\r\nmore");
    }

    #[test]
    fn rejects_replies_that_are_not_http_or_do_not_end() {
        let open = |wire: &[u8]| Reply::Header(Vec::new()).open(wire, &mut Vec::new());
        assert_eq!(open(&[b'E'; 2048]), Err(OpenError::UnexpectedReply));
        assert_eq!(open(b"H"), Ok(()));
        let endless = [&b"HTTP/1.1 200 OK\r\nX: "[..], &[b'a'; MAX_REPLY]].concat();
        assert_eq!(open(&endless), Err(OpenError::ReplyTooLong(MAX_REPLY)));
    }
}
