//! Collecting a block of a segment's matching documents at once: a column is read for the whole block, a bucket
//! aggregation sorts the block into its buckets and hands each bucket's documents to the aggregations nested in it,
//! and a metric adds the block's values in one loop. Each state still sees its documents in doc id order, so sums
//! and digests come out exactly as one document at a time gives them. A whole block of the segment whose values all
//! fall in one bucket (see [`crate::search::column::spans`]) goes to it without reading a value. Whatever a block cannot do (several values in
//! a document, a missing value, a keyword metric) goes one document at a time.

use std::collections::BTreeMap;

use tantivy::DocId;

use crate::{breaker, search::column::spans::FINE};

use super::{
    histogram::keys::{self, goes_on},
    keyed::{Keyed, MAX_SLOTS},
    plan::Plan,
    reader::Reader,
    request::{Agg, AggKind},
    state::{self, Bucket, State},
    values::{Key, Typed, to_f64},
};

/// How many documents one block holds.
pub const BLOCK: usize = 1024;

/// Adds `docs`, in doc id order, of a segment read through `readers`, to the `states` of `aggs`.
pub fn collect(
    aggs: &[Agg],
    plans: &[Plan],
    readers: &mut [Reader],
    states: &mut [State],
    docs: &[DocId],
) {
    if breaker::tripped() {
        // The search fails at its next check: what it would add until then could be more than the node has left.
        return;
    }
    // Sibling metrics on the same path (`min`, `max`, `avg` of one field) read and summarize its block once.
    let mut shared: Option<(&str, Option<Summary>)> = None;
    for (((agg, plan), reader), state) in aggs.iter().zip(plans).zip(readers).zip(states) {
        let done = match state {
            // Its buckets are those of queries, not of values.
            _ if matches!(agg.kind, AggKind::Adjacency(_)) => {
                super::filter::collect(agg, plan, reader, state, docs)
            }
            State::Buckets(buckets) => {
                keyed(agg, plan, reader, buckets, docs);
                true
            }
            State::Cardinality(_) => super::tally::count(plan, reader, docs),
            State::Stats { .. } => stats_block(plan, reader, state, docs, &mut shared),
            _ => {
                own_buckets(agg, plan, reader, state, docs)
                    || super::objects::collect(agg, plan, reader, state, docs)
                    || super::filter::collect(agg, plan, reader, state, docs)
                    || super::marks::ranges(agg, plan, reader, state, docs)
                    || (reader.gathers || is_deep(agg, state))
                        && gathered(agg, plan, reader, state, docs)
            }
        };
        if !done {
            for &doc in docs {
                state::collect_doc(agg, plan, reader, state, doc);
            }
        }
    }
}

/// Adds `docs` to `buckets`, those of their values. Each span's documents go to its bucket whole when its values share
/// one; the documents of the spans between are read together.
pub(super) fn keyed(
    agg: &Agg,
    plan: &Plan,
    reader: &mut Reader,
    buckets: &mut Keyed,
    docs: &[DocId],
) {
    if super::tally::count(plan, reader, docs) || super::leaves::collect(reader, buckets, docs) {
        return;
    }
    let mut rest = 0;
    let mut start = 0;
    while let Some(&first) = docs.get(start) {
        let span = first / FINE;
        let end = start + docs[start..].partition_point(|doc| doc / FINE == span);
        let group = &docs[start..end];
        if let Some((slot, raw)) = reader.block_slot(group) {
            buckets_read(agg, plan, reader, buckets, &docs[rest..start]);
            rest = end;
            let (segment, count) = (reader.segment, reader.slot_count());
            let bucket = buckets.slot(
                segment,
                count,
                slot,
                || reader.key(agg, raw),
                || Bucket::new(&agg.subs, true),
            );
            bucket.count += u64::try_from(group.len()).unwrap_or(u64::MAX);
            collect(
                &agg.subs,
                &plan.subs,
                &mut reader.subs,
                &mut bucket.subs,
                group,
            );
        }
        start = end;
    }
    buckets_read(agg, plan, reader, buckets, &docs[rest..]);
}

/// Whether `state` is one of ranges with aggregations inside, which take a range's documents faster at once than one by
/// one.
fn is_deep(agg: &Agg, state: &State) -> bool {
    matches!(state, State::Ranges(_)) && !agg.subs.is_empty()
}

