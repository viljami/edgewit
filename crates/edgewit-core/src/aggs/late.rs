//! A `terms` that shows a few of its many buckets, and has aggregations inside (ADR 0290). The search only counts the
//! documents of each value and remembers which documents matched. The aggregations inside then collect those of the
//! buckets that are shown, as OpenSearch does with `collect_mode: breadth_first`.

use tantivy::{DocId, Searcher, SegmentOrdinal};

use super::{
    Agg,
    collect::Aggregating,
    computed,
    finish::Shard,
    leaves::{
        NONE, cut,
        numbers::{self, Numbers},
    },
    plan::Plan,
    reader::Reader,
    request::{AggKind, Order},
    sample,
    state::{Bucket, State},
    weights,
};
use crate::{breaker, error::IndexError, stop};

/// There must be so many values for each bucket that is shown.
const PART: usize = 2;
/// How many documents are shared out at once.
const BLOCK: usize = 1 << 16;

/// Some documents of a segment.
#[derive(Debug, Clone, Default)]
pub struct Documents(Vec<u64>);

impl Documents {
    fn new(most: DocId) -> Self {
        let words = most as usize / 64 + 1;
        breaker::grew(words * size_of::<u64>());
        Self(vec![0; words])
    }

    pub fn add(&mut self, docs: &[DocId]) {
        for doc in docs {
            if let Some(word) = self.0.get_mut(*doc as usize / 64) {
                *word |= 1 << (doc % 64);
            }
        }
    }

    /// All of them, in order.
    fn iter(&self) -> impl Iterator<Item = DocId> {
        (0..).step_by(64).zip(&self.0).flat_map(|(first, word)| {
            let mut left = *word;
            std::iter::from_fn(move || {
                let next = (left != 0).then(|| first + left.trailing_zeros())?;
                left &= left - 1;
                Some(next)
            })
        })
    }
}

/// Which of `aggs`, the outermost ones of a search with one shard, wait like that.
///
/// # Errors
///
/// Any tantivy failure.
pub fn which(aggs: &[Agg], plans: &[Plan], searcher: &Searcher) -> tantivy::Result<Vec<bool>> {
    let each = aggs.iter().zip(plans);
    each.map(|(agg, plan)| waits(agg, plan, searcher)).collect()
}

fn waits(agg: &Agg, plan: &Plan, searcher: &Searcher) -> tantivy::Result<bool> {
    let AggKind::Terms {
        size,
        min_doc_count,
        order,
        ..
    } = &agg.kind
    else {
        return Ok(false);
    };
    let is_by_metric = order.iter().any(|by| matches!(by, Order::Metric { .. }));
    if agg.subs.is_empty()
        || is_by_metric
        || *min_doc_count == 0
        || plan.missing.is_some()
        || sample::is_in(&agg.subs)
        || computed::needs_score(&plan.subs)
        || agg.subs.iter().any(weights::is_hidden)
    {
        return Ok(false);
    }
    let mut values = 0;
    for (segment, reader) in (0..).zip(searcher.segment_readers()) {
        let bare = Agg {
            subs: Vec::new(),
            ..agg.clone()
        };
        let opened = Reader::open(&[bare], std::slice::from_ref(plan), reader, segment, false)?;
        for reader in opened.iter().filter(|reader| !reader.columns.is_empty()) {
            if !reader.has_one_leaf_slot() {
                return Ok(false);
            }
            values = values.max(reader.slot_count());
        }
    }
    Ok(values / PART > *size)
}

/// Lets those of `readers`, the outermost ones of `segment`, that are in `which` only count, and remember the
/// documents.
pub fn start(which: &[bool], readers: &mut [Reader], most: DocId) {
    for (reader, _) in readers.iter_mut().zip(which).filter(|(_, waits)| **waits) {
        reader.whole = None;
        reader.subs = Vec::new();
        reader.leaves = Some(Vec::new());
        reader.documents = Some(Documents::new(most));
    }
}

