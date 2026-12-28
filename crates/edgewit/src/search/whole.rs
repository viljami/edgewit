//! `allow_partial_search_results=false`: a search that cannot read every shard to its end fails instead of answering
//! with what it found.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use std::sync::atomic::{AtomicBool, Ordering};

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

use crate::{error::OpenSearchError, params};

/// Whether a search without the parameter answers with what it found.
pub(crate) const PARTIAL: &str = "search.default_allow_partial_results";

/// Whether searches here do so, as `PUT _cluster/settings` last set it.
static ALLOWED: AtomicBool = AtomicBool::new(true);

/// Sets it.
pub(crate) fn set_partial(allowed: bool) {
    ALLOWED.store(allowed, Ordering::Relaxed);
}

/// The URL parameter.
pub(super) const PARAM: &str = "allow_partial_search_results";

/// Whether `query` asks for all results or none.
///
/// # Errors
///
/// A 400 for a value that is not a boolean.
pub(super) fn asked(query: &[(String, String)]) -> Result<bool, OpenSearchError> {
    Ok(!params::boolean(query, PARAM)?.unwrap_or_else(|| ALLOWED.load(Ordering::Relaxed)))
}

/// OpenSearch's answer when `shards` (index name and shard number) have no copy to read.
pub(crate) fn missing(shards: &[(String, u32)]) -> Response {
    let shards: Vec<String> = shards
        .iter()
        .map(|(index, number)| format!("[{index}][{number}]"))
        .collect();
    let reason = format!(
        "Search rejected due to missing shards [{}]. Consider using `allow_partial_search_results` setting to bypass \
         this error.",
        shards.join(", ")
    );
    let cause = json!({
        "type": "search_phase_execution_exception",
        "reason": reason,
        "phase": "query",
        "grouped": true,
        "failed_shards": [],
    });
    refused(StatusCode::SERVICE_UNAVAILABLE, "", &cause)
}

/// Checks that the search that found `answer` was not cut short by its `timeout`.
///
/// # Errors
///
/// OpenSearch's failure of a shard that ran out of time.
pub(super) fn in_time(answer: &Value) -> Result<(), Response> {
    if answer["timed_out"] != true {
        return Ok(());
    }
    let cause = json!({"type": "query_phase_execution_exception", "reason": "Time exceeded"});
    let status = StatusCode::INTERNAL_SERVER_ERROR;
    Err(refused(status, "all shards failed", &cause))
}

fn refused(status: StatusCode, reason: &str, cause: &Value) -> Response {
    let body = json!({
        "error": {
            "root_cause": [],
            "type": "search_phase_execution_exception",
            "reason": reason,
            "phase": "query",
            "grouped": true,
            "failed_shards": [],
            "caused_by": cause,
        },
        "status": status.as_u16(),
    });
    let headers = [(
        axum::http::header::CONTENT_TYPE,
        "application/json; charset=UTF-8",
    )];
    (status, headers, body.to_string()).into_response()
}
