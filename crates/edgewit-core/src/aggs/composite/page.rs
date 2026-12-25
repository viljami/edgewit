//! Cutting the chain of a `composite` or `multi_terms` to the buckets its result shows, before anything of it is
//! rendered: a page of ten buckets out of a million renders ten.

use std::cmp::Ordering;

use serde_json::{Map, Value};

use super::{CHAIN, Composite, SourceSpec, after, value_order};
use crate::aggs::{
    keyed::Keyed,
    measure,
    multi_terms::MultiTerms,
    plan::Plan,
    render::shown_key,
    request::{Agg, AggKind, Measures, Order},
    state::{Bucket, State},
    values::{Key, Typed},
};
use crate::{breaker, error::IndexError};

/// Leaves, in the chain of each `composite` and `multi_terms` of `aggs`, the buckets that [`super::collapse`] shows. The
/// state of a `multi_terms` becomes the documents in its other buckets, which [`noted`] shows for [`other`].
pub fn cut(aggs: &[Agg], plans: &[Plan], states: &mut [State]) {
    for (own, agg) in aggs.iter().enumerate() {
        let AggKind::Composite(composite) = &agg.kind else {
            continue;
        };
        let name = format!("{}{CHAIN}", agg.name);
        let Some(place) = aggs.iter().position(|agg| agg.name == name) else {
            continue;
        };
        let (Some(plan), Some(State::Buckets(chain))) = (plans.get(place), states.get_mut(place))
        else {
            continue;
        };
        let levels = Levels::new(composite, plan);
        let (rows, other) = match &composite.multi {
            Some(multi) => largest(&levels, multi, &aggs[place], chain).unzip(),
            None => (first(&levels, composite, chain), None),
        };
        if let Some(rows) = rows {
            keep(chain, rows);
        }
        if let Some(count) = other {
            let subs = Vec::new();
            states[own] = State::Ranges(vec![Bucket { count, subs }]);
        }
    }
}

/// The sources of a chain, each with its plan.
struct Levels<'a> {
    levels: Vec<(&'a SourceSpec, &'a Plan)>,
}

impl<'a> Levels<'a> {
    fn new(composite: &'a Composite, top: &'a Plan) -> Self {
        let mut plan = top;
        let mut levels = Vec::with_capacity(composite.sources.len());
        for (depth, spec) in composite.sources.iter().enumerate() {
            if depth > 0 {
                // Each source is the only aggregation in the one before it.
                plan = &plan.subs[0];
            }
            levels.push((spec, plan));
        }
        Self { levels }
    }

    /// Whether `depth` is the last source, whose buckets are the rows.
    fn is_last(&self, depth: usize) -> bool {
        depth + 1 == self.levels.len()
    }

    /// The buckets of a source in `chain` that a result may show, by key.
    fn buckets(chain: &Keyed) -> impl Iterator<Item = (&Key, &Bucket)> {
        chain.iter().filter(|(_, b)| b.count > 0)
    }

    /// The value of source `depth` in a row with `key`, as [`after::read`] gives it: a date as its milliseconds, an
    /// address as its bytes, a tile as its number.
    fn value(&self, depth: usize, key: &Key) -> Value {
        let (spec, plan) = self.levels[depth];
        if let (Typed::Ip, Key::Text(text)) = (&plan.typed, key) {
            return Value::String(text.to_string());
        }
        // A tile stands by its number, not by its name.
        if let (AggKind::Grid(_), Key::Long(cell)) = (&spec.kind, key) {
            return Value::from(*cell);
        }
        let (value, text) = shown_key(&spec.kind, plan, key);
        match (&spec.kind, &plan.typed) {
            (AggKind::Terms { .. }, Typed::Bool) if text.is_some() => {
                Value::Bool(text.as_deref() == Some("true"))
            }
            _ => value,
        }
    }

    /// The values of `after`, in the order of the sources; one that is not there counts as none.
    fn after<'b>(&self, after: &'b Map<String, Value>) -> Result<Vec<After<'b>>, IndexError> {
        let values = self.levels.iter().map(|(spec, plan)| {
            let given = after.get(&spec.name).unwrap_or(&Value::Null);
            let value = after::read(spec, &plan.typed, given)?;
            let text = given.as_str().filter(|_| spec.source.format.is_some());
            Ok(After { value, text })
        });
        values.collect()
    }

    /// Where `key` of source `depth`, whose value is `value`, stands to `after`. A date that shows as the same text is the
    /// same: with the format `yyyy` the pages would never end if a later day of the year came after it.
    fn past(&self, depth: usize, key: &Key, value: &Value, after: &After<'_>) -> Ordering {
        let (spec, plan) = self.levels[depth];
        let is_same = |text| shown_key(&spec.kind, plan, key).1.as_deref() == Some(text);
        if after.text.is_some_and(is_same) {
            return Ordering::Equal;
        }
        spec.compare(Some(value), Some(&after.value))
    }
}