/// Adds `docs` to a `state` whose buckets depend on the values found so far. False, having added nothing, for others.
pub(super) fn own_buckets(
    agg: &Agg,
    plan: &Plan,
    reader: &mut Reader,
    state: &mut State,
    docs: &[DocId],
) -> bool {
    match state {
        State::Auto(found) => super::auto_dates::collect(agg, plan, reader, found, docs),
        State::Varied(found) => super::varied::collect(agg, plan, reader, found, docs),
        State::Sample(sample) => {
            if let AggKind::Sampler(asked) = &agg.kind {
                super::sample::collect(asked, plan, reader, sample, docs);
            }
        }
        State::Scripted(found) => super::scripted::collect(plan, reader, found, docs),
        State::Joined(found) => super::joined::collect(reader, found, docs),
        State::Significant(found) => super::significant::collect(agg, plan, reader, found, docs),
        _ => return false,
    }
    true
}

/// Adds `docs` to `buckets`, reading their values: a block at once when the reader can slot them, else one
/// document at a time.
fn buckets_read(agg: &Agg, plan: &Plan, reader: &mut Reader, buckets: &mut Keyed, docs: &[DocId]) {
    if docs.is_empty() {
        return;
    }
    if agg.subs.is_empty() && reader.tally_block(docs) {
        let (segment, count) = (reader.segment, reader.slot_count());
        let (mut tally, touched) = (
            std::mem::take(&mut reader.tally),
            std::mem::take(&mut reader.touched),
        );
        for &(slot, raw) in &touched {
            buckets
                .slot(
                    segment,
                    count,
                    slot,
                    || reader.key(agg, raw),
                    || Bucket::new(&agg.subs, true),
                )
                .count += std::mem::take(&mut tally[slot]);
        }
        (reader.tally, reader.touched) = (tally, touched);
        return;
    }
    if reader.block_slots(docs) {
        buckets_block(agg, plan, reader, buckets, docs);
        return;
    }
    let mut state = State::Buckets(std::mem::take(buckets));
    if !(reader.gathers && gathered(agg, plan, reader, &mut state, docs)) {
        for &doc in docs {
            state::collect_doc(agg, plan, reader, &mut state, doc);
        }
    }
    if let State::Buckets(collected) = state {
        *buckets = collected;
    }
}

/// Adds `docs` to the buckets of `state`, each bucket's at once, so that a `reverse_nested` inside sees a document once
/// however many of its objects are there. False, having added nothing, for a state without buckets.
fn gathered(
    agg: &Agg,
    plan: &Plan,
    reader: &mut Reader,
    state: &mut State,
    docs: &[DocId],
) -> bool {
    let add = |reader: &mut Reader, bucket: &mut Bucket, group: &[DocId]| {
        bucket.count += u64::try_from(group.len()).unwrap_or(u64::MAX);
        collect(
            &agg.subs,
            &plan.subs,
            &mut reader.subs,
            &mut bucket.subs,
            group,
        );
    };
    match state {
        State::Buckets(buckets) => {
            let mut groups: BTreeMap<Key, Vec<DocId>> = BTreeMap::new();
            for &doc in docs {
                reader.read_values(plan, doc);
                keys::each(agg, plan, &reader.values, |key| {
                    groups
                        .entry(key)
                        .or_insert_with(|| {
                            breaker::grew(size_of::<(Key, Vec<DocId>)>());
                            Vec::new()
                        })
                        .push(doc);
                    goes_on()
                });
            }
            for (key, group) in groups {
                let bucket = buckets.bucket(key, || Bucket::new(&agg.subs, true));
                add(reader, bucket, &group);
            }
        }
        State::Ranges(buckets) => {
            let mut groups = vec![Vec::new(); buckets.len()];
            for &doc in docs {
                reader.read_values(plan, doc);
                for (place, group) in groups.iter_mut().enumerate() {
                    if reader.takes(agg, plan, place, &reader.values) {
                        group.push(doc);
                    }
                }
            }
            for (bucket, group) in buckets.iter_mut().zip(groups) {
                add(reader, bucket, &group);
            }
        }
        _ => return false,
    }
    true
}

