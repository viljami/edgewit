//! What searches worked out of a segment, kept for the searches after them.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use tantivy::{SegmentReader, index::SegmentId};

use crate::breaker::{self, Held};

/// Something for each path of each segment.
pub struct Kept<T> {
    all: Mutex<All<T>>,
    /// The part of the memory for searches (`indices.breaker.request.limit`) that it may take: one in so many.
    part: u64,
}

struct All<T> {
    found: BTreeMap<(SegmentId, String), (T, Held)>,
    bytes: u64,
}

impl<T: Clone> Kept<T> {
    /// Keeps nothing yet, and at most one in `part` of the memory for searches.
    #[must_use]
    pub const fn new(part: u64) -> Self {
        let all = All {
            found: BTreeMap::new(),
            bytes: 0,
        };
        Self {
            all: Mutex::new(all),
            part,
        }
    }

    /// What is kept for `path` in the segment `reader`.
    #[must_use]
    pub fn get(&self, reader: &SegmentReader, path: &str) -> Option<T> {
        let all = self.all.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (reader.segment_id(), path.to_owned());
        all.found.get(&key).map(|(found, _)| found.clone())
    }

    /// Keeps `found`, which takes `bytes`, if there is memory for it.
    pub fn keep(&self, reader: &SegmentReader, path: &str, found: T, bytes: usize) {
        let mut all = self.all.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (reader.segment_id(), path.to_owned());
        all.keep(key, found, bytes, breaker::stats().0 / self.part);
    }
}

impl<T> All<T> {
    /// Keeps `found`, which takes `bytes`, unless that is over `limit`. When there is no place left for it, all others
    /// go: they may be of segments that were merged away.
    fn keep(&mut self, key: (SegmentId, String), found: T, bytes: usize, limit: u64) {
        let size = u64::try_from(bytes).unwrap_or(u64::MAX);
        if size > limit {
            return;
        }
        if self.bytes.saturating_add(size) > limit {
            self.found.clear();
            self.bytes = 0;
        }
        if let Ok(held) = breaker::hold(bytes, "fielddata")
            && self.found.insert(key, (found, held)).is_none()
        {
            self.bytes += size;
        }
    }
}

#[cfg(test)]
mod tests;
