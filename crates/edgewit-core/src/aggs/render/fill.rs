//! The empty buckets of a `histogram` or `date_histogram` with `min_doc_count: 0`, capped at OpenSearch's
//! `search.max_buckets`: the gaps come from the request (`interval`, `extended_bounds`), not from the data, so without
//! the cap one request could ask for billions of buckets and exhaust the node's memory.

use super::{super::state::empty, Agg, AggKind, Bucket, IndexError, Key, as_f64, to_i64};

/// OpenSearch's `search.max_buckets` default.
pub const MAX_BUCKETS: usize = 65_535;

/// Adds the empty buckets between the first and last keys, widened to `bounds`.
///
/// # Errors
///
/// `too_many_buckets_exception` when the filled list would hold more than [`MAX_BUCKETS`] buckets.
pub fn fill(
    agg: &Agg,
    buckets: &mut Vec<(Key, Bucket)>,
    bounds: Option<(Option<f64>, Option<f64>)>,
    next: impl Fn(&Key) -> Key,
) -> Result<(), IndexError> {
    let (low, high) = bounds.unwrap_or((None, None));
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
    let mut existing = std::mem::take(buckets).into_iter().peekable();
    let mut key = template(start);
    while as_f64(&key) <= end {
        // Every step adds a bucket, so this also ends a walk whose key stops growing (an interval below the
        // precision of a large key).
        if filled.len() == MAX_BUCKETS {
            return Err(IndexError::too_many_buckets(MAX_BUCKETS, MAX_BUCKETS + 1));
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
