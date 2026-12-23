//! `GET /_nodes[/{node_id}][/{metric}]`: OpenSearch's nodes info API for this one node (ADR 0019). Clients such as
//! OpenSearch Dashboards read it to check the node's version and HTTP address.
//! <https://docs.opensearch.org/3.10/api-reference/nodes-apis/nodes-info/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::catalog::glob_matches;
use serde_json::{Map, Value, json};

use edgewit_cluster::Member;

use crate::{cluster::Cluster, info, node::Node, params, render};

const PARAMS: &[&str] = &["flat_settings", "timeout"];

/// Every metric OpenSearch 3.10.1 knows. Edgewit reports `settings`, `http` and `plugins`; the others describe a JVM
/// and thread pools Edgewit does not have, and are left out of the answer.
const METRICS: &[&str] = &[
    "settings",
    "os",
    "process",
    "jvm",
    "thread_pool",
    "transport",
    "http",
    "plugins",
    "ingest",
    "aggregations",
    "indices",
    "search_pipelines",
];

/// Handles `GET /_nodes`: every node, every metric.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or `?pretty` value.
#[utoipa::path(
    get,
    path = "/_nodes",
    responses((status = 200, description = "The node's information."))
)]
pub async fn all(
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&node, cluster.as_deref(), None, None, &uri, &query)
}

/// Handles `GET /_nodes/{target}`: `target` is a comma list of metrics when every entry is one, else of node ids,
/// names or patterns (`_all`, `_local`, `_cluster_manager`), as OpenSearch reads it.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_nodes/{target}",
    params(("target" = String, Path, description = "Metrics, or node ids, names and patterns.")),
    responses((status = 200, description = "The matching nodes' information."))
)]
pub async fn one(
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(target): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    if target.split(',').all(|entry| METRICS.contains(&entry)) {
        answer(&node, cluster.as_deref(), None, Some(&target), &uri, &query)
    } else {
        answer(&node, cluster.as_deref(), Some(&target), None, &uri, &query)
    }
}

/// Handles `GET /_nodes/{node_id}/{metric}`.
///
/// # Errors
///
/// As [`all`]. An unknown metric is ignored, as OpenSearch ignores it.
#[utoipa::path(
    get,
    path = "/_nodes/{node_id}/{metric}",
    params(
        ("node_id" = String, Path, description = "Node ids, names or patterns."),
        ("metric" = String, Path, description = "A comma list of metrics, or `_all`."),
    ),
    responses((status = 200, description = "The matching nodes' information."))
)]
pub async fn with_metrics(
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path((nodes, metrics)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(
        &node,
        cluster.as_deref(),
        Some(&nodes),
        Some(&metrics),
        &uri,
        &query,
    )
}

fn answer(
    node: &Node,
    cluster: Option<&Cluster>,
    nodes: Option<&str>,
    metrics: Option<&str>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let pretty = render::is_pretty(query)?;
    params::boolean(query, "flat_settings")?;
    params::time_value(query, "timeout")?;
    let metrics = selected_metrics(metrics);
    let mut found = Map::new();
    if let Some(cluster) = cluster {
        let manager = cluster.manager().map(|member| member.id);
        for member in cluster.state().live_members() {
            let is_manager = manager.as_ref() == Some(&member.id);
            if nodes
                .is_none_or(|nodes| selects_member(member, is_manager, &cluster.local.id, nodes))
            {
                found.insert(member.id.clone(), member_info(node, member, &metrics));
            }
        }
    } else if nodes.is_none_or(|nodes| selects(node, nodes)) {
        found.insert(node.id.clone(), info(node, &metrics));
    }
    let count = found.len();
    let body = json!({
        "_nodes": {"total": count, "successful": count, "failed": 0},
        "cluster_name": node.cluster_name,
        "nodes": found,
    });
    Ok(render::json(&body, pretty))
}

/// The metrics a comma list names; every one for `None` or `_all`. OpenSearch ignores a name it does not know.
fn selected_metrics(list: Option<&str>) -> Vec<&'static str> {
    let Some(list) = list.filter(|list| *list != "_all") else {
        return METRICS.to_vec();
    };
    let names: Vec<&str> = list.split(',').collect();
    METRICS
        .iter()
        .copied()
        .filter(|metric| names.contains(metric))
        .collect()
}

