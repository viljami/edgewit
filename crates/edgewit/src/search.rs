//! `GET|POST /{index}/_search` and `GET|POST /{index}/_count` (spec §5, ADR 0008). `{index}` is an index expression:
//! names, `*` wildcards, commas or `_all`.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/count/>

use std::{sync::Arc, time::Instant};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    rollup::{self, Job},
    search,
};
use serde_json::{Map, Value, json};

use crate::{
    cluster::Cluster,
    error::OpenSearchError,
    indices::{blocking, reject_path},
    params, render,
};

/// The URL parameters `_search` takes besides the global ones.
const SEARCH_PARAMS: &[&str] = &["from", "size", "preference", "search_type"];

/// The URL parameters `_count` takes besides the global ones.
const COUNT_PARAMS: &[&str] = &["preference"];

/// The shards a `preference` of `_shards:<n>[,<n>…]` limits a search to (ADR 0019). Any other preference picks a
/// copy among replicas, and one node holds only primaries, so it changes nothing.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a shard number that is not one.
pub(crate) fn preferred_shards(
    query: &[(String, String)],
) -> Result<Option<Vec<u32>>, OpenSearchError> {
    let Some(list) =
        params::last(query, "preference").and_then(|value| value.strip_prefix("_shards:"))
    else {
        return Ok(None);
    };
    let list = list.split('|').next().unwrap_or_default();
    list.split(',')
        .map(|number| {
            number.parse().map_err(|_| {
                OpenSearchError::illegal_argument(format!(
                    "Failed to parse int parameter [preference] with value [{number}]"
                ))
            })
        })
        .collect::<Result<Vec<u32>, _>>()
        .map(Some)
}

/// `search_type`: `query_then_fetch`, or `dfs_query_then_fetch` (ADR 0019), with OpenSearch's error otherwise.
fn search_type(query: &[(String, String)]) -> Result<bool, OpenSearchError> {
    match params::last(query, "search_type") {
        None | Some("query_then_fetch") => Ok(false),
        Some("dfs_query_then_fetch") => Ok(true),
        Some(other) => Err(OpenSearchError::illegal_argument(format!(
            "No search type for [{other}]"
        ))),
    }
}

struct Request {
    method: Method,
    index: String,
    uri: Uri,
    query: Vec<(String, String)>,
    body: Bytes,
}

/// Handles `POST /{index}/_search`.
///
/// # Errors
///
/// 400 for a request OpenSearch refuses (with its `parsing_exception`, `x_content_parse_exception` or
/// `search_phase_execution_exception`), 404 for a missing index, 503 during recovery.
#[utoipa::path(
    post,
    path = "/{index}/_search",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "The hits, `hits.total` and `max_score`."))
)]
pub async fn post(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    run_search(
        engine,
        cluster,
        Request {
            method: Method::POST,
            index,
            uri,
            query,
            body,
        },
    )
    .await
}

/// Handles `GET /{index}/_search`, the same as `POST` (a body is allowed).
///
/// # Errors
///
/// Those of `POST /{index}/_search`.
#[utoipa::path(
    get,
    path = "/{index}/_search",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "The hits, `hits.total` and `max_score`."))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    run_search(
        engine,
        cluster,
        Request {
            method: Method::GET,
            index,
            uri,
            query,
            body,
        },
    )
    .await
}

/// Handles `POST /{index}/_count`.
///
/// # Errors
///
/// As `POST /{index}/_search`.
#[utoipa::path(
    post,
    path = "/{index}/_count",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`count`: the documents the query matches."))
)]
pub async fn count_post(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    run_count(
        engine,
        cluster,
        Request {
            method: Method::POST,
            index,
            uri,
            query,
            body,
        },
    )
    .await
}

/// Handles `GET /{index}/_count`, the same as `POST`.
///
/// # Errors
///
/// As `POST /{index}/_count`.
#[utoipa::path(
    get,
    path = "/{index}/_count",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`count`: the documents the query matches."))
)]
pub async fn count_get(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    run_count(
        engine,
        cluster,
        Request {
            method: Method::GET,
            index,
            uri,
            query,
            body,
        },
    )
    .await
}

/// A URL parameter as a whole number, with OpenSearch's error otherwise.
fn number(query: &[(String, String)], name: &str) -> Result<Option<i64>, OpenSearchError> {
    params::last(query, name)
        .map(|value| {
            value.parse().map_err(|_| {
                OpenSearchError::illegal_argument(format!(
                    "Failed to parse int parameter [{name}] with value [{value}]"
                ))
            })
        })
        .transpose()
}

fn shards(count: usize) -> Value {
    json!({"total": count, "successful": count, "skipped": 0, "failed": 0})
}

