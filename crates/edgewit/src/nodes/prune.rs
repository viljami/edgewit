//! `POST /_filecache/prune`: empties the cache of the nodes that search snapshots, those with the role `warm` (ADR 0401).
//! `POST /_blockcache/prune` would empty a cache that only plugins of OpenSearch have (ADR 0404).

use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::engine::Engine;
use serde_json::{Map, Value, json};

use super::selects;
use crate::{error::OpenSearchError, indices::blocking, node::Node, params, render};

type Parameters = Query<Vec<(String, String)>>;

/// Where the cache of snapshots is emptied.
pub(crate) const FILES: &str = "/_filecache/prune";

/// Where the cache that no node has is.
pub(crate) const BLOCKS: &str = "/_blockcache/prune";

/// The parameters of `path` that list nodes: `node` counts only without `nodes`.
pub(crate) fn names(path: &str) -> &'static [&'static str] {
    if path == FILES {
        &["nodes", "node"]
    } else {
        &["nodes"]
    }
}

/// The nodes that the first of `names` in `query` lists.
#[must_use]
pub(crate) fn wanted<'a>(query: &'a [(String, String)], names: &[&str]) -> Option<&'a str> {
    names
        .iter()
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
    let wanted = wanted(&query, names(FILES));
    let is_warm = node.roles.iter().any(|role| role == "warm");
    let mut nodes = Map::new();
    let (mut pruned, mut size) = (0, 0);
    if is_warm && wanted.is_none_or(|list| selects(&node, list)) {
        size = engine.cache_stats().size;
        pruned = blocking(move || engine.prune_cache()).await?;
        let mut entry = about(&node);
        entry["pruned_bytes"] = pruned.into();
        entry["cache_capacity"] = size.into();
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

/// Handles `POST /_blockcache/prune`.
///
/// # Errors
///
/// 400 for an unrecognized parameter, a bad `timeout`, and for `nodes` none of which is a `warm` one.
#[utoipa::path(
    post,
    path = "/_blockcache/prune",
    params(("nodes" = Option<String>, Query, description = "Node ids, names or patterns; every `warm` node without it.")),
    responses((status = 200, description = "Each `warm` node, with `cleared: false`: no node has such a cache.", content_type = "application/json"))
)]
pub async fn blocks(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["nodes", "timeout"])?;
    params::time_value(&query, "timeout")?;
    let pretty = render::is_pretty(&query)?;
    let wanted = wanted(&query, names(BLOCKS));
    let mut nodes = Map::new();
    let is_warm = node.roles.iter().any(|role| role == "warm");
    if is_warm && wanted.is_none_or(|list| selects(&node, list)) {
        let mut entry = about(&node);
        entry["cleared"] = false.into();
        nodes.insert(node.id.clone(), entry);
    } else if wanted.is_some() {
        let why = "No warm nodes found matching the specified criteria. BlockCache operations can only target warm nodes.";
        return Err(OpenSearchError::illegal_argument(why).into());
    }
    let body = json!({
        "acknowledged": true,
        "summary": {
            "total_nodes_targeted": nodes.len(),
            "successful_nodes": nodes.len(),
            "failed_nodes": 0,
        },
        "nodes": nodes,
    });
    Ok(render::json(&body, pretty))
}

/// How a node is shown.
fn about(node: &Node) -> Value {
    let address = node.publish_address();
    json!({
        "name": node.name,
        "transport_address": address.to_string(),
        "host": address.ip().to_string(),
        "ip": address.ip().to_string(),
    })
}
