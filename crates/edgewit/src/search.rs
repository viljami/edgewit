//! `GET|POST /{index}/_search` and `GET|POST /{index}/_count` (spec §5, ADR 0008). `{index}` is an index expression:
//! names, `*` wildcards, commas or `_all`.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/count/>

use std::sync::Arc;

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
    slow_log::searches,
};
use serde_json::{Map, Value, json};

use crate::{
    cluster::{Cluster, ccs},
    contexts::Contexts,
    error::OpenSearchError,
    preference::{Only, Preference},
    security::{
        Caller,
        restrictions::{self, Reader},
        user_name,
    },
    state::AppState,
};
use prepared::Prepared;
pub(crate) use waiting::{listening, refusable, searching};

/// The URL parameters `_search` takes besides the global ones.
const SEARCH_PARAMS: &[&str] = &[
    "preference",
    "routing",
    "search_type",
    "q",
    "df",
    "default_operator",
    "analyzer",
    "analyze_wildcard",
    "lenient",
    "scroll",
];

/// Checks that `_search` takes every parameter of `query`.
///
/// # Errors
///
/// OpenSearch's 400 that names the others.
pub(crate) fn check_params(uri: &Uri, query: &[(String, String)]) -> Result<(), Response> {
    check_with(uri, query, &[])
}

/// [`check_params`], with `more` that a search of another API takes.
fn check_with(uri: &Uri, query: &[(String, String)], more: &[&str]) -> Result<(), Response> {
    options::check(uri, query, &[SEARCH_PARAMS, more].concat())
}

/// `search_type`: `query_then_fetch`, or `dfs_query_then_fetch` (ADR 0019), with OpenSearch's error otherwise.
pub(crate) fn search_type(name: Option<&str>) -> Result<bool, OpenSearchError> {
    match name {
        None | Some("query_then_fetch") => Ok(false),
        Some("dfs_query_then_fetch") => Ok(true),
        Some(other) => Err(OpenSearchError::illegal_argument(format!(
            "No search type for [{other}]"
        ))),
    }
}

pub(crate) struct Request {
    pub method: Method,
    pub index: String,
    /// `/_search` without an index: the only path a `pit` search takes.
    pub indexless: bool,
    pub uri: Uri,
    pub query: Vec<(String, String)>,
    pub body: Bytes,
    /// The signed-in user, who owns a scroll this search opens.
    pub user: Option<String>,
    /// What the signed-in user may read.
    pub reader: Reader,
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

fn shards(count: usize) -> Value {
    json!({"total": count, "successful": count, "skipped": 0, "failed": 0})
}

async fn run_search(
    engine: Arc<Engine>,
    contexts: Arc<Contexts>,
    cluster: Option<Arc<Cluster>>,
    request: Request,
) -> Result<Response, Response> {
    let held = scroll::Holders {
        contexts,
        engine,
        cluster,
    };
    let (prepared, shown) = Prepared::new(held, request, &[])?;
    let body = prepared.run().await?;
    Ok(shown.render(body))
}

/// A search as it was sent: its index expression, its body with what the URL says in it, for whom, and on which copies.
pub(crate) struct Sent {
    pub index: String,
    pub raw: Bytes,
    pub reader: Reader,
    pub preference: Preference,
}

/// Runs `parsed`, the search `sent`, across clusters, over the nodes of `cluster`, or here: its answer without `took`.
///
/// # Errors
///
/// Those of the search, wherever it runs.
pub(crate) async fn run(
    engine: &Arc<Engine>,
    cluster: Option<&Arc<Cluster>>,
    mut parsed: search::request::SearchRequest,
    sent: Sent,
) -> Result<Value, Response> {
    let Sent {
        index,
        raw,
        reader,
        preference,
    } = sent;
    if let Some(cluster) = cluster {
        if ccs::names_remote(cluster, &index) {
            let ask = ccs::ask(&index, &raw, parsed.dfs);
            return ccs::search(cluster, engine, ask, parsed, reader.user()).await;
        }
        let at = (cluster, engine, &reader);
        return crate::cluster::search::answer(at, &index, parsed, &raw, preference).await;
    }
    let engine = Arc::clone(engine);
    let only = preference.only();
    let answered = searching(move || {
        let searched = Searched {
            index: &index,
            reader: &reader,
            only: &only,
        };
        answer(&engine, &searched, &mut parsed, &raw)
    });
    Ok(answered.await?)
}

/// What a search runs on: the indices `index` names, as `reader` may read them, and only the shards `only` names
/// when it names any.
pub(crate) struct Searched<'a> {
    pub index: &'a str,
    pub reader: &'a Reader,
    pub only: &'a Only,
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
) -> Result<Value, edgewit_core::error::IndexError> {
    pit::no_slice(parsed, searched.index)?;
    let (targets, filters) = restrictions::targets(engine, searched.reader, searched.index)?;
    restrictions::refuse_unsafe(targets.iter().map(|(meta, _)| meta), raw)?;
    let targets = searched.only.keep(engine, searched.index, targets);
    parsed.filters = filters;
    parsed.asked = asked(&targets, raw);
    parsed.narrow.resolve(engine.catalog())?;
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
        Some(job) => {
            let mut result = rollup::search::search(&targets, &job, raw)?;
            let mappings = targets.iter().map(|(meta, _)| &meta.mappings);
            search::typed_keys::name(&mut result, parsed, &mappings);
            result
        }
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
    Ok(render_result(result))
}

/// What the slow logs of `targets` say of the search for `body` that runs now, if one of their indices has one.
pub(crate) fn asked(targets: &[search::Target], body: &[u8]) -> Option<Arc<searches::Asked>> {
    searches::Asked::of(targets, body, crate::opaque_id::current())
}

/// A search's result as `_search` answers it, without `took`.
pub(crate) fn render_result(result: search::SearchResult) -> Value {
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
        "timed_out": result.timed_out,
        "_shards": shards(result.shards),
        "hits": hits,
    });
    if let Some(early) = result.terminated_early {
        body["terminated_early"] = early.into();
    }
    if let Some(aggregations) = result.aggregations {
        body["aggregations"] = Value::Object(aggregations);
    }
    if let Some(suggest) = result.suggest {
        body["suggest"] = Value::Object(suggest);
    }
    if let Some(shards) = result.profile {
        body["profile"] = json!({"shards": shards});
    }
    body
}

pub(crate) mod accepted;
pub mod all;
pub mod count;
pub mod explain;
mod in_body;
pub(crate) mod options;
pub(crate) mod piped;
pub mod pit;
pub mod pool;
pub(crate) mod prepared;
pub mod scroll;
pub(crate) mod timeout;
mod url_query;
pub mod validate;
mod waiting;
pub(crate) mod whole;

#[cfg(test)]
mod tests;
