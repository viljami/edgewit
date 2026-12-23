//! Reading DER (ITU-T X.690), just enough to take a public key out of its PEM file.

/// The tags of the values a public key consists of.
pub const INTEGER: u8 = 0x02;
pub const BIT_STRING: u8 = 0x03;
pub const OBJECT_ID: u8 = 0x06;
pub const SEQUENCE: u8 = 0x30;
/// What is there only when it differs from its default, `[0]`.
pub const CONTEXT_0: u8 = 0xa0;

/// Values one after the other, read from the front.
#[derive(Debug, Clone, Copy)]
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    /// The content of the next value, which must have the tag `tag`.
    pub fn value(&mut self, tag: u8) -> Option<&'a [u8]> {
        let (&found, rest) = self.0.split_first()?;
        let (&first, rest) = rest.split_first()?;
        if found != tag {
            return None;
        }
        // A length up to 127 is one byte; a longer one says how many bytes follow with it.
        let (length, rest) = if first < 0x80 {
            (usize::from(first), rest)
        } else {
            let (bytes, rest) = rest.split_at_checked(usize::from(first & 0x7f))?;
            if bytes.is_empty() || bytes.len() > 4 {
                return None;
            }
            let length = bytes
                .iter()
                .fold(0, |length, byte| length << 8 | usize::from(*byte));
            (length, rest)
        };
        let (value, rest) = rest.split_at_checked(length)?;
        self.0 = rest;
        Some(value)
    }

    /// The next integer, without the zero that marks it as positive.
    pub fn unsigned(&mut self) -> Option<&'a [u8]> {
        let value = self.value(INTEGER)?;
        Some(value.strip_prefix(&[0]).unwrap_or(value))
    }
}

#[cfg(test)]
mod tests;
