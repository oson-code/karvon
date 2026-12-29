//! Runs a session against a small model of the server over a simulated network.

use std::collections::BTreeMap;

use super::*;
use crate::account::KEY_LEN;
use crate::pattern::TrafficPattern;
use crate::segment::{Segment, Transport};

const ID: u32 = 77;
const MINUTE: u32 = 29_000_000;

const fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn cipher() -> Cipher {
    Cipher::new(&[3; KEY_LEN])
}

fn sealer() -> Sealer {
    let pattern = TrafficPattern::decode("CAE=").unwrap();
    Sealer::new(Transport::Udp, cipher(), "user", &pattern).unwrap()
}

fn session(request: &[u8]) -> PacketSession {
    PacketSession::new(ID, sealer(), cipher(), request)
}

fn open(packet: &[u8]) -> Segment {
    open_packet(&cipher(), &mut packet.to_vec()).unwrap()
}

fn send_all(session: &mut PacketSession, now: Duration) -> Vec<Segment> {
    std::iter::from_fn(|| session.next_packet(now, MINUTE).unwrap())
        .map(|packet| open(&packet))
        .collect()
}

fn kinds(segments: &[Segment]) -> Vec<Kind> {
    segments.iter().map(|s| s.header.kind).collect()
}

fn read_all(session: &mut PacketSession) -> Vec<u8> {
    std::iter::from_fn(|| session.read()).flatten().collect()
}

/// Delivers a segment from the server.
fn deliver(session: &mut PacketSession, header: Header, payload: &[u8], now: Duration) {
    let mut packet = sealer().seal(header, payload, MINUTE).unwrap();
    session.receive(&mut packet, now);
}

fn from_server(kind: Kind, sequence: u32, expected: u32) -> Header {
    Header {
        expected,
        window: RECEIVE_WINDOW,
        ..Header::new(kind, ID, sequence)
    }
}

/// Returns a session whose request the server has answered.
fn open_session(now: Duration) -> PacketSession {
    let mut session = session(b"request");
    send_all(&mut session, now);
    deliver(
        &mut session,
        from_server(Kind::OpenResponse, 0, 0),
        b"",
        now,
    );
    send_all(&mut session, now + ACK_DELAY);
    session
}

/// Repeatable numbers, so that a failing case can be run again.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }
}

/// The network between both sides.
#[derive(Clone, Copy)]
struct Weather {
    /// Out of a hundred packets.
    lost: u64,
    /// Out of a hundred packets.
    doubled: u64,
    delay_ms: u64,
    jitter_ms: u64,
    link: Option<Link>,
}

/// The slowest part of the way. It drops what does not fit into its queue.
#[derive(Clone, Copy)]
struct Link {
    per_packet: Duration,
    queue: Duration,
}

const CALM: Weather = Weather {
    lost: 0,
    doubled: 0,
    delay_ms: 20,
    jitter_ms: 0,
    link: None,
};

struct Network {
    weather: Weather,
    dice: Dice,
    count: u64,
    packets: BTreeMap<(Duration, u64), Vec<u8>>,
    /// When the link has sent everything in its queue.
    free_at: Duration,
}

impl Network {
    fn new(weather: Weather, seed: u64) -> Self {
        Self {
            weather,
            dice: Dice(seed),
            count: 0,
            packets: BTreeMap::new(),
            free_at: Duration::ZERO,
        }
    }

    fn send(&mut self, packet: Vec<u8>, now: Duration) {
        let Some(now) = self.pass_link(now) else {
            return;
        };
        let copies = 1 + u64::from(self.dice.roll(100) < self.weather.doubled);
        for _ in 0..copies {
            if self.dice.roll(100) < self.weather.lost {
                continue;
            }
            let delay = self.weather.delay_ms + self.dice.roll(self.weather.jitter_ms + 1);
            self.count += 1;
            self.packets
                .insert((now + ms(delay), self.count), packet.clone());
        }
    }

    /// Returns when a packet leaves the slowest link, unless its queue is full.
    fn pass_link(&mut self, now: Duration) -> Option<Duration> {
        let Some(link) = self.weather.link else {
            return Some(now);
        };
        let starts = self.free_at.max(now);
        if starts - now > link.queue {
            return None;
        }
        self.free_at = starts + link.per_packet;
        Some(self.free_at)
    }

    fn arrive(&mut self, now: Duration) -> Option<Vec<u8>> {
        let entry = self.packets.first_entry()?;
        (entry.key().0 <= now).then(|| entry.remove())
    }

    fn next_arrival(&self) -> Option<Duration> {
        self.packets.keys().next().map(|(at, _)| *at)
    }
}

