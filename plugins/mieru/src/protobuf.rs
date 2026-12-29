//! Reads the few parts of the protobuf format that a traffic pattern uses.

/// One field of a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Value<'a> {
    Number(u64),
    /// Text or a nested message.
    Bytes(&'a [u8]),
    /// A fixed-size number, which traffic patterns do not use.
    Other,
}

/// The message ended early or is not protobuf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Malformed;

/// Goes through the fields of a message. Stops after the first malformed one.
#[derive(Clone, Debug)]
pub(crate) struct Fields<'a> {
    rest: &'a [u8],
}

impl<'a> Fields<'a> {
    pub(crate) fn new(message: &'a [u8]) -> Self {
        Self { rest: message }
    }

    fn field(&mut self) -> Result<(u64, Value<'a>), Malformed> {
        let tag = self.varint()?;
        let value = match tag & 7 {
            0 => Value::Number(self.varint()?),
            1 => {
                self.take(8)?;
                Value::Other
            }
            2 => {
                let len = usize::try_from(self.varint()?).map_err(|_| Malformed)?;
                Value::Bytes(self.take(len)?)
            }
            5 => {
                self.take(4)?;
                Value::Other
            }
            _ => return Err(Malformed),
        };
        Ok((tag >> 3, value))
    }

    fn varint(&mut self) -> Result<u64, Malformed> {
        let mut number = 0;
        for shift in (0..u64::BITS).step_by(7) {
            let byte = self.take(1)?[0];
            number |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(number);
            }
        }
        Err(Malformed)
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], Malformed> {
        let (taken, rest) = self.rest.split_at_checked(len).ok_or(Malformed)?;
        self.rest = rest;
        Ok(taken)
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = Result<(u64, Value<'a>), Malformed>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        let field = self.field();
        if field.is_err() {
            self.rest = &[];
        }
        Some(field)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(message: &[u8]) -> Result<Vec<(u64, Value<'_>)>, Malformed> {
        Fields::new(message).collect()
    }

    #[test]
    fn reads_every_kind_of_field() {
        let message = [
            0x08, 0x96, 0x01, // field 1, number 150
            0x12, 0x02, b'h', b'i', // field 2, text
            0x1d, 1, 2, 3, 4, // field 3, fixed 32 bits
            0x21, 1, 2, 3, 4, 5, 6, 7, 8, // field 4, fixed 64 bits
        ];
        assert_eq!(
            read(&message).unwrap(),
            [
                (1, Value::Number(150)),
                (2, Value::Bytes(b"hi")),
                (3, Value::Other),
                (4, Value::Other),
            ]
        );
        assert_eq!(read(&[]).unwrap(), []);
    }

    #[test]
    fn refuses_what_is_cut_or_unknown() {
        for message in [
            &[0x08][..],
            &[0x08, 0x96],
            &[0x12, 0x03, b'h', b'i'],
            &[
                0x12, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01,
            ],
            &[0x1d, 1, 2, 3],
            &[0x21, 1, 2, 3],
            &[0x0b],
            &[0xff; 20],
        ] {
            assert_eq!(read(message), Err(Malformed), "{message:?}");
        }
    }
}
