use super::*;
use crate::account::KEY_LEN;
use crate::low_entropy::{Mode, Rotation};

const MINUTE: u32 = 29_000_000;

fn cipher() -> Cipher {
    Cipher::new(&[3; KEY_LEN])
}

fn pattern(low_entropy: Option<Mode>) -> TrafficPattern {
    let mut pattern = TrafficPattern::decode("CAE=").unwrap();
    pattern.low_entropy = low_entropy.map(|mode| LowEntropyPattern {
        mode,
        rotation: Rotation::from_wire(3).unwrap(),
    });
    pattern
}

fn sealer(transport: Transport, low_entropy: Option<Mode>) -> Sealer {
    Sealer::new(transport, cipher(), "user", &pattern(low_entropy)).unwrap()
}

fn data(sequence: u32) -> Header {
    Header {
        expected: 4,
        window: 5,
        remaining: 6,
        ..Header::new(Kind::DataToClient, 77, sequence)
    }
}

/// Several segments as they follow each other on one TCP connection.
fn conversation(low_entropy: Option<Mode>) -> (Vec<u8>, Vec<(Header, Vec<u8>)>) {
    let mut sealer = sealer(Transport::Tcp, low_entropy);
    let max = sealer.max_data();
    let segments = vec![
        (Header::new(Kind::OpenResponse, 77, 0), Vec::new()),
        (data(1), b"x".to_vec()),
        (Header::new(Kind::AckToClient, 77, 1), Vec::new()),
        (data(2), vec![9; max]),
        (data(3), vec![1; 100]),
        (Header::new(Kind::CloseRequest, 77, 4), Vec::new()),
    ];
    let wire = segments
        .iter()
        .flat_map(|(header, payload)| sealer.seal(*header, payload, MINUTE).unwrap())
        .collect();
    (wire, segments)
}

fn open_all(opener: &mut StreamOpener) -> Vec<(Header, Vec<u8>)> {
    let mut opened = Vec::new();
    while let Some(segment) = opener.next().unwrap() {
        opened.push((segment.header, segment.payload));
    }
    opened
}

const ALL_MODES: [Option<Mode>; 5] = [
    None,
    Some(Mode::Half),
    Some(Mode::FiveEighths),
    Some(Mode::ThreeQuarters),
    Some(Mode::SevenEighths),
];

#[test]
fn a_stream_survives_a_round_trip_in_every_mode() {
    for mode in ALL_MODES {
        let (wire, segments) = conversation(mode);
        let mut opener = StreamOpener::new(cipher());
        opener.push(&wire);
        assert_eq!(open_all(&mut opener), segments);
    }
}

#[test]
fn a_stream_may_be_split_anywhere() {
    let mut sealer = sealer(Transport::Tcp, None);
    let mut wire = sealer.seal(data(0), b"hello", MINUTE).unwrap();
    wire.extend(sealer.seal(data(1), b"world", MINUTE).unwrap());
    let expected = [(data(0), b"hello".to_vec()), (data(1), b"world".to_vec())];
    for cut in 0..=wire.len() {
        let mut opener = StreamOpener::new(cipher());
        opener.push(&wire[..cut]);
        let mut opened = open_all(&mut opener);
        opener.push(&wire[cut..]);
        opened.extend(open_all(&mut opener));
        assert_eq!(opened, expected, "cut at {cut}");
    }
    let mut opener = StreamOpener::new(cipher());
    let mut opened = Vec::new();
    for byte in &wire {
        opener.push(&[*byte]);
        opened.extend(open_all(&mut opener));
    }
    assert_eq!(opened, expected);
}

#[test]
fn a_stream_with_a_changed_byte_never_yields_wrong_data() {
    let mut sealer = sealer(Transport::Tcp, None);
    let wire = sealer.seal(data(0), b"hello", MINUTE).unwrap();
    for at in 0..wire.len() {
        let mut changed = wire.clone();
        changed[at] ^= 0x40;
        let mut opener = StreamOpener::new(cipher());
        opener.push(&changed);
        match opener.next() {
            // Padding is not protected, and a change there does no harm.
            Ok(Some(segment)) => assert_eq!(segment.payload, b"hello"),
            Ok(None) => panic!("a changed byte must not look like missing data"),
            Err(error) => assert_eq!(error, SegmentError::Forged),
        }
    }
}

#[test]
fn another_key_opens_nothing() {
    let (wire, _) = conversation(None);
    let mut opener = StreamOpener::new(Cipher::new(&[4; KEY_LEN]));
    opener.push(&wire);
    assert_eq!(opener.next(), Err(SegmentError::Forged));
}

#[test]
fn packets_survive_a_round_trip_and_fit() {
    for mode in ALL_MODES {
        let mut sealer = sealer(Transport::Udp, mode);
        for len in [0, 1, 7, 100, 500, sealer.max_data()] {
            for _ in 0..20 {
                let payload = vec![8; len];
                let mut packet = sealer.seal(data(3), &payload, MINUTE).unwrap();
                assert!(packet.len() <= PACKET_LEN);
                let segment = open_packet(&cipher(), &mut packet).unwrap();
                assert_eq!((segment.header, segment.payload), (data(3), payload));
            }
        }
        let opening = Header::new(Kind::OpenRequest, 77, 0);
        for len in [0, 1024] {
            let packet = sealer.seal(opening, &vec![1; len], MINUTE).unwrap();
            assert!(packet.len() <= PACKET_LEN);
        }
    }
}

#[test]
fn packets_that_are_cut_extended_or_changed_are_refused() {
    let mut sealer = sealer(Transport::Udp, None);
    let packet = sealer.seal(data(0), b"hello", MINUTE).unwrap();
    for len in 0..packet.len() {
        assert!(open_packet(&cipher(), &mut packet[..len].to_vec()).is_err());
    }
    let mut longer = packet.clone();
    longer.push(0);
    assert_eq!(
        open_packet(&cipher(), &mut longer),
        Err(SegmentError::Malformed)
    );
    for at in 0..packet.len() {
        let mut changed = packet.clone();
        changed[at] ^= 1;
        if let Ok(segment) = open_packet(&cipher(), &mut changed) {
            assert_eq!(segment.payload, b"hello");
        }
    }
}

#[test]
fn every_packet_has_its_own_nonce() {
    let mut sealer = sealer(Transport::Udp, None);
    let first = sealer.seal(data(0), b"hello", MINUTE).unwrap();
    let second = sealer.seal(data(0), b"hello", MINUTE).unwrap();
    assert_ne!(first[..NONCE_LEN], second[..NONCE_LEN]);
}
