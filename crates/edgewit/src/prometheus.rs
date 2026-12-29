//! `GET /_prometheus/metrics` (ADR 0081): the gauges of the Prometheus exporter plugin for OpenSearch that Edgewit
//! has figures for, under the plugin's names and labels, so its dashboards and alerts work unchanged. As the plugin
//! does by default, a node reports the cluster's health, its own statistics and every index's.
//! <https://github.com/Aiven-Open/prometheus-exporter-plugin-for-opensearch>

pub mod exposition;
pub mod families;
mod gauges;

use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::{Uri, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use edgewit_core::{engine::Engine, index_stats};

use crate::{cluster::Cluster, health, indices::blocking, info, node::Node, nodes_stats, params};

/// The prefix of every metric name, the plugin's default.
pub const PREFIX: &str = "opensearch_";

/// The `_nodes/stats` metrics the gauges read.
const NODE_METRICS: &[&str] = &["indices", "os", "process", "fs"];

/// Handles `GET /_prometheus/metrics`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter; the indices cannot be read.
#[utoipa::path(
    get,
    path = "/_prometheus/metrics",
    responses((status = 200, description = "Metrics in Prometheus' text format.", content_type = "text/plain"))
)]
pub async fn metrics(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let health = health::current(&engine, &node, cluster.as_ref()).await?;
    let uuid = info::cluster_uuid(&node, cluster.as_deref());
    let (stats, indices) = {
        let (node, engine) = (Arc::clone(&node), Arc::clone(&engine));
        blocking(move || {
            let stats =
                nodes_stats::stats(&node, &engine, NODE_METRICS, (index_stats::SUPPORTED, ""))?;
            let every = edgewit_core::catalog::with_hidden("_all");
            let indices = index_stats::stats(
                &engine,
                &every,
                &index_stats::Asked {
                    metrics: index_stats::SUPPORTED,
                    ..index_stats::Asked::default()
                },
            )?;
            Ok((stats, indices))
        })
        .await?
    };
    let version = [
        ("version", info::OPENSEARCH_VERSION),
        ("distribution", "opensearch"),
        ("build_type", "edgewit"),
        ("build_hash", info::BUILD_HASH),
        ("build_date", info::BUILD_DATE),
        ("lucene_version", "none"),
    ];
    let scrape = families::Scrape {
        cluster: &node.cluster_name,
        cluster_uuid: &uuid,
        node_id: &node.id,
        health: &health,
        node: &stats,
        indices: &indices,
        version: &version,
    };
    let text = families::render(PREFIX, &scrape);
    Ok(([(CONTENT_TYPE, "text/plain; charset=UTF-8")], text).into_response())
}

#[cfg(test)]
mod tests;
