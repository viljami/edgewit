//! The `_bulk` body a request's metrics become.

use base64::{Engine as _, prelude::BASE64_URL_SAFE_NO_PAD};
use ring::digest::{SHA256, digest};
use serde_json::json;

use edgewit_metrics::Document;

use super::{Refusal, body::too_large};
use crate::pressure::Held;

/// How much of a document's hash is its id: 120 bits, in 20 characters as the ids Edgewit makes itself.
const ID_BYTES: usize = 15;

/// The lines of a `_bulk` that creates a document for each data point.
pub struct Batch {
    index: String,
    lines: Vec<u8>,
    max: usize,
    held: Held,
}

impl Batch {
    /// A batch for `index` of at most `max` bytes, which `held` counts as the node's writes.
    pub const fn new(index: String, max: usize, held: Held) -> Self {
        Self {
            index,
            lines: Vec::new(),
            max,
            held,
        }
    }

    /// Adds `document`. Its id is made of what it says, so that a client that sends a request again, because it never
    /// saw the answer, does not store it twice.
    ///
    /// # Errors
    ///
    /// 413 past the batch's size, and 429 past `indexing_pressure.memory.limit`.
    pub fn add(&mut self, document: &Document<'_>) -> Result<(), Refusal> {
        let source = serde_json::to_vec(document).map_err(|err| Refusal::from(err.to_string()))?;
        let hash = digest(&SHA256, &source);
        let id = BASE64_URL_SAFE_NO_PAD.encode(&hash.as_ref()[..ID_BYTES]);
        let action = json!({"create": {"_index": self.index, "_id": id}}).to_string();
        let added = action.len() + source.len() + 2;
        if self.lines.len() + added > self.max {
            return Err(too_large());
        }
        self.held.add(u64::try_from(added).unwrap_or(u64::MAX))?;
        for line in [action.as_bytes(), &source] {
            self.lines.extend_from_slice(line);
            self.lines.push(b'\n');
        }
        Ok(())
    }

    /// The lines, and what counts them until it is dropped.
    pub fn into_parts(self) -> (Vec<u8>, Held) {
        (self.lines, self.held)
    }
}

#[cfg(test)]
mod tests;
