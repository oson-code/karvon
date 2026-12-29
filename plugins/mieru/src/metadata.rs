//! The 32 bytes in front of every segment: what it is and how long its parts are.
//!
//! See `docs/protocol.md` of mieru for the layout.

use crate::low_entropy::Spreading;

pub(crate) const METADATA_LEN: usize = 32;

/// The largest payload that opening or closing a session may carry.
pub(crate) const MAX_SESSION_PAYLOAD: usize = 1024;

/// How many segments the client holds until the user's program reads them. The reference
/// client and server have the same limit.
pub(crate) const RECEIVE_WINDOW: u16 = 4096;

/// What a segment does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    OpenRequest,
    OpenResponse,
    CloseRequest,
    CloseResponse,
    DataToServer,
    DataToClient,
    AckToServer,
    AckToClient,
}

impl Kind {
    /// Whether the segment opens or closes a session. These have a shorter metadata.
    pub(crate) fn is_session(self) -> bool {
        matches!(
            self,
            Self::OpenRequest | Self::OpenResponse | Self::CloseRequest | Self::CloseResponse
        )
    }
}

const DATA_TO_SERVER_LOW_ENTROPY: u8 = 10;
const DATA_TO_CLIENT_LOW_ENTROPY: u8 = 11;

/// What the two sides tell each other with a segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) kind: Kind,
    pub(crate) session: u32,
    pub(crate) sequence: u32,
    /// The sequence number the sender expects next. Unused when opening or closing.
    pub(crate) expected: u32,
    /// How many more segments the sender can hold. Unused when opening or closing.
    pub(crate) window: u16,
    /// How many segments of the same write follow. Unused when opening or closing.
    pub(crate) remaining: u8,
    /// Why the session was closed. Used only when opening or closing.
    pub(crate) status: u8,
}

impl Header {
    /// Returns a header without the values that only data and acknowledgements have.
    pub(crate) fn new(kind: Kind, session: u32, sequence: u32) -> Self {
        Self {
            kind,
            session,
            sequence,
            expected: 0,
            window: 0,
            remaining: 0,
            status: 0,
        }
    }
}

/// The lengths of a segment's parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) middle_padding: u8,
    /// Without the authentication tag.
    pub(crate) payload: u16,
    pub(crate) end_padding: u8,
    pub(crate) spread: Option<Spread>,
}

/// A payload in low-entropy encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Spread {
    pub(crate) spreading: Spreading,
    /// The length of the payload once it is decoded.
    pub(crate) decoded_len: u16,
}

/// A segment's metadata before encryption.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Metadata {
    pub(crate) header: Header,
    pub(crate) layout: Layout,
    /// When the segment was sent, in minutes of Unix time.
    pub(crate) minute: u32,
}

impl Metadata {
    pub(crate) fn encode(&self) -> [u8; METADATA_LEN] {
        let Self {
            header,
            layout,
            minute,
        } = self;
        let mut bytes = [0; METADATA_LEN];
        bytes[0] = match (header.kind, layout.spread) {
            (Kind::OpenRequest, _) => 2,
            (Kind::OpenResponse, _) => 3,
            (Kind::CloseRequest, _) => 4,
            (Kind::CloseResponse, _) => 5,
            (Kind::DataToServer, None) => 6,
            (Kind::DataToClient, None) => 7,
            (Kind::AckToServer, _) => 8,
            (Kind::AckToClient, _) => 9,
            (Kind::DataToServer, Some(_)) => DATA_TO_SERVER_LOW_ENTROPY,
            (Kind::DataToClient, Some(_)) => DATA_TO_CLIENT_LOW_ENTROPY,
        };
        bytes[2..6].copy_from_slice(&minute.to_be_bytes());
        bytes[6..10].copy_from_slice(&header.session.to_be_bytes());
        bytes[10..14].copy_from_slice(&header.sequence.to_be_bytes());
        if header.kind.is_session() {
            bytes[14] = header.status;
            bytes[15..17].copy_from_slice(&layout.payload.to_be_bytes());
            bytes[17] = layout.end_padding;
            return bytes;
        }
        bytes[14..18].copy_from_slice(&header.expected.to_be_bytes());
        bytes[18..20].copy_from_slice(&header.window.to_be_bytes());
        bytes[20] = header.remaining;
        bytes[21] = layout.middle_padding;
        bytes[22..24].copy_from_slice(&layout.payload.to_be_bytes());
        bytes[24] = layout.end_padding;
        if let Some(spread) = &layout.spread {
            bytes[1] = spread.spreading.mode.to_wire();
            bytes[25..29].copy_from_slice(&spread.spreading.half_mask().to_be_bytes());
            bytes[29..31].copy_from_slice(&spread.decoded_len.to_be_bytes());
            bytes[31] = spread.spreading.rotation.to_wire();
        }
        bytes
    }

