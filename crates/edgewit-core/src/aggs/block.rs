//! Collecting a block of a segment's matching documents at once: a column is read for the whole block, a bucket
//! aggregation sorts the block into its buckets and hands each bucket's documents to the aggregations nested in it,
//! and a metric adds the block's values in one loop. Each state still sees its documents in doc id order, so sums
//! and digests come out exactly as one document at a time gives them. A whole block of the segment whose values all
//! fall in one bucket (see [`crate::search::column::spans`]) goes to it without reading a value. Whatever a block cannot do (several values in
//! a document, a missing value, a keyword metric) goes one document at a time.

use tantivy::DocId;

use super::{
    keyed::Keyed,
    plan::Plan,
    reader::Reader,
    request::Agg,
    state::{self, Bucket, State},
    values::{Typed, to_f64},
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
    for (((agg, plan), reader), state) in aggs.iter().zip(plans).zip(readers).zip(states) {
        let done = match state {
            State::Buckets(buckets) => {
                if let Some((slot, raw)) = reader.block_slot(docs) {
                    let (segment, count) = (reader.segment, reader.slot_count());
                    let bucket = buckets.slot(
                        segment,
                        count,
                        slot,
                        || reader.key(agg, raw),
                        || Bucket::new(&agg.subs, true),
                    );
                    bucket.count += u64::try_from(docs.len()).unwrap_or(u64::MAX);
                    collect(
                        &agg.subs,
                        &plan.subs,
                        &mut reader.subs,
                        &mut bucket.subs,
                        docs,
                    );
                    continue;
                }
                reader.block_slots(docs) && {
                    buckets_block(agg, plan, reader, buckets, docs);
                    true
                }
            }
            State::Stats { .. } => stats_block(plan, reader, state, docs),
            _ => false,
        };
        if !done {
            for &doc in docs {
                state::collect_doc(agg, plan, reader, state, doc);
            }
        }
    }
}

/// Adds `docs`, whose slots `reader.slots` holds, to `buckets`.
fn buckets_block(agg: &Agg, plan: &Plan, reader: &mut Reader, buckets: &mut Keyed, docs: &[DocId]) {
    let slots = std::mem::take(&mut reader.slots);
    let (segment, count) = (reader.segment, reader.slot_count());
    let make = || Bucket::new(&agg.subs, true);
    if agg.subs.is_empty() {
        for run in slots.chunk_by(|a, b| a.0 == b.0) {
            let (slot, raw) = run[0];
            buckets
                .slot(segment, count, slot, || reader.key(agg, raw), make)
                .count += u64::try_from(run.len()).unwrap_or(u64::MAX);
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

/// Adds the values of `docs` to a metric's `state` when they are whole numbers, at most one per document, and no
/// document needs the `missing` value. False, having added nothing, otherwise.
fn stats_block(plan: &Plan, reader: &mut Reader, state: &mut State, docs: &[DocId]) -> bool {
    if !matches!(plan.typed, Typed::Integer | Typed::Date(_)) {
        return false;
    }
    let State::Stats {
        count,
        sum,
        min,
        max,
    } = state
    else {
        return false;
    };
    let Some(values) = reader.block_numbers(docs) else {
        return false;
    };
    if plan.missing.is_some() && values.iter().any(Option::is_none) {
        return false;
    }
    for x in values.iter().flatten() {
        let x = to_f64(*x);
        *count += 1;
        sum.add(x);
        *min = min.min(x);
        *max = max.max(x);
    }
    true
}
