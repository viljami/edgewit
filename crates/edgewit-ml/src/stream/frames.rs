//! The frames in which services of AWS stream: the lengths of a frame and of its headers and a checksum of both, four bytes
//! each, then the headers, the payload and another checksum. The connection takes care that the bytes are right.
//! <https://smithy.io/2.0/aws/amazon-eventstream.html>

use crate::Refusal;

/// The bytes before the headers, and those after the payload.
const HEAD: usize = 12;
const TAIL: usize = 4;

/// The most bytes that a frame may have, as AWS says.
const MOST: usize = 25 * 1024 * 1024;

/// A message of the server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frame {
    /// What it is about.
    pub event: String,
    /// What went wrong, when it says that.
    pub exception: Option<String>,
    pub payload: Vec<u8>,
}

/// The frames as they come.
#[derive(Debug, Default)]
pub struct Frames(Vec<u8>);

fn number(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .fold(0, |number, byte| number * 256 + usize::from(*byte))
}

fn damaged() -> Refusal {
    Refusal::status(502, "the model server streams something that is no answer")
}

/// The first `count` bytes of `from`, which loses them.
fn cut<'a>(from: &mut &'a [u8], count: usize) -> Result<&'a [u8], Refusal> {
    let (first, rest) = from.split_at_checked(count).ok_or_else(damaged)?;
    *from = rest;
    Ok(first)
}

/// A header's text, if it is one.
fn value<'a>(headers: &mut &'a [u8]) -> Result<Option<&'a [u8]>, Refusal> {
    let kind = number(cut(headers, 1)?);
    let size = match kind {
        0 | 1 => 0,
        2 => 1,
        3 => 2,
        4 => 4,
        5 | 8 => 8,
        6 | 7 => number(cut(headers, 2)?),
        9 => 16,
        _ => return Err(damaged()),
    };
    let value = cut(headers, size)?;
    Ok((kind == 7).then_some(value))
}

impl Frame {
    fn read(mut headers: &[u8], payload: &[u8]) -> Result<Self, Refusal> {
        let mut frame = Self {
            payload: payload.to_vec(),
            ..Self::default()
        };
        while !headers.is_empty() {
            let size = number(cut(&mut headers, 1)?);
            let name = cut(&mut headers, size)?;
            let Some(value) = value(&mut headers)? else {
                continue;
            };
            let value = String::from_utf8_lossy(value).into_owned();
            match name {
                b":event-type" => frame.event = value,
                b":exception-type" | b":error-code" => frame.exception = Some(value),
                _ => {}
            }
        }
        Ok(frame)
    }
}

impl Frames {
    /// The frames that end within `bytes`.
    ///
    /// # Errors
    ///
    /// The bytes are no frames.
    pub fn read(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, Refusal> {
        self.0.extend_from_slice(bytes);
        let mut frames = Vec::new();
        let mut from = 0;
        while let Some(head) = self.0.get(from..from + HEAD) {
            let (all, headers) = (number(&head[..4]), number(&head[4..8]));
            if all > MOST || all < HEAD + headers + TAIL {
                return Err(damaged());
            }
            let Some(frame) = self.0.get(from..from + all) else {
                break;
            };
            let (headers, payload) = frame[HEAD..all - TAIL].split_at(headers);
            frames.push(Frame::read(headers, payload)?);
            from += all;
        }
        self.0.drain(..from);
        Ok(frames)
    }
}

#[cfg(test)]
pub mod tests;
