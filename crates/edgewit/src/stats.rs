//! `GET [/{index}]/_stats[/{metric}]` (T-154): index statistics, OpenSearch's metrics endpoint.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/stats/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{engine::Engine, index_stats, units};

use crate::{
    error::OpenSearchError,
    index_options::{Closed, available_or_none},
    params,
    rollups::answer,
};

/// The URL parameters `_stats` takes; all but `groups` and those that choose indices change nothing here.
const PARAMS: &[&str] = &[
    "level",
    "fields",
    "completion_fields",
    "fielddata_fields",
    "groups",
    "include_segment_file_sizes",
    "include_unloaded_segments",
    "ignore_unavailable",
    "allow_no_indices",
    "expand_wildcards",
    "forbid_closed_indices",
    "timeout",
];

/// The groups of searches that `groups` names.
pub(crate) fn groups(query: &[(String, String)]) -> String {
    params::last(query, "groups").unwrap_or_default().to_owned()
}

async fn run(
    engine: Arc<Engine>,
    index: String,
    metric: Option<String>,
    uri: Uri,
    query: Vec<(String, String)>,
) -> Result<Response, Response> {
    let metrics =
        index_stats::metrics(uri.path(), metric.as_deref()).map_err(OpenSearchError::from)?;
    params::check(&uri, &query, PARAMS)?;
    if let Some(timeout) = params::last(&query, "timeout") {
        units::time_value("IndicesStatsRequest.timeout", timeout).map_err(OpenSearchError::from)?;
    }
    let index = available_or_none(engine.catalog(), &query, &index, Closed::LeftOut)?;
    let groups = groups(&query);
    answer(&uri, &query, PARAMS, move || {
        index_stats::stats(&engine, &index, &metrics, &groups)
    })
    .await
}

/// Handles `GET /_stats`: every index.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_stats",
    responses((status = 200, description = "`_all` and each index's `docs`, `store`, `indexing`, `search`, `refresh`."))
)]
pub async fn all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(engine, "_all".to_owned(), None, uri, query).await
}

/// Handles `GET /_stats/{metric}`: the metrics named, of every index.
///
/// # Errors
///
/// 400 for an unknown metric or parameter.
#[utoipa::path(
    get,
    path = "/_stats/{metric}",
    params(("metric" = String, Path, description = "A comma list of metrics, or `_all`.")),
    responses((status = 200, description = "The metrics named."))
)]
pub async fn all_metric(
    State(engine): State<Arc<Engine>>,
    Path(metric): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(engine, "_all".to_owned(), Some(metric), uri, query).await
}

/// Handles `GET /{index}/_stats`.
///
/// # Errors
///
/// 404 for a missing index.
#[utoipa::path(
    get,
    path = "/{index}/_stats",
    params(("index" = String, Path, description = "An index expression.")),
    responses((status = 200, description = "The indices' statistics."))
)]
pub async fn index(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(engine, index, None, uri, query).await
}

/// Handles `GET /{index}/_stats/{metric}`.
///
/// # Errors
///
/// 400 for an unknown metric, 404 for a missing index.
#[utoipa::path(
    get,
    path = "/{index}/_stats/{metric}",
    params(
        ("index" = String, Path, description = "An index expression."),
        ("metric" = String, Path, description = "A comma list of metrics, or `_all`."),
    ),
    responses((status = 200, description = "The metrics named."))
)]
pub async fn index_metric(
    State(engine): State<Arc<Engine>>,
    Path((index, metric)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(engine, index, Some(metric), uri, query).await
}
