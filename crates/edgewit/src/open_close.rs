//! `POST /{index}/_close` and `POST /{index}/_open`: a closed index keeps its data and metadata but refuses reads and
//! writes (`index_closed_exception`), and patterns leave it out.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/close-index/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/open-index/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::engine::Engine;
use serde_json::{Map, Value, json};

use crate::{
    index_options::{Closed, available_or_none},
    indices::{blocking, reject_path},
    params, render,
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
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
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
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let index = available_or_none(engine.catalog(), &query, &index, Closed::Kept)?;
    blocking(move || engine.open(&index)).await?;
    Ok(render::json(
        &json!({"acknowledged": true, "shards_acknowledged": true}),
        pretty,
    ))
}
