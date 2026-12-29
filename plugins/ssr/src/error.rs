//! Why a proxy cannot be set up, and why a server's data cannot be used.

use thiserror::Error;

/// Something in the proxy's options that cannot work.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SetupError {
    #[error("invalid options: {0}")]
    InvalidOptions(String),
    #[error("option `{0}` is not supported for ShadowsocksR")]
    UnsupportedOption(&'static str),
    #[error("unknown {layer} `{name}`; supported: {supported}")]
    UnknownMethod {
        layer: &'static str,
        name: String,
        supported: String,
    },
    #[error("a host name in `obfs-param` is longer than {0} bytes")]
    HostTooLong(usize),
}

/// A destination that cannot be written in an SSR request.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("the target host name is empty or longer than 255 bytes")]
pub struct InvalidTargetError;

/// Data from the server that breaks the protocol. The connection cannot go on after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum OpenError {
    #[error("a frame has an impossible length")]
    InvalidLength,
    #[error("a frame has a wrong checksum; check the password, cipher, protocol and obfs")]
    WrongChecksum,
    #[error("a frame has impossible padding")]
    InvalidPadding,
    #[error("the server refused the request or does not use this obfs")]
    UnexpectedReply,
    #[error("the server's obfs reply is longer than {0} bytes")]
    ReplyTooLong(usize),
    #[error("the server's obfs reply has a wrong signature; check the password and cipher")]
    WrongSignature,
    #[error("the packet is too short")]
    PacketTooShort,
    #[error("the packet does not hold a valid address")]
    InvalidAddress,
    #[error("this connection has carried as much as its cipher allows")]
    CipherExhausted,
}