/// Hands the documents that `readers` remember to their `states`, once a segment is done.
pub fn keep(readers: &mut [Reader], states: &mut [State]) {
    for (reader, state) in readers.iter_mut().zip(states) {
        if let (Some(documents), State::Buckets(buckets)) = (reader.documents.take(), state) {
            buckets.leaves.documents.push((reader.segment, documents));
        }
    }
}

/// Makes the buckets that are shown of those of `aggs`, the outermost ones, that waited, and collects what is inside.
///
/// # Errors
///
/// Those of the queries inside, any tantivy failure, and those of a search that was stopped or takes too much memory.
pub fn settle(
    aggs: &[Agg],
    plans: &[Plan],
    states: &mut [State],
    shard: &Shard<'_>,
) -> Result<(), IndexError> {
    for ((agg, plan), state) in aggs.iter().zip(plans).zip(states) {
        let State::Buckets(buckets) = state else {
            continue;
        };
        if buckets.leaves.documents.is_empty() {
            continue;
        }
        stop::check()?;
        let mut leaves = std::mem::take(&mut buckets.leaves);
        let mut documents = std::mem::take(&mut leaves.documents);
        documents.sort_unstable_by_key(|(segment, _)| *segment);
        let numbers = Numbers::of_all((agg, plan), std::iter::once(&mut leaves), shard)?;
        let mut shown = numbers.counts(&mut leaves);
        drop(leaves);
        buckets.left_out = cut(agg, &mut shown);
        let mut made: Vec<Bucket> = shown.iter().map(|_| Bucket::new(&agg.subs, true)).collect();
        let place = |segment, slot| {
            let number = numbers.of(segment, slot);
            let place = shown.binary_search_by_key(&number, |(number, _)| *number);
            place.ok().and_then(|place| u32::try_from(place).ok())
        };
        fill((agg, plan), &documents, &mut made, &place, shard)?;
        let keyed = shown.iter().zip(made).map(|((number, count), mut bucket)| {
            // Those that were counted, even when the search has no time left to look inside.
            bucket.count = *count;
            (numbers.key(agg, *number), bucket)
        });
        buckets.fill(keyed.collect(), agg);
    }
    shard.charge.check("aggregations")
}

/// Collects those of `documents` that have a `place` in `buckets`.
fn fill(
    (agg, plan): (&Agg, &Plan),
    documents: &[(SegmentOrdinal, Documents)],
    buckets: &mut [Bucket],
    place: &dyn Fn(SegmentOrdinal, u32) -> Option<u32>,
    shard: &Shard<'_>,
) -> Result<(), IndexError> {
    let inside = Aggregating::new(&agg.subs, &plan.subs, shard.charge)
        .numbered(shard.bases)
        .on(shard.meta, shard.ctx)?;
    let mut buckets: Vec<&mut Bucket> = buckets.iter_mut().collect();
    for (segment, documents) in documents {
        let Some(mut reader) = numbers::open(agg, plan, *segment, shard)? else {
            continue;
        };
        if !reader.has_one_leaf_slot() {
            continue;
        }
        let places: Vec<u32> = (0..reader.slot_count())
            .map(|slot| {
                u32::try_from(slot)
                    .ok()
                    .and_then(|slot| place(*segment, slot))
            })
            .map(|place| place.unwrap_or(NONE))
            .collect();
        let mut inside = inside.many(*segment, shard.ctx.searcher.segment_reader(*segment))?;
        let mut documents = documents.iter();
        let mut slots = Vec::new();
        loop {
            let docs: Vec<DocId> = documents.by_ref().take(BLOCK).collect();
            if docs.is_empty() || stop::now() {
                break;
            }
            reader.read_leaf_slot_of_each(&docs, &mut slots);
            let led = docs.iter().zip(&slots).filter_map(|(doc, slot)| {
                let place = places.get(*slot as usize)?;
                (*place != NONE).then(|| (*doc, std::slice::from_ref(place)))
            });
            inside.share(&mut buckets, &led.collect::<Vec<_>>())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
