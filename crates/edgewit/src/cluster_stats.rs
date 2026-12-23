//! `GET /_cluster/stats[/{metric}[/{index_metric}]][/nodes/{node_id}]`: OpenSearch's cluster stats, the indices and nodes
//! of the whole cluster summed up. What describes a JVM, its network layer or caches Edgewit does not have is left out,
//! as `_nodes/stats` leaves it out.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-stats/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::engine::Engine;
use serde_json::json;

use self::metrics::Wanted;
use crate::{
    cluster::{Cluster, report, report::placed},
    error::OpenSearchError,
    health::Health,
    node::Node,
    nodes_stats::system::now_millis,
    params, render,
};

mod indices;
mod metrics;
mod nodes;

type Params = Query<Vec<(String, String)>>;

/// What the handlers read.
type States = (
    State<Arc<Engine>>,
    State<Arc<Node>>,
    State<Option<Arc<Cluster>>>,
);

/// Handles `GET /_cluster/stats`: every node and every metric.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or a `timeout` that is not a time.
#[utoipa::path(get, path = "/_cluster/stats", responses((status = 200, description = "The cluster's statistics.")))]
pub async fn all(states: States, uri: Uri, Query(query): Params) -> Result<Response, Response> {
    answer(states, (None, None, None), &uri, &query).await
}

/// Handles `GET /_cluster/stats/nodes/{node_id}`: the shards and machines of some nodes.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_cluster/stats/nodes/{node_id}",
    params(("node_id" = String, Path, description = "Node ids, names or patterns.")),
    responses((status = 200, description = "The statistics of the matching nodes."))
)]
pub async fn some_nodes(
    states: States,
    Path(node): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    answer(states, (None, None, Some(&node)), &uri, &query).await
}

/// Handles `GET /_cluster/stats/{metric}/nodes/{node_id}`.
///
/// # Errors
///
/// As [`all`], and a 400 for an unknown metric.
#[utoipa::path(
    get,
    path = "/_cluster/stats/{metric}/nodes/{node_id}",
    params(
        ("metric" = String, Path, description = "A comma list of metrics, or `_all`."),
        ("node_id" = String, Path, description = "Node ids, names or patterns."),
    ),
    responses((status = 200, description = "The metrics named."))
)]
pub async fn metric(
    states: States,
    Path((metric, node)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    answer(states, (Some(&metric), None, Some(&node)), &uri, &query).await
}

/// Handles `GET /_cluster/stats/{metric}/{index_metric}/nodes/{node_id}`.
///
/// # Errors
///
/// As [`metric`], and a 400 for index metrics without `indices`.
#[utoipa::path(
    get,
    path = "/_cluster/stats/{metric}/{index_metric}/nodes/{node_id}",
    params(
        ("metric" = String, Path, description = "A comma list of metrics, with `indices`, or `_all`."),
        ("index_metric" = String, Path, description = "A comma list of index metrics, or `_all`."),
        ("node_id" = String, Path, description = "Node ids, names or patterns."),
    ),
    responses((status = 200, description = "The metrics named."))
)]
pub async fn index_metric(
    states: States,
    Path((metric, index_metric, node)): Path<(String, String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let asked = (Some(&*metric), Some(&*index_metric), Some(&*node));
    answer(states, asked, &uri, &query).await
}

async fn answer(
    (State(engine), State(node), State(cluster)): States,
    (metrics, index_metrics, list): (Option<&str>, Option<&str>, Option<&str>),
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, &["timeout"])?;
    if let Some(timeout) = params::last(query, "timeout") {
        edgewit_core::units::time_value("ClusterStatsRequest.timeout", timeout)
            .map_err(OpenSearchError::from)?;
    }
    let pretty = render::is_pretty(query)?;
    let wanted =
        Wanted::parse(uri.path(), metrics, index_metrics).map_err(OpenSearchError::from)?;

    let cluster = cluster.as_deref();
    let reports = report::gather(&engine, &node, cluster, list).await;
    let answered = reports.iter().filter(|(_, report)| report.is_some());
    let answered: Vec<&str> = answered.map(|(member, _)| member.id.as_str()).collect();
    let mut body = json!({
        "_nodes": {
            "total": reports.len(),
            "successful": answered.len(),
            "failed": reports.len() - answered.len(),
        },
        "cluster_name": node.cluster_name,
        "cluster_uuid": cluster.map_or_else(|| node.cluster_uuid.clone(), |c| c.state().cluster_uuid.clone()),
        "timestamp": now_millis(),
    });
    // The cluster manager is the one to know it.
    let manager = cluster.map_or_else(|| Some(node.id.clone()), |c| Some(c.manager()?.id));
    if manager.is_some_and(|manager| answered.contains(&manager.as_str())) {
        let health = Health::current(Arc::clone(&engine), cluster).await?;
        body["status"] = health.status.as_str().into();
    }
    if wanted.metric("indices") {
        let metas = engine.catalog().list();
        let mut placed = placed(&node, cluster, &metas);
        placed.retain(|copy| copy.started && answered.contains(&copy.node.as_str()));
        body["indices"] = indices::section(&placed, &reports, &metas, &wanted);
    }
    if wanted.of_nodes() {
        let discovery = cluster.map_or("single-node", |_| "zen");
        let pipelines = node.pipelines.get(None).map_err(OpenSearchError::from)?;
        body["nodes"] = nodes::section(&reports, &wanted, discovery, pipelines.len());
    }
    Ok(render::json(&body, pretty))
}
