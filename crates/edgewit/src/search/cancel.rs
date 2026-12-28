//! `cancel_after_time_interval`: a search that takes longer fails, where one with a `timeout` answers with what it found.
//! It comes from the URL, from the header of a search in a `_msearch`, or from the cluster setting (ADR 0358).
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use std::{
    sync::{PoisonError, RwLock},
    time::Duration,
};

use axum::response::Response;
use edgewit_core::{
    error::{ErrorKind, IndexError},
    units,
};
use serde_json::Value;

use crate::{error::OpenSearchError, params, tasks::search::BY_REQUEST};

/// The URL parameter, and the key in a header.
pub(crate) const PARAM: &str = "cancel_after_time_interval";

/// The setting for searches that say nothing of their own.
pub(crate) const DEFAULT: &str = "search.cancel_after_time_interval";

/// How long a search may take, when something says so; without a time it takes as long as it needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit(pub Option<Duration>);

static LIMIT: RwLock<Option<Duration>> = RwLock::new(None);

/// Sets this node's `search.cancel_after_time_interval`; `-1` sets no limit.
pub(crate) fn set_default(text: Option<String>) {
    let limit = text.and_then(|text| units::time_value(DEFAULT, &text).ok()?);
    *LIMIT.write().unwrap_or_else(PoisonError::into_inner) = limit;
}

/// The setting's limit.
pub(crate) fn default() -> Option<Duration> {
    *LIMIT.read().unwrap_or_else(PoisonError::into_inner)
}

/// How long `query` says that its search may take, if it says so: `-1` lifts every limit.
///
/// # Errors
///
/// A 400 for a value that is no time.
pub(super) fn asked(query: &[(String, String)]) -> Result<Option<Limit>, OpenSearchError> {
    let text = params::last(query, PARAM);
    let limit = text
        .map(|text| units::time_value(PARAM, text))
        .transpose()?;
    Ok(limit.map(Limit))
}

/// The error of a search of `index` that took longer than `limit`.
pub(crate) fn expired(limit: Duration, index: &str) -> IndexError {
    let limit = units::nanos_text(u64::try_from(limit.as_nanos()).unwrap_or(u64::MAX));
    let reason = format!("cancelled task with reason: Cancellation timeout of {limit} is expired");
    cancelled(reason, index)
}

/// The error of a search of `index` that somebody stopped.
pub(crate) fn by_request(index: &str) -> IndexError {
    cancelled(format!("cancelled task with reason: {BY_REQUEST}"), index)
}

fn cancelled(reason: String, index: &str) -> IndexError {
    let error = IndexError::of(ErrorKind::TaskCancelledException, reason);
    if index.is_empty() {
        error.on_no_shard()
    } else {
        error.on_shard(index)
    }
}

/// What `search`, one of `index`, answers within `limit`. One that takes longer is dropped, which stops it on every node.
///
/// # Errors
///
/// Those of the search, and [`expired`].
pub(crate) async fn within(
    limit: Option<Duration>,
    index: &str,
    search: impl Future<Output = Result<Value, Response>>,
) -> Result<Value, Response> {
    let Some(limit) = limit else {
        return search.await;
    };
    let answer = tokio::time::timeout(limit, search).await;
    answer.unwrap_or_else(|_| Err(OpenSearchError::from(expired(limit, index)).into()))
}

#[cfg(test)]
mod tests;
