//! The empty buckets of a `histogram` or `date_histogram` with `min_doc_count: 0`, capped at OpenSearch's
//! `search.max_buckets` (OpenSearch's default until `PUT _cluster/settings` changes it): the gaps come from the request (`interval`, `extended_bounds`), not from the data, so without
//! the cap one request could ask for billions of buckets and exhaust the node's memory.

use std::{
    cell::Cell,
    sync::atomic::{AtomicUsize, Ordering},
};

use super::{
    super::{histogram::limits::Span, state::empty},
    Agg, AggKind, Bucket, IndexError, Key, as_f64, java_double, to_i64,
};

/// OpenSearch's `search.max_buckets` default.
pub const MAX_BUCKETS: usize = 65_535;

/// The node's `search.max_buckets`, as `PUT _cluster/settings` last set it.
static LIMIT: AtomicUsize = AtomicUsize::new(MAX_BUCKETS);

/// Sets this node's `search.max_buckets`.
pub fn set_max_buckets(limit: usize) {
    LIMIT.store(limit, Ordering::Relaxed);
}

thread_local! {
    /// The limit of this thread's search, when it has one of its own.
    static OWN: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Puts the limit back that a thread had before, also when its search panics.
struct Before(Option<usize>);

impl Drop for Before {
    fn drop(&mut self) {
        OWN.set(self.0);
    }
}

/// Runs `search`, which may show `limit` buckets, or as many as the node's setting says without one.
pub fn with_max_buckets<T>(limit: Option<usize>, search: impl FnOnce() -> T) -> T {
    let _before = Before(OWN.replace(limit));
    search()
}

/// The `search.max_buckets` of this thread's search: its own, or this node's.
#[must_use]
pub fn max_buckets() -> usize {
    OWN.get().unwrap_or_else(|| LIMIT.load(Ordering::Relaxed))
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
        if filled.len() == limit {
            return Err(IndexError::too_many_buckets(
                limit,
                filled_by_documents.max(limit + 1),
            ));
        }
        match existing.peek() {
            // The keys of the documents lead, which are not in steps of the interval where an `f64` has no such numbers.
            Some((next_key, _)) if as_f64(next_key) <= as_f64(&key) => {
                if let Some(entry) = existing.next() {
                    key = entry.0.clone();
                    filled.push(entry);
                }
            }
            _ => filled.push((key.clone(), empty(&agg.subs))),
        }
        let after = next(&key);
        if as_f64(&after) <= as_f64(&key) {
            if existing.peek().is_some() {
                return Err(stuck(agg, as_f64(&key)));
            }
            if as_f64(&key) >= end {
                break;
            }
        }
        key = after;
    }
    filled.extend(existing);
    *buckets = filled;
    Ok(())
}

/// The error for an interval that is lost in the precision of `key`.
fn stuck(agg: &Agg, key: f64) -> IndexError {
    let interval = match agg.kind {
        AggKind::Histogram { interval, .. } => interval,
        _ => 0.0,
    };
    let [key, interval] = [key, interval].map(java_double);
    IndexError::illegal_argument(format!(
        "Failed to advance histogram bucket key [{key}] with interval [{interval}]"
    ))
    .in_reduce()
}

#[cfg(test)]
mod tests;
