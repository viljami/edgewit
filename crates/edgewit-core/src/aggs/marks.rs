//! Which documents of a block meet each condition of an aggregation whose buckets are those of ranges or queries: a bit
//! for each document. A bucket above hands over some of the block's documents, and 64 of them are counted at once. So
//! 100 ranges inside the 5,050 buckets of a matrix read each value once, not 5,050 times.

use std::sync::Arc;

use tantivy::DocId;

use super::{
    block,
    plan::Plan,
    reader::Reader,
    request::{Agg, AggKind},
    state::{Bucket, State},
};
use crate::stop;

/// What the conditions of one aggregation say about the last block.
#[derive(Default)]
pub struct Marks {
    /// The block's documents, in order.
    block: Arc<[DocId]>,
    /// For each condition, a bit for each document of the block.
    met: Vec<Vec<u64>>,
    /// How many documents the aggregation was handed before `met` was known.
    seen: usize,
}

/// Some documents of a block: the bits of its words from `start` on.
pub struct Places {
    start: usize,
    bits: Vec<u64>,
}

impl Marks {
    /// For the next `block`, with what is known of its conditions.
    #[must_use]
    pub fn new(block: &Arc<[DocId]>, met: Vec<Vec<u64>>) -> Self {
        Self {
            block: Arc::clone(block),
            met,
            seen: 0,
        }
    }

    /// Where `docs`, in order, are in the block; `None` when one is not in it.
    #[must_use]
    pub fn places(&self, docs: &[DocId]) -> Option<Places> {
        let (&first, &last) = (docs.first()?, docs.last()?);
        let start = self.block.binary_search(&first).ok()?;
        let end = self.block.binary_search(&last).ok()?;
        let mut bits = vec![0; end / 64 - start / 64 + 1];
        // Without gaps between the documents, a number is a place.
        let is_whole = usize::try_from(last - first).is_ok_and(|span| span == end - start);
        let mut place = start;
        for &doc in docs {
            place = if is_whole {
                start + usize::try_from(doc - first).ok()?
            } else {
                place + self.block[place..=end].binary_search(&doc).ok()?
            };
            bits[place / 64 - start / 64] |= 1 << (place % 64);
        }
        let start = start / 64;
        Some(Places { start, bits })
    }

    /// For each condition, which of `places` meet it.
    #[must_use]
    pub fn each(&self, places: &Places) -> Vec<Places> {
        self.met.iter().map(|met| places.that(met, true)).collect()
    }

    /// The documents at `places`.
    #[must_use]
    pub fn docs(&self, places: &Places) -> Vec<DocId> {
        let mut docs = Vec::with_capacity(places.count());
        for (word, &bits) in places.bits.iter().enumerate() {
            let mut rest = bits;
            while rest != 0 {
                docs.push(self.block[(places.start + word) * 64 + rest.trailing_zeros() as usize]);
                rest &= rest - 1;
            }
        }
        docs
    }
}

impl Places {
    #[must_use]
    pub fn count(&self) -> usize {
        let ones = self.bits.iter().map(|word| word.count_ones() as usize);
        ones.sum()
    }

    /// How many are also in `other`, places of the same documents.
    #[must_use]
    pub fn shared(&self, other: &Self) -> usize {
        let words = self.bits.iter().zip(&other.bits);
        words
            .map(|(one, other)| (one & other).count_ones() as usize)
            .sum()
    }

    /// Those that are also in `other`, places of the same documents.
    #[must_use]
    pub fn and(&self, other: &Self) -> Self {
        let words = self.bits.iter().zip(&other.bits);
        Self {
            start: self.start,
            bits: words.map(|(one, other)| one & other).collect(),
        }
    }

    /// Those that also meet a condition, or that do not, by its bits of the whole block.
    fn that(&self, met: &[u64], is_met: bool) -> Self {
        let flip = if is_met { 0 } else { u64::MAX };
        let words = self.bits.iter().zip(&met[self.start..]);
        Self {
            start: self.start,
            bits: words.map(|(here, met)| here & (met ^ flip)).collect(),
        }
    }
}

/// A bit for each of `docs` that passes `test`.
pub fn bits(docs: &[DocId], mut test: impl FnMut(DocId) -> bool) -> Vec<u64> {
    let mut bits = vec![0; docs.len().div_ceil(64)];
    for (place, &doc) in docs.iter().enumerate() {
        bits[place / 64] |= u64::from(test(doc)) << (place % 64);
    }
    bits
}

/// Adds `docs` to those of `buckets` whose condition they meet, and to the last when there is one more bucket than
/// conditions and they meet none.
pub fn share(
    agg: &Agg,
    plan: &Plan,
    reader: &mut Reader,
    buckets: &mut [Bucket],
    docs: &[DocId],
) -> bool {
    let Some(here) = reader.marks.places(docs) else {
        return false;
    };
    let marks = std::mem::take(&mut reader.marks);
    let (buckets, rest) = buckets.split_at_mut(marks.met.len().min(buckets.len()));
    for (met, bucket) in marks.met.iter().zip(buckets) {
        add(agg, plan, reader, bucket, &marks, &here.that(met, true));
    }
    if let Some(bucket) = rest.first_mut() {
        let none = marks
            .met
            .iter()
            .fold(here, |rest, met| rest.that(met, false));
        add(agg, plan, reader, bucket, &marks, &none);
    }
    reader.marks = marks;
    true
}

/// Adds `docs` to those of `buckets` whose range they are in. False, having added nothing, for another aggregation, and
/// while reading only what it was handed costs less than reading the whole block.
pub fn ranges(
    agg: &Agg,
    plan: &Plan,
    reader: &mut Reader,
    state: &mut State,
    docs: &[DocId],
) -> bool {
    let (
        State::Ranges(buckets),
        AggKind::Range { .. } | AggKind::IpRange(_) | AggKind::GeoDistance(_),
    ) = (state, &agg.kind)
    else {
        return false;
    };
    if reader.marks.met.is_empty() {
        reader.marks.seen += docs.len();
        if reader.marks.seen <= reader.marks.block.len() {
            return false;
        }
        let block = Arc::clone(&reader.marks.block);
        let mut met = vec![vec![0; block.len().div_ceil(64)]; buckets.len()];
        for (at, &doc) in block.iter().enumerate() {
            reader.read_values(plan, doc);
            for (place, met) in met.iter_mut().enumerate() {
                met[at / 64] |=
                    u64::from(reader.takes(agg, plan, place, &reader.values)) << (at % 64);
            }
        }
        reader.marks.met = met;
    }
    share(agg, plan, reader, buckets, docs)
}

/// Adds the documents of the block of `marks` at `places` to `bucket`, one of `agg`.
fn add(
    agg: &Agg,
    plan: &Plan,
    reader: &mut Reader,
    bucket: &mut Bucket,
    marks: &Marks,
    places: &Places,
) {
    let count = places.count();
    bucket.count += u64::try_from(count).unwrap_or(u64::MAX);
    if count == 0 || agg.subs.is_empty() || stop::now() {
        return;
    }
    let docs = marks.docs(places);
    let (subs, plans, readers) = (&agg.subs, &plan.subs, &mut reader.subs);
    block::collect(subs, plans, readers, &mut bucket.subs, &docs);
}

#[cfg(test)]
mod tests;
