use std::convert::Infallible;
use std::fmt::Display;

/// Turns what the client sends into what the server expects.
pub trait Seal {
    /// Appends the wire form of `plain` to `wire`. An empty `plain` appends nothing.
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>);

    /// Appends whatever the protocol sends when the client has finished.
    fn finish(&mut self, _wire: &mut Vec<u8>) {}
}

/// Turns what the server sends into what the client expects.
pub trait Open {
    /// Why the server's data cannot be used.
    type Error: Display;

    /// Takes the next bytes from the server, cut at any point, and appends what they contain for
    /// the client to `plain`. Incomplete data is kept until the rest arrives.
    ///
    /// # Errors
    ///
    /// Fails if the data is not valid; the connection has to be closed then.
    fn open(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<(), Self::Error>;
}

/// A protocol that leaves the traffic as it is, such as a tunnel after its handshake.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Plain;

impl Seal for Plain {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        wire.extend_from_slice(plain);
    }
}

impl Open for Plain {
    type Error = Infallible;

    fn open(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<(), Infallible> {
        plain.extend_from_slice(wire);
        Ok(())
    }
}
