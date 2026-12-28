//! `POST /{index}/_close` and `POST /{index}/_open`: a closed index keeps its data and metadata but refuses reads and
//! writes (`index_closed_exception`), and patterns leave it out.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/close-index/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/open-index/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
};
use serde_json::{Map, Value, json};

use crate::{
    error::OpenSearchError,
    index_options::{Closed, available_or_none},
    indices::{blocking, reject_path},
    node::Node,
    params, render, tasks,
};

/// The parameters both take; Edgewit has no other copies to wait for, nor a cluster manager to time out on.
const PARAMS: &[&str] = &[
    "wait_for_active_shards",
    "timeout",
    "master_timeout",
    "cluster_manager_timeout",
    "ignore_unavailable",
    "allow_no_indices",
    "expand_wildcards",
];

/// Whether indices may be closed (ADR 0444).
pub(crate) const CLOSING: &str = "cluster.indices.close.enable";

/// Handles `POST /{index}/_close`.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing index.
#[utoipa::path(
    post,
    path = "/{index}/_close",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`indices`: each index closed now."))
)]
pub async fn close(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    if !node.settings.is_on(CLOSING) {
        let reason = format!(
            "closing indices is disabled - set [{CLOSING}: true] to enable it. NOTE: closed indices still consume a \
             significant amount of diskspace"
        );
        let refused = IndexError::of(ErrorKind::IllegalStateException, reason);
        return Err(OpenSearchError::from(refused).into());
    }
    let index = available_or_none(engine.catalog(), &query, &index, Closed::Kept)?;
    let closed = blocking(move || engine.close(&index)).await?;
    let indices: Map<String, Value> = closed
        .iter()
        .map(|name| (name.clone(), json!({"closed": true})))
        .collect();
    let body = json!({
        "acknowledged": true,
        "shards_acknowledged": !indices.is_empty(),
        "indices": indices,
    });
    Ok(render::json(&body, pretty))
}

/// Handles `POST /{index}/_open`.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing index.
#[utoipa::path(
    post,
    path = "/{index}/_open",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "Opened."))
)]
pub async fn open(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    params::check(&uri, &query, &[PARAMS, &["wait_for_completion"]].concat())?;
    if !tasks::api::waits(&query)? {
        let reason =
            "Edgewit answers once the index is open: [wait_for_completion] cannot be [false]";
        return Err(OpenSearchError::illegal_argument(reason).into());
    }
    let pretty = render::is_pretty(&query)?;
    let index = available_or_none(engine.catalog(), &query, &index, Closed::Kept)?;
    blocking(move || engine.open(&index)).await?;
    Ok(render::json(
        &json!({"acknowledged": true, "shards_acknowledged": true}),
        pretty,
    ))
}

/// Refuses to open or close indices that the path does not name, once the parameters are checked.
fn no_index(uri: &Uri, query: &[(String, String)]) -> Response {
    match params::check(uri, query, PARAMS) {
        Ok(()) => OpenSearchError::from(IndexError::validation("index is missing")).into_response(),
        Err(refused) => refused.into_response(),
    }
}

/// Handles `POST /_close`, which OpenSearch refuses for want of an index.
#[utoipa::path(
    post,
    path = "/_close",
    responses((status = 400, description = "The path names no index."))
)]
pub async fn close_none(uri: Uri, Query(query): Query<Vec<(String, String)>>) -> Response {
    no_index(&uri, &query)
}

/// Handles `POST /_open`, which OpenSearch refuses for want of an index.
#[utoipa::path(
    post,
    path = "/_open",
    responses((status = 400, description = "The path names no index."))
)]
pub async fn open_none(uri: Uri, Query(query): Query<Vec<(String, String)>>) -> Response {
    no_index(&uri, &query)
}
