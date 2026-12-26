//! The buckets of a `terms` that is inside another aggregation and has nothing inside itself (ADR 0289). While the search
//! runs, the shard only counts how many documents have each value, by the value's number in its segment. Once it has run,
//! it makes the buckets: when no other shard has a part in them, only those that are shown.

use std::{cmp::Ordering, collections::BTreeMap};

use tantivy::{DocId, SegmentOrdinal};

use super::{
    Agg,
    empty_terms::rows,
    finish::Shard,
    keyed::Keyed,
    plan::Plan,
    reader::Reader,
    render::directed,
    request::{AggKind, Order},
    state::{Bucket, State},
    values::Key,
};
use crate::{breaker, error::IndexError, stop};

/// No slot, and no number.
pub(super) const NONE: u32 = u32::MAX;

/// What was counted in each segment.
#[derive(Debug, Clone, Default)]
pub struct Leaves(Vec<(SegmentOrdinal, Counts)>);

#[derive(Debug, Clone)]
enum Counts {
    /// The slot of every value, as the documents came.
    Few(Vec<u32>),
    /// How often each slot came: once there are as many as slots, this is the smaller of the two.
    Every(Vec<u32>),
}

impl Leaves {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Counts the values in `found`, each one of `slots` in `segment`.
    pub fn add(&mut self, segment: SegmentOrdinal, slots: usize, found: &[u32]) {
        if found.is_empty() {
            return;
        }
        if self.0.last().is_none_or(|(last, _)| *last != segment) {
            // Most buckets see few segments, and there may be many buckets.
            self.0.reserve_exact(1);
            breaker::grew(size_of::<(SegmentOrdinal, Counts)>());
            self.0.push((segment, Counts::Few(Vec::new())));
        }
        let Some((_, counts)) = self.0.last_mut() else {
            return;
        };
        if let Counts::Few(few) = counts {
            if few.len() + found.len() < slots {
                let held = few.capacity();
                few.extend_from_slice(found);
                breaker::grew((few.capacity() - held) * size_of::<u32>());
                return;
            }
            breaker::grew(slots * size_of::<u32>());
            let mut every = vec![0; slots];
            count(&mut every, few);
            *counts = Counts::Every(every);
        }
        if let Counts::Every(every) = counts {
            count(every, found);
        }
    }

    /// Adds what was counted for a bucket that is now one with this.
    pub fn merge(&mut self, more: Self) {
        self.0.extend(more.0);
    }

    /// Calls `take` with each slot that came, its segment and how often it came there. A segment may come more than once,
    /// its slots in order each time.
    fn each(&mut self, take: &mut dyn FnMut(SegmentOrdinal, u32, u64)) {
        for (segment, counts) in &mut self.0 {
            match counts {
                Counts::Few(few) => {
                    few.sort_unstable();
                    for same in few.chunk_by(|a, b| a == b) {
                        take(
                            *segment,
                            same[0],
                            u64::try_from(same.len()).unwrap_or(u64::MAX),
                        );
                    }
                }
                Counts::Every(every) => {
                    for (slot, count) in (0..).zip(every) {
                        if *count > 0 {
                            take(*segment, slot, u64::from(*count));
                        }
                    }
                }
            }
        }
    }
}

fn count(every: &mut [u32], found: &[u32]) {
    for slot in found {
        if let Some(count) = every.get_mut(*slot as usize) {
            *count += 1;
        }
    }
}

/// Lets those of `readers` that are for such a `terms` count, but not the outermost, which [`super::tally`] counts.
pub fn start(aggs: &[Agg], plans: &[Plan], readers: &mut [Reader]) {
    for ((agg, plan), reader) in aggs.iter().zip(plans).zip(readers) {
        for ((agg, plan), reader) in agg.subs.iter().zip(&plan.subs).zip(&mut reader.subs) {
            let only_counts = agg.subs.is_empty()
                && matches!(agg.kind, AggKind::Terms { .. })
                && plan.missing.is_none()
                && reader.has_leaf_slots();
            reader.leaves = only_counts.then(Vec::new);
        }
        start(&agg.subs, &plan.subs, &mut reader.subs);
    }
}