    /// Returns `None` if the bytes are not valid metadata.
    pub(crate) fn decode(bytes: &[u8; METADATA_LEN]) -> Option<Self> {
        let kind = match bytes[0] {
            2 => Kind::OpenRequest,
            3 => Kind::OpenResponse,
            4 => Kind::CloseRequest,
            5 => Kind::CloseResponse,
            6 | DATA_TO_SERVER_LOW_ENTROPY => Kind::DataToServer,
            7 | DATA_TO_CLIENT_LOW_ENTROPY => Kind::DataToClient,
            8 => Kind::AckToServer,
            9 => Kind::AckToClient,
            _ => return None,
        };
        let mut header = Header::new(kind, u32_at(bytes, 6), u32_at(bytes, 10));
        let layout = if kind.is_session() {
            header.status = bytes[14];
            Self::session_layout(bytes)?
        } else {
            header.expected = u32_at(bytes, 14);
            header.window = u16_at(bytes, 18);
            header.remaining = bytes[20];
            Self::data_layout(bytes)?
        };
        Some(Self {
            header,
            layout,
            minute: u32_at(bytes, 2),
        })
    }

    fn session_layout(bytes: &[u8; METADATA_LEN]) -> Option<Layout> {
        let payload = u16_at(bytes, 15);
        (usize::from(payload) <= MAX_SESSION_PAYLOAD).then_some(Layout {
            middle_padding: 0,
            payload,
            end_padding: bytes[17],
            spread: None,
        })
    }

    fn data_layout(bytes: &[u8; METADATA_LEN]) -> Option<Layout> {
        let payload = u16_at(bytes, 22);
        let low_entropy = matches!(
            bytes[0],
            DATA_TO_SERVER_LOW_ENTROPY | DATA_TO_CLIENT_LOW_ENTROPY
        );
        let spread = if low_entropy {
            let spreading = Spreading::from_wire(bytes[1], u32_at(bytes, 25), bytes[31])?;
            let decoded_len = u16_at(bytes, 29);
            let expected_len = spreading.mode.encoded_len(usize::from(decoded_len));
            if decoded_len == 0 || usize::from(payload) != expected_len {
                return None;
            }
            Some(Spread {
                spreading,
                decoded_len,
            })
        } else {
            None
        };
        Some(Layout {
            middle_padding: bytes[21],
            payload,
            end_padding: bytes[24],
            spread,
        })
    }
}

fn u16_at(bytes: &[u8; METADATA_LEN], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8; METADATA_LEN], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(kind: Kind) -> Metadata {
        Metadata {
            header: Header {
                expected: 0x0102_0304,
                window: 0x0506,
                remaining: 7,
                ..Header::new(kind, 0x1122_3344, 0x5566_7788)
            },
            layout: Layout {
                middle_padding: 8,
                payload: 0x090a,
                end_padding: 11,
                spread: None,
            },
            minute: 0x0c0d_0e0f,
        }
    }

    #[test]
    fn data_is_laid_out_as_documented() {
        let bytes = plain(Kind::DataToServer).encode();
        let expected = [
            6, 0, 0x0c, 0x0d, 0x0e, 0x0f, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 1, 2, 3,
            4, 5, 6, 7, 8, 9, 10, 11, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(bytes, expected);
        assert_eq!(Metadata::decode(&bytes), Some(plain(Kind::DataToServer)));
    }

    #[test]
    fn opening_is_laid_out_as_documented() {
        let metadata = Metadata {
            header: Header {
                status: 1,
                ..Header::new(Kind::OpenRequest, 0x1122_3344, 5)
            },
            layout: Layout {
                middle_padding: 0,
                payload: 1024,
                end_padding: 9,
                spread: None,
            },
            minute: 3,
        };
        let bytes = metadata.encode();
        let expected = [
            2, 0, 0, 0, 0, 3, 0x11, 0x22, 0x33, 0x44, 0, 0, 0, 5, 1, 4, 0, 9,
        ];
        assert_eq!(bytes[..18], expected);
        assert_eq!(bytes[18..], [0; 14]);
        assert_eq!(Metadata::decode(&bytes), Some(metadata));
    }

    #[test]
    fn low_entropy_data_survives_a_round_trip() {
        let mut metadata = plain(Kind::DataToClient);
        metadata.layout.payload = 16;
        metadata.layout.spread = Some(Spread {
            spreading: Spreading::from_wire(1, 0x0f0f_0f0f, 0x30).unwrap(),
            decoded_len: 7,
        });
        let bytes = metadata.encode();
        assert_eq!((bytes[0], bytes[1], bytes[31]), (11, 1, 0x30));
        assert_eq!(Metadata::decode(&bytes), Some(metadata));

        let mut wrong_length = bytes;
        wrong_length[30] = 9;
        assert_eq!(Metadata::decode(&wrong_length), None);
        let mut empty = bytes;
        (empty[23], empty[30]) = (0, 0);
        assert_eq!(Metadata::decode(&empty), None);
        let mut unknown_mode = bytes;
        unknown_mode[1] = 9;
        assert_eq!(Metadata::decode(&unknown_mode), None);
    }

    #[test]
    fn refuses_unknown_kinds_and_oversized_openings() {
        for kind in [0, 1, 12, 255] {
            let mut bytes = plain(Kind::DataToClient).encode();
            bytes[0] = kind;
            assert_eq!(Metadata::decode(&bytes), None);
        }
        let mut bytes = [0; METADATA_LEN];
        bytes[0] = 3;
        bytes[15..17].copy_from_slice(&1025_u16.to_be_bytes());
        assert_eq!(Metadata::decode(&bytes), None);
    }

    #[test]
    fn any_bytes_are_safe_to_decode() {
        for _ in 0..2000 {
            let mut bytes = [0; METADATA_LEN];
            crate::random::fill(&mut bytes).unwrap();
            bytes[0] %= 13;
            let _ = Metadata::decode(&bytes);
        }
    }
}
