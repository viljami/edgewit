//! Documents counted per text of a segment, for the buckets of a keyword with nothing inside, and for its `cardinality`.
//! The texts are read once the segment is done, all in a row: to read the text of each document as it comes takes 50
//! times as long.

use tantivy::{DocId, columnar::Cardinality};

use super::{
    Agg,
    plan::Plan,
    reader::{Reader, texts},
    state::{Bucket, State},
    values::Key,
};
use crate::breaker;

/// The counts start once so many documents were seen for each text of the segment: a search that finds a few documents
/// should not take memory for every text there is.
const PART: usize = 16;

/// The counts of an aggregation that is not inside another.
#[derive(Debug, Default)]
pub struct Tally {
    seen: usize,
    /// How many documents have the text of each ordinal; empty until there are enough.
    counts: Vec<u32>,
    ords: Vec<Option<u64>>,
}

/// Lets `readers`, those of the outermost `aggs`, count.
pub fn start(aggs: &[Agg], readers: &mut [Reader]) {
    for (agg, reader) in aggs.iter().zip(readers) {
        reader.whole = (agg.subs.is_empty() && reader.has_ordinals()).then(Tally::default);
    }
}

/// Lets none of `readers` count.
pub fn end(readers: &mut [Reader]) {
    for reader in readers {
        reader.whole = None;
    }
}

/// Counts `docs`. False, having counted nothing, when they need another way to their buckets.
pub(super) fn count(plan: &Plan, reader: &mut Reader, docs: &[DocId]) -> bool {
    let texts = reader.slot_count();
    let (Some(tally), Some(column)) = (&mut reader.whole, reader.columns.only_text()) else {
        return false;
    };
    let column = column.ords();
    if plan.missing.is_some() || column.get_cardinality() == Cardinality::Multivalued {
        return false;
    }
    if tally.counts.is_empty() {
        tally.seen += docs.len();
        if tally.seen < texts / PART {
            return false;
        }
        breaker::grew(texts * size_of::<u32>());
        tally.counts.resize(texts, 0);
    }
    tally.ords.clear();
    tally.ords.resize(docs.len(), None);
    column.first_vals(docs, &mut tally.ords);
    for ord in tally.ords.iter().flatten() {
        let place = usize::try_from(*ord).unwrap_or(usize::MAX);
        if let Some(count) = tally.counts.get_mut(place) {
            *count += 1;
        }
    }
    true
}

/// Adds what `readers` counted to `states`, those of the outermost `aggs`.
pub fn settle(readers: &mut [Reader], states: &mut [State]) {
    for (reader, state) in readers.iter_mut().zip(states) {
        let (Some(tally), Some(column)) = (reader.whole.take(), reader.columns.only_text()) else {
            continue;
        };
        texts::each(column, &tally.counts, |text, count| {
            if breaker::tripped() {
                return;
            }
            let key = Key::Text(text.into());
            let buckets = match state {
                State::Buckets(buckets) => buckets,
                State::Significant(found) => &mut found.buckets,
                State::Cardinality(distinct) => return distinct.insert(key),
                _ => return,
            };
            buckets.bucket(key, || Bucket::new(&[], true)).count += u64::from(count);
        });
    }
}
