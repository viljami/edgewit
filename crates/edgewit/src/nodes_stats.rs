//! `GET /_nodes[/{node_id}]/stats[/{metric}[/{index_metric}]]`: OpenSearch's nodes stats API for this one node. Edgewit
//! reports `indices` (its index counters, summed as `_stats` sums them), `os`, `process`, `fs` (the file system of
//! `data_dir`), `breaker` (the memory of searches and requests) and `indexing_pressure` (the document writes in flight) and
//! `thread_pool` (only `search`: the searches that run and wait) and `adaptive_selection` (the nodes this one asked to
//! search, ADR 0210) and `weighted_routing`, and what pipelines, scripts
//! and connections did (ADR 0505); the other metrics describe a JVM and a transport layer Edgewit does not have and are accepted and
//! left out, as `_nodes` leaves them out. Metric errors are OpenSearch's.
//! <https://docs.opensearch.org/3.10/api-reference/nodes-apis/nodes-stats/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    index_stats::{self, Asked},
    painless::counts,
};
use serde_json::{Map, Value, json};

use self::level::Level;
use crate::{node::Node, nodes, rollups::answer, search::pool, workload::busy};

mod between;
mod level;
mod sections;
pub mod system;

/// The URL parameters OpenSearch 3.10.1 takes here; those but `groups` and `level` change nothing.
const PARAMS: &[&str] = &[
    "level",
    "completion_fields",
    "fielddata_fields",
    "fields",
    "groups",
    "include_segment_file_sizes",
    "include_all",
    "timeout",
];

/// Every metric OpenSearch 3.10.1 knows here.
const METRICS: &[&str] = &[
    "indices",
    "os",
    "process",
    "jvm",
    "thread_pool",
    "fs",
    "transport",
    "http",
    "breaker",
    "script",
    "discovery",
    "ingest",
    "adaptive_selection",
    "script_cache",
    "indexing_pressure",
    "shard_indexing_pressure",
    "search_backpressure",
    "cluster_manager_throttling",
    "weighted_routing",
    "file_cache",
    "task_cancellation",
    "search_pipeline",
    "resource_usage_stats",
    "segment_replication_backpressure",
    "repositories",
    "admission_control",
    "caches",
    "remote_store",
    "native_memory",
];

/// The request's path parts: which nodes, metrics and index metrics.
struct Selection<'a> {
    nodes: Option<&'a str>,
    metrics: Option<&'a str>,
    index_metrics: Option<&'a str>,
}

/// Handles `GET /_nodes/stats`: every metric.
///
/// # Errors
///
/// A 400 for an unrecognized parameter.
#[utoipa::path(get, path = "/_nodes/stats", responses((status = 200, description = "The node's statistics.")))]
pub async fn all(
    State(node): State<Arc<Node>>,
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let selection = Selection {
        nodes: None,
        metrics: None,
        index_metrics: None,
    };
    respond(node, engine, &selection, &uri, &query).await
}

/// Handles `GET /_nodes/stats/{metric}`.
///
/// # Errors
///
/// A 400 for an unrecognized metric or parameter.
#[utoipa::path(
    get,
    path = "/_nodes/stats/{metric}",
    params(("metric" = String, Path, description = "A comma list of metrics, or `_all`.")),
    responses((status = 200, description = "The metrics named."))
)]
pub async fn metric(
    State(node): State<Arc<Node>>,
    State(engine): State<Arc<Engine>>,
    Path(metric): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let selection = Selection {
        nodes: None,
        metrics: Some(&metric),
        index_metrics: None,
    };
    respond(node, engine, &selection, &uri, &query).await
}

/// Handles `GET /_nodes/stats/{metric}/{index_metric}`.
///
/// # Errors
///
/// A 400 for an unrecognized metric, index metric or parameter, or index metrics without `indices`.
#[utoipa::path(
    get,
    path = "/_nodes/stats/{metric}/{index_metric}",
    params(
        ("metric" = String, Path, description = "A comma list of metrics, with `indices`."),
        ("index_metric" = String, Path, description = "A comma list of index metrics, or `_all`."),
    ),
    responses((status = 200, description = "The metrics named."))
)]
pub async fn index_metric(
    State(node): State<Arc<Node>>,
    State(engine): State<Arc<Engine>>,
    Path((metric, index_metric)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let selection = Selection {
        nodes: None,
        metrics: Some(&metric),
        index_metrics: Some(&index_metric),
    };
    respond(node, engine, &selection, &uri, &query).await
}

/// Handles `GET /_nodes/{node_id}/stats`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_nodes/{node_id}/stats",
    params(("node_id" = String, Path, description = "Node ids, names or patterns.")),
    responses((status = 200, description = "The matching nodes' statistics."))
)]
pub async fn node(
    State(node): State<Arc<Node>>,
    State(engine): State<Arc<Engine>>,
    Path(node_id): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let selection = Selection {
        nodes: Some(&node_id),
        metrics: None,
        index_metrics: None,
    };
    respond(node, engine, &selection, &uri, &query).await
}

