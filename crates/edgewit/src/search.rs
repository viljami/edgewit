//! `GET|POST /{index}/_search` and `GET|POST /{index}/_count` (spec §5, ADR 0008). `{index}` is an index expression:
//! names, `*` wildcards, commas or `_all`.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/count/>

use std::{sync::Arc, time::Instant};

use axum::{
    Extension,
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
    cluster::{Cluster, ccs},
    contexts::Contexts,
    error::OpenSearchError,
    indices::{blocking, reject_path},
    params,
    preference::Preference,
    render,
    security::{
        Caller,
        restrictions::{self, Reader, unsupported},
        user_name,
    },
    state::AppState,
};

/// The URL parameters `_search` takes besides the global ones.
const SEARCH_PARAMS: &[&str] = &[
    "from",
    "size",
    "preference",
    "search_type",
    "q",
    "df",
    "default_operator",
    "analyzer",
    "analyze_wildcard",
    "lenient",
    "scroll",
];

/// The URL parameters `_count` takes besides the global ones.
const COUNT_PARAMS: &[&str] = &[
    "preference",
    "q",
    "df",
    "default_operator",
    "analyzer",
    "analyze_wildcard",
    "lenient",
];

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
    /// `/_search` without an index: the only path a `pit` search takes.
    indexless: bool,
    uri: Uri,
    query: Vec<(String, String)>,
    body: Bytes,
    /// The signed-in user, who owns a scroll this search opens.
    user: Option<String>,
    /// What the signed-in user may read.
    reader: Reader,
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
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    run_search(
        state.engine,
        state.contexts,
        state.cluster,
        Request {
            method: Method::POST,
            index,
            indexless: false,
            uri,
            query,
            body,
            user: user_name(caller.as_deref()),
            reader: Reader::new(caller.as_deref()),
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
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    run_search(
        state.engine,
        state.contexts,
        state.cluster,
        Request {
            method: Method::GET,
            index,
            indexless: false,
            uri,
            query,
            body,
            user: user_name(caller.as_deref()),
            reader: Reader::new(caller.as_deref()),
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
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    run_count(
        state.engine,
        state.cluster,
        Request {
            method: Method::POST,
            index,
            indexless: false,
            uri,
            query,
            body,
            user: None,
            reader: Reader::new(caller.as_deref()),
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
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    run_count(
        state.engine,
        state.cluster,
        Request {
            method: Method::GET,
            index,
            indexless: false,
            uri,
            query,
            body,
            user: None,
            reader: Reader::new(caller.as_deref()),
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
    contexts: Arc<Contexts>,
    cluster: Option<Arc<Cluster>>,
    mut request: Request,
) -> Result<Response, Response> {
    reject_path(&request.method, request.uri.path(), &request.index)?;
    let accepted: Vec<&str> = SEARCH_PARAMS
        .iter()
        .chain(options::PARAMS)
        .copied()
        .collect();
    params::check(&request.uri, &request.query, &accepted)?;
    let pit = pit::take(&request.body)?;
    if let Some((rest, _, _)) = &pit {
        request.body = rest.clone();
    }
    request.body = url_query::apply(&request.query, request.body)?;
    let as_int = options::total_as_int(&request.query)?;
    request.body = options::track_total_hits(&request.query, as_int, request.body)?;
    let pretty = render::is_pretty(&request.query)?;
    let from = number(&request.query, "from")?;
    let size = number(&request.query, "size")?;
    let preference = Preference::parse(&request.query)?;
    let dfs = search_type(&request.query)?;
    let started = Instant::now();
    let body = search::request::body(&request.body).map_err(OpenSearchError::from)?;
    let mut parsed =
        search::request::search(body.as_ref(), from, size).map_err(OpenSearchError::from)?;
    parsed.dfs = dfs;
    if let Some(source) = options::source(&request.query)? {
        parsed.source = source;
    }
    let scroll = params::last(&request.query, "scroll").map(str::to_owned);
    if request.reader.restricts() {
        if pit.is_some() {
            return Err(unsupported("A point in time search", None).into());
        }
        if cluster.is_some() {
            return Err(unsupported("A search in a cluster", None).into());
        }
    }
    if pit.is_some() || scroll.is_some() {
        scroll::single_node(cluster.as_ref())?;
        let mut body = match pit {
            Some(_) if !request.indexless => return Err(pit::on_index_path().into()),
            Some((_, id, keep)) => pit::search_in(contexts, id, keep, parsed).await?,
            None => {
                let keep = scroll.unwrap_or_default();
                if request.reader.restricts() {
                    let (targets, _) =
                        restrictions::targets(&engine, &request.reader, &request.index)
                            .map_err(OpenSearchError::from)?;
                    restrictions::refuse_masked(&targets, &request.body)
                        .map_err(OpenSearchError::from)?;
                }
                let owner = (request.user, request.reader);
                scroll::start(engine, contexts, owner, request.index, parsed, &keep).await?
            }
        };
        body["took"] = json!(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
        if as_int {
            options::plain_total(&mut body);
        }
        return Ok(render::json(&body, pretty));
    }
    let remote = cluster
        .as_ref()
        .filter(|cluster| ccs::names_remote(cluster, &request.index));
    let mut body = if let Some(cluster) = remote {
        let ask = ccs::ask(&request.index, &request.body, from, size, dfs);
        ccs::search(cluster, &engine, ask, parsed, request.reader.user()).await?
    } else {
        let Some(index) = options::available(&engine, &request.query, &request.index)? else {
            return Ok(options::no_indices(parsed.size, as_int, pretty));
        };
        let raw = request.body;
        if let Some(cluster) = cluster {
            crate::cluster::search::answer(
                &cluster, &engine, &index, parsed, &raw, size, preference,
            )
            .await?
        } else {
            let only = preference.shards;
            let reader = request.reader;
            blocking(move || {
                let searched = Searched {
                    index: &index,
                    reader: &reader,
                    only: only.as_deref(),
                };
                answer(&engine, &searched, &mut parsed, &raw, size)
            })
            .await?
        }
    };
    let took = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    body["took"] = json!(took);
    if as_int {
        options::plain_total(&mut body);
    }
    Ok(render::json(&body, pretty))
}

/// What a search runs on: the indices `index` names, as `reader` may read them, and only the shards `only` names
/// when it names any.
pub(crate) struct Searched<'a> {
    pub index: &'a str,
    pub reader: &'a Reader,
    pub only: Option<&'a [u32]>,
}

/// Runs a parsed search: the `_search` answer without `took`. `raw` is the body as sent, which a rollup index reads
/// in its source's terms (ADR 0013).
///
/// # Errors
///
/// Those of the search: a missing index, a query that does not fit the mapping.
pub(crate) fn answer(
    engine: &Engine,
    searched: &Searched<'_>,
    parsed: &mut search::request::SearchRequest,
    raw: &[u8],
    size: Option<i64>,
) -> Result<Value, edgewit_core::error::IndexError> {
    let (targets, filters) = restrictions::targets(engine, searched.reader, searched.index)?;
    restrictions::refuse_masked(&targets, raw)?;
    let targets = keep_shards(targets, searched.only);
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
    // A search that reaches no shard, such as a pattern matching only closed indices, scores nothing at 0.0.
    let result = if targets.is_empty() {
        search::SearchResult {
            max_score: Some(json!(0.0)),
            ..result
        }
    } else {
        result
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
    mut request: Request,
) -> Result<Response, Response> {
    reject_path(&request.method, request.uri.path(), &request.index)?;
    params::check(&request.uri, &request.query, COUNT_PARAMS)?;
    request.body = url_query::apply(&request.query, request.body)?;
    let pretty = render::is_pretty(&request.query)?;
    let preference = Preference::parse(&request.query)?;
    let body = search::request::body(&request.body).map_err(OpenSearchError::from)?;
    let query = search::request::count(body.as_ref()).map_err(OpenSearchError::from)?;
    let index = request.index;
    let reader = request.reader;
    if let Some(cluster) = cluster {
        if reader.restricts() {
            return Err(unsupported("A count in a cluster", None).into());
        }
        let body =
            crate::cluster::search::count(&cluster, &engine, &index, &request.body, preference)
                .await?;
        return Ok(render::json(&body, pretty));
    }
    let (count, targets) = blocking(move || {
        let (targets, filters) = restrictions::targets(&engine, &reader, &index)?;
        let targets = keep_shards(targets, preference.shards.as_deref());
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

pub mod all;
pub mod explain;
mod options;
pub mod pit;
pub mod scroll;
mod url_query;
pub mod validate;

#[cfg(test)]
mod tests;
