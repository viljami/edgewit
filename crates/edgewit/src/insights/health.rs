//! `GET /_insights/health_stats` (ADR 0413): how many searches each node keeps.
//! <https://docs.opensearch.org/3.10/observing-your-data/query-insights/health/>

use std::collections::BTreeMap;

use axum::{
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::units;
use serde_json::{Value, json};

use super::{
    between::{self, Look, Seen},
    record::Metric,
};
use crate::{params, render, state::AppState};

/// Handles `GET /_insights/health_stats`. A search is noted when it ends, so nothing waits in a queue, and none has a pool of
/// threads or a cache of its own.
///
/// # Errors
///
/// 400 for a parameter that cannot be.
#[utoipa::path(
    get,
    path = "/_insights/health_stats",
    params(
        ("nodeId" = Option<String>, Query, description = "Node ids, names or filters, comma-separated.")
    ),
    responses(
        (status = 200, description = "For each node how many searches it keeps for each metric."),
        (status = 400, description = "A parameter that cannot be.")
    )
)]
pub async fn stats(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    if let Some(timeout) = params::last(&query, "timeout") {
        units::time_value("HealthStatsRequest.timeout", timeout)
            .map_err(crate::error::OpenSearchError::from)?;
    }
    params::check(&uri, &query, &["nodeId", "timeout"])?;
    let pretty = render::is_pretty(&query)?;
    let nodes = params::last(&query, "nodeId").filter(|list| !list.is_empty());
    let seen = between::look(&state, nodes, Look::default()).await;
    let answer: BTreeMap<String, Value> = seen
        .into_iter()
        .map(|seen| (seen.node.clone(), health(&seen)))
        .collect();
    Ok(render::json(&json!(answer), pretty))
}

/// The health of a node.
fn health(seen: &Seen) -> Value {
    let kept: BTreeMap<&str, Value> = Metric::ALL
        .into_iter()
        .zip(seen.sizes.into_iter().zip(seen.groups))
        .map(|(metric, (size, groups))| {
            let kept = json!({
                "TopQueriesHeapSize": size,
                "QueryGroupCount_Total": groups,
                "QueryGroupCount_MaxHeap": groups.saturating_sub(size),
            });
            (metric.name(), kept)
        })
        .collect();
    json!({
        "ThreadPoolInfo": {},
        "QueryRecordsQueueSize": 0,
        "TopQueriesHealthStats": kept,
        "FieldTypeCacheStats": {
            "size_in_bytes": 0,
            "entry_count": 0,
            "evictions": 0,
            "hit_count": 0,
            "miss_count": 0,
        },
    })
}