/// The value of a source in `after`.
struct After<'a> {
    /// As the source reads it.
    value: Value,
    /// The text of a date with a `format`.
    text: Option<&'a str>,
}

/// Refuses an `after` of `composite`, whose chain runs as `plan`, that its sources cannot read.
///
/// # Errors
///
/// Those of [`after::read`].
pub fn check_after(composite: &Composite, plan: &Plan) -> Result<(), IndexError> {
    let Some(after) = &composite.after else {
        return Ok(());
    };
    Levels::new(composite, plan).after(after).map(|_| ())
}

/// The chain inside `bucket`, a bucket of a source that is not the last.
fn below(bucket: &Bucket) -> Option<&Keyed> {
    match bucket.subs.first() {
        Some(State::Buckets(chain)) => Some(chain),
        _ => None,
    }
}

/// The keys of the first `size` rows after `after`, or `None` when a source cannot read it, which is an error.
fn first(levels: &Levels<'_>, composite: &Composite, chain: &Keyed) -> Option<Vec<Vec<Key>>> {
    let after = match &composite.after {
        Some(after) => Some(levels.after(after).ok()?),
        None => None,
    };
    let mut rows = Vec::new();
    let top = [(Vec::new(), chain)];
    page(levels, &top, after.as_deref(), composite.size, &mut rows);
    Some(rows)
}

/// Adds rows to `rows`, up to `size`, from `chains`: buckets of one source whose rows show the same values for the
/// sources before it, each with its keys of those. With `after` only rows past it count.
fn page(
    levels: &Levels<'_>,
    chains: &[(Vec<Key>, &Keyed)],
    after: Option<&[After<'_>]>,
    size: usize,
    rows: &mut Vec<Vec<Key>>,
) {
    let Some(depth) = chains.first().map(|(keys, _)| keys.len()) else {
        return;
    };
    let spec = levels.levels[depth].0;
    let mut found: Vec<(Value, &[Key], &Key, &Bucket)> = chains
        .iter()
        .flat_map(|(keys, chain)| {
            let buckets = Levels::buckets(chain);
            buckets.map(|(key, bucket)| {
                let value = levels.value(depth, key);
                (value, keys.as_slice(), key, bucket)
            })
        })
        .collect();
    found.sort_by(|a, b| spec.compare(Some(&a.0), Some(&b.0)));
    for same in found.chunk_by(|a, b| value_order(Some(&a.0), Some(&b.0)).is_eq()) {
        if rows.len() >= size {
            return;
        }
        let past = after.map_or(Ordering::Greater, |after| {
            levels.past(depth, same[0].2, &same[0].0, &after[depth])
        });
        if past.is_lt() || past.is_eq() && levels.is_last(depth) {
            continue;
        }
        let keys = |(_, keys, key, _): &(Value, &[Key], &Key, &Bucket)| {
            let mut keys = keys.to_vec();
            keys.push((*key).clone());
            keys
        };
        if levels.is_last(depth) {
            rows.extend(same.iter().take(size - rows.len()).map(keys));
        } else {
            let inside: Vec<(Vec<Key>, &Keyed)> = same
                .iter()
                .filter_map(|entry| Some((keys(entry), below(entry.3)?)))
                .collect();
            let after = after.filter(|_| past.is_eq());
            page(levels, &inside, after, size, rows);
        }
    }
}

/// A bucket of the last source, and where the ones above it are.
struct Row<'a> {
    /// The place of the bucket around it, in the list of those.
    outer: usize,
    key: &'a Key,
    bucket: &'a Bucket,
    /// What each order that is not by key compares.
    values: Vec<f64>,
}

/// The keys of `row`, one for each source, from the first.
fn row_keys<'a>(outers: &[(usize, &'a Key)], row: &Row<'a>) -> Vec<&'a Key> {
    let mut keys = vec![row.key];
    let mut at = row.outer;
    while let Some((outer, key)) = outers.get(at) {
        keys.push(key);
        at = *outer;
    }
    keys.reverse();
    keys
}

