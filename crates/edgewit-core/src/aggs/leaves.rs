//! The buckets of a `terms` that is inside another aggregation and has nothing inside itself (ADR 0289). While the search
//! runs, the shard only counts how many documents have each value, by the value's number in its segment. Once it has run,
//! it makes the buckets: when no other shard has a part in them, only those that are shown.

use std::cmp::Ordering;

use tantivy::{DocId, SegmentOrdinal};

use super::{
    Agg,
    empty_terms::rows,
    finish::Shard,
    keyed::Keyed,
    late::Documents,
    plan::Plan,
    reader::Reader,
    render::directed,
    request::{AggKind, Order},
    state::{Bucket, State},
    values::Key,
};
use crate::{breaker, error::IndexError, stop};

pub mod numbers;

use numbers::Numbers;

/// No slot, and no number.
pub(super) const NONE: u32 = u32::MAX;

/// What was counted in each segment.
#[derive(Debug, Clone, Default)]
pub struct Leaves {
    counts: Vec<(SegmentOrdinal, Counts)>,
    /// The documents, of an outermost `terms` whose buckets are filled later ([`super::late`]).
    pub documents: Vec<(SegmentOrdinal, Documents)>,
}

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
        self.counts.is_empty()
    }

    /// Counts the values in `found`, each one of `slots` in `segment`.
    pub fn add(&mut self, segment: SegmentOrdinal, slots: usize, found: &[u32]) {
        if found.is_empty() {
            return;
        }
        if self.counts.last().is_none_or(|(last, _)| *last != segment) {
            // Most buckets see few segments, and there may be many buckets.
            self.counts.reserve_exact(1);
            breaker::grew(size_of::<(SegmentOrdinal, Counts)>());
            self.counts.push((segment, Counts::Few(Vec::new())));
        }
        let Some((_, counts)) = self.counts.last_mut() else {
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
        self.counts.extend(more.counts);
        self.documents.extend(more.documents);
    }

    /// Calls `take` with each slot that came, its segment and how often it came there. A segment may come more than once,
    /// its slots in order each time.
    fn each(&mut self, take: &mut dyn FnMut(SegmentOrdinal, u32, u64)) {
        for (segment, counts) in &mut self.counts {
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
        start_with(&agg.subs, &plan.subs, &mut reader.subs);
    }
}

/// The same with the outermost.
pub fn start_with(aggs: &[Agg], plans: &[Plan], readers: &mut [Reader]) {
    for ((agg, plan), reader) in aggs.iter().zip(plans).zip(&mut *readers) {
        let only_counts = agg.subs.is_empty()
            && matches!(agg.kind, AggKind::Terms { .. })
            && plan.missing.is_none()
            && reader.has_leaf_slots();
        reader.leaves = only_counts.then(Vec::new);
    }
    start(aggs, plans, readers);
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
    if let Some(documents) = &mut reader.documents {
        documents.add(docs);
    }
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
    let counted = counted.into_iter();
    let mut all: Vec<(&mut Keyed, Leaves)> = counted
        .map(|buckets| {
            let leaves = std::mem::take(&mut buckets.leaves);
            (buckets, leaves)
        })
        .collect();
    let numbers = Numbers::of_all((agg, plan), all.iter_mut().map(|(_, leaves)| leaves), shard)?;
    for (buckets, mut leaves) in all {
        let mut found = numbers.counts(&mut leaves);
        drop(leaves);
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
pub(super) fn cut(agg: &Agg, found: &mut Vec<(u32, u64)>) -> u64 {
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

#[cfg(test)]
mod tests;
