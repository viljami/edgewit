//! `GET /_plugins/_knn[/{node_id}]/stats[/{stat}]`: how often each node searched vectors (ADR 0401). Edgewit builds no
//! graphs and keeps no vectors in memory of its own, so what OpenSearch counts of those stays at zero.
//! <https://docs.opensearch.org/3.10/vector-search/api/knn/#stats>

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{error::IndexError, search::knn::usage};
use serde_json::{Map, Value};

use crate::{error::OpenSearchError, node::Node, params, render, state::AppState, vector_models};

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
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    answer(&state, "_all", None, &uri, &query).await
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
    State(state): State<AppState>,
    Path(asked): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    answer(&state, "_all", Some(&asked), &uri, &query).await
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
    State(state): State<AppState>,
    Path(nodes): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    answer(&state, &nodes, None, &uri, &query).await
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
    State(state): State<AppState>,
    Path((nodes, asked)): Path<(String, String)>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    answer(&state, &nodes, Some(&asked), &uri, &query).await
}

async fn answer(
    state: &AppState,
    nodes: &str,
    asked: Option<&str>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, &["timeout"])?;
    super::timeout(query, "KNNStatsRequest")?;
    let pretty = render::is_pretty(query)?;
    let node = state.node.as_ref();
    let mut told = told(node);
    let is_known = |name: &str| told.contains_key(name) || [BREAKER, MODELS].contains(&name);
    let names = names(asked, uri.path(), is_known).map_err(OpenSearchError::from)?;
    let is_asked = |name: &str| names.as_ref().is_none_or(|names| names.contains(&name));
    told.retain(|name, _| is_asked(name));
    let mut body = super::of_this_node(node, nodes, told.into());
    if is_asked(BREAKER) {
        body[BREAKER] = false.into();
    }
    if is_asked(MODELS) {
        body[MODELS] = vector_models::health(state).await.into();
    }
    Ok(render::json(&body, pretty))
}

/// The statistics of this node.
fn told(node: &Node) -> Map<String, Value> {
    let mut told: Map<String, Value> = serde_json::from_str(OF_NODES).unwrap_or_default();
    let counts = usage::NODE.shown();
    for (name, count) in counts.chain(node.trainer.shown()) {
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
