//! `GET /_nodes[/{node_id}]/usage[/{metric}]`: how often clients called each API of a node, and how often its searches
//! aggregated, since the node started (ADR 0397).
//! <https://docs.opensearch.org/3.10/api-reference/nodes-apis/nodes-usage/>

mod names;

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    extract::{Path, Query, Request, State},
    http::{StatusCode, Uri},
    middleware::{self, Next},
    response::Response,
};
use edgewit_core::aggs;
use serde_json::{Map, Value, json};

use crate::{node::Node, nodes_stats::system::now_millis, params, render};

/// How often each API was called, by the name OpenSearch gives it.
#[derive(Debug, Default)]
pub struct Usage(Mutex<BTreeMap<&'static str, u64>>);

impl Usage {
    fn count(&self, name: &'static str) {
        if let Ok(mut counts) = self.0.lock() {
            *counts.entry(name).or_default() += 1;
        }
    }

    fn shown(&self) -> Value {
        self.0.lock().map_or(Value::Null, |counts| json!(*counts))
    }
}

/// `router`, whose answers `node` counts.
pub(crate) fn layer(router: Router, node: Arc<Node>) -> Router {
    router.layer(middleware::from_fn_with_state(node, counted))
}

/// OpenSearch counts a request once it has read it: not one that it refuses for its form.
async fn counted(State(node): State<Arc<Node>>, request: Request, next: Next) -> Response {
    let name = names::of(request.method(), request.uri().path());
    let answer = next.run(request).await;
    if let Some(name) = name
        && answer.status() != StatusCode::BAD_REQUEST
    {
        node.usage.count(name);
    }
    answer
}

/// Handles `GET /_nodes/usage`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or a bad `timeout`.
#[utoipa::path(
    get,
    path = "/_nodes/usage",
    responses((status = 200, description = "How often each API and each aggregation ran on every node."))
)]
pub async fn all(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&node, "_all", "_all", &uri, &query)
}

/// Handles `GET /_nodes/usage/{metric}`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_nodes/usage/{metric}",
    params(("metric" = String, Path, description = "`rest_actions`, `aggregations`, both or `_all`.")),
    responses((status = 200, description = "The counts named, of every node."))
)]
pub async fn metric(
    State(node): State<Arc<Node>>,
    Path(metric): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&node, "_all", &metric, &uri, &query)
}

/// Handles `GET /_nodes/{node_id}/usage`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_nodes/{node_id}/usage",
    params(("node_id" = String, Path, description = "Node ids, names or patterns.")),
    responses((status = 200, description = "The counts of the matching nodes."))
)]
pub async fn of_nodes(
    State(node): State<Arc<Node>>,
    Path(nodes): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&node, &nodes, "_all", &uri, &query)
}

/// Handles `GET /_nodes/{node_id}/usage/{metric}`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_nodes/{node_id}/usage/{metric}",
    params(
        ("node_id" = String, Path, description = "Node ids, names or patterns."),
        ("metric" = String, Path, description = "`rest_actions`, `aggregations`, both or `_all`."),
    ),
    responses((status = 200, description = "The counts named, of the matching nodes."))
)]
pub async fn of_nodes_metric(
    State(node): State<Arc<Node>>,
    Path((nodes, metric)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&node, &nodes, &metric, &uri, &query)
}

/// The counts that `metrics` names; OpenSearch passes over a name it does not know.
fn answer(
    node: &Node,
    nodes: &str,
    metrics: &str,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, &["timeout"])?;
    super::timeout(query, "NodesUsageRequest")?;
    let pretty = render::is_pretty(query)?;
    let is_asked = |name| {
        metrics
            .split(',')
            .any(|metric| metric == "_all" || metric == name)
    };
    let mut entry = Map::new();
    entry.insert("timestamp".to_owned(), now_millis().into());
    entry.insert("since".to_owned(), node.started.into());
    if is_asked("rest_actions") {
        entry.insert("rest_actions".to_owned(), node.usage.shown());
    }
    if is_asked("aggregations") {
        entry.insert("aggregations".to_owned(), aggs::usage::shown());
    }
    let body = super::of_this_node(node, nodes, entry.into());
    Ok(render::json(&body, pretty))
}

#[cfg(test)]
mod tests;
