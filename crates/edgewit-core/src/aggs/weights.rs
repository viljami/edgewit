//! Buckets of documents that stand for several others, such as those of a rollup job (ADR 0393). An aggregation whose
//! name starts with [`HIDDEN`] is not shown: it sums what each document stands for.
//!
//! - [`HIDDEN`] alone gives the count of the bucket that it is in.
//! - [`HIDDEN`] and the name of a metric beside it give how many values that metric has.

use std::collections::BTreeMap;

use super::{Agg, plan::Plan, state::State, values::to_i64};

/// What the names of such aggregations start with.
pub const HIDDEN: &str = "\u{0}count of ";

/// Whether one of `aggs` is hidden, which counts the bucket that they are in or a metric beside it.
pub(super) fn is_hidden(agg: &Agg) -> bool {
    agg.name.starts_with(HIDDEN)
}

fn is_weighed(aggs: &[Agg]) -> bool {
    let mut aggs = aggs.iter();
    aggs.any(|agg| is_hidden(agg) || is_weighed(&agg.subs))
}

/// Gives the counts of the hidden ones of `aggs` to `states`, and leaves out what is not shown. Those of `aggs` that are,
/// if some are hidden.
pub(super) fn settle(
    aggs: &[Agg],
    plans: &mut Vec<Plan>,
    states: &mut Vec<State>,
) -> Option<Vec<Agg>> {
    if !is_weighed(aggs) {
        return None;
    }
    count(aggs, states);
    plan(aggs, plans);
    Some(shown(aggs))
}

/// The count of the bucket that `aggs` are in, if it has one of its own.
fn count(aggs: &[Agg], states: &mut Vec<State>) -> Option<u64> {
    let counts: BTreeMap<&str, u64> = aggs
        .iter()
        .zip(&*states)
        .filter_map(|(agg, state)| match state {
            State::Stats { sum, .. } => {
                let sum = u64::try_from(to_i64(sum.value)).unwrap_or(0);
                Some((agg.name.strip_prefix(HIDDEN)?, sum))
            }
            _ => None,
        })
        .collect();
    for (agg, state) in aggs.iter().zip(&mut *states) {
        if let (Some(own), State::Stats { count, .. }) =
            (counts.get(agg.name.as_str()), &mut *state)
        {
            *count = *own;
        }
        for bucket in state.buckets_mut() {
            if let Some(own) = count(&agg.subs, &mut bucket.subs) {
                bucket.count = own;
            }
        }
    }
    let mut aggs = aggs.iter();
    states.retain(|_| !aggs.next().is_some_and(is_hidden));
    counts.get("").copied()
}

fn plan(aggs: &[Agg], plans: &mut Vec<Plan>) {
    for (agg, inside) in aggs.iter().zip(&mut *plans) {
        plan(&agg.subs, &mut inside.subs);
    }
    let mut aggs = aggs.iter();
    plans.retain(|_| !aggs.next().is_some_and(is_hidden));
}

fn shown(aggs: &[Agg]) -> Vec<Agg> {
    let aggs = aggs.iter().filter(|agg| !is_hidden(agg));
    aggs.map(|agg| Agg {
        subs: shown(&agg.subs),
        ..agg.clone()
    })
    .collect()
}

#[cfg(test)]
mod tests;
