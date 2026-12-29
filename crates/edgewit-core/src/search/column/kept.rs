//! What searches worked out of a segment, kept for the searches after them.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use tantivy::{Searcher, SegmentReader, index::SegmentId};

use crate::breaker::{Held, kinds::FIELDDATA};

/// Something for each path of each segment.
pub struct Kept<T> {
    all: Mutex<All<T>>,
    /// The part of `indices.breaker.fielddata.limit` that it may take: one in so many.
    part: u64,
}

struct All<T> {
    found: BTreeMap<Key, (T, Place)>,
    bytes: u64,
}

/// A segment, and a path in it.
type Key = (SegmentId, String);

/// The bytes that are kept for each, everywhere.
static SIZES: Mutex<BTreeMap<Key, u64>> = Mutex::new(BTreeMap::new());

/// The memory of one thing that is kept.
struct Place {
    key: Key,
    bytes: u64,
    _held: Held,
}

impl Place {
    fn new(key: Key, bytes: u64, held: Held) -> Self {
        let mut sizes = SIZES.lock().unwrap_or_else(PoisonError::into_inner);
        *sizes.entry(key.clone()).or_default() += bytes;
        Self {
            key,
            bytes,
            _held: held,
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut sizes = SIZES.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(size) = sizes.get_mut(&self.key) {
            *size -= self.bytes;
            if *size == 0 {
                sizes.remove(&self.key);
            }
        }
    }
}

/// The bytes that are kept for each path of the segments that `searcher` reads.
#[must_use]
pub fn sizes(searcher: &Searcher) -> BTreeMap<String, u64> {
    let sizes = SIZES.lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = BTreeMap::new();
    for reader in searcher.segment_readers() {
        let segment = reader.segment_id();
        let of_it = sizes.range((segment, String::new())..);
        for ((_, path), bytes) in of_it.take_while(|((of, _), _)| *of == segment) {
            *all.entry(path.clone()).or_default() += bytes;
        }
    }
    all
}

impl<T: Clone> Kept<T> {
    /// Keeps nothing yet, and at most one in `part` of `indices.breaker.fielddata.limit`.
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
        all.keep(key, found, bytes, FIELDDATA.room() / self.part);
    }
}

impl<T> All<T> {
    /// Keeps `found`, which takes `bytes`, unless that is over `limit`. When there is no place left for it, all others
    /// go: they may be of segments that were merged away.
    fn keep(&mut self, key: Key, found: T, bytes: usize, limit: u64) {
        let size = u64::try_from(bytes).unwrap_or(u64::MAX);
        if size > limit {
            return;
        }
        if self.bytes.saturating_add(size) > limit {
            self.found.clear();
            self.bytes = 0;
        }
        if let Ok(held) = FIELDDATA.hold(size, "fielddata") {
            let place = Place::new(key.clone(), size, held);
            if self.found.insert(key, (found, place)).is_none() {
                self.bytes += size;
            }
        }
    }
}

#[cfg(test)]
mod tests;
