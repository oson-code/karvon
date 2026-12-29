use super::*;
use crate::account::KEY_LEN;
use crate::cipher::Cipher;
use crate::low_entropy::{Mode, Rotation};
use crate::pattern::{LowEntropyPattern, TrafficPattern};
use crate::segment::Transport;

const SESSION: u32 = 77;
const MINUTE: u32 = 29_000_000;

fn cipher() -> Cipher {
    Cipher::new(&[3; KEY_LEN])
}

fn pattern() -> TrafficPattern {
    TrafficPattern::decode("CAE=").unwrap()
}

fn sealer(pattern: &TrafficPattern) -> Sealer {
    Sealer::new(Transport::Tcp, cipher(), "user", pattern).unwrap()
}

fn sender(pattern: &TrafficPattern) -> StreamSender {
    StreamSender::new(sealer(pattern), pattern.fragments.clone(), SESSION)
}

fn fragments(target: FragmentTarget) -> FragmentPattern {
    FragmentPattern {
        target,
        min_len: 5,
        max_len: 9,
        max_fragments: 4,
        max_pause: Duration::from_millis(7),
    }
}

/// Reads what the client sent, as the server would.
fn read(writes: &[Write]) -> Vec<Segment> {
    let mut opener = StreamOpener::new(cipher());
    for write in writes {
        opener.push(&write.bytes);
    }
    std::iter::from_fn(|| opener.next().unwrap()).collect()
}

fn kinds(segments: &[Segment]) -> Vec<Kind> {
    segments.iter().map(|s| s.header.kind).collect()
}

/// Plays the server: returns the client's view of `segments`.
fn receive(segments: &[(Header, &[u8])]) -> Vec<Result<Event, SessionError>> {
    let mut sealer = sealer(&pattern());
    let mut receiver = StreamReceiver::new(StreamOpener::new(cipher()), SESSION);
    for (header, payload) in segments {
        receiver.push(&sealer.seal(*header, payload, MINUTE).unwrap());
    }
    let mut events = Vec::new();
    loop {
        match receiver.next() {
            Ok(Some(event)) => events.push(Ok(event)),
            Ok(None) => return events,
            Err(error) => {
                events.push(Err(error));
                return events;
            }
        }
    }
}

#[test]
fn small_data_travels_with_the_opening() {
    let segments = read(&sender(&pattern()).open(b"request", MINUTE).unwrap());
    assert_eq!(kinds(&segments), [Kind::OpenRequest]);
    assert_eq!(segments[0].payload, b"request");
    assert_eq!(segments[0].header.session, SESSION);
}

#[test]
fn large_data_follows_the_opening() {
    let data = vec![1; MAX_SESSION_PAYLOAD + 1];
    let segments = read(&sender(&pattern()).open(&data, MINUTE).unwrap());
    assert_eq!(kinds(&segments), [Kind::OpenRequest, Kind::DataToServer]);
    assert_eq!(segments[1].payload, data);
}

#[test]
fn low_entropy_keeps_data_out_of_the_opening() {
    let mut pattern = pattern();
    pattern.low_entropy = Some(LowEntropyPattern {
        mode: Mode::Half,
        rotation: Rotation::from_wire(1).unwrap(),
    });
    let segments = read(&sender(&pattern).open(b"request", MINUTE).unwrap());
    assert_eq!(kinds(&segments), [Kind::OpenRequest, Kind::DataToServer]);
    assert_eq!(segments[1].payload, b"request");
}