/// Whether a comma list of node ids, names and patterns selects this node.
pub(crate) fn selects(node: &Node, list: &str) -> bool {
    list.split(',').any(|entry| match entry {
        "_all" | "_local" | "_cluster_manager" | "_master" => true,
        _ => entry == node.id || glob_matches(entry, &node.name) || glob_matches(entry, &node.id),
    })
}

/// Whether a comma list of node ids, names, patterns and attributes such as `zone:a` selects `member` of a cluster:
/// `_local` is the answering node, `_cluster_manager` the elected manager.
pub(crate) fn selects_member(member: &Member, is_manager: bool, local: &str, list: &str) -> bool {
    list.split(',').any(|entry| match entry {
        "_all" => true,
        "_local" => member.id == local,
        "_cluster_manager" | "_master" => is_manager,
        _ => {
            entry == member.id
                || glob_matches(entry, &member.name)
                || glob_matches(entry, &member.id)
                || entry.split_once(':').is_some_and(|(name, value)| {
                    let mut attributes = member.attributes.iter();
                    attributes.any(|(has, of)| glob_matches(name, has) && glob_matches(value, of))
                })
        }
    })
}

/// A cluster member's entry, as [`info`] gives this node's; `node` gives the settings every node shares.
fn member_info(node: &Node, member: &Member, metrics: &[&str]) -> Value {
    let mut out = json!({
        "name": member.name,
        "transport_address": member.transport,
        "host": crate::cat::cluster::host_of(&member.http),
        "ip": crate::cat::cluster::host_of(&member.http),
        "version": info::OPENSEARCH_VERSION,
        "build_type": "edgewit",
        "build_hash": info::BUILD_HASH,
        "roles": member.roles,
        "attributes": member.attributes,
    });
    if metrics.contains(&"settings") {
        let mut settings = json!({
            "cluster": {"name": node.cluster_name},
            "node": {"name": member.name, "roles": member.roles},
            "discovery": {"type": "zen"},
        });
        if !member.attributes.is_empty() {
            settings["node"]["attr"] = json!(member.attributes);
        }
        out["settings"] = settings;
    }
    if metrics.contains(&"transport") {
        out["transport"] =
            json!({"bound_address": [member.transport], "publish_address": member.transport});
    }
    if metrics.contains(&"http") {
        out["http"] = json!({
            "bound_address": [member.http],
            "publish_address": member.http,
            "max_content_length_in_bytes": node.max_content_length,
        });
    }
    if metrics.contains(&"plugins") {
        out["plugins"] = json!([]);
        out["modules"] = json!([]);
    }
    out
}

/// The node's entry: what every answer carries, and the metrics asked for that Edgewit reports.
fn info(node: &Node, metrics: &[&str]) -> Value {
    let address = node.publish_address();
    let mut out = json!({
        "name": node.name,
        "transport_address": address.to_string(),
        "host": address.ip().to_string(),
        "ip": address.ip().to_string(),
        "version": info::OPENSEARCH_VERSION,
        "build_type": "edgewit",
        "build_hash": info::BUILD_HASH,
        "roles": node.sorted_roles(),
        "attributes": node.attributes,
    });
    if metrics.contains(&"settings") {
        let mut settings = json!({
            "cluster": {"name": node.cluster_name},
            "node": {"name": node.name, "roles": node.sorted_roles()},
            "discovery": {"type": "single-node"},
        });
        if !node.attributes.is_empty() {
            settings["node"]["attr"] = json!(node.attributes);
        }
        out["settings"] = settings;
    }
    if metrics.contains(&"http") {
        out["http"] = json!({
            "bound_address": [node.bind.to_string()],
            "publish_address": address.to_string(),
            "max_content_length_in_bytes": node.max_content_length,
        });
    }
    if metrics.contains(&"plugins") {
        out["plugins"] = json!([]);
        out["modules"] = json!([]);
    }
    out
}
