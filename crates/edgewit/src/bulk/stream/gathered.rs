//! The lines of a stream that wait to be written: `_bulk` reads them again, so here they only have to end where an operation
//! ends.

use axum::body::Bytes;
use serde::{Deserialize, de::IgnoredAny};

/// The body as far as it has arrived and is not written.
#[derive(Debug, Default)]
pub(super) struct Gathered {
    bytes: Vec<u8>,
    /// How many operations end in `bytes`, and where the last one does.
    operations: usize,
    end: usize,
    /// Where the line begins that is read next, and how much of it was looked at for its end.
    line: usize,
    looked: usize,
    /// Whether that line is the document of the action before it.
    is_source: bool,
}

impl Gathered {
    /// Adds what has arrived; lines may go on in the next chunk.
    pub fn chunk(&mut self, chunk: &[u8]) {
        self.bytes.extend_from_slice(chunk);
        while let Some(length) = self.bytes[self.looked..]
            .iter()
            .position(|&byte| byte == b'\n')
        {
            let line = &self.bytes[self.line..self.looked + length];
            // `_bulk` passes over an empty line between two operations.
            let ends = self.is_source || !(line.trim_ascii().is_empty() || has_source(line));
            self.is_source = !ends && !line.trim_ascii().is_empty();
            self.line = self.looked + length + 1;
            self.looked = self.line;
            if ends {
                self.operations += 1;
                self.end = self.line;
            }
        }
        self.looked = self.bytes.len();
    }

    /// How many whole operations wait.
    pub const fn operations(&self) -> usize {
        self.operations
    }

    /// How many bytes they have.
    pub const fn bytes(&self) -> usize {
        self.end
    }

    /// How many bytes have arrived of the operation that has not ended.
    pub fn unfinished(&self) -> u64 {
        u64::try_from(self.bytes.len() - self.end).unwrap_or(u64::MAX)
    }

    /// The whole operations.
    pub fn take(&mut self) -> Bytes {
        let rest = self.bytes.split_off(self.end);
        self.line -= self.end;
        self.looked -= self.end;
        self.end = 0;
        self.operations = 0;
        std::mem::replace(&mut self.bytes, rest).into()
    }

    /// Everything, with what was not finished. Nothing if that is only empty lines.
    pub fn rest(&mut self) -> Bytes {
        let rest = std::mem::take(self).bytes;
        if rest.trim_ascii().is_empty() {
            return Bytes::new();
        }
        rest.into()
    }
}

/// The actions that a document follows.
#[derive(Deserialize)]
struct WithSource {
    create: Option<IgnoredAny>,
    index: Option<IgnoredAny>,
    update: Option<IgnoredAny>,
}

/// Whether a document follows the action in `line`. None does after one that `_bulk` cannot read: it refuses it.
fn has_source(line: &[u8]) -> bool {
    serde_json::from_slice::<WithSource>(line)
        .is_ok_and(|action| action.create.or(action.index).or(action.update).is_some())
}

#[cfg(test)]
mod tests;