#[test]
fn data_is_split_and_numbered() {
    let mut sender = sender(&pattern());
    let mut writes = sender.open(&[], MINUTE).unwrap();
    writes.extend(sender.data(&vec![5; 70_000], MINUTE).unwrap());
    writes.extend(sender.data(&[], MINUTE).unwrap());
    writes.extend(sender.close(MINUTE).unwrap());
    writes.extend(sender.confirm_close(MINUTE).unwrap());

    let segments = read(&writes);
    let sequences: Vec<u32> = segments.iter().map(|s| s.header.sequence).collect();
    assert_eq!(sequences, [0, 1, 2, 3, 4, 5]);
    let remaining: Vec<u8> = segments[1..4].iter().map(|s| s.header.remaining).collect();
    assert_eq!(remaining, [2, 1, 0]);
    let len: usize = segments.iter().map(|s| s.payload.len()).sum();
    assert_eq!(len, 70_000);
    assert_eq!(
        kinds(&segments[4..]),
        [Kind::CloseRequest, Kind::CloseResponse]
    );
}

#[test]
fn only_the_wanted_writes_are_fragmented() {
    for (target, split_close) in [
        (FragmentTarget::Sessions, true),
        (FragmentTarget::FirstWrite, false),
    ] {
        let mut pattern = pattern();
        pattern.fragments = Some(fragments(target));
        let mut sender = sender(&pattern);
        let opening = sender.open(b"request", MINUTE).unwrap();
        assert_eq!(opening.len(), 4);
        for write in &opening[..3] {
            assert!((5..=9).contains(&write.bytes.len()));
            assert!((1..=7).contains(&write.pause.as_millis()));
        }
        assert_eq!(opening[3].pause, Duration::ZERO);
        let data = sender.data(b"data", MINUTE).unwrap();
        assert_eq!(data.len(), 1);
        let close = sender.close(MINUTE).unwrap();
        assert_eq!(close.len() > 1, split_close);

        let all = [opening, data, close].concat();
        assert_eq!(
            kinds(&read(&all)),
            [Kind::OpenRequest, Kind::DataToServer, Kind::CloseRequest]
        );
    }
}

#[test]
fn fragment_lengths_match_the_reference() {
    let lens = |min_len, max_len| {
        let pattern = FragmentPattern {
            min_len,
            max_len,
            ..fragments(FragmentTarget::Sessions)
        };
        fragment_lens(100, &pattern)
    };
    assert_eq!(lens(0, 0), (11, 50));
    assert_eq!(lens(0, 8), (4, 8));
    assert_eq!(lens(0, 1), (1, 1));
    assert_eq!(lens(60, 0), (60, 60));
    assert_eq!(lens(6, 12), (6, 12));
}

#[test]
fn the_server_opens_answers_and_closes() {
    let header = |kind, sequence| Header::new(kind, SESSION, sequence);
    let quota = Header {
        status: STATUS_QUOTA_EXHAUSTED,
        ..header(Kind::CloseRequest, 4)
    };
    let events = receive(&[
        (header(Kind::OpenResponse, 0), b""),
        (header(Kind::DataToClient, 1), b"hello"),
        (header(Kind::DataToClient, 2), b""),
        (header(Kind::AckToClient, 2), b""),
        (header(Kind::CloseRequest, 3), b""),
        (quota, b""),
        (header(Kind::CloseResponse, 5), b""),
    ]);
    assert_eq!(
        events,
        [
            Ok(Event::Data(b"hello".to_vec())),
            Ok(Event::CloseRequested(CloseReason::Finished)),
            Ok(Event::CloseRequested(CloseReason::QuotaExhausted)),
            Ok(Event::Closed),
        ]
    );
    let events = receive(&[(header(Kind::OpenResponse, 0), b"early")]);
    assert_eq!(events, [Ok(Event::Data(b"early".to_vec()))]);
}

#[test]
fn refuses_other_sessions_and_client_segments() {
    let other = Header::new(Kind::DataToClient, SESSION + 1, 0);
    assert_eq!(receive(&[(other, b"x")]), [Err(SessionError::Unexpected)]);
    for kind in [Kind::OpenRequest, Kind::DataToServer, Kind::AckToServer] {
        let reflected = Header::new(kind, SESSION, 0);
        assert_eq!(
            receive(&[(reflected, b"x")]),
            [Err(SessionError::Unexpected)]
        );
    }
}
