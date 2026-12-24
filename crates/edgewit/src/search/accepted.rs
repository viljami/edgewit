//! URL parameters of `_search` and `_msearch` that OpenSearch's caches, batches and search pipelines read. Edgewit has
//! none of these, so a value that is right changes nothing.

use edgewit_core::error::IndexError;

use crate::{error::OpenSearchError, params};

/// Those of `_search`.
pub(super) const PARAMS: &[&str] = &[
    "batched_reduce_size",
    "ccs_minimize_roundtrips",
    "max_concurrent_shard_requests",
    "pre_filter_shard_size",
    "request_cache",
    "search_pipeline",
    "stats",
    "typed_keys",
];

/// Checks the values of all but `typed_keys`.
///
/// # Errors
///
/// OpenSearch's 400 for a value that it refuses.
pub(crate) fn check(query: &[(String, String)]) -> Result<(), OpenSearchError> {
    for (name, least, refusal) in [
        ("batched_reduce_size", 2, "batchedReduceSize must be >= 2"),
        (
            "max_concurrent_shard_requests",
            1,
            "maxConcurrentShardRequests must be >= 1",
        ),
        (
            "pre_filter_shard_size",
            1,
            "preFilterShardSize must be >= 1",
        ),
        (
            "max_concurrent_searches",
            1,
            "maxConcurrentSearchRequests must be positive",
        ),
    ] {
        if params::int(query, name)?.is_some_and(|number| number < least) {
            return Err(OpenSearchError::illegal_argument(refusal));
        }
    }
    params::boolean(query, "ccs_minimize_roundtrips")?;
    let caches = params::boolean(query, "request_cache")?;
    if caches == Some(true) && params::last(query, "scroll").is_some() {
        let mistake = "[request_cache] cannot be used in a scroll context";
        return Err(IndexError::validation(mistake).into());
    }
    match params::last(query, "search_pipeline") {
        None | Some("_none") => Ok(()),
        Some(name) => Err(OpenSearchError::illegal_argument(format!(
            "Pipeline {name} is not defined"
        ))),
    }
}