/// Behaves like the reference server as far as the client can tell.
struct Server {
    sealer: Sealer,
    expected: u32,
    early: BTreeMap<u32, Vec<u8>>,
    received: Vec<u8>,
    /// What to send, and when it was sent last.
    segments: Vec<(Kind, Vec<u8>, Option<Duration>)>,
    acknowledged: usize,
    equal_acks: u32,
    owes_ack: bool,
    saw_close_request: bool,
}

impl Server {
    const WINDOW: usize = 64;
    const TIMEOUT: Duration = ms(300);

    fn new(answer: &[u8]) -> Self {
        let mut segments = vec![(Kind::OpenResponse, Vec::new(), None)];
        segments.extend(
            answer
                .chunks(1000)
                .map(|piece| (Kind::DataToClient, piece.to_vec(), None)),
        );
        Self {
            sealer: sealer(),
            expected: 0,
            early: BTreeMap::new(),
            received: Vec::new(),
            segments,
            acknowledged: 0,
            equal_acks: 0,
            owes_ack: false,
            saw_close_request: false,
        }
    }

    fn receive(&mut self, packet: &[u8]) {
        let segment = open(packet);
        match segment.header.kind {
            Kind::OpenRequest | Kind::DataToServer => {
                self.owes_ack = true;
                let sequence = segment.header.sequence;
                if sequence >= self.expected {
                    self.early.insert(sequence, segment.payload);
                }
                while let Some(payload) = self.early.remove(&self.expected) {
                    self.expected += 1;
                    self.received.extend(payload);
                }
            }
            Kind::CloseRequest => self.saw_close_request = true,
            _ => {}
        }
        if !segment.header.kind.is_session() {
            self.on_expected(segment.header.expected as usize, segment.header.kind);
        }
    }

    fn on_expected(&mut self, expected: usize, kind: Kind) {
        if expected > self.acknowledged {
            self.acknowledged = expected;
            self.equal_acks = 0;
        } else if expected == self.acknowledged && kind == Kind::AckToServer {
            self.equal_acks += 1;
            if self.equal_acks == 3
                && let Some(lost) = self.segments.get_mut(expected)
            {
                lost.2 = None;
            }
        }
    }

    fn send(&mut self, network: &mut Network, now: Duration) {
        if self.expected == 0 {
            return;
        }
        let room = RECEIVE_WINDOW - u16::try_from(self.early.len()).unwrap();
        let window = self.segments.iter_mut().enumerate();
        for (sequence, (kind, payload, sent)) in window.skip(self.acknowledged).take(Self::WINDOW) {
            if sent.is_none_or(|at| now >= at + Self::TIMEOUT) {
                *sent = Some(now);
                let mut header = from_server(*kind, sequence as u32, self.expected);
                header.window = room;
                network.send(self.sealer.seal(header, payload, MINUTE).unwrap(), now);
            }
        }
        if std::mem::take(&mut self.owes_ack) {
            let mut header = from_server(Kind::AckToClient, 0, self.expected);
            header.window = room;
            network.send(self.sealer.seal(header, &[], MINUTE).unwrap(), now);
        }
    }

    fn deadline(&self) -> Option<Duration> {
        self.segments
            .iter()
            .skip(self.acknowledged)
            .filter_map(|(_, _, sent)| sent.map(|at| at + Self::TIMEOUT))
            .min()
    }
}

/// Transfers `upload` and `download` at the same time. Returns how long it took.
fn exchange(weather: Weather, seed: u64, upload: &[u8], download: &[u8]) -> Duration {
    let mut client = session(b"");
    let mut server = Server::new(download);
    let mut to_server = Network::new(weather, seed);
    let mut to_client = Network::new(weather, seed ^ 0xabcd_ef01);
    let mut pieces = upload.chunks(5000);
    let mut received = Vec::new();
    let mut now = ms(1000);
    let start = now;
    while server.received.len() < upload.len() || received.len() < download.len() {
        assert!(now < start + ms(120_000), "stuck with seed {seed}");
        assert_eq!(client.outcome(), None, "seed {seed}");
        while client.is_writable()
            && let Some(piece) = pieces.next()
        {
            client.write(piece);
        }
        while let Some(packet) = to_server.arrive(now) {
            server.receive(&packet);
        }
        server.send(&mut to_client, now);
        while let Some(mut packet) = to_client.arrive(now) {
            client.receive(&mut packet, now);
        }
        received.extend(read_all(&mut client));
        while let Some(packet) = client.next_packet(now, MINUTE).unwrap() {
            to_server.send(packet, now);
        }
        let next = [
            to_server.next_arrival(),
            to_client.next_arrival(),
            client.deadline(),
            server.deadline(),
        ];
        now = next.into_iter().flatten().min().unwrap().max(now + ms(1));
    }
    assert_eq!(server.received, upload, "seed {seed}");
    assert_eq!(received, download, "seed {seed}");
    now - start
}

