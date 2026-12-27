//! The buckets of a `terms`, `histogram` or `date_histogram` aggregation, by key.
//!
//! While a shard collects, a document's value usually maps to a small number in its segment, its slot: a keyword's
//! ordinal, or the index of a number's bucket counted from the segment's smallest value. A per-segment cache from
//! slot to bucket lets most documents find their bucket without building, comparing or allocating a key.
//!
//! The cache starts as a map of the slots seen, and becomes a list of every slot only once a good part of them was
//! seen (ADR 0103): with a list from the start, a bucket per value of one field would each hold a list as long as
//! another field has values, although each bucket sees only a few of them.

use std::collections::{BTreeMap, HashMap};

use tantivy::SegmentOrdinal;

use super::{leaves::Leaves, request::Agg, state::Bucket, values::Key};
use crate::breaker;

/// Numbers whose slots would be more than this many have none, and a block is not counted per slot past it: both would
/// take memory for every slot, although few may be in use.
pub const MAX_SLOTS: usize = 1 << 16;

/// The cache becomes a list once one slot in this many was seen: from there on the list is the smaller of the two.
const SLOTS_PER_SEEN: usize = 4;
/// Up to this many slots the cache is a list from the start.
const FEW_SLOTS: usize = 64;
/// About what the map keeps for one slot seen.
const SEEN: usize = 16;
/// About what one bucket keeps besides its key's text and its sub-aggregations: its place in the index and in the list
/// of buckets, which grows by doubling.
pub(super) const BUCKET: usize = 96 + 2 * size_of::<Bucket>();

/// What the first bucket takes besides: the index makes room for eleven keys and the list for four buckets.
const FIRST: usize = 11 * size_of::<(Key, u32)>() + 4 * size_of::<Bucket>();

const UNKNOWN: u32 = u32::MAX;

/// Buckets in the order they were created, found by key or, within a segment, by slot.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Keyed {
    index: BTreeMap<Key, u32>,
    buckets: Vec<Bucket>,
    /// The segment `cache` holds slots of; a per-segment cache, so it never travels between nodes.
    #[serde(skip)]
    segment: Option<SegmentOrdinal>,
    /// Each slot's bucket in `buckets`, or `UNKNOWN`; empty while `seen` is the cache.
    #[serde(skip)]
    cache: Vec<u32>,
    /// The bucket in `buckets` of each slot seen, until `cache` takes over.
    #[serde(skip)]
    seen: HashMap<u32, u32>,
    /// What waits to become buckets once the shard's search has run ([`super::leaves`]).
    #[serde(skip)]
    pub leaves: Leaves,
    /// How many documents are in buckets that the shard left out, as they are not shown.
    #[serde(skip)]
    pub left_out: u64,
}

impl Keyed {
    /// The bucket of `key`, made by `make` if there is none yet.
    pub fn bucket(&mut self, key: Key, make: impl FnOnce() -> Bucket) -> &mut Bucket {
        let position = self.position(key, make);
        &mut self.buckets[position]
    }

    /// Adds `made`, buckets of `agg` in key order, each key once.
    pub(super) fn fill(&mut self, made: Vec<(Key, Bucket)>, agg: &Agg) {
        if !self.is_empty() {
            for (key, bucket) in made {
                self.add(key, bucket, agg);
            }
            return;
        }
        let (keys, buckets): (Vec<Key>, Vec<Bucket>) = made.into_iter().unzip();
        self.index = keys.into_iter().zip(0..).collect();
        self.buckets = buckets;
    }

    /// Makes `bucket` one with that of `key`, or that of `key` when there is none yet.
    pub(super) fn add(&mut self, key: Key, bucket: Bucket, agg: &Agg) {
        let mut added = Some(bucket);
        let made = || {
            added
                .take()
                .unwrap_or_else(|| Bucket::new(&agg.subs, false))
        };
        let same = self.bucket(key, made);
        if let Some(bucket) = added {
            same.merge(bucket, agg);
        }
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
            self.seen.clear();
        }
        if self.cache.is_empty() {
            if slots > FEW_SLOTS && (self.seen.len() + 1) * SLOTS_PER_SEEN < slots {
                let position = self.seen_position(slot, key, make);
                return &mut self.buckets[position];
            }
            breaker::grew(slots.saturating_sub(self.cache.capacity()) * size_of::<u32>());
            self.cache.resize(slots, UNKNOWN);
            for (slot, position) in self.seen.drain() {
                if let Some(cached) = self
                    .cache
                    .get_mut(usize::try_from(slot).unwrap_or(usize::MAX))
                {
                    *cached = position;
                }
            }
        }
        let mut position = self.cache[slot];
        if position == UNKNOWN {
            position = u32::try_from(self.position(key(), make)).unwrap_or(UNKNOWN);
            self.cache[slot] = position;
        }
        &mut self.buckets[usize::try_from(position).unwrap_or(usize::MAX)]
    }

    /// The place of `slot`'s bucket, through the map of the slots seen.
    fn seen_position(
        &mut self,
        slot: usize,
        key: impl FnOnce() -> Key,
        make: impl FnOnce() -> Bucket,
    ) -> usize {
        let Ok(slot) = u32::try_from(slot) else {
            return self.position(key(), make);
        };
        if let Some(position) = self.seen.get(&slot) {
            return usize::try_from(*position).unwrap_or(usize::MAX);
        }
        let position = self.position(key(), make);
        if self.seen.len() == self.seen.capacity() {
            // The map doubles when it is full.
            breaker::grew(self.seen.capacity().max(4) * SEEN);
        }
        self.seen
            .insert(slot, u32::try_from(position).unwrap_or(UNKNOWN));
        position
    }

    fn position(&mut self, key: Key, make: impl FnOnce() -> Bucket) -> usize {
        let next = u32::try_from(self.buckets.len()).unwrap_or(UNKNOWN);
        let text = match &key {
            Key::Text(text) => text.len(),
            _ => 0,
        };
        let position = *self.index.entry(key).or_insert(next);
        if position == next {
            let first = if next == 0 { FIRST } else { 0 };
            breaker::grew(first + BUCKET + text);
            self.buckets.push(make());
        }
        usize::try_from(position).unwrap_or(usize::MAX)
    }

    /// The bucket of `key`, if there is one.
    #[must_use]
    pub fn get(&self, key: &Key) -> Option<&Bucket> {
        let place = usize::try_from(*self.index.get(key)?).ok()?;
        self.buckets.get(place)
    }

    /// The buckets in key order, with their keys.
    pub fn iter(&self) -> impl Iterator<Item = (&Key, &Bucket)> {
        self.index.iter().filter_map(|(key, place)| {
            Some((key, self.buckets.get(usize::try_from(*place).ok()?)?))
        })
    }

    /// The key of each bucket with its place in [`Keyed::iter_mut`].
    pub fn places(&self) -> impl Iterator<Item = (&Key, usize)> {
        let place = |place: &u32| usize::try_from(*place).ok();
        self.index
            .iter()
            .filter_map(move |(key, at)| Some((key, place(at)?)))
    }

    /// Every bucket.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Bucket> {
        self.buckets.iter_mut()
    }

    /// How many buckets there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.index.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// Leaves the buckets that `keep` says yes to.
    pub fn retain(&mut self, mut keep: impl FnMut(&Key, &mut Bucket) -> bool) {
        let buckets = &mut self.buckets;
        self.index.retain(|key, place| {
            usize::try_from(*place)
                .ok()
                .and_then(|place| buckets.get_mut(place))
                .is_some_and(|bucket| keep(key, bucket))
        });
        // A bucket left out stays in the list until the list goes.
        self.segment = None;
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
