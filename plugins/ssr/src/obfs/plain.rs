//! `plain`: no disguise.

use karvon_plugin_kit::{Open, Plain as Unchanged, Seal};

use super::{Obfs, ObfsConnection, ObfsMethod, ObfsOpen};
use crate::error::OpenError;

pub(super) const PLAIN: ObfsMethod = ObfsMethod {
    name: "plain",
    overhead: 0,
    new: |_| Ok(Box::new(Plain)),
};

struct Plain;

impl Obfs for Plain {
    fn connect(&self) -> ObfsConnection {
        ObfsConnection {
            hello: Vec::new(),
            answer: None,
            seal: Box::new(Plain),
            open: Box::new(Plain),
        }
    }
}

impl Seal for Plain {
    fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) {
        Unchanged.seal(plain, wire);
    }
}

impl Open for Plain {
    type Error = OpenError;

    fn open(&mut self, wire: &[u8], plain: &mut Vec<u8>) -> Result<(), OpenError> {
        plain.extend_from_slice(wire);
        Ok(())
    }
}

impl ObfsOpen for Plain {
    fn has_replied(&self) -> bool {
        true
    }
}
