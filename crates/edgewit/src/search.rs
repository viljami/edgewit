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
    slow_log::searches,
};
use serde_json::{Map, Value, json};

use crate::{
    cluster::{Cluster, ccs},
    contexts::Contexts,
    error::OpenSearchError,
    indices::reject_path,
    params,
    preference::{Only, Preference},
    render,
    security::{
        Caller,
        restrictions::{self, Reader},
        user_name,
    },
    state::AppState,
};
use piped::{Asked, Piped};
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
    options::check(uri, query, SEARCH_PARAMS)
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
    check_params(&request.uri, &request.query)?;
    let pit = pit::take(&request.body)?;
    if let Some((rest, _, _)) = &pit {
        request.body = rest.clone();
    }
    accepted::check(&request.query)?;
    let as_int = options::total_as_int(&request.query)?;
    request.body = options::with_url(&request.query, as_int, request.body)?;
    let pretty = render::is_pretty(&request.query)?;
    let preference = Preference::parse(&request.query).map_err(OpenSearchError::from)?;
    let dfs = search_type(params::last(&request.query, "search_type"))?;
    let started = Instant::now();
    let (piped, mut parsed) = pipeline(&engine, &mut request)?;
    parsed.dfs = dfs;
    search::hybrid::check(&parsed).map_err(OpenSearchError::from)?;
    parsed.names = params::boolean(&request.query, "typed_keys")?.into();
    parsed.whole = whole::asked(&request.query)?;
    let whole = parsed.whole;
    let done = |mut body: Value| {
        if whole {
            whole::in_time(&body)?;
        }
        if let Some(piped) = &piped {
            piped.finish(&mut body)?;
        }
        body["took"] = json!(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
        if as_int {
            options::plain_total(&mut body);
        }
        Ok(render::json(&body, pretty))
    };
    if let Some(source) = options::source(&request.query)? {
        // The other nodes read it in the body.
        request.body = timeout::with(&request.body, "_source", &source.as_value()).into();
        parsed.source = source;
    }
    let scroll = params::last(&request.query, "scroll").map(str::to_owned);
    if scroll.is_none() {
        request.body = timeout::or_default(&mut parsed, request.body);
    }
    if pit.is_some() || scroll.is_some() {
        let held = scroll::Holders {
            contexts,
            engine,
            cluster,
        };
        let body = match pit {
            Some(_) if !request.indexless => return Err(pit::on_index_path().into()),
            Some((_, id, keep)) => {
                let sent = (&*request.body, &request.reader);
                pit::search_in(held, (id, keep), parsed, sent).await?
            }
            None => {
                let keep = scroll.unwrap_or_default();
                let owner = (request.user, request.reader);
                let opened = (request.index, request.body);
                scroll::start(held, owner, opened, parsed, (&keep, preference)).await?
            }
        };
        return done(body);
    }
    let remote = cluster
        .as_ref()
        .is_some_and(|cluster| ccs::names_remote(cluster, &request.index));
    let index = if remote {
        request.index
    } else {
        let Some(index) = options::available(&engine, &request.query, &request.index)? else {
            return done(options::nothing());
        };
        index
    };
    let sent = Sent {
        index,
        raw: request.body,
        reader: request.reader,
        preference,
    };
    done(run(&engine, cluster.as_ref(), parsed, sent).await?)
}

/// The pipeline of `request` and the search it makes, which `request` then has as its body.
fn pipeline(
    engine: &Engine,
    request: &mut Request,
) -> Result<(Option<Piped>, search::request::SearchRequest), OpenSearchError> {
    let (own, body) = piped::take(std::mem::take(&mut request.body));
    let asked = Asked {
        named: params::last(&request.query, "search_pipeline"),
        own,
        index: (!request.indexless).then_some(request.index.as_str()),
    };
    let (piped, parsed, body) = Piped::prepare(engine, asked, piped::parse(&body)?, body)?;
    request.body = body;
    Ok((piped, parsed))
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
pub mod scroll;
pub(crate) mod timeout;
mod url_query;
pub mod validate;
mod waiting;
pub(crate) mod whole;

#[cfg(test)]
mod tests;
