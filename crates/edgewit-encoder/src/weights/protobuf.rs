//! Protocol Buffers, as far as ONNX files need them: fields in a row, read from a file without holding it.

use std::io::{self, BufRead, Seek};

/// A field: its number, and what follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    pub number: u64,
    pub value: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    Number(u64),
    /// Four bytes, which may be a fraction.
    Four([u8; 4]),
    Eight([u8; 8]),
    /// So many bytes follow.
    Bytes(u64),
}

fn damaged() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "the file is damaged")
}

/// Reads one number.
///
/// # Errors
///
/// The file ends, or the number has too many bytes.
pub fn number(from: &mut impl BufRead) -> io::Result<u64> {
    let mut number = 0;
    for shift in (0..64).step_by(7) {
        let mut byte = [0];
        from.read_exact(&mut byte)?;
        number |= u64::from(byte[0] & 0x7f) << shift;
        if byte[0] < 0x80 {
            return Ok(number);
        }
    }
    Err(damaged())
}

/// A message: the fields up to `end`.
#[derive(Debug)]
pub struct Message<'a, R> {
    pub from: &'a mut R,
    end: u64,
}

impl<'a, R: BufRead + Seek> Message<'a, R> {
    /// The message in the next `size` bytes.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub fn new(from: &'a mut R, size: u64) -> io::Result<Self> {
        let end = from.stream_position()?.checked_add(size);
        Ok(Self {
            from,
            end: end.ok_or_else(damaged)?,
        })
    }

    /// The next field, when there is one. What it holds has to be read or passed over before the next call.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or is damaged.
    pub fn next(&mut self) -> io::Result<Option<Field>> {
        if self.from.stream_position()? >= self.end {
            return Ok(None);
        }
        let key = number(self.from)?;
        let value = match key & 7 {
            0 => Value::Number(number(self.from)?),
            1 => {
                let mut bytes = [0; 8];
                self.from.read_exact(&mut bytes)?;
                Value::Eight(bytes)
            }
            2 => {
                let size = number(self.from)?;
                let left = self.end.saturating_sub(self.from.stream_position()?);
                if size > left {
                    return Err(damaged());
                }
                Value::Bytes(size)
            }
            5 => {
                let mut bytes = [0; 4];
                self.from.read_exact(&mut bytes)?;
                Value::Four(bytes)
            }
            _ => return Err(damaged()),
        };
        Ok(Some(Field {
            number: key >> 3,
            value,
        }))
    }

    /// Passes over what `value` holds.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub fn pass(&mut self, value: Value) -> io::Result<()> {
        if let Value::Bytes(size) = value {
            let size = i64::try_from(size).map_err(|_| damaged())?;
            self.from.seek_relative(size)?;
        }
        Ok(())
    }

    /// The next `size` bytes.
    ///
    /// # Errors
    ///
    /// The file ends before.
    pub fn bytes(&mut self, size: u64) -> io::Result<Vec<u8>> {
        let mut bytes = vec![0; usize::try_from(size).map_err(|_| damaged())?];
        self.from.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    /// The next `size` bytes as a text.
    ///
    /// # Errors
    ///
    /// The file ends before.
    pub fn text(&mut self, size: u64) -> io::Result<String> {
        Ok(String::from_utf8_lossy(&self.bytes(size)?).into_owned())
    }
}

#[cfg(test)]
mod tests;
