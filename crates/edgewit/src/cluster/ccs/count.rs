//! `_count` across clusters (ADR 0101): a count is a search of no hits with an exact total, as OpenSearch runs it, so
//! `alias:index` reaches remote clusters as in `_search`; the answer is the count and `_shards`, without `_clusters`.

use std::sync::Arc;

use axum::response::Response;
use edgewit_core::{engine::Engine, search};
use edgewit_security::user::User;
use serde_json::{Value, json};

use super::{Cluster, ask};
use crate::error::OpenSearchError;

/// Counts the documents `raw` (a `_count` body) matches in `index`, over this cluster and the remote clusters it
/// names.
///
/// # Errors
///
/// A body that is not a count's, a cluster's error, or a remote that does not answer and may not be skipped.
pub async fn count(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    index: &str,
    raw: &[u8],
    user: Option<&User>,
) -> Result<Value, Response> {
    let node = search::request::body(raw).map_err(OpenSearchError::from)?;
    search::request::count(node.as_ref()).map_err(OpenSearchError::from)?;
    let query = if raw.iter().all(u8::is_ascii_whitespace) {
        None
    } else {
        serde_json::from_slice::<Value>(raw)
            .ok()
            .and_then(|body| body.get("query").cloned())
    };
    let mut body = json!({"size": 0, "track_total_hits": true});
    if let Some(query) = query {
        body["query"] = query;
    }
    let raw = body.to_string().into_bytes();
    let node = search::request::body(&raw).map_err(OpenSearchError::from)?;
    let parsed =
        search::request::search(node.as_ref(), None, None).map_err(OpenSearchError::from)?;
    let found = super::search(
        cluster,
        engine,
        ask(index, &raw, None, None, false),
        parsed,
        user,
    )
    .await?;
    Ok(json!({"count": found["hits"]["total"]["value"], "_shards": found["_shards"]}))
}
