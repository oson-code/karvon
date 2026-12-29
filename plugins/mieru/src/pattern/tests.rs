//! The expected values come from `mieru describe effective-traffic-pattern`, version 3.41.0.
//! Only the low-entropy mode a seed gives follows the newer rule, which avoids the mode that
//! was deprecated after that release.

use super::*;

fn right(count: u8) -> Rotation {
    Rotation::from_wire(count).unwrap()
}

fn left(count: u8) -> Rotation {
    Rotation::from_wire(count * 16).unwrap()
}

fn invalid(encoded: &str) -> &'static str {
    match TrafficPattern::decode(encoded) {
        Err(PatternError::Invalid { field, .. }) => field,
        other => panic!("{encoded}: {other:?}"),
    }
}

#[test]
fn a_seed_alone_gives_a_cautious_pattern() {
    assert_eq!(
        TrafficPattern::decode("CAE=").unwrap(),
        TrafficPattern {
            fragments: None,
            nonce: NoncePattern {
                prefix: NoncePrefix::Printable(LengthRange { min: 12, max: 12 }),
                every_packet: false,
            },
            padding: PaddingPattern {
                max_middle: 23,
                max_end: 255,
            },
            low_entropy: None,
        }
    );
}

#[test]
fn unlocked_seeds_match_the_official_client() {
    assert_eq!(
        TrafficPattern::decode("CHsQAQ==").unwrap(),
        TrafficPattern {
            fragments: Some(FragmentPattern {
                target: FragmentTarget::Sessions,
                min_len: 15,
                max_len: 51,
                max_fragments: 8,
                max_pause: Duration::from_millis(6),
            }),
            nonce: NoncePattern {
                prefix: NoncePrefix::Random,
                every_packet: true,
            },
            padding: PaddingPattern {
                max_middle: 0,
                max_end: 134,
            },
            low_entropy: Some(LowEntropyPattern {
                mode: Mode::FiveEighths,
                rotation: right(8),
            }),
        }
    );
    assert_eq!(
        TrafficPattern::decode("CPv//////////wEQAQ==").unwrap(),
        TrafficPattern {
            fragments: Some(FragmentPattern {
                target: FragmentTarget::Sessions,
                min_len: 33,
                max_len: 58,
                max_fragments: 16,
                max_pause: Duration::from_millis(94),
            }),
            nonce: NoncePattern {
                prefix: NoncePrefix::Printable(LengthRange { min: 12, max: 12 }),
                every_packet: false,
            },
            padding: PaddingPattern {
                max_middle: 0,
                max_end: 200,
            },
            low_entropy: Some(LowEntropyPattern {
                mode: Mode::Half,
                rotation: left(5),
            }),
        }
    );
    let third = TrafficPattern::decode("CNHfBBAB").unwrap();
    assert_eq!(third.fragments, None);
    assert_eq!(third.padding.max_end, 66);
}

#[test]
fn explicit_settings_win_over_the_seed() {
    let encoded =
        "CAkQARoMCAEQMhgBIAYoDDADIhwIAxABGAYgCCoIMDAwMTAyMDMqCDA0MDUwNjA3KgUIQBCAATIECAQQcA==";
    assert_eq!(
        TrafficPattern::decode(encoded).unwrap(),
        TrafficPattern {
            fragments: Some(FragmentPattern {
                target: FragmentTarget::FirstWrite,
                min_len: 6,
                max_len: 12,
                max_fragments: 3,
                max_pause: Duration::from_millis(50),
            }),
            nonce: NoncePattern {
                prefix: NoncePrefix::Fixed(vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]),
                every_packet: true,
            },
            padding: PaddingPattern {
                max_middle: 64,
                max_end: 128,
            },
            low_entropy: Some(LowEntropyPattern {
                mode: Mode::ThreeQuarters,
                rotation: left(7),
            }),
        }
    );
}

