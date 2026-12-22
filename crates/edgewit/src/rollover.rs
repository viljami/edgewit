//! `POST /{alias}/_rollover` and `POST /{alias}/_rollover/{new_index}` (T-150, ADR 0015), of a data stream too
//! (ADR 0130).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/rollover/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{engine::Engine, rollover, search};
use serde_json::{Map, Value, json};

use crate::{
    error::OpenSearchError,
    indices::{blocking, reject_path},
    params, render,
};

/// `dry_run`, and what a single node accepts and ignores.
const PARAMS: &[&str] = &[
    "dry_run",
    "timeout",
    "cluster_manager_timeout",
    "wait_for_active_shards",
];

type Params = Query<Vec<(String, String)>>;

/// Handles `POST /{alias}/_rollover`: the new index is named after the old one's trailing number plus one.
///
/// # Errors
///
/// 400 for a target that is neither an alias nor a data stream, an old name without a trailing number, a bad body, or an existing new
/// index.
#[utoipa::path(
    post,
    path = "/{alias}/_rollover",
    params(("alias" = String, Path, description = "The alias or data stream to roll over.")),
    responses((status = 200, description = "Whether it rolled over, and each condition's result.", content_type = "application/json"))
)]
pub async fn post(
    State(engine): State<Arc<Engine>>,
    Path(alias): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    run(engine, alias, None, &uri, &query, &body).await
}

/// Handles `POST /{alias}/_rollover/{new_index}`.
///
/// # Errors
///
/// As `POST /{alias}/_rollover`.
#[utoipa::path(
    post,
    path = "/{alias}/_rollover/{new_index}",
    params(
        ("alias" = String, Path, description = "The alias or data stream to roll over."),
        ("new_index" = String, Path, description = "The new index's name."),
    ),
    responses((status = 200, description = "Whether it rolled over, and each condition's result.", content_type = "application/json"))
)]
pub async fn post_named(
    State(engine): State<Arc<Engine>>,
    Path((alias, new_index)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    run(engine, alias, Some(new_index), &uri, &query, &body).await
}

async fn run(
    engine: Arc<Engine>,
    alias: String,
    new_index: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
    body: &[u8],
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &alias)?;
    params::check(uri, query, PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let dry_run = params::boolean(query, "dry_run")?.unwrap_or(false);
    let request = rollover::parse(body).map_err(OpenSearchError::from)?;
    let outcome = blocking(move || {
        rollover::run(
            &engine,
            &alias,
            new_index.as_deref(),
            &request,
            dry_run,
            search::now(),
        )
    })
    .await?;
    let conditions: Map<String, Value> = outcome
        .conditions
        .iter()
        .map(|(label, met)| (label.clone(), (*met).into()))
        .collect();
    Ok(render::json(
        &json!({
            "acknowledged": outcome.rolled_over,
            "shards_acknowledged": outcome.rolled_over,
            "old_index": outcome.old_index,
            "new_index": outcome.new_index,
            "rolled_over": outcome.rolled_over,
            "dry_run": dry_run,
            "conditions": conditions,
        }),
        pretty,
    ))
}
