//! `_flush`, `_forcemerge` and `_cache/clear`, on every index or on an index expression.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/flush/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/force-merge/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/clear-index-cache/>
//!
//! A refresh already commits tantivy and deletes the WAL it covers (D5), which is what OpenSearch's flush does, so a
//! flush is a refresh. OpenSearch kept `_flush/synced` as a flush with a shorter answer. Edgewit keeps no query, request or fielddata cache to clear: `_cache/clear` checks the indices
//! and answers.

use edgewit_core::settings::Level;
use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::engine::Engine;

use crate::{
    copies::{self, Style},
    index_options::{self, Closed},
    indices::{blocking, reject_path},
    params, render,
};

#[derive(Clone, Copy)]
enum Operation {
    Flush,
    SyncedFlush,
    ForceMerge,
    ClearCache,
}

impl Operation {
    fn params(self) -> &'static [&'static str] {
        match self {
            Self::Flush => &["force", "wait_if_ongoing"],
            Self::SyncedFlush => &[],
            Self::ForceMerge => &[
                "max_num_segments",
                "only_expunge_deletes",
                "flush",
                "wait_for_completion",
                "primary_only",
            ],
            Self::ClearCache => &["query", "fielddata", "request", "fields", "file"],
        }
    }
}

async fn run(
    engine: Arc<Engine>,
    operation: Operation,
    method: &Method,
    index: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    if let Some(index) = &index {
        reject_path(method, uri.path(), index)?;
    }
    let index = index.unwrap_or_else(|| "_all".to_owned());
    params::check(
        uri,
        query,
        &[operation.params(), index_options::OPTIONS].concat(),
    )?;
    let index = index_options::available_or_none(engine.catalog(), query, &index, Closed::LeftOut)?;
    let pretty = render::is_pretty(query)?;
    let max_segments = match params::last(query, "max_num_segments") {
        Some(value) => value.parse::<usize>().map_err(|_| {
            crate::error::OpenSearchError::illegal_argument(format!(
                "Failed to parse int parameter [max_num_segments] with value [{value}]"
            ))
        })?,
        None => 1,
    };
    let done = blocking(move || match operation {
        Operation::Flush | Operation::SyncedFlush => engine.refresh(&index),
        Operation::ForceMerge => engine.force_merge(&index, max_segments),
        Operation::ClearCache => {
            engine.catalog().resolve_for(&index, Level::MetadataRead)?;
            engine.on_copies(&index, |_| Ok(()))
        }
    })
    .await?;
    let style = match operation {
        Operation::SyncedFlush => Style::Synced,
        _ => Style::Told,
    };
    Ok(copies::answer(done, style, pretty))
}

/// Handles `GET|POST /_flush`: every index.
///
/// # Errors
///
/// 400 for a bad parameter, 503 during recovery.
#[utoipa::path(
    method(get, post),
    path = "/_flush",
    responses((status = 200, description = "Flushed; `_shards` counts the copies."))
)]
pub async fn flush_all(
    State(engine): State<Arc<Engine>>,
    method: Method,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(engine, Operation::Flush, &method, None, &uri, &query).await
}

/// Handles `GET|POST /{index}/_flush`.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing index, 503 during recovery.
#[utoipa::path(
    method(get, post),
    path = "/{index}/_flush",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "Flushed; `_shards` counts the copies."))
)]
pub async fn flush(
    State(engine): State<Arc<Engine>>,
    method: Method,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(engine, Operation::Flush, &method, Some(index), &uri, &query).await
}

/// Handles `GET|POST /_flush/synced`: a flush of every index that only counts the copies.
///
/// # Errors
///
/// 400 for a bad parameter, 409 when a copy failed, 503 during recovery.
#[utoipa::path(
    method(get, post),
    path = "/_flush/synced",
    responses(
        (status = 200, description = "Flushed; `_shards` counts the copies."),
        (status = 409, description = "Some copies failed; `_shards` counts them."),
    )
)]
pub async fn synced_flush_all(
    State(engine): State<Arc<Engine>>,
    method: Method,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(engine, Operation::SyncedFlush, &method, None, &uri, &query).await
}

/// Handles `GET|POST /{index}/_flush/synced`.
///
/// # Errors
///
/// As `/_flush/synced`, and 404 for a missing index.
#[utoipa::path(
    method(get, post),
    path = "/{index}/_flush/synced",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses(
        (status = 200, description = "Flushed; `_shards` counts the copies."),
        (status = 409, description = "Some copies failed; `_shards` counts them."),
    )
)]
pub async fn synced_flush(
    State(engine): State<Arc<Engine>>,
    method: Method,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let index = Some(index);
    run(engine, Operation::SyncedFlush, &method, index, &uri, &query).await
}

/// Handles `POST /_forcemerge`: every index, merged to `max_num_segments` segments per shard (default 1).
///
/// # Errors
///
/// 400 for a bad parameter, 503 during recovery.
#[utoipa::path(
    post,
    path = "/_forcemerge",
    responses((status = 200, description = "Merged; `_shards` counts the copies."))
)]
pub async fn force_merge_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(
        engine,
        Operation::ForceMerge,
        &Method::POST,
        None,
        &uri,
        &query,
    )
    .await
}

/// Handles `POST /{index}/_forcemerge`.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing index, 503 during recovery.
#[utoipa::path(
    post,
    path = "/{index}/_forcemerge",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "Merged; `_shards` counts the copies."))
)]
pub async fn force_merge(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let index = Some(index);
    run(
        engine,
        Operation::ForceMerge,
        &Method::POST,
        index,
        &uri,
        &query,
    )
    .await
}

/// Handles `POST /_cache/clear`.
///
/// # Errors
///
/// 400 for a bad parameter.
#[utoipa::path(
    post,
    path = "/_cache/clear",
    responses((status = 200, description = "`_shards` counts the copies."))
)]
pub async fn clear_cache_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(
        engine,
        Operation::ClearCache,
        &Method::POST,
        None,
        &uri,
        &query,
    )
    .await
}

/// Handles `POST /{index}/_cache/clear`.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing index.
#[utoipa::path(
    post,
    path = "/{index}/_cache/clear",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`_shards` counts the copies."))
)]
pub async fn clear_cache(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let index = Some(index);
    run(
        engine,
        Operation::ClearCache,
        &Method::POST,
        index,
        &uri,
        &query,
    )
    .await
}