/// Handles `GET /_nodes/{node_id}/stats/{metric}`.
///
/// # Errors
///
/// As [`metric`].
#[utoipa::path(
    get,
    path = "/_nodes/{node_id}/stats/{metric}",
    params(
        ("node_id" = String, Path, description = "Node ids, names or patterns."),
        ("metric" = String, Path, description = "A comma list of metrics, or `_all`."),
    ),
    responses((status = 200, description = "The matching nodes' metrics."))
)]
pub async fn node_metric(
    State(node): State<Arc<Node>>,
    State(engine): State<Arc<Engine>>,
    Path((node_id, metric)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let selection = Selection {
        nodes: Some(&node_id),
        metrics: Some(&metric),
        index_metrics: None,
    };
    respond(node, engine, &selection, &uri, &query).await
}

/// Handles `GET /_nodes/{node_id}/stats/{metric}/{index_metric}`.
///
/// # Errors
///
/// As [`index_metric`].
#[utoipa::path(
    get,
    path = "/_nodes/{node_id}/stats/{metric}/{index_metric}",
    params(
        ("node_id" = String, Path, description = "Node ids, names or patterns."),
        ("metric" = String, Path, description = "A comma list of metrics, with `indices`."),
        ("index_metric" = String, Path, description = "A comma list of index metrics, or `_all`."),
    ),
    responses((status = 200, description = "The matching nodes' metrics."))
)]
pub async fn node_index_metric(
    State(node): State<Arc<Node>>,
    State(engine): State<Arc<Engine>>,
    Path((node_id, metric, index_metric)): Path<(String, String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let selection = Selection {
        nodes: Some(&node_id),
        metrics: Some(&metric),
        index_metrics: Some(&index_metric),
    };
    respond(node, engine, &selection, &uri, &query).await
}

async fn respond(
    node: Arc<Node>,
    engine: Arc<Engine>,
    selection: &Selection<'_>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    let path = uri.path().to_owned();
    let nodes = selection.nodes.map(str::to_owned);
    let metrics = selection.metrics.map(str::to_owned);
    let index_metrics = selection.index_metrics.map(str::to_owned);
    let groups = crate::stats::groups(query);
    let level = Level::of(query);
    answer(uri, query, PARAMS, move || {
        let metrics = selected_metrics(&path, metrics.as_deref(), index_metrics.as_deref())?;
        let index_metrics = selected_index_metrics(&path, index_metrics.as_deref())?;
        let mut found = Map::new();
        if nodes
            .as_deref()
            .is_none_or(|list| nodes::selects(&node, list))
        {
            let shown = (index_metrics.as_slice(), groups.as_str());
            let mut stats = stats(&node, &engine, &metrics, shown)?;
            if metrics.contains(&"indices") {
                level?.show(&mut stats["indices"], &engine, &node, shown)?;
            }
            found.insert(node.id.clone(), stats);
        }
        let count = found.len();
        Ok(json!({
            "_nodes": {"total": count, "successful": count, "failed": 0},
            "cluster_name": node.cluster_name,
            "nodes": found,
        }))
    })
    .await
}

/// Adds the metrics that are the same whoever asks: of scripts, of connections and of what Edgewit never does.
fn others(out: &mut Value, metrics: &[&str]) {
    if metrics.contains(&"http") {
        out["http"] = crate::serve::stats();
    }
    if metrics.contains(&"script") {
        out["script"] = counts::sum();
    }
    if metrics.contains(&"script_cache") {
        out["script_cache"] = counts::by_context();
    }
    // It refuses no change of the metadata because of too many others.
    if metrics.contains(&"cluster_manager_throttling") {
        let stats = json!({"total_throttled_tasks": 0, "throttled_tasks_per_task_type": {}});
        out["cluster_manager_throttling"] = json!({"stats": stats});
    }
}

/// The node's entry: what every answer carries, and the metrics asked for that Edgewit reports.
pub(crate) fn stats(
    node: &Node,
    engine: &Engine,
    metrics: &[&str],
    (index_metrics, groups): (&[&str], &str),
) -> Result<Value, IndexError> {
    let address = node.publish_address();
    let mut out = json!({
        "timestamp": system::now_millis(),
        "name": node.name,
        "transport_address": address.to_string(),
        "host": address.ip().to_string(),
        "ip": address.ip().to_string(),
        "roles": node.sorted_roles(),
        "attributes": node.attributes,
    });
    if metrics.contains(&"indices") {
        out["indices"] = index_stats::node_totals(
            engine,
            &Asked {
                metrics: index_metrics,
                groups,
                ..Asked::default()
            },
        )?;
    }
    // One CPU sample per request: a second one would cover only the microseconds since the first.
    let cpu = ["os", "process"]
        .iter()
        .any(|name| metrics.contains(name))
        .then(system::cpu_percents)
        .flatten();
    if metrics.contains(&"os")
        && let Some(section) = system::os(cpu)
    {
        out["os"] = section;
    }
    if metrics.contains(&"process")
        && let Some(section) = system::process(cpu)
    {
        out["process"] = section;
    }
    if metrics.contains(&"fs")
        && let Some(section) = system::fs(&node.data_dir)
    {
        out["fs"] = section;
    }
    if metrics.contains(&"breaker") {
        out["breakers"] = crate::limits::breakers::shown();
    }
    if metrics.contains(&"indexing_pressure") {
        out["indexing_pressure"] = node.pressure.stats();
    }
    others(&mut out, metrics);
    sections::add(&mut out, metrics, node, engine)?;
    if metrics.contains(&"ingest") {
        out["ingest"] = node.pipelines.stats()?;
    }
    if metrics.contains(&"search_pipeline") {
        out["search_pipeline"] = engine.search_pipelines().stats()?;
    }
    if metrics.contains(&"search_backpressure") {
        out["search_backpressure"] = crate::workload::pressure::stats(node);
    }
    if metrics.contains(&"admission_control") {
        out["admission_control"] = busy::stats();
    }
    if metrics.contains(&"resource_usage_stats") {
        out["resource_usage_stats"] = busy::usage_stats(&node.id);
    }
    if metrics.contains(&"file_cache") && node.roles.iter().any(|role| role == "warm") {
        out["aggregate_file_cache"] = crate::searchable::file_cache(engine.cache_stats());
    }
    if metrics.contains(&"thread_pool") {
        out["thread_pool"] = json!({"search": pool::node().stats()});
    }
    if metrics.contains(&"adaptive_selection") {
        out["adaptive_selection"] = node.adaptive.stats();
    }
    if metrics.contains(&"weighted_routing") {
        out["weighted_routing"] = node.weighted.stats();
    }
    Ok(out)
}

/// `[a], [b]`: names as OpenSearch lists them in an error, sorted.
pub(crate) fn bracketed(mut names: Vec<&str>) -> String {
    names.sort_unstable();
    names.dedup();
    names
        .iter()
        .map(|name| format!("[{name}]"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The metrics a comma list names; every one for `None` or `_all`.
fn selected_metrics(
    path: &str,
    list: Option<&str>,
    index_metrics: Option<&str>,
) -> Result<Vec<&'static str>, IndexError> {
    let Some(list) = list else {
        return Ok(METRICS.to_vec());
    };
    let names: Vec<&str> = list.split(',').collect();
    if names.contains(&"_all") {
        if names.len() > 1 {
            return Err(IndexError::illegal_argument(format!(
                "request [{path}] contains _all and individual metrics [{list}]"
            )));
        }
        if let Some(index_metrics) = index_metrics {
            return Err(IndexError::illegal_argument(format!(
                "request [{path}] contains index metrics [{index_metrics}] but all stats requested"
            )));
        }
        return Ok(METRICS.to_vec());
    }
    let unknown: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| !METRICS.contains(name))
        .collect();
    if !unknown.is_empty() {
        let plural = if unknown.len() > 1 { "s" } else { "" };
        return Err(IndexError::illegal_argument(format!(
            "request [{path}] contains unrecognized metric{plural}: {}",
            bracketed(unknown)
        )));
    }
    if let Some(index_metrics) = index_metrics
        && !names.contains(&"indices")
    {
        return Err(IndexError::illegal_argument(format!(
            "request [{path}] contains index metrics [{index_metrics}] but indices stats not requested"
        )));
    }
    Ok(METRICS
        .iter()
        .copied()
        .filter(|metric| names.contains(metric))
        .collect())
}

/// The index metrics Edgewit reports of those a comma list names; every one for `None` or `_all`.
fn selected_index_metrics(path: &str, list: Option<&str>) -> Result<Vec<&'static str>, IndexError> {
    let Some(list) = list.filter(|list| *list != "_all") else {
        return Ok(index_stats::SUPPORTED.to_vec());
    };
    let names: Vec<&str> = list.split(',').collect();
    let unknown: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| !index_stats::SUPPORTED.contains(name))
        .collect();
    if !unknown.is_empty() {
        let plural = if unknown.len() > 1 { "s" } else { "" };
        return Err(IndexError::illegal_argument(format!(
            "request [{path}] contains unrecognized index metric{plural}: {}",
            bracketed(unknown)
        )));
    }
    Ok(index_stats::SUPPORTED
        .iter()
        .copied()
        .filter(|metric| names.contains(metric))
        .collect())
}

#[cfg(test)]
mod tests;
