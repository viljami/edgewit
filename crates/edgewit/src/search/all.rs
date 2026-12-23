//! `GET|POST /_search` and `GET|POST /_count`: a search or count over every index, as `/_all/_search` is; `/_search`
//! is also the path a `pit` search takes (ADR 0034).

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::engine::Engine;

use super::Request;
use crate::{
    cluster::Cluster,
    contexts::Contexts,
    security::{Caller, restrictions::Reader, user_name},
    state::AppState,
};

fn request(
    method: Method,
    uri: Uri,
    query: Vec<(String, String)>,
    body: Bytes,
    caller: Option<&Caller>,
) -> Request {
    Request {
        method,
        index: "_all".to_owned(),
        indexless: true,
        uri,
        query,
        body,
        user: user_name(caller),
        reader: Reader::new(caller),
    }
}

/// Handles `POST /_search`.
///
/// # Errors
///
/// Those of `POST /{index}/_search`, and 400 for a `pit` search with a `scroll`.
#[utoipa::path(
    post,
    path = "/_search",
    responses((status = 200, description = "The hits, `hits.total` and `max_score`."))
)]
pub async fn post(
    State(engine): State<Arc<Engine>>,
    State(contexts): State<Arc<Contexts>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    super::run_search(
        engine,
        contexts,
        cluster,
        request(Method::POST, uri, query, body, caller.as_deref()),
    )
    .await
}

/// Handles `GET /_search`, the same as `POST`.
///
/// # Errors
///
/// Those of `POST /_search`.
#[utoipa::path(
    get,
    path = "/_search",
    responses((status = 200, description = "The hits, `hits.total` and `max_score`."))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    State(contexts): State<Arc<Contexts>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    super::run_search(
        engine,
        contexts,
        cluster,
        request(Method::GET, uri, query, body, caller.as_deref()),
    )
    .await
}

/// Handles `POST /_count`.
///
/// # Errors
///
/// Those of `POST /{index}/_count`.
#[utoipa::path(
    post,
    path = "/_count",
    responses((status = 200, description = "`count`: the documents the query matches."))
)]
pub async fn count_post(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    super::count::count(
        state.engine,
        state.cluster,
        request(Method::POST, uri, query, body, caller.as_deref()),
    )
    .await
}

/// Handles `GET /_count`, the same as `POST`.
///
/// # Errors
///
/// Those of `POST /_count`.
#[utoipa::path(
    get,
    path = "/_count",
    responses((status = 200, description = "`count`: the documents the query matches."))
)]
pub async fn count_get(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    super::count::count(
        state.engine,
        state.cluster,
        request(Method::GET, uri, query, body, caller.as_deref()),
    )
    .await
}
