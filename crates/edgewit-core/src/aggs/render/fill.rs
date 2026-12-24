//! The empty buckets of a `histogram` or `date_histogram` with `min_doc_count: 0`, capped at OpenSearch's
//! `search.max_buckets` (OpenSearch's default until `PUT _cluster/settings` changes it): the gaps come from the request (`interval`, `extended_bounds`), not from the data, so without
//! the cap one request could ask for billions of buckets and exhaust the node's memory.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::{
    super::{histogram::limits::Span, state::empty},
    Agg, AggKind, Bucket, IndexError, Key, as_f64, to_i64,
};

/// OpenSearch's `search.max_buckets` default.
pub const MAX_BUCKETS: usize = 65_535;

/// The node's `search.max_buckets`, as `PUT _cluster/settings` last set it.
static LIMIT: AtomicUsize = AtomicUsize::new(MAX_BUCKETS);

/// Sets this node's `search.max_buckets`.
pub fn set_max_buckets(limit: usize) {
    LIMIT.store(limit, Ordering::Relaxed);
}

/// This node's `search.max_buckets`.
#[must_use]
pub fn max_buckets() -> usize {
    LIMIT.load(Ordering::Relaxed)
}

/// Adds the empty buckets between the first and last keys, widened to `bounds`, two keys.
///
/// # Errors
///
/// `too_many_buckets_exception` when the filled list would hold more than [`max_buckets`] buckets.
pub fn fill(
    agg: &Agg,
    buckets: &mut Vec<(Key, Bucket)>,
    bounds: Span,
    next: impl Fn(&Key) -> Key,
) -> Result<(), IndexError> {
    let Span {
        min: low,
        max: high,
    } = bounds;
    let first = buckets.first().map(|(key, _)| as_f64(key));
    let last = buckets.last().map(|(key, _)| as_f64(key));
    let Some(start) = [first, low].into_iter().flatten().reduce(f64::min) else {
        return Ok(());
    };
    let Some(end) = [last, high].into_iter().flatten().reduce(f64::max) else {
        return Ok(());
    };
    let template = |key: f64| {
        if matches!(agg.kind, AggKind::DateHistogram { .. }) {
            Key::Long(to_i64(key))
        } else {
            Key::Double(key)
        }
    };
    let mut filled: Vec<(Key, Bucket)> = Vec::new();
    // OpenSearch counts these together, and each empty one after them.
    let filled_by_documents = buckets.len();
    let mut existing = std::mem::take(buckets).into_iter().peekable();
    let limit = max_buckets();
    let mut key = template(start);
    while as_f64(&key) <= end {
        // Every step adds a bucket, so this also ends a walk whose key stops growing (an interval below the
        // precision of a large key).
        if filled.len() == limit {
            return Err(IndexError::too_many_buckets(
                limit,
                filled_by_documents.max(limit + 1),
            ));
        }
        match existing.peek() {
            Some((next_key, _)) if *next_key == key => {
                if let Some(entry) = existing.next() {
                    filled.push(entry);
                }
            }
            _ => filled.push((key.clone(), empty(&agg.subs))),
        }
        key = next(&key);
    }
    filled.extend(existing);
    *buckets = filled;
    Ok(())
}
