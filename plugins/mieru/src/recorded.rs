//! Reads conversations between the official client and server, version 3.41.0.
//!
//! Both sent a small web page through a session, with the user `user` and the password `secret`.
//! Client and server used different low-entropy modes, so both directions show that encoding.

use std::time::Duration;

use crate::account::Account;
use crate::cipher::Cipher;
use crate::metadata::Kind;
use crate::segment::{Segment, StreamOpener, open_packet};
use crate::socks::{self, ReplyReader};
use crate::stream::{Event, StreamReceiver};

const TCP: &str = include_str!("recorded/tcp.txt");
const UDP: &str = include_str!("recorded/udp.txt");
const PAGE: &str = "recorded by the reference";

struct Recording {
    /// When the client connected, in seconds.
    time: u64,
    to_server: Vec<Vec<u8>>,
    to_client: Vec<Vec<u8>>,
}

fn load(text: &str) -> Recording {
    let time = text.lines().find_map(|line| line.strip_prefix("time "));
    let direction = |mark| {
        text.lines()
            .filter_map(|line| line.strip_prefix(mark))
            .map(decode_hex)
            .collect()
    };
    Recording {
        time: time.unwrap().parse().unwrap(),
        to_server: direction("> "),
        to_client: direction("< "),
    }
}

fn decode_hex(text: &str) -> Vec<u8> {
    let digits: Vec<u32> = text.chars().map(|c| c.to_digit(16).unwrap()).collect();
    digits
        .chunks(2)
        .map(|pair| (pair[0] << 4 | pair[1]) as u8)
        .collect()
}

fn cipher(password: &str, secs: u64) -> Cipher {
    let account = Account::new("user", password);
    Cipher::new(&account.key_at(Duration::from_secs(secs)))
}

fn read_stream(wire: &[Vec<u8>], secs: u64) -> Vec<Segment> {
    let mut opener = StreamOpener::new(cipher("secret", secs));
    opener.push(&wire.concat());
    std::iter::from_fn(|| opener.next().unwrap()).collect()
}

fn read_packets(wire: &[Vec<u8>], secs: u64) -> Vec<Segment> {
    let cipher = cipher("secret", secs);
    let open = |packet: &Vec<u8>| open_packet(&cipher, &mut packet.clone()).unwrap();
    let mut segments: Vec<Segment> = wire.iter().map(open).collect();
    segments.retain(|s| !matches!(s.header.kind, Kind::AckToServer | Kind::AckToClient));
    segments
}

fn data(segments: &[Segment]) -> Vec<u8> {
    segments.iter().flat_map(|s| s.payload.clone()).collect()
}

/// Checks what the official client sent: a SOCKS request and then the one for the page.
fn check_requests(segments: &[Segment]) {
    assert_eq!(segments[0].header.kind, Kind::OpenRequest);
    let sequences = segments.iter().map(|s| s.header.sequence);
    assert!(sequences.eq(0..segments.len() as u32));
    let sent = data(segments);
    let request = socks::connect_request("127.0.0.1", 8080).unwrap();
    let http = sent.strip_prefix(&request[..]).unwrap();
    assert!(http.starts_with(b"GET /small HTTP/1.1\r\n"));
}

fn check_answer(answer: &[u8]) {
    let page = ReplyReader::default().push(answer).unwrap().unwrap();
    assert!(page.starts_with(b"HTTP/1.0 200 OK\r\n"));
    assert!(page.ends_with(PAGE.as_bytes()));
}

#[test]
fn reads_the_official_client_over_tcp() {
    let recording = load(TCP);
    check_requests(&read_stream(&recording.to_server, recording.time));
}

#[test]
fn reads_the_official_server_over_tcp() {
    let recording = load(TCP);
    let session = read_stream(&recording.to_server, recording.time)[0]
        .header
        .session;
    let opener = StreamOpener::new(cipher("secret", recording.time));
    let mut receiver = StreamReceiver::new(opener, session);
    let mut answer = Vec::new();
    for wire in &recording.to_client {
        receiver.push(wire);
        while let Some(event) = receiver.next().unwrap() {
            if let Event::Data(data) = event {
                answer.extend(data);
            }
        }
    }
    check_answer(&answer);
}

#[test]
fn reads_both_sides_over_udp() {
    let recording = load(UDP);
    check_requests(&read_packets(&recording.to_server, recording.time));
    check_answer(&data(&read_packets(&recording.to_client, recording.time)));
}

#[test]
fn another_password_or_time_reads_nothing() {
    let recording = load(TCP);
    let wire = recording.to_client.concat();
    let time = recording.time;
    for cipher in [
        cipher("Secret", time),
        cipher("secret", time - 120),
        cipher("secret", time + 120),
    ] {
        let mut opener = StreamOpener::new(cipher);
        opener.push(&wire);
        assert!(opener.next().is_err());
    }
}