/// Adds `docs`, whose slots `reader.slots` holds, to `buckets`.
fn buckets_block(agg: &Agg, plan: &Plan, reader: &mut Reader, buckets: &mut Keyed, docs: &[DocId]) {
    let slots = std::mem::take(&mut reader.slots);
    let (segment, count) = (reader.segment, reader.slot_count());
    let make = || Bucket::new(&agg.subs, true);
    if agg.subs.is_empty() && count <= MAX_SLOTS {
        // Counted per slot first, then added once per slot the block touched, in the order it first touched them.
        let mut tally = std::mem::take(&mut reader.tally);
        tally.resize(count, 0);
        let mut touched = Vec::new();
        for &(slot, raw) in &slots {
            if tally[slot] == 0 {
                touched.push((slot, raw));
            }
            tally[slot] += 1;
        }
        for (slot, raw) in touched {
            buckets
                .slot(segment, count, slot, || reader.key(agg, raw), make)
                .count += std::mem::take(&mut tally[slot]);
        }
        reader.tally = tally;
    } else if super::leaves::read_each(&mut reader.subs, docs) {
        // Everything inside only counts: each document goes to its bucket as it comes.
        for (place, &(slot, raw)) in slots.iter().enumerate() {
            let bucket = buckets.slot(segment, count, slot, || reader.key(agg, raw), make);
            bucket.count += 1;
            super::leaves::add_one(&reader.subs, &mut bucket.subs, place);
        }
    } else if slots.is_sorted_by_key(|(slot, _)| *slot) {
        // Slots already in order, as when values rise with doc ids: each run of documents is a group as it stands.
        let mut start = 0;
        for run in slots.chunk_by(|a, b| a.0 == b.0) {
            let (slot, raw) = run[0];
            let group = &docs[start..start + run.len()];
            start += run.len();
            let bucket = buckets.slot(segment, count, slot, || reader.key(agg, raw), make);
            bucket.count += u64::try_from(group.len()).unwrap_or(u64::MAX);
            collect(
                &agg.subs,
                &plan.subs,
                &mut reader.subs,
                &mut bucket.subs,
                group,
            );
        }
    } else {
        // The block's positions grouped by slot, each group in doc id order.
        let mut order: Vec<usize> = (0..docs.len()).collect();
        order.sort_by_key(|&position| slots[position].0);
        let mut group = Vec::new();
        for positions in order.chunk_by(|a, b| slots[*a].0 == slots[*b].0) {
            let (slot, raw) = slots[positions[0]];
            group.clear();
            group.extend(positions.iter().map(|&position| docs[position]));
            let bucket = buckets.slot(segment, count, slot, || reader.key(agg, raw), make);
            bucket.count += u64::try_from(group.len()).unwrap_or(u64::MAX);
            collect(
                &agg.subs,
                &plan.subs,
                &mut reader.subs,
                &mut bucket.subs,
                &group,
            );
        }
    }
    reader.slots = slots;
}

/// A block's whole numbers, at most one per document.
#[derive(Debug, Clone, Copy)]
struct Summary {
    low: i64,
    high: i64,
    added: u64,
    total: i64,
    /// The sum of the values' magnitudes, saturating.
    magnitude: u64,
    /// Whether a document has no value.
    gaps: bool,
}

impl Summary {
    fn of(values: &[Option<i64>]) -> Self {
        let mut summary = Self {
            low: i64::MAX,
            high: i64::MIN,
            added: 0,
            total: 0,
            magnitude: 0,
            gaps: false,
        };
        for value in values {
            let Some(x) = *value else {
                summary.gaps = true;
                continue;
            };
            summary.low = summary.low.min(x);
            summary.high = summary.high.max(x);
            summary.added += 1;
            summary.total = summary.total.wrapping_add(x);
            summary.magnitude = summary.magnitude.saturating_add(x.unsigned_abs());
        }
        summary
    }
}

/// Adds the values of `docs` to a metric's `state` when they are whole numbers, at most one per document, and no
/// document needs the `missing` value. False, having added nothing, otherwise. `shared` keeps the last path's
/// summary for the next sibling.
fn stats_block<'a>(
    plan: &'a Plan,
    reader: &mut Reader,
    state: &mut State,
    docs: &[DocId],
    shared: &mut Option<(&'a str, Option<Summary>)>,
) -> bool {
    if plan.computed.is_some() || !matches!(plan.typed, Typed::Integer | Typed::Date(_)) {
        return false;
    }
    let State::Stats {
        count,
        sum,
        min,
        max,
        squares: None,
    } = state
    else {
        return false;
    };
    let summary = match shared {
        Some((path, summary)) if *path == plan.path => *summary,
        _ => {
            let summary = reader.block_numbers(docs).map(Summary::of);
            *shared = Some((&plan.path, summary));
            summary
        }
    };
    let Some(summary) = summary else {
        return false;
    };
    if plan.missing.is_some() && summary.gaps {
        return false;
    }
    if summary.added == 0 {
        return true;
    }
    *count += summary.added;
    // `f64` keeps the order of whole numbers, so the extremes convert once.
    *min = min.min(to_f64(summary.low));
    *max = max.max(to_f64(summary.high));
    if sum.exact_whole() && summary.magnitude < EXACT {
        // Every partial sum is a whole number below 2^53, so each Kahan step would add exactly: one addition does.
        sum.value += to_f64(summary.total);
    } else if let Some(values) = reader.block_numbers(docs) {
        for &x in values.iter().flatten() {
            sum.add(to_f64(x));
        }
    }
    true
}

/// Whole numbers up to this size, and sums of them, are exact in `f64` (2^52, leaving room for the running sum).
const EXACT: u64 = 1 << 52;
