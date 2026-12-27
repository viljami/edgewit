//! `GET /_plugins/_knn[/{node_id}]/stats[/{stat}]`: how often each node searched vectors (ADR 0401). Edgewit builds no
//! graphs, trains no models and keeps no vectors in memory of its own, so what OpenSearch counts of those stays at zero.
//! <https://docs.opensearch.org/3.10/vector-search/api/knn/#stats>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{error::IndexError, search::knn::usage};
use serde_json::{Map, Value, json};

use crate::{error::OpenSearchError, node::Node, params, render};

/// What each node tells, before it counted anything.
const OF_NODES: &str = include_str!("knn_stats/zero.json");

/// What the cluster tells.
const BREAKER: &str = "circuit_breaker_triggered";
const MODELS: &str = "model_index_status";

type Parameters = Query<Vec<(String, String)>>;

/// Handles `GET /_plugins/_knn/stats`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or a bad `timeout`.
#[utoipa::path(
    get,
    path = "/_plugins/_knn/stats",
    responses((status = 200, description = "How often every node searched vectors."))
)]
pub async fn all(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    answer(&node, "_all", None, &uri, &query)
}

/// Handles `GET /_plugins/_knn/stats/{stat}`.
///
/// # Errors
///
/// As [`all`], and a 400 for an unknown name.
#[utoipa::path(
    get,
    path = "/_plugins/_knn/stats/{stat}",
    params(("stat" = String, Path, description = "Names of statistics, or `_all`.")),
    responses((status = 200, description = "The statistics named, of every node."))
)]
pub async fn stat(
    State(node): State<Arc<Node>>,
    Path(stats): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    answer(&node, "_all", Some(&stats), &uri, &query)
}

/// Handles `GET /_plugins/_knn/{node_id}/stats`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_plugins/_knn/{node_id}/stats",
    params(("node_id" = String, Path, description = "Node ids, names or patterns.")),
    responses((status = 200, description = "How often the matching nodes searched vectors."))
)]
pub async fn of_nodes(
    State(node): State<Arc<Node>>,
    Path(nodes): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    answer(&node, &nodes, None, &uri, &query)
}

/// Handles `GET /_plugins/_knn/{node_id}/stats/{stat}`.
///
/// # Errors
///
/// As [`stat`].
#[utoipa::path(
    get,
    path = "/_plugins/_knn/{node_id}/stats/{stat}",
    params(
        ("node_id" = String, Path, description = "Node ids, names or patterns."),
        ("stat" = String, Path, description = "Names of statistics, or `_all`."),
    ),
    responses((status = 200, description = "The statistics named, of the matching nodes."))
)]
pub async fn of_nodes_stat(
    State(node): State<Arc<Node>>,
    Path((nodes, stats)): Path<(String, String)>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    answer(&node, &nodes, Some(&stats), &uri, &query)
}

fn answer(
    node: &Node,
    nodes: &str,
    stats: Option<&str>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, &["timeout"])?;
    super::timeout(query, "KNNStatsRequest")?;
    let pretty = render::is_pretty(query)?;
    let mut told = told();
    let is_known = |name: &str| told.contains_key(name) || [BREAKER, MODELS].contains(&name);
    let names = names(stats, uri.path(), is_known).map_err(OpenSearchError::from)?;
    let is_asked = |name: &str| names.as_ref().is_none_or(|names| names.contains(&name));
    told.retain(|name, _| is_asked(name));
    let mut body = super::of_this_node(node, nodes, told.into());
    for (name, value) in [(BREAKER, json!(false)), (MODELS, Value::Null)] {
        if is_asked(name) {
            body[name] = value;
        }
    }
    Ok(render::json(&body, pretty))
}

/// The statistics of this node.
fn told() -> Map<String, Value> {
    let mut told: Map<String, Value> = serde_json::from_str(OF_NODES).unwrap_or_default();
    for (name, count) in usage::NODE.shown() {
        told.insert(name.to_owned(), count.into());
    }
    told
}

/// The names in the comma list `stats`; `None` for all.
fn names<'a>(
    stats: Option<&'a str>,
    path: &str,
    is_known: impl Fn(&str) -> bool,
) -> Result<Option<Vec<&'a str>>, IndexError> {
    let Some(stats) = stats else {
        return Ok(None);
    };
    let names: Vec<&str> = stats.split(',').collect();
    if names == ["_all"] {
        return Ok(None);
    }
    if names.contains(&"_all") {
        let why = format!("Request {path} contains _all and individual stats");
        return Err(IndexError::illegal_argument(why));
    }
    let unknown: Vec<String> = names
        .iter()
        .filter(|name| !is_known(name))
        .map(|name| format!("[{name}]"))
        .collect();
    if unknown.is_empty() {
        return Ok(Some(names));
    }
    let plural = if unknown.len() == 1 { "" } else { "s" };
    Err(IndexError::illegal_argument(format!(
        "request [{path}] contains unrecognized stat{plural}: {}",
        unknown.join(", ")
    )))
}

#[cfg(test)]
mod tests;
