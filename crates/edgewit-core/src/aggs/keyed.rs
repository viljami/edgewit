//! The buckets of a `terms`, `histogram` or `date_histogram` aggregation, by key.
//!
//! While a shard collects, a document's value usually maps to a small number in its segment, its slot: a keyword's
//! ordinal, or the index of a number's bucket counted from the segment's smallest value. A per-segment cache from
//! slot to bucket lets most documents find their bucket without building, comparing or allocating a key.

use std::collections::BTreeMap;

use tantivy::SegmentOrdinal;

use super::{state::Bucket, values::Key};

/// Slots past this many are not cached: the cache would cost more memory than the lookups it saves.
pub const MAX_SLOTS: usize = 1 << 16;

const UNKNOWN: u32 = u32::MAX;

/// Buckets in the order they were created, found by key or, within a segment, by slot.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Keyed {
    index: BTreeMap<Key, u32>,
    buckets: Vec<Bucket>,
    /// The segment `cache` holds slots of; a per-segment cache, so it never travels between nodes.
    #[serde(skip)]
    segment: Option<SegmentOrdinal>,
    /// Each slot's bucket in `buckets`, or `UNKNOWN`.
    #[serde(skip)]
    cache: Vec<u32>,
}

impl Keyed {
    /// The bucket of `key`, made by `make` if there is none yet.
    pub fn bucket(&mut self, key: Key, make: impl FnOnce() -> Bucket) -> &mut Bucket {
        let position = self.position(key, make);
        &mut self.buckets[position]
    }

    /// The bucket of `slot` (one of `slots`) in `segment`. The first time a slot is seen in a segment, `key` gives
    /// its key, and `make` the bucket if the key is new.
    pub fn slot(
        &mut self,
        segment: SegmentOrdinal,
        slots: usize,
        slot: usize,
        key: impl FnOnce() -> Key,
        make: impl FnOnce() -> Bucket,
    ) -> &mut Bucket {
        if self.segment != Some(segment) {
            self.segment = Some(segment);
            self.cache.clear();
            self.cache.resize(slots, UNKNOWN);
        }
        let mut position = self.cache[slot];
        if position == UNKNOWN {
            position = u32::try_from(self.position(key(), make)).unwrap_or(UNKNOWN);
            self.cache[slot] = position;
        }
        &mut self.buckets[usize::try_from(position).unwrap_or(usize::MAX)]
    }

    fn position(&mut self, key: Key, make: impl FnOnce() -> Bucket) -> usize {
        let next = u32::try_from(self.buckets.len()).unwrap_or(UNKNOWN);
        let position = *self.index.entry(key).or_insert(next);
        if position == next {
            self.buckets.push(make());
        }
        usize::try_from(position).unwrap_or(usize::MAX)
    }

    /// The buckets in key order.
    #[must_use]
    pub fn into_sorted(self) -> Vec<(Key, Bucket)> {
        let mut buckets: Vec<Option<Bucket>> = self.buckets.into_iter().map(Some).collect();
        self.index
            .into_iter()
            .filter_map(|(key, position)| {
                let bucket = buckets.get_mut(usize::try_from(position).ok()?)?.take()?;
                Some((key, bucket))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