fn numbered(len: usize) -> Vec<u8> {
    (0..len).map(|n| (n * 31 + n / 251) as u8).collect()
}

#[test]
fn a_good_network_needs_no_repetition() {
    let took = exchange(CALM, 1, &numbered(1_000_000), &numbered(300_000));
    // About ten round trips, while the window still grows.
    assert!(took < ms(600), "{took:?}");
}

/// The queue of a slow link overflows and drops hundreds of packets at once.
#[test]
fn an_upload_uses_a_slow_link_well() {
    let link = |queue_ms| {
        Some(Link {
            // About 100 Mbit/s, or 11 MB/s of data.
            per_packet: Duration::from_micros(112),
            queue: ms(queue_ms),
        })
    };
    let upload = numbered(3_000_000);
    // One loss in a hundred limits the speed much more than the link does.
    for (delay_ms, queue_ms, lost, limit) in [
        (5, 50, 0, ms(600)),
        (20, 10, 0, ms(2500)),
        (20, 50, 0, ms(1000)),
        (20, 50, 1, ms(4000)),
    ] {
        let weather = Weather {
            lost,
            delay_ms,
            link: link(queue_ms),
            ..CALM
        };
        let took = exchange(weather, 1, &upload, b"");
        assert!(took < limit, "{took:?} with {delay_ms} {queue_ms} {lost}");
    }
}

#[test]
fn data_survives_loss_copies_and_disorder() {
    let (upload, download) = (numbered(100_000), numbered(100_000));
    for (lost, doubled, jitter_ms) in [(5, 0, 0), (0, 20, 0), (0, 0, 60), (10, 10, 30), (30, 5, 5)]
    {
        for seed in 1..=8 {
            let weather = Weather {
                lost,
                doubled,
                delay_ms: 10,
                jitter_ms,
                link: None,
            };
            exchange(weather, seed, &upload, &download);
        }
    }
}

#[test]
fn data_waits_for_the_answer_of_the_server() {
    let mut session = session(b"request");
    session.write(b"data");
    let sent = send_all(&mut session, ms(0));
    assert_eq!(kinds(&sent), [Kind::OpenRequest]);
    assert_eq!(sent[0].payload, b"request");

    // The opening is repeated until then, with its own number.
    let deadline = session.deadline().unwrap();
    assert_eq!(
        kinds(&send_all(&mut session, deadline)),
        [Kind::OpenRequest]
    );

    let now = deadline + ms(5);
    deliver(
        &mut session,
        from_server(Kind::OpenResponse, 0, 0),
        b"",
        now,
    );
    let sent = send_all(&mut session, now);
    assert_eq!(kinds(&sent), [Kind::DataToServer]);
    assert_eq!((sent[0].header.sequence, sent[0].header.expected), (1, 1));
}

#[test]
fn an_unknown_user_gets_no_answer() {
    let mut session = session(b"request");
    let mut now = ms(0);
    let mut sent = 0;
    while session.outcome().is_none() {
        sent += send_all(&mut session, now).len();
        now = session.deadline().unwrap_or(now);
    }
    let failed = Outcome::Failed(Failure::Unreachable);
    assert_eq!((sent, session.outcome()), (20, Some(failed)));
}

#[test]
fn acknowledges_after_a_moment_and_when_idle() {
    let mut session = open_session(ms(0));
    for sequence in 1..=3 {
        let header = from_server(Kind::DataToClient, sequence, 1);
        deliver(&mut session, header, b"x", ms(10));
    }
    assert_eq!(send_all(&mut session, ms(10)), []);
    assert_eq!(session.deadline(), Some(ms(11)));
    let sent = send_all(&mut session, ms(11));
    assert_eq!(kinds(&sent), [Kind::AckToServer]);
    assert_eq!(sent[0].header.expected, 4);

    let deadline = session.deadline().unwrap();
    assert!((ms(4011)..=ms(6011)).contains(&deadline), "{deadline:?}");
    assert_eq!(
        kinds(&send_all(&mut session, deadline)),
        [Kind::AckToServer]
    );
}

#[test]
fn tells_the_server_when_there_is_room_again() {
    let mut session = open_session(ms(0));
    for sequence in 1..=4096 {
        let header = from_server(Kind::DataToClient, sequence, 1);
        deliver(&mut session, header, b"x", ms(10));
    }
    let sent = send_all(&mut session, ms(11));
    assert_eq!(sent[0].header.window, 0);
    for _ in 0..2047 {
        session.read().unwrap();
    }
    assert!(!session.has_urgent_news());
    session.read().unwrap();
    assert!(session.has_urgent_news());
    assert_eq!(send_all(&mut session, ms(12))[0].header.window, 2048);
}