async fn run_search(
    engine: Arc<Engine>,
    cluster: Option<Arc<Cluster>>,
    request: Request,
) -> Result<Response, Response> {
    reject_path(&request.method, request.uri.path(), &request.index)?;
    params::check(&request.uri, &request.query, SEARCH_PARAMS)?;
    let pretty = render::is_pretty(&request.query)?;
    let from = number(&request.query, "from")?;
    let size = number(&request.query, "size")?;
    let only = preferred_shards(&request.query)?;
    let dfs = search_type(&request.query)?;
    let started = Instant::now();
    let body = search::request::body(&request.body).map_err(OpenSearchError::from)?;
    let mut parsed =
        search::request::search(body.as_ref(), from, size).map_err(OpenSearchError::from)?;
    parsed.dfs = dfs;
    let index = request.index;
    let raw = request.body;
    let mut body = match cluster {
        Some(cluster) => {
            crate::cluster::search::answer(&cluster, &engine, &index, parsed, &raw, size, only)
                .await?
        }
        None => {
            blocking(move || answer(&engine, &index, &mut parsed, &raw, size, only.as_deref()))
                .await?
        }
    };
    let took = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    body["took"] = json!(took);
    Ok(render::json(&body, pretty))
}

/// Runs a parsed search over the indices `index` names: the `_search` answer without `took`. `raw` is the body as
/// sent, which a rollup index reads in its source's terms (ADR 0013).
///
/// # Errors
///
/// Those of the search: a missing index, a query that does not fit the mapping.
pub(crate) fn answer(
    engine: &Engine,
    index: &str,
    parsed: &mut search::request::SearchRequest,
    raw: &[u8],
    size: Option<i64>,
    only: Option<&[u32]>,
) -> Result<Value, edgewit_core::error::IndexError> {
    let (targets, filters) = engine.search_targets(index)?;
    let targets = keep_shards(targets, only);
    parsed.filters = filters;
    let jobs: Vec<Job> = if targets.iter().any(|(meta, _)| meta.settings.rollup_index) {
        engine
            .rollups()
            .list()?
            .into_iter()
            .map(|entry| entry.job)
            .collect()
    } else {
        Vec::new()
    };
    let result = match rollup::search::job_of(&targets, &jobs)? {
        Some(job) => rollup::search::search(&targets, &job, raw, size)?,
        None => search::search(&targets, parsed)?,
    };
    Ok(render_result(result, parsed.size))
}

/// A search's result as `_search` answers it, without `took`. `size` is the request's: OpenSearch says it stopped
/// early when it needs no hits.
pub(crate) fn render_result(result: search::SearchResult, size: u64) -> Value {
    let mut hits = Map::new();
    if let Some((value, exact)) = result.total {
        hits.insert(
            "total".into(),
            json!({"value": value, "relation": if exact { "eq" } else { "gte" }}),
        );
    }
    hits.insert("max_score".into(), result.max_score.unwrap_or(Value::Null));
    hits.insert("hits".into(), Value::Array(result.hits));
    let mut body = json!({
        "took": 0,
        "timed_out": false,
        "_shards": shards(result.shards),
        "hits": hits,
    });
    if let Some(aggregations) = result.aggregations {
        // OpenSearch's query phase stops collecting hits early when it needs none, and says so.
        if size == 0 {
            body["terminated_early"] = Value::Bool(true);
        }
        body["aggregations"] = Value::Object(aggregations);
    }
    body
}

/// `targets` without the shards a `preference=_shards:…` leaves out.
fn keep_shards(targets: Vec<search::Target>, only: Option<&[u32]>) -> Vec<search::Target> {
    match only {
        Some(only) => targets
            .into_iter()
            .filter(|(_, shard)| only.contains(&shard.number()))
            .collect(),
        None => targets,
    }
}

async fn run_count(
    engine: Arc<Engine>,
    cluster: Option<Arc<Cluster>>,
    request: Request,
) -> Result<Response, Response> {
    reject_path(&request.method, request.uri.path(), &request.index)?;
    params::check(&request.uri, &request.query, COUNT_PARAMS)?;
    let pretty = render::is_pretty(&request.query)?;
    let only = preferred_shards(&request.query)?;
    let body = search::request::body(&request.body).map_err(OpenSearchError::from)?;
    let query = search::request::count(body.as_ref()).map_err(OpenSearchError::from)?;
    let index = request.index;
    if let Some(cluster) = cluster {
        let body =
            crate::cluster::search::count(&cluster, &engine, &index, &request.body, only).await?;
        return Ok(render::json(&body, pretty));
    }
    let (count, targets) = blocking(move || {
        let (targets, filters) = engine.search_targets(&index)?;
        let targets = keep_shards(targets, only.as_deref());
        Ok((
            search::count_filtered(&targets, &query, &filters)?,
            targets.len(),
        ))
    })
    .await?;
    Ok(render::json(
        &json!({"count": count, "_shards": shards(targets)}),
        pretty,
    ))
}

#[cfg(test)]
mod tests;
