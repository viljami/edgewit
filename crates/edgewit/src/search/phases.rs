//! `phase_took`: how long each phase of a search took. A shard here finds its hits and shows them in one step, as OpenSearch
//! does for a search of one shard, so all the time is that of `query` (ADR 0358).
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use serde_json::{Value, json};

use crate::{error::OpenSearchError, params};

/// The URL parameter, and the key in a header and in the answer.
pub(crate) const PARAM: &str = "phase_took";

/// The setting for searches that say nothing of their own.
pub(crate) const DEFAULT: &str = "search.phase_took_enabled";

static ENABLED: AtomicBool = AtomicBool::new(false);

/// Sets this node's `search.phase_took_enabled`.
pub(crate) fn set_default(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// Whether the setting asks for the phases.
pub(crate) fn default() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Whether `query`, or else the setting, asks for the phases.
///
/// # Errors
///
/// A 400 for a value that is not a boolean.
pub(super) fn asked(query: &[(String, String)]) -> Result<bool, OpenSearchError> {
    Ok(params::boolean(query, PARAM)?.unwrap_or_else(default))
}

/// Adds the phases of a search that took `took` to its `answer`.
pub(crate) fn show(answer: &mut Value, took: Duration) {
    let query = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
    answer[PARAM] = json!({
        "dfs_pre_query": 0, "query": query, "fetch": 0, "dfs_query": 0, "expand": 0, "can_match": 0,
    });
}
