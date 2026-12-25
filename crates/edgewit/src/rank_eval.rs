//! `[/{index}]/_rank_eval` (ADR 0262): how well searches rank the documents that people have rated. The endpoint reads the
//! searches, and [`layer`] then sends them as the `_msearch` that a client would have sent: to whichever nodes have the
//! documents, and only as far as the caller may read them.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/rank-eval/>

use std::sync::Arc;

use axum::{
    Router,
    body::{Bytes, to_bytes},
    extract::{Query, Request, State},
    http::{StatusCode, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    rank_eval::{Evaluation, RankEval},
};
use serde_json::{Map, Value};
use tower::ServiceExt;

use crate::{
    error::OpenSearchError, indices::blocking, params, render, search::search_type, sent_on,
};

const PATH: &str = "_rank_eval";

/// The URL parameters that say which indices are searched.
const INDEX_OPTIONS: [&str; 4] = [
    "allow_no_indices",
    "expand_wildcards",
    "ignore_throttled",
    "ignore_unavailable",
];

type Params = Query<Vec<(String, String)>>;

/// `router` behind this module. It goes outside users and roles, which check both the evaluation and its searches.
pub fn layer(router: Router) -> Router {
    let searches = Arc::new(router.clone());
    Router::new()
        .fallback_service(router)
        .layer(middleware::from_fn_with_state(searches, run))
}

async fn run(State(searches): State<Arc<Router>>, request: Request, next: Next) -> Response {
    let Some(before) = request.uri().path().strip_suffix(PATH).map(str::to_owned) else {
        return next.run(request).await;
    };
    let (parts, body) = request.into_parts();
    let mut answer = next.run(Request::from_parts(parts.clone(), body)).await;
    let Some(evaluation) = answer.extensions_mut().remove::<Evaluation>() else {
        return answer;
    };
    let query = sent_on::query(&parts.uri);
    let uri = format!(
        "{before}_msearch?max_concurrent_searches={}",
        evaluation.max_concurrent_searches
    );
    let search = sent_on::request(
        parts,
        &uri,
        Bytes::from(evaluation.searches(&header(&query))),
    );
    let answer = match Router::clone(&searches).oneshot(search).await {
        Ok(answer) => answer,
        Err(never) => match never {},
    };
    if answer.status() != StatusCode::OK {
        return answer;
    }
    let Ok(bytes) = to_bytes(answer.into_body(), usize::MAX).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let found: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let responses = found["responses"].as_array();
    let shown = |error: &IndexError| OpenSearchError::from(error.clone()).body();
    let value = evaluation.answer(responses.map_or(&[], Vec::as_slice), shown);
    let answer = render::json(&value, sent_on::is_pretty(&query));
    sent_on::filtered(answer, &query).await
}

/// The header of each search, with what `query` says of indices and scores.
fn header(query: &[(String, String)]) -> Value {
    let names = INDEX_OPTIONS.iter().chain(&["search_type"]);
    let given = names.filter_map(|&name| {
        let value = params::last(query, name)?;
        Some((name.to_owned(), value.into()))
    });
    Value::Object(given.collect::<Map<_, _>>())
}

/// Handles `POST /_rank_eval`: measures how searches on every index rank rated documents.
///
/// # Errors
///
/// 400 for a request or a template OpenSearch refuses, 404 for a stored script that there is not. A search that fails has
/// its error in `failures`.
#[utoipa::path(
    post,
    path = "/_rank_eval",
    responses((status = 200, description = "`metric_score`, the mean of all requests; `details` of each and `failures`."))
)]
pub async fn every(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    read(engine, &uri, &query, body).await
}

/// Handles `GET /_rank_eval`, the same as `POST`.
///
/// # Errors
///
/// As `POST /_rank_eval`.
#[utoipa::path(
    get,
    path = "/_rank_eval",
    responses((status = 200, description = "`metric_score`, the mean of all requests; `details` of each and `failures`."))
)]
pub async fn every_get(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    read(engine, &uri, &query, body).await
}

/// Handles `POST /{index}/_rank_eval`: measures how searches rank rated documents.
///
/// # Errors
///
/// As `POST /_rank_eval`.
#[utoipa::path(
    post,
    path = "/{index}/_rank_eval",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`metric_score`, the mean of all requests; `details` of each and `failures`."))
)]
pub async fn some(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    read(engine, &uri, &query, body).await
}

/// Handles `GET /{index}/_rank_eval`, the same as `POST`.
///
/// # Errors
///
/// As `POST /_rank_eval`.
#[utoipa::path(
    get,
    path = "/{index}/_rank_eval",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`metric_score`, the mean of all requests; `details` of each and `failures`."))
)]
pub async fn some_get(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    read(engine, &uri, &query, body).await
}

/// The answer that [`layer`] takes for the evaluation that `body` asks for.
async fn read(
    engine: Arc<Engine>,
    uri: &Uri,
    query: &[(String, String)],
    body: Bytes,
) -> Result<Response, Response> {
    let known: Vec<&str> = INDEX_OPTIONS.into_iter().chain(["search_type"]).collect();
    params::check(uri, query, &known)?;
    search_type(params::last(query, "search_type"))?;
    let evaluation = blocking(move || {
        RankEval::parse(&String::from_utf8_lossy(&body))?.evaluation(engine.scripts())
    })
    .await?;
    let mut answer = StatusCode::OK.into_response();
    answer.extensions_mut().insert(evaluation);
    Ok(answer)
}

#[cfg(test)]
mod tests;
