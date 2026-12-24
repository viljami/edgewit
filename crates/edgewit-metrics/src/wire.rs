//! Reading and writing protobuf's binary format, as far as OTLP and Prometheus use it: a message is a run of numbered
//! fields. A reader walks the fields where they are, so a message costs no memory beyond what its fields are turned into.
//! <https://protobuf.dev/programming-guides/encoding/>

use crate::limits;

/// The bytes are no protobuf message, or a field is not of its type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Malformed;

/// A field's value as its wire type gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Value<'a> {
    Varint(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
    Fixed32,
}

impl<'a> Value<'a> {
    pub(crate) fn bytes(self) -> Result<&'a [u8], Malformed> {
        match self {
            Self::Bytes(bytes) => Ok(bytes),
            _ => Err(Malformed),
        }
    }

    /// Text; bytes that are not UTF-8 become `�`.
    pub(crate) fn text(self) -> Result<String, Malformed> {
        Ok(String::from_utf8_lossy(self.bytes()?).into_owned())
    }

    pub(crate) fn varint(self) -> Result<u64, Malformed> {
        match self {
            Self::Varint(value) => Ok(value),
            _ => Err(Malformed),
        }
    }

    /// A `uint32` or an enum. A larger number keeps its low half, as protobuf readers do.
    pub(crate) fn uint32(self) -> Result<u32, Malformed> {
        let low = self.varint()? & u64::from(u32::MAX);
        u32::try_from(low).map_err(|_| Malformed)
    }

    /// A `sint32`: zigzag encoded.
    pub(crate) fn sint32(self) -> Result<i32, Malformed> {
        let zigzag = self.uint32()?;
        let half = (zigzag >> 1).cast_signed();
        Ok(if zigzag & 1 == 0 { half } else { !half })
    }

    pub(crate) fn fixed64(self) -> Result<u64, Malformed> {
        match self {
            Self::Fixed64(value) => Ok(value),
            _ => Err(Malformed),
        }
    }

    pub(crate) fn double(self) -> Result<f64, Malformed> {
        self.fixed64().map(f64::from_bits)
    }

    /// Adds the numbers of a repeated `fixed64` field: packed into one value, or one of them.
    pub(crate) fn fixed64s(self, into: &mut Vec<u64>) -> Result<(), Malformed> {
        let Self::Bytes(packed) = self else {
            into.push(self.fixed64()?);
            return Ok(());
        };
        let (numbers, rest) = packed.as_chunks::<8>();
        if !rest.is_empty() {
            return Err(Malformed);
        }
        into.extend(numbers.iter().copied().map(u64::from_le_bytes));
        Ok(())
    }

    /// Adds the numbers of a repeated `uint64` field: packed into one value, or one of them.
    pub(crate) fn varints(self, into: &mut Vec<u64>) -> Result<(), Malformed> {
        let Self::Bytes(mut packed) = self else {
            into.push(self.varint()?);
            return Ok(());
        };
        while !packed.is_empty() {
            into.push(varint(&mut packed)?);
        }
        Ok(())
    }
}

/// The fields of a message, each with its number, in the order they were written.
#[derive(Debug)]
pub(crate) struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    pub(crate) const fn new(message: &'a [u8]) -> Self {
        Self(message)
    }

    fn read(&mut self) -> Result<(u64, Value<'a>), Malformed> {
        let key = varint(&mut self.0)?;
        let value = match key & 7 {
            0 => Value::Varint(varint(&mut self.0)?),
            1 => {
                let (number, rest) = self.0.split_first_chunk().ok_or(Malformed)?;
                self.0 = rest;
                Value::Fixed64(u64::from_le_bytes(*number))
            }
            2 => {
                let length = usize::try_from(varint(&mut self.0)?).map_err(|_| Malformed)?;
                Value::Bytes(self.0.split_off(..length).ok_or(Malformed)?)
            }
            5 => {
                self.0.split_off(..4).ok_or(Malformed)?;
                Value::Fixed32
            }
            _ => return Err(Malformed),
        };
        Ok((key >> 3, value))
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = Result<(u64, Value<'a>), Malformed>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.0.is_empty() {
            return None;
        }
        let read = self.read();
        if read.is_err() {
            self.0 = &[];
        }
        Some(read)
    }
}

/// Refuses `message` when a list of its, the fields `lists`, is too long, or `what` it says besides is too large. Bytes that are no
/// message are left to who reads them.
pub(crate) fn check(message: &[u8], what: &str, lists: &[u64]) -> Result<(), String> {
    let (mut entries, mut bytes) = (0, 0);
    for (number, value) in Fields::new(message).map_while(Result::ok) {
        if lists.contains(&number) {
            entries += 1;
        } else {
            // A field takes at least two bytes.
            bytes += 2 + value.bytes().map_or(0, <[u8]>::len);
        }
    }
    limits::list(entries)?;
    limits::message(what, bytes)
}

/// Takes a varint off the front of `bytes`.
fn varint(bytes: &mut &[u8]) -> Result<u64, Malformed> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.split_off_first().ok_or(Malformed)?;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(Malformed)
}

/// Appends `value` as a varint.
fn push_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let low = u8::try_from(value & 0x7f).unwrap_or_default();
        value >>= 7;
        if value == 0 {
            out.push(low);
            return;
        }
        out.push(low + 0x80);
    }
}

/// Appends the integer field `number`.
pub fn push_integer(out: &mut Vec<u8>, number: u64, value: u64) {
    push_varint(out, number << 3);
    push_varint(out, value);
}

/// Appends the `double` field `number`.
pub fn push_double(out: &mut Vec<u8>, number: u64, value: f64) {
    push_varint(out, (number << 3) + 1);
    out.extend_from_slice(&value.to_le_bytes());
}

/// Appends the text or message field `number`.
pub fn push_bytes(out: &mut Vec<u8>, number: u64, bytes: &[u8]) {
    push_varint(out, (number << 3) + 2);
    push_varint(out, u64::try_from(bytes.len()).unwrap_or(u64::MAX));
    out.extend_from_slice(bytes);
}

#[cfg(test)]
mod tests;
