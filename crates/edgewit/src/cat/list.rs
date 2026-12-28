//! `GET /_cat`: the paths of the `_cat` APIs.
//! <https://docs.opensearch.org/3.10/api-reference/cat/index/>

use axum::{extract::Query, http::Uri, response::Response};

use super::table::plain;
use crate::{params, render};

/// The `_cat` APIs, in OpenSearch's order.
const PATHS: &[&str] = &[
    "/_cat/allocation",
    "/_cat/segment_replication",
    "/_cat/segment_replication/{index}",
    "/_cat/shards",
    "/_cat/shards/{index}",
    "/_cat/cluster_manager",
    "/_cat/nodes",
    "/_cat/tasks",
    "/_cat/indices",
    "/_cat/indices/{index}",
    "/_cat/segments",
    "/_cat/segments/{index}",
    "/_cat/count",
    "/_cat/count/{index}",
    "/_cat/recovery",
    "/_cat/recovery/{index}",
    "/_cat/health",
    "/_cat/pending_tasks",
    "/_cat/aliases",
    "/_cat/aliases/{alias}",
    "/_cat/thread_pool",
    "/_cat/thread_pool/{thread_pools}",
    "/_cat/plugins",
    "/_cat/fielddata",
    "/_cat/fielddata/{fields}",
    "/_cat/nodeattrs",
    "/_cat/repositories",
    "/_cat/snapshots/{repository}",
    "/_cat/templates",
    "/_cat/pit_segments",
    "/_cat/pit_segments/{pit_id}",
];

/// Handles `GET /_cat`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_cat",
    responses((status = 200, description = "The paths of the `_cat` APIs, one on each line."))
)]
pub async fn list(
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    // OpenSearch takes `format` everywhere and reads it only where it renders JSON.
    params::check(&uri, &query, &["format"])?;
    render::is_pretty(&query)?;
    Ok(plain(format!("=^.^=\n{}\n", PATHS.join("\n"))))
}
