//! URL parameters of `_search` that go into its body, where every node of a cluster reads them: `sort`, `version`,
//! `seq_no_primary_term`, `track_scores`, `explain`, `include_named_queries_score` and `terminate_after`.

use axum::body::Bytes;
use serde_json::{Map, Value, json};

use super::timeout::with;
use crate::{error::OpenSearchError, params};

/// The parameters this module reads.
pub(super) const PARAMS: &[&str] = &[
    "sort",
    "terminate_after",
    FLAGS[0],
    FLAGS[1],
    FLAGS[2],
    FLAGS[3],
    FLAGS[4],
];

/// Those that replace the boolean of the same name in the body.
const FLAGS: [&str; 5] = [
    "version",
    "seq_no_primary_term",
    "track_scores",
    "explain",
    "include_named_queries_score",
];

/// `body` with the parameters in `query`.
///
/// # Errors
///
/// A 400 for a value that is not a boolean where one is expected.
pub(super) fn apply(query: &[(String, String)], body: Bytes) -> Result<Bytes, OpenSearchError> {
    let mut body = body;
    for name in FLAGS {
        // An empty value unsets the flag, as in OpenSearch, but not this one.
        let empty = params::last(query, name) == Some("") && name != "include_named_queries_score";
        if let Some(value) = params::boolean(query, name)? {
            body = with(&body, name, &Value::Bool(value && !empty)).into();
        }
    }
    if let Some(limit) = terminate_after(query)? {
        body = with(&body, "terminate_after", &json!(limit)).into();
    }
    let sorts = sorts(params::last(query, "sort").unwrap_or_default());
    if sorts.is_empty() {
        return Ok(body);
    }
    let mut all = match given(&body) {
        Value::Null => Vec::new(),
        Value::Array(given) => given,
        one => vec![one],
    };
    all.extend(sorts);
    Ok(with(&body, "sort", &Value::Array(all)).into())
}

/// The URL's `terminate_after`, unless it is 0, which leaves the body's.
///
/// # Errors
///
/// A 400 for a value that is no whole number, or below zero.
pub(super) fn terminate_after(query: &[(String, String)]) -> Result<Option<i64>, OpenSearchError> {
    match super::number(query, "terminate_after")? {
        Some(limit) if limit < 0 => Err(OpenSearchError::illegal_argument(
            "terminateAfter must be > 0",
        )),
        limit => Ok(limit.filter(|limit| *limit > 0)),
    }
}

/// The sorts of a comma list of `field`, `field:asc` and `field:desc`. As in OpenSearch, a field with anything else
/// after its last colon sorts nothing.
fn sorts(list: &str) -> Vec<Value> {
    list.split(',')
        .filter(|sort| !sort.is_empty())
        .filter_map(|sort| match sort.rsplit_once(':') {
            None => Some(json!(sort)),
            Some((field, order @ ("asc" | "desc"))) => Some(json!({field: order})),
            Some(_) => None,
        })
        .collect()
}

/// The `sort` of `body`; `null` without one.
fn given(body: &[u8]) -> Value {
    serde_json::from_slice::<Map<String, Value>>(body)
        .ok()
        .and_then(|mut body| body.remove("sort"))
        .unwrap_or_default()
}
