//! Decrypted parts of index files, the most recently used ones (ADR 0160). A plain index file is mapped into memory, so
//! reading it again costs nothing; a sealed one would be decrypted for every search. A part is a run of whole chunks,
//! as a read needed them.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Mutex, PoisonError},
};

use tantivy::directory::OwnedBytes;

/// A part of a file: the file's salt, which names it, its first chunk and how many follow it.
pub type Part = ([u8; 32], u64, u64);

#[derive(Default)]
struct Parts {
    by_part: HashMap<Part, (OwnedBytes, u64)>,
    /// Each part by when it was last used.
    by_use: BTreeMap<u64, Part>,
    bytes: usize,
    clock: u64,
}

/// At most `budget` bytes of parts.
pub struct Cache {
    budget: usize,
    parts: Mutex<Parts>,
}

impl Cache {
    #[must_use]
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            parts: Mutex::default(),
        }
    }

    /// The content of `part`, if it is kept.
    pub fn get(&self, part: &Part) -> Option<OwnedBytes> {
        let mut parts = self.parts.lock().unwrap_or_else(PoisonError::into_inner);
        let parts = &mut *parts;
        let (bytes, used) = parts.by_part.get_mut(part)?;
        parts.by_use.remove(used);
        parts.clock += 1;
        *used = parts.clock;
        parts.by_use.insert(parts.clock, *part);
        Some(bytes.clone())
    }

    /// Keeps `bytes` as the content of `part`, in place of the parts not used for the longest time. One that would take
    /// more than a quarter of the cache, such as a merge's, is not kept.
    pub fn put(&self, part: Part, bytes: &OwnedBytes) {
        if bytes.len() > self.budget / 4 {
            return;
        }
        let mut parts = self.parts.lock().unwrap_or_else(PoisonError::into_inner);
        let parts = &mut *parts;
        parts.clock += 1;
        let entry = (bytes.clone(), parts.clock);
        if let Some((old, used)) = parts.by_part.insert(part, entry) {
            parts.bytes -= old.len();
            parts.by_use.remove(&used);
        }
        parts.by_use.insert(parts.clock, part);
        parts.bytes += bytes.len();
        while parts.bytes > self.budget {
            let Some((_, oldest)) = parts.by_use.pop_first() else {
                break;
            };
            if let Some((old, _)) = parts.by_part.remove(&oldest) {
                parts.bytes -= old.len();
            }
        }
    }
}

#[cfg(test)]
mod tests;
