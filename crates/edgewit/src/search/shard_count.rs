//! `action.search.shard_count.limit`: how many shards one search may read (ADR 0444).
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/search-settings/>

use std::sync::atomic::{AtomicU64, Ordering};

use edgewit_core::error::IndexError;

/// The setting.
pub(crate) const SETTING: &str = "action.search.shard_count.limit";

/// This node's limit, as `PUT _cluster/settings` last set it.
static LIMIT: AtomicU64 = AtomicU64::new(u64::MAX);

/// Sets this node's limit; none for no limit.
pub(crate) fn set(limit: Option<u64>) {
    LIMIT.store(limit.unwrap_or(u64::MAX), Ordering::Relaxed);
}

/// Refuses a search of `shards` shards when that is over this node's limit.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub(crate) fn check(shards: usize) -> Result<(), IndexError> {
    within(shards, LIMIT.load(Ordering::Relaxed))
}

fn within(shards: usize, limit: u64) -> Result<(), IndexError> {
    if u64::try_from(shards).unwrap_or(u64::MAX) <= limit {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "Trying to query {shards} shards, which is over the limit of {limit}. This limit exists because querying many \
         shards at the same time can make the job of the coordinating node very CPU and/or memory intensive. It is \
         usually a better idea to have a smaller number of larger shards. Update [{SETTING}] to a greater value if you \
         really want to query that many shards at the same time."
    )))
}

#[cfg(test)]
mod tests;
