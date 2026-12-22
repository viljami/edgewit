//! Why the search of a rollup job's window failed.

/// Why a search over the cluster failed. One whose answers could not be put together says nothing in its reason, as in
/// OpenSearch, and passed one of the two limits.
pub(super) fn told(reason: String) -> String {
    if reason.is_empty() {
        "too many buckets, or Data too large: the search passed [search.max_buckets] or [indices.breaker.request.limit]"
            .to_owned()
    } else {
        reason
    }
}

/// Whether a search failed for its number of buckets or the memory they take.
pub(super) fn over_limit(reason: &str) -> bool {
    reason.contains("too many buckets") || reason.contains("Data too large")
}