#[test]
fn the_server_closes_after_its_data() {
    let mut session = open_session(ms(0));
    deliver(
        &mut session,
        from_server(Kind::CloseRequest, 2, 0),
        b"",
        ms(10),
    );
    assert_eq!(session.outcome(), None);
    deliver(
        &mut session,
        from_server(Kind::DataToClient, 1, 1),
        b"last",
        ms(20),
    );
    let closed = Outcome::ClosedByServer(CloseReason::Finished);
    assert_eq!(session.outcome(), Some(closed));
    assert_eq!(read_all(&mut session), b"last");
    assert_eq!(
        kinds(&send_all(&mut session, ms(20))),
        [Kind::CloseResponse]
    );
    assert_eq!(session.deadline(), None);
}

#[test]
fn lost_data_before_a_close_is_a_failure() {
    let mut session = open_session(ms(0));
    deliver(
        &mut session,
        from_server(Kind::CloseRequest, 2, 0),
        b"",
        ms(10),
    );
    send_all(&mut session, ms(10));
    let deadline = session.deadline().unwrap();
    assert!((ms(510)..=ms(1010)).contains(&deadline), "{deadline:?}");
    assert_eq!(
        kinds(&send_all(&mut session, deadline)),
        [Kind::CloseResponse]
    );
    assert_eq!(session.outcome(), Some(Outcome::Failed(Failure::Truncated)));
}

#[test]
fn a_used_up_quota_ends_at_once() {
    let mut session = open_session(ms(0));
    let header = Header {
        status: 1,
        ..from_server(Kind::CloseRequest, 9, 0)
    };
    deliver(&mut session, header, b"", ms(10));
    let closed = Outcome::ClosedByServer(CloseReason::QuotaExhausted);
    assert_eq!(session.outcome(), Some(closed));
}

#[test]
fn closing_waits_until_everything_has_arrived() {
    let mut session = open_session(ms(0));
    session.write(b"last");
    session.close(ms(10));
    assert_eq!(kinds(&send_all(&mut session, ms(10))), [Kind::DataToServer]);
    let acknowledgement = from_server(Kind::AckToClient, 0, 2);
    deliver(&mut session, acknowledgement, b"", ms(20));
    let sent = send_all(&mut session, ms(20));
    assert_eq!(kinds(&sent), [Kind::CloseRequest]);
    assert_eq!(sent[0].header.sequence, 2);
    deliver(
        &mut session,
        from_server(Kind::CloseResponse, 1, 0),
        b"",
        ms(30),
    );
    assert_eq!(session.outcome(), Some(Outcome::Closed));
    assert_eq!(send_all(&mut session, ms(30)), []);
}

#[test]
fn closing_ends_even_if_the_server_is_gone() {
    for data in [&b""[..], b"last"] {
        let mut session = open_session(ms(0));
        session.write(data);
        session.close(ms(10));
        let mut now = ms(10);
        let mut close_requests = 0;
        while session.outcome().is_none() {
            let sent = send_all(&mut session, now);
            close_requests += sent
                .iter()
                .filter(|s| s.header.kind == Kind::CloseRequest)
                .count();
            now = session.deadline().unwrap_or(now);
        }
        assert_eq!(close_requests, if data.is_empty() { 3 } else { 1 });
        assert!(now < ms(4000), "{now:?}");
    }
}

#[test]
fn ignores_what_is_not_from_the_session() {
    let mut session = open_session(ms(0));
    let other = Header::new(Kind::CloseRequest, ID + 1, 0);
    deliver(&mut session, other, b"", ms(10));
    for kind in [Kind::OpenRequest, Kind::DataToServer, Kind::AckToServer] {
        deliver(&mut session, from_server(kind, 1, 1), b"mine", ms(10));
    }
    // Nobody asked for this one.
    deliver(
        &mut session,
        from_server(Kind::CloseResponse, 1, 1),
        b"",
        ms(10),
    );
    let mut packet = sealer()
        .seal(from_server(Kind::DataToClient, 1, 1), b"data", MINUTE)
        .unwrap();
    for len in 0..packet.len() {
        session.receive(&mut packet[..len].to_vec(), ms(10));
    }
    packet[40] ^= 1;
    session.receive(&mut packet, ms(10));
    assert_eq!((session.outcome(), session.read()), (None, None));
}

#[test]
fn closes_a_session_that_nobody_uses_any_more() {
    let mut session = open_session(ms(0));
    session.end_data(ms(1000));
    let header = from_server(Kind::DataToClient, 1, 1);
    deliver(&mut session, header, b"late", ms(6000));
    let mut now = ms(6000);
    let sent = loop {
        let sent = send_all(&mut session, now);
        if kinds(&sent).contains(&Kind::CloseRequest) {
            break sent;
        }
        now = session.deadline().unwrap();
    };
    // Counted from the last data, not from the end of the program.
    assert_eq!((now, sent.len()), (ms(6000) + LINGER, 1));
}