/// Counts `docs`. False, having counted nothing, when they need another way to their buckets.
pub(super) fn collect(reader: &mut Reader, buckets: &mut Keyed, docs: &[DocId]) -> bool {
    let Some(mut found) = reader.leaves.take() else {
        return false;
    };
    reader.read_leaf_slots(docs, &mut found);
    buckets
        .leaves
        .add(reader.segment, reader.slot_count(), &found);
    reader.leaves = Some(found);
    true
}

/// Reads the slots of `docs` for all of `readers`, one for each document. False when they need another way.
pub(super) fn read_each(readers: &mut [Reader], docs: &[DocId]) -> bool {
    let mut read = |reader: &mut Reader| {
        let Some(mut found) = reader.leaves.take() else {
            return false;
        };
        let is_read = reader.read_leaf_slot_of_each(docs, &mut found);
        reader.leaves = Some(found);
        is_read
    };
    !readers.is_empty() && readers.iter_mut().all(&mut read)
}

/// Counts the document at `place` of those that [`read_each`] read.
pub(super) fn add_one(readers: &[Reader], states: &mut [State], place: usize) {
    for (reader, state) in readers.iter().zip(states) {
        if let State::Buckets(buckets) = state
            && let Some(found) = &reader.leaves
            && found[place] != NONE
        {
            buckets
                .leaves
                .add(reader.segment, reader.slot_count(), &found[place..=place]);
        }
    }
}

/// Makes the buckets of what was counted for `aggs`, `places` being the states that each bucket above holds for them.
///
/// # Errors
///
/// Any tantivy failure, and that of a search that was stopped.
pub fn settle(
    aggs: &[Agg],
    plans: &[Plan],
    places: Vec<&mut [State]>,
    shard: &Shard<'_>,
) -> Result<(), IndexError> {
    for ((agg, plan), mut row) in aggs.iter().zip(plans).zip(rows(aggs, places)) {
        if agg.subs.is_empty() {
            let counted = row.into_iter().filter_map(|state| match state {
                State::Buckets(buckets) if !buckets.leaves.is_empty() => Some(buckets),
                _ => None,
            });
            fill(agg, plan, counted.collect(), shard)?;
        } else {
            let below = row.iter_mut().flat_map(|state| state.buckets_mut());
            let below = below.map(|bucket| &mut *bucket.subs).collect();
            settle(&agg.subs, &plan.subs, below, shard)?;
        }
    }
    Ok(())
}

/// Makes the buckets of `counted`, all of `agg`.
fn fill(
    agg: &Agg,
    plan: &Plan,
    counted: Vec<&mut Keyed>,
    shard: &Shard<'_>,
) -> Result<(), IndexError> {
    if counted.is_empty() {
        return Ok(());
    }
    stop::check()?;
    let mut numbers = Numbers::default();
    let mut all = Vec::with_capacity(counted.len());
    for buckets in counted {
        let mut leaves = std::mem::take(&mut buckets.leaves);
        leaves.each(&mut |segment, slot, _| numbers.meet(segment, slot));
        all.push((buckets, leaves));
    }
    numbers.settle(agg, plan, shard)?;
    for (buckets, mut leaves) in all {
        let mut found: Vec<(u32, u64)> = Vec::new();
        leaves.each(&mut |segment, slot, count| found.push((numbers.of(segment, slot), count)));
        drop(leaves);
        if !found.is_sorted_by_key(|(number, _)| number) {
            found.sort_unstable_by_key(|(number, _)| *number);
        }
        found.dedup_by(|next, kept| {
            let is_same = next.0 == kept.0;
            if is_same {
                kept.1 += next.1;
            }
            is_same
        });
        if shard.is_alone && buckets.is_empty() {
            buckets.left_out = cut(agg, &mut found);
        }
        breaker::grew(found.len() * (size_of::<(Key, u32)>() + size_of::<Bucket>()));
        if breaker::tripped() {
            break;
        }
        let made = found.into_iter().map(|(number, count)| {
            let mut bucket = Bucket::new(&agg.subs, true);
            bucket.count = count;
            (numbers.key(agg, number), bucket)
        });
        buckets.fill(made.collect(), agg);
    }
    shard.charge.check("aggregations")
}

