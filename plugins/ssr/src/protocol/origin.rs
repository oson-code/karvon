//! `origin`: plain Shadowsocks without a protocol layer.

use karvon_plugin_kit::{Open, Plain, Seal};

use super::{Protocol, ProtocolConnection, ProtocolMethod};
use crate::error::OpenError;

pub(super) const ORIGIN: ProtocolMethod = ProtocolMethod {
    name: "origin",
    new: |_| Box::new(Origin),
};

struct Origin;

impl Protocol for Origin {
    fn connect(&self, _iv: &[u8], request: &[u8]) -> ProtocolConnection {
        ProtocolConnection {
            first: request.to_vec(),
            seal: Box::new(Origin),
            open: Box::new(Origin),
        }
    }

    fn seal_packet(&self, plain: &[u8]) -> Vec<u8> {
        plain.to_vec()
    }

    fn open_packet(&self, packet: &[u8]) -> Result<Vec<u8>, OpenError> {
        Ok(packet.to_vec())
    }
}

impl Seal for Origin {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        Plain.seal(plain, wire);
    }
}

impl Open for Origin {
    type Error = OpenError;

    fn open(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<(), OpenError> {
        plain.extend_from_slice(wire);
        Ok(())
    }
}
