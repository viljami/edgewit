//! The values of a `terms` query that the hits of another query have (ADR 0251).

use axum::{Router, http::request::Parts, response::Response};
use edgewit_core::{
    error::IndexError,
    search::terms_lookup::{Lookup, Of},
};
use serde_json::{Value, json};

use super::{Reads, fill, liked, refused_by};

/// How many hits a lookup asks for first: what `index.max_result_window` is without a setting.
const HITS: usize = 10_000;
/// The most hits that a lookup reads: what `index.max_terms_count` is without a setting.
const MOST: usize = 65_536;

/// The values of `lookup`, when they are in the hits of a query; `None` when they are in one document.
///
/// # Errors
///
/// The answer to a caller who is not known.
pub async fn read(
    reads: &Reads,
    parts: &Parts,
    lookup: &Lookup,
) -> Result<Option<Result<Value, IndexError>>, Response> {
    let Of::Query(query) = &lookup.of else {
        return Ok(None);
    };
    if lookup.index.contains(',') {
        return Ok(Some(Err(IndexError::not_found(&lookup.index))));
    }
    // The query may have a lookup itself.
    let query = Box::pin(fill(reads, parts, &lookup.index, &query.to_string())).await?;
    let query: Value = serde_json::from_str(&query).unwrap_or_default();
    let mut answer = search(&reads.router, parts, lookup, (&query, HITS)).await?;
    let mut limit = HITS;
    if let Some(window) = window(&answer) {
        limit = window;
        answer = search(&reads.router, parts, lookup, (&query, limit)).await?;
    }
    // An index with a larger window gives more.
    if let Some(all) = total(&answer).filter(|total| *total > HITS && limit == HITS) {
        let larger = search(&reads.router, parts, lookup, (&query, all.min(MOST))).await?;
        if let Some(window) = window(&larger) {
            limit = window;
        } else {
            (answer, limit) = (larger, MOST);
        }
    }
    if let Some(error) = answer.get("error") {
        return Ok(Some(Err(refused_by(error, &lookup.index))));
    }
    let hits = answer["hits"]["hits"].as_array();
    let hits = hits.map(Vec::as_slice).unwrap_or_default();
    if let Some(total) = total(&answer).filter(|total| *total > limit) {
        let why = format!(
            "Terms lookup subquery total hits [{total}] exceed fetch limit [{limit}]; filter may be incomplete."
        );
        return Ok(Some(Err(IndexError::illegal_argument(why))));
    }
    let values: Vec<Value> = hits.iter().flat_map(|hit| lookup.values_in(hit)).collect();
    Ok(Some(Ok(values.into())))
}

/// The first `size` hits of `query` with what `lookup` wants of them.
async fn search(
    reads: &Router,
    parts: &Parts,
    lookup: &Lookup,
    (query, size): (&Value, usize),
) -> Result<Value, Response> {
    let body = json!({"size": size, "query": query, "track_total_hits": true});
    let mut uri = format!("/{}/_search", crate::sm_jobs::encode(&lookup.index));
    if let Some(routing) = &lookup.routing {
        uri = format!("{uri}?routing={}", crate::sm_jobs::encode(routing));
    }
    liked::answered(reads, liked::post(parts, &uri, &body)).await
}

/// How many documents match.
fn total(answer: &Value) -> Option<usize> {
    let total = answer["hits"]["total"]["value"].as_u64()?;
    usize::try_from(total).ok()
}

/// The most hits that the index gives, when the search was refused for asking for more.
fn window(answer: &Value) -> Option<usize> {
    let reason = answer["error"]["root_cause"][0]["reason"].as_str()?;
    let rest = reason.strip_prefix("Result window is too large")?;
    let (_, rest) = rest.split_once('[')?;
    rest.split_once(']')?.0.parse().ok()
}

#[cfg(test)]
mod tests;