#[test]
fn an_empty_pattern_is_like_no_pattern() {
    for pattern in [
        TrafficPattern::decode("").unwrap(),
        TrafficPattern::random().unwrap(),
    ] {
        assert_eq!(pattern.fragments, None);
        assert_eq!(pattern.low_entropy, None);
        assert_eq!(pattern.padding.max_end, 255);
        assert!(pattern.padding.max_middle < 128);
    }
}

#[test]
fn refuses_what_is_not_a_pattern() {
    assert_eq!(TrafficPattern::decode("%"), Err(PatternError::Base64));
    for cut in ["CA==", "GgEI"] {
        assert_eq!(
            TrafficPattern::decode(cut),
            Err(PatternError::Malformed),
            "{cut}"
        );
    }
    // Field 7 of the pattern itself, then of a nested message.
    for unknown in ["OAE=", "GgI4AQ=="] {
        assert_eq!(
            TrafficPattern::decode(unknown),
            Err(PatternError::Unknown),
            "{unknown}"
        );
    }
}

#[test]
fn refuses_values_mieru_does_not_allow() {
    let encode = |message: &[u8]| BASE64_STANDARD.encode(message);
    // Each message holds one nested message with one bad number, or two that contradict.
    assert_eq!(invalid(&encode(&[0x1a, 2, 0x10, 101])), "maxSleepMs");
    assert_eq!(invalid(&encode(&[0x1a, 2, 0x18, 2])), "target");
    assert_eq!(
        invalid(&encode(&[0x1a, 3, 0x20, 0x81, 8])),
        "tcpFragment.minLen"
    );
    assert_eq!(
        invalid(&encode(&[0x1a, 3, 0x28, 0x81, 8])),
        "tcpFragment.maxLen"
    );
    assert_eq!(
        invalid(&encode(&[0x1a, 4, 0x20, 9, 0x28, 8])),
        "tcpFragment.minLen"
    );
    assert_eq!(invalid(&encode(&[0x1a, 2, 0x30, 1])), "maxFragments");
    assert_eq!(invalid(&encode(&[0x1a, 2, 0x30, 17])), "maxFragments");
    assert_eq!(invalid(&encode(&[0x22, 2, 0x08, 4])), "nonce.type");
    assert_eq!(invalid(&encode(&[0x22, 2, 0x18, 13])), "nonce.minLen");
    assert_eq!(invalid(&encode(&[0x22, 2, 0x20, 13])), "nonce.maxLen");
    assert_eq!(
        invalid(&encode(&[0x22, 4, 0x18, 9, 0x20, 8])),
        "nonce.minLen"
    );
    assert_eq!(
        invalid(&encode(&[0x2a, 3, 0x08, 0x80, 2])),
        "maxMiddlePaddingLen"
    );
    assert_eq!(
        invalid(&encode(&[0x2a, 3, 0x10, 0x80, 2])),
        "maxEndPaddingLen"
    );
    assert_eq!(invalid(&encode(&[0x32, 2, 0x08, 5])), "lowEntropy.mode");
    assert_eq!(invalid(&encode(&[0x32, 2, 0x10, 17])), "maskRotation");
    for hex in [&b"0"[..], b"0g", b"00000000000000000000000000"] {
        let mut message = vec![0x22, hex.len() as u8 + 2, 0x2a, hex.len() as u8];
        message.extend_from_slice(hex);
        assert_eq!(
            TrafficPattern::decode(&encode(&message)),
            Err(PatternError::NoncePrefix)
        );
    }
}

#[test]
fn a_cut_pattern_never_panics() {
    let whole = BASE64_STANDARD
        .decode(
            "CAkQARoMCAEQMhgBIAYoDDADIhwIAxABGAYgCCoIMDAwMTAyMDMqCDA0MDUwNjA3KgUIQBCAATIECAQQcA==",
        )
        .unwrap();
    for len in 0..whole.len() {
        let _ = TrafficPattern::decode(&BASE64_STANDARD.encode(&whole[..len]));
    }
}