/// The keys of the `size` rows a `multi_terms` shows, and the documents in the others; `None` when only the rendered
/// buckets tell their order.
fn largest(
    levels: &Levels<'_>,
    multi: &MultiTerms,
    top: &Agg,
    chain: &Keyed,
) -> Option<(Vec<Vec<Key>>, u64)> {
    let mut last = top;
    for _ in 1..levels.levels.len() {
        last = last.subs.first()?;
    }
    if !multi.order.iter().all(|order| is_known(order, &last.subs)) {
        return None;
    }
    // Each bucket of the sources before the last: the place of the one around it, and its key.
    let mut outers: Vec<(usize, &Key)> = Vec::new();
    let mut chains = vec![(usize::MAX, chain)];
    for _ in 1..levels.levels.len() {
        let mut inside = Vec::new();
        for (outer, chain) in chains {
            for (key, bucket) in Levels::buckets(chain) {
                inside.extend(below(bucket).map(|chain| (outers.len(), chain)));
                outers.push((outer, key));
            }
        }
        chains = inside;
    }
    let mut rows: Vec<Row<'_>> = Vec::new();
    for (outer, chain) in chains {
        if breaker::tripped() {
            // Past the memory searches may use: the search fails once this returns.
            return None;
        }
        for (key, bucket) in Levels::buckets(chain) {
            if bucket.count >= multi.min_doc_count {
                breaker::grew(size_of::<Row<'_>>() + multi.order.len() * size_of::<f64>());
                rows.push(Row {
                    outer,
                    key,
                    bucket,
                    values: measured(&multi.order, &last.subs, bucket),
                });
            }
        }
    }
    let all: u64 = rows.iter().map(|row| row.bucket.count).sum();
    let by_key = |a: &Row<'_>, b: &Row<'_>| row_keys(&outers, a).cmp(&row_keys(&outers, b));
    let mut order: Vec<usize> = (0..rows.len()).collect();
    let compare = |x: &usize, y: &usize| {
        let (a, b) = (&rows[*x], &rows[*y]);
        let mut values = a.values.iter().zip(&b.values);
        for order in &multi.order {
            let (found, ascending) = match order {
                Order::Key { ascending } => (by_key(a, b), *ascending),
                Order::Count { ascending } => (a.bucket.count.cmp(&b.bucket.count), *ascending),
                Order::Metric { ascending, .. } => (
                    values
                        .next()
                        .map_or(Ordering::Equal, |(a, b)| a.total_cmp(b)),
                    *ascending,
                ),
            };
            let found = if ascending { found } else { found.reverse() };
            if found.is_ne() {
                return found;
            }
        }
        by_key(a, b).then(x.cmp(y))
    };
    if multi.size < order.len() {
        order.select_nth_unstable_by(multi.size, compare);
        order.truncate(multi.size);
    }
    let kept: u64 = order.iter().map(|row| rows[*row].bucket.count).sum();
    let rows = order.iter().map(|row| {
        row_keys(&outers, &rows[*row])
            .into_iter()
            .cloned()
            .collect()
    });
    Some((rows.collect(), all - kept))
}

/// Whether a bucket's state tells its place in `order` as its rendered form does: for a metric, one with a single value.
fn is_known(order: &Order, subs: &[Agg]) -> bool {
    let Order::Metric { path, .. } = order else {
        return true;
    };
    subs.iter()
        .find(|sub| sub.name == *path)
        .is_some_and(|sub| sub.kind.measures() == Measures::One)
}

/// The metrics of `bucket` that `orders` compare; one without a value sorts lowest.
fn measured(orders: &[Order], subs: &[Agg], bucket: &Bucket) -> Vec<f64> {
    orders
        .iter()
        .filter_map(|order| match order {
            Order::Metric { path, .. } => {
                let value = measure::value(subs, &bucket.subs, path);
                Some(if value.is_finite() {
                    value
                } else {
                    f64::NEG_INFINITY
                })
            }
            _ => None,
        })
        .collect()
}

/// Leaves the buckets of `chain` that `rows` lead through.
fn keep(chain: &mut Keyed, mut rows: Vec<Vec<Key>>) {
    rows.sort();
    let mut inside = rows
        .chunk_by(|a, b| a[0] == b[0])
        .map(|same| (same[0][0].clone(), same))
        .collect::<std::collections::BTreeMap<_, _>>();
    chain.retain(|key, bucket| {
        let Some(same) = inside.remove(key) else {
            return false;
        };
        if let (true, Some(State::Buckets(below))) = (same[0].len() > 1, bucket.subs.first_mut()) {
            keep(below, same.iter().map(|keys| keys[1..].to_vec()).collect());
        }
        true
    });
}

/// The documents in the buckets that [`cut`] took away, as [`super::collapse`] finds them.
#[must_use]
pub fn other(rendered: Option<&Value>) -> u64 {
    let other = rendered.and_then(|shown| shown.get(OTHER));
    other.and_then(Value::as_u64).unwrap_or(0)
}

/// What [`cut`] left in the state of a `multi_terms`, for [`other`].
#[must_use]
pub fn noted(left: &[Bucket]) -> Value {
    let count: u64 = left.iter().map(|bucket| bucket.count).sum();
    serde_json::json!({OTHER: count})
}

const OTHER: &str = "sum_other_doc_count";

#[cfg(test)]
mod tests;