/// Leaves those of `found`, sorted by their keys' numbers, that `agg` shows. How many documents are in the others that it
/// may show.
fn cut(agg: &Agg, found: &mut Vec<(u32, u64)>) -> u64 {
    let AggKind::Terms {
        size,
        min_doc_count,
        order,
        ..
    } = &agg.kind
    else {
        return 0;
    };
    if *min_doc_count == 0 {
        // The values that no document has come later, and need to know which ones do.
        return 0;
    }
    found.retain(|(_, count)| count >= min_doc_count);
    if *size >= found.len() {
        return 0;
    }
    let sum = |found: &[(u32, u64)]| found.iter().map(|(_, count)| count).sum::<u64>();
    let all = sum(found);
    found.select_nth_unstable_by(*size, |a, b| {
        let ordered = order.iter().map(|entry| match entry {
            Order::Key { ascending } => directed(a.0.cmp(&b.0), *ascending),
            Order::Count { ascending } => directed(a.1.cmp(&b.1), *ascending),
            // It has nothing inside to be ordered by.
            Order::Metric { .. } => Ordering::Equal,
        });
        let mut ordered = ordered.filter(|ordering| ordering.is_ne());
        ordered.next().unwrap_or_else(|| a.0.cmp(&b.0))
    });
    found.truncate(*size);
    found.sort_unstable_by_key(|(number, _)| *number);
    all - sum(found)
}

/// A number for each value that was found on the shard, in the order of their keys.
#[derive(Default)]
struct Numbers {
    /// Those of each segment by their slots, with one that is not found as [`NONE`].
    segments: BTreeMap<SegmentOrdinal, Vec<u32>>,
    /// The key of each number; empty when there is one segment, whose slots are the numbers.
    keys: Vec<Key>,
    /// The reader of the only segment.
    only: Option<Reader>,
}

impl Numbers {
    /// Says that `slot` was found in `segment`.
    fn meet(&mut self, segment: SegmentOrdinal, slot: u32) {
        let slots = self.segments.entry(segment).or_default();
        let place = slot as usize;
        if slots.len() <= place {
            slots.resize(place + 1, NONE);
        }
        slots[place] = slot;
    }

    /// Gives a number to every value that was found.
    fn settle(&mut self, agg: &Agg, plan: &Plan, shard: &Shard<'_>) -> Result<(), IndexError> {
        let open = |segment: SegmentOrdinal| {
            let reader = shard.ctx.searcher.segment_reader(segment);
            let (agg, plan) = (std::slice::from_ref(agg), std::slice::from_ref(plan));
            let opened = Reader::open(agg, plan, reader, segment, false);
            opened.map_err(|err| IndexError::from(std::io::Error::other(err)))
        };
        if self.segments.len() == 1 {
            for segment in self.segments.keys() {
                self.only = open(*segment)?.pop();
            }
            return Ok(());
        }
        let mut met: Vec<(Key, SegmentOrdinal, u32)> = Vec::new();
        for (segment, slots) in &self.segments {
            let Some(reader) = open(*segment)?.pop() else {
                continue;
            };
            breaker::grew(slots.len() * size_of::<(Key, SegmentOrdinal, u32)>());
            let slots = slots.iter().filter(|slot| **slot != NONE);
            met.extend(slots.map(|slot| (reader.leaf_key(agg, *slot), *segment, *slot)));
        }
        // The keys of each segment are in order: this only merges them.
        met.sort_by(|a, b| a.0.cmp(&b.0));
        for (key, segment, slot) in met {
            if self.keys.last() != Some(&key) {
                self.keys.push(key);
            }
            let number = u32::try_from(self.keys.len() - 1).unwrap_or(NONE);
            if let Some(slots) = self.segments.get_mut(&segment) {
                slots[slot as usize] = number;
            }
        }
        Ok(())
    }

    fn of(&self, segment: SegmentOrdinal, slot: u32) -> u32 {
        let slots = self.segments.get(&segment);
        slots
            .and_then(|slots| slots.get(slot as usize))
            .copied()
            .unwrap_or(NONE)
    }

    fn key(&self, agg: &Agg, number: u32) -> Key {
        match &self.only {
            Some(reader) => reader.leaf_key(agg, number),
            None => self.keys[number as usize].clone(),
        }
    }
}

#[cfg(test)]
mod tests;
