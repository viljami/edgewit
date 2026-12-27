//! `POST /_filecache/prune`: empties the cache of the nodes that search snapshots, those with the role `warm` (ADR 0401).

use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::engine::Engine;
use serde_json::{Map, json};

use super::selects;
use crate::{error::OpenSearchError, indices::blocking, node::Node, params, render};

type Parameters = Query<Vec<(String, String)>>;

/// The parameter that lists the nodes; `node` counts only without `nodes`.
#[must_use]
pub(crate) fn wanted(query: &[(String, String)]) -> Option<&str> {
    ["nodes", "node"]
        .into_iter()
        .filter_map(|name| params::last(query, name))
        .find(|list| !list.is_empty())
}

/// Handles `POST /_filecache/prune`.
///
/// # Errors
///
/// 400 for an unrecognized parameter, a bad `timeout`, and for `nodes` none of which is a `warm` one.
#[utoipa::path(
    post,
    path = "/_filecache/prune",
    params(("nodes" = Option<String>, Query, description = "Node ids, names or patterns; every `warm` node without it.")),
    responses((status = 200, description = "`total_pruned_bytes`, and what each node pruned.", content_type = "application/json"))
)]
pub async fn files(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["nodes", "node", "timeout"])?;
    params::time_value(&query, "timeout")?;
    let pretty = render::is_pretty(&query)?;
    let wanted = wanted(&query);
    let is_warm = node.roles.iter().any(|role| role == "warm");
    let mut nodes = Map::new();
    let (mut pruned, mut size) = (0, 0);
    if is_warm && wanted.is_none_or(|list| selects(&node, list)) {
        size = engine.cache_stats().size;
        pruned = blocking(move || engine.prune_cache()).await?;
        let address = node.publish_address();
        let entry = json!({
            "name": node.name,
            "transport_address": address.to_string(),
            "host": address.ip().to_string(),
            "ip": address.ip().to_string(),
            "pruned_bytes": pruned,
            "cache_capacity": size,
        });
        nodes.insert(node.id.clone(), entry);
    } else if wanted.is_some() {
        let why = "No warm nodes found matching the specified criteria. FileCache operations can only target warm nodes.";
        return Err(OpenSearchError::illegal_argument(why).into());
    }
    let body = json!({
        "acknowledged": true,
        "total_pruned_bytes": pruned,
        "summary": {
            "total_nodes_targeted": nodes.len(),
            "successful_nodes": nodes.len(),
            "failed_nodes": 0,
            "total_cache_capacity": size,
        },
        "nodes": nodes,
    });
    Ok(render::json(&body, pretty))
}
