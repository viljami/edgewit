//! `GET [/{index}]/_stats[/{metric}]` (T-154): index statistics, OpenSearch's metrics endpoint.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/stats/>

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
    units,
};
use serde_json::Value;

use crate::{
    error::OpenSearchError,
    index_options::{Closed, available_or_none},
    node::Node,
    params,
    rollups::answer,
};

/// The URL parameters `_stats` takes. Every segment is loaded, so `include_unloaded_segments` changes nothing.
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

/// What `query` asks to be shown beside the metrics.
struct Shown {
    level: Level,
    groups: String,
    completion_fields: Option<String>,
    fielddata_fields: Option<String>,
    file_sizes: bool,
}

/// How deep the answer goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Cluster,
    Indices,
    Shards,
}

impl Shown {
    fn parse(query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        let level = match params::last(query, "level") {
            None | Some("indices") => Level::Indices,
            Some("cluster") => Level::Cluster,
            Some("shards") => Level::Shards,
            Some(other) => {
                return Err(OpenSearchError::illegal_argument(format!(
                    "level parameter must be one of [cluster] or [indices] or [shards] but was [{other}]"
                )));
            }
        };
        let fields = |name| {
            let given = params::last(query, name).or_else(|| params::last(query, "fields"));
            given.map(str::to_owned)
        };
        Ok(Self {
            level,
            groups: groups(query),
            completion_fields: fields("completion_fields"),
            fielddata_fields: fields("fielddata_fields"),
            file_sizes: params::boolean(query, "include_segment_file_sizes")?.unwrap_or(false),
        })
    }

    /// The statistics of `index` that the `metrics` name, on the node `node`.
    fn of(
        &self,
        engine: &Engine,
        index: &str,
        metrics: &[&str],
        node: &Node,
    ) -> Result<Value, IndexError> {
        let asked = Asked {
            metrics,
            groups: &self.groups,
            completion_fields: self.completion_fields.as_deref(),
            fielddata_fields: self.fielddata_fields.as_deref(),
            file_sizes: self.file_sizes,
            shards_of: (self.level == Level::Shards).then_some(node.id.as_str()),
        };
        let mut answer = index_stats::stats(engine, index, &asked)?;
        if self.level == Level::Cluster
            && let Some(answer) = answer.as_object_mut()
        {
            answer.remove("indices");
        }
        if self.level == Level::Shards {
            add_ingestion(&mut answer, node);
        }
        Ok(answer)
    }
}

/// Adds what the readers of streams on `node` count (ADR 0490) to their shards in `answer`.
fn add_ingestion(answer: &mut Value, node: &Node) {
    let indices = answer["indices"].as_object_mut().into_iter().flatten();
    for (_, index) in indices {
        let uuid = index["uuid"].as_str().unwrap_or_default().to_owned();
        let shards = index["shards"].as_object_mut().into_iter().flatten();
        for (number, copies) in shards {
            let stats = number
                .parse()
                .ok()
                .and_then(|number| node.ingestion.stats(&uuid, number));
            if let Some(stats) = stats {
                copies[0]["polling_ingest_stats"] = stats;
            }
        }
    }
}

/// Where the statistics are.
type At = (State<Arc<Engine>>, State<Arc<Node>>);

async fn run(
    (State(engine), State(node)): At,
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
    let shown = Shown::parse(&query)?;
    let index = available_or_none(engine.catalog(), &query, &index, Closed::LeftOut)?;
    answer(&uri, &query, PARAMS, move || {
        shown.of(&engine, &index, &metrics, &node)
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
    responses((status = 200, description = "`_all` and each index's `docs`, `store`, `indexing`, `search` and the other metrics."))
)]
pub async fn all(
    at: At,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(at, "_all".to_owned(), None, uri, query).await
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
    at: At,
    Path(metric): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(at, "_all".to_owned(), Some(metric), uri, query).await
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
    at: At,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(at, index, None, uri, query).await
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
    at: At,
    Path((index, metric)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(at, index, Some(metric), uri, query).await
}
